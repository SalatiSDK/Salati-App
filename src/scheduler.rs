//! Durable at-most-one attempt, independent of rendering and OS timers.
use crate::{
    prayer_core::{Event, EventKind, Snapshot},
    storage::{self, StoreResult},
};
use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const RETENTION: i64 = 45 * 86400;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventId {
    pub location: String,
    pub date: String,
    pub prayer: EventKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Reserved,
    Requested,
    Failed,
    Skipped,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: EventId,
    pub event_at: String,
    pub visual: Outcome,
    pub audio: Outcome,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema_version: u32,
    maximum_seen: i64,
    records: Vec<Record>,
}

pub struct LedgerStore {
    path: PathBuf,
    ledger: Ledger,
}
impl LedgerStore {
    pub fn open(path: &Path, now: Timestamp) -> StoreResult<Self> {
        let ledger: Ledger = storage::read(path)?.unwrap_or(Ledger {
            schema_version: 1,
            maximum_seen: now.as_second(),
            records: Vec::new(),
        });
        if ledger.schema_version != 1 || ledger.records.len() > 10000 {
            return Err("Unsupported or oversized event ledger".into());
        }
        Timestamp::from_second(ledger.maximum_seen)?;
        for (index, record) in ledger.records.iter().enumerate() {
            let date: Date = record.id.date.parse()?;
            let at: Timestamp = record.event_at.parse()?;
            if record.id.location.is_empty()
                || record.id.location.len() > 64
                || !record
                    .id
                    .location
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || at.in_tz("Asia/Kuwait")?.date() != date
                || record.id.prayer.prayer_index().is_none()
                || ledger.records[..index]
                    .iter()
                    .any(|prior| prior.id == record.id)
            {
                return Err("Invalid or duplicate event reservation".into());
            }
        }
        Ok(Self {
            path: path.into(),
            ledger,
        })
    }
    fn reserve(
        &mut self,
        event: &Event,
        location: &str,
        now: Timestamp,
        visual: bool,
        audio: bool,
    ) -> StoreResult<Option<Record>> {
        if now.as_second() < self.ledger.maximum_seen.saturating_sub(RETENTION) {
            return Err("Clock is older than the event history horizon".into());
        }
        let id = EventId {
            location: location.into(),
            date: event.date.to_string(),
            prayer: event.kind,
        };
        if self.ledger.records.iter().any(|record| record.id == id) {
            return Ok(None);
        }
        let mut next = self.ledger.clone();
        next.maximum_seen = next.maximum_seen.max(now.as_second());
        let floor = next.maximum_seen.saturating_sub(RETENTION);
        next.records.retain(|record| {
            record
                .event_at
                .parse::<Timestamp>()
                .is_ok_and(|at| at.as_second() >= floor)
        });
        let record = Record {
            id,
            event_at: event.at.to_string(),
            visual: if visual {
                Outcome::Reserved
            } else {
                Outcome::Skipped
            },
            audio: if audio {
                Outcome::Reserved
            } else {
                Outcome::Skipped
            },
        };
        next.records.push(record.clone());
        storage::write(&self.path, &next)?;
        self.ledger = next;
        Ok(Some(record))
    }
    pub fn complete(&mut self, id: &EventId, visual: Outcome, audio: Outcome) -> StoreResult<()> {
        let mut next = self.ledger.clone();
        let record = next
            .records
            .iter_mut()
            .find(|record| &record.id == id)
            .ok_or("Unknown reservation")?;
        if record.visual == Outcome::Reserved {
            record.visual = visual;
        }
        if record.audio == Outcome::Reserved {
            record.audio = audio;
        }
        storage::write(&self.path, &next)?;
        self.ledger = next;
        Ok(())
    }
    pub fn records(&self) -> &[Record] {
        &self.ledger.records
    }
    fn checkpoint(&mut self, now: Timestamp) -> StoreResult<()> {
        if now.as_second().saturating_sub(self.ledger.maximum_seen) < 86400 {
            return Ok(());
        }
        let mut next = self.ledger.clone();
        next.maximum_seen = now.as_second();
        let floor = next.maximum_seen.saturating_sub(RETENTION);
        next.records.retain(|record| {
            record
                .event_at
                .parse::<Timestamp>()
                .is_ok_and(|at| at.as_second() >= floor)
        });
        storage::write(&self.path, &next)?;
        self.ledger = next;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct DeliveryPolicy {
    pub enabled: [bool; 5],
    pub muted: bool,
    pub automatic_audio_allowed: bool,
    pub audio_levels: [u8; 5],
    pub visual_allowed: bool,
}
pub struct Scheduler {
    generation: u64,
    future_only_after: Option<Timestamp>,
    maximum_seen: Timestamp,
}
impl Scheduler {
    pub fn new(now: Timestamp) -> Self {
        Self {
            generation: 0,
            future_only_after: None,
            maximum_seen: now,
        }
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// Settings, location and calendar changes never replay past events.
    pub fn reconfigure(&mut self, now: Timestamp) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.future_only_after = Some(now);
        self.generation
    }
    pub fn tick(
        &mut self,
        generation: u64,
        now: Timestamp,
        snapshot: &Snapshot,
        policy: DeliveryPolicy,
        ledger: &mut LedgerStore,
    ) -> StoreResult<Option<Record>> {
        if generation != self.generation {
            return Ok(None);
        }
        let maximum = self.maximum_seen.max(now);
        if now.as_second() < maximum.as_second().saturating_sub(RETENTION)
            || now.as_second() < ledger.ledger.maximum_seen.saturating_sub(RETENTION)
        {
            return Err("Clock predates retained event history".into());
        }
        self.maximum_seen = maximum;
        ledger.checkpoint(now)?;
        let today = now.in_tz("Asia/Kuwait")?.date();
        if snapshot.day(today).is_none() {
            return Ok(None);
        }
        let Some(event) = snapshot
            .events()
            .rev()
            .find(|event| event.kind.prayer_index().is_some() && event.at <= now)
        else {
            return Ok(None);
        };
        if now.as_nanosecond() - event.at.as_nanosecond() > 60_000_000_000
            || self
                .future_only_after
                .is_some_and(|cutoff| event.at <= cutoff)
        {
            return Ok(None);
        }
        let enabled = policy.enabled[event.kind.prayer_index().expect("Prayer event")];
        ledger.reserve(
            event,
            snapshot.location_id(),
            now,
            enabled && policy.visual_allowed,
            enabled
                && !policy.muted
                && policy.automatic_audio_allowed
                && policy.audio_levels[event.kind.prayer_index().expect("Prayer event")] > 0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prayer_core::{DayTimes, PrayerTimesProvider, mock::MockProvider};
    fn at(value: &str) -> Timestamp {
        value.parse().unwrap()
    }
    fn policy() -> DeliveryPolicy {
        DeliveryPolicy {
            enabled: [true; 5],
            muted: false,
            automatic_audio_allowed: true,
            audio_levels: [70; 5],
            visual_allowed: true,
        }
    }
    fn data() -> Snapshot {
        MockProvider
            .snapshot("2027-01-01".parse().unwrap())
            .unwrap()
    }
    #[test]
    fn zero_level_reserves_visual_only_and_raising_it_does_not_replay_audio() {
        let folder = crate::storage::test_directory("zero-audio-delivery");
        let date = "2026-10-31".parse().unwrap();
        let data = MockProvider.snapshot(date).unwrap();
        let event = data.day(date).unwrap()[0].clone();
        let now = event.at;
        let mut ledger = LedgerStore::open(&folder.join("ledger.json"), now).unwrap();
        let mut scheduler = Scheduler::new(now);
        let mut policy = policy();
        policy.audio_levels[0] = 0;
        let record = scheduler
            .tick(scheduler.generation(), now, &data, policy, &mut ledger)
            .unwrap()
            .unwrap();
        assert_eq!(record.visual, Outcome::Reserved);
        assert_eq!(record.audio, Outcome::Skipped);
        policy.audio_levels[0] = 100;
        assert!(
            scheduler
                .tick(scheduler.generation(), now, &data, policy, &mut ledger)
                .unwrap()
                .is_none()
        );
        drop(ledger);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn resume_window_is_exactly_sixty_seconds_and_never_a_queue() {
        for (seconds, expected) in [(30, true), (60, true), (61, false)] {
            let dir = storage::test_directory("catchup");
            let now = at("2027-01-01T05:01+03:00")
                .checked_add(jiff::SignedDuration::from_secs(seconds))
                .unwrap();
            let mut ledger = LedgerStore::open(&dir.join("events.json"), now).unwrap();
            let mut scheduler = Scheduler::new(now);
            assert_eq!(
                scheduler
                    .tick(0, now, &data(), policy(), &mut ledger)
                    .unwrap()
                    .is_some(),
                expected
            );
            if expected {
                assert!(
                    scheduler
                        .tick(0, now, &data(), policy(), &mut ledger)
                        .unwrap()
                        .is_none()
                );
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
    #[test]
    fn reservation_survives_restart_and_clock_rollback_and_calendar_correction() {
        let dir = storage::test_directory("restart");
        let file = dir.join("events.json");
        let now = at("2027-01-01T05:01+03:00");
        let mut ledger = LedgerStore::open(&file, now).unwrap();
        let mut scheduler = Scheduler::new(now);
        assert!(
            scheduler
                .tick(0, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_some()
        );
        drop(ledger);
        let mut ledger = LedgerStore::open(&file, now).unwrap();
        let mut restarted = Scheduler::new(now);
        assert!(
            restarted
                .tick(0, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_none()
        );
        assert!(
            restarted
                .tick(
                    0,
                    at("2027-01-01T05:00+03:00"),
                    &data(),
                    policy(),
                    &mut ledger
                )
                .unwrap()
                .is_none()
        );
        let times =
            ["05:02", "06:02", "12:02", "15:02", "17:02", "19:02"].map(|s| s.parse().unwrap());
        let corrected = Snapshot::new(
            "kw-demo-capital".into(),
            true,
            vec![DayTimes::new("2027-01-01".parse().unwrap(), times).unwrap()],
        )
        .unwrap();
        assert!(
            restarted
                .tick(
                    0,
                    at("2027-01-01T05:02+03:00"),
                    &corrected,
                    policy(),
                    &mut ledger
                )
                .unwrap()
                .is_none()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn stale_generations_settings_changes_and_muting_do_not_replay() {
        let dir = storage::test_directory("generation");
        let now = at("2027-01-01T05:01+03:00");
        let mut ledger = LedgerStore::open(&dir.join("events.json"), now).unwrap();
        let mut scheduler = Scheduler::new(now);
        let mut muted = policy();
        muted.muted = true;
        let record = scheduler
            .tick(0, now, &data(), muted, &mut ledger)
            .unwrap()
            .unwrap();
        assert_eq!(record.audio, Outcome::Skipped);
        assert!(
            scheduler
                .tick(0, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_none()
        );
        scheduler.reconfigure(now);
        assert!(
            scheduler
                .tick(0, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_none()
        );
        assert!(
            scheduler
                .tick(1, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_none()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn failed_storage_and_corrupt_ledger_never_authorize_delivery() {
        let dir = storage::test_directory("ledger-fail");
        let now = at("2027-01-01T05:01+03:00");
        let target = dir.join("events.json");
        let mut ledger = LedgerStore::open(&target, now).unwrap();
        std::fs::create_dir(&target).unwrap();
        assert!(
            Scheduler::new(now)
                .tick(0, now, &data(), policy(), &mut ledger)
                .is_err()
        );
        assert!(ledger.records().is_empty());
        std::fs::remove_dir(&target).unwrap();
        std::fs::write(&target, b"broken").unwrap();
        assert!(LedgerStore::open(&target, now).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn sunrise_and_old_history_do_not_trigger_and_channels_are_independent() {
        let dir = storage::test_directory("channels");
        let now = at("2027-01-01T06:01+03:00");
        let mut ledger = LedgerStore::open(&dir.join("events.json"), now).unwrap();
        let mut scheduler = Scheduler::new(now);
        assert!(
            scheduler
                .tick(0, now, &data(), policy(), &mut ledger)
                .unwrap()
                .is_none()
        );
        let noon = at("2027-01-01T12:01+03:00");
        let record = scheduler
            .tick(0, noon, &data(), policy(), &mut ledger)
            .unwrap()
            .unwrap();
        ledger
            .complete(&record.id, Outcome::Requested, Outcome::Failed)
            .unwrap();
        assert_eq!(ledger.records()[0].visual, Outcome::Requested);
        assert_eq!(ledger.records()[0].audio, Outcome::Failed);
        assert!(
            scheduler
                .tick(
                    0,
                    at("2026-01-01T05:01+03:00"),
                    &data(),
                    policy(),
                    &mut ledger
                )
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
