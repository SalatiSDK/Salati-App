//! Pure time/state derivation. No UI, OS notification, sound or file access.
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use std::{collections::BTreeMap, fmt};

pub trait Clock {
    fn now(&self) -> Timestamp;
}
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Fajr,
    Sunrise,
    Dhuhr,
    Asr,
    Maghrib,
    Isha,
}
impl EventKind {
    const ALL: [Self; 6] = [
        Self::Fajr,
        Self::Sunrise,
        Self::Dhuhr,
        Self::Asr,
        Self::Maghrib,
        Self::Isha,
    ];
    pub fn prayer_index(self) -> Option<usize> {
        match self {
            Self::Fajr => Some(0),
            Self::Sunrise => None,
            Self::Dhuhr => Some(1),
            Self::Asr => Some(2),
            Self::Maghrib => Some(3),
            Self::Isha => Some(4),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError(pub &'static str);
impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for CoreError {}

/// Six ordered civil times in the selected Kuwait calendar date.
#[derive(Debug, Clone)]
pub struct DayTimes {
    date: Date,
    times: [Time; 6],
}
impl DayTimes {
    pub fn new(date: Date, times: [Time; 6]) -> Result<Self, CoreError> {
        if times.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(CoreError(
                "Prayer/sunrise times must be strictly increasing",
            ));
        }
        Ok(Self { date, times })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub date: Date,
    pub kind: EventKind,
    pub at: Timestamp,
}

/// Validated local data window. Location and mock provenance remain explicit.
pub struct Snapshot {
    location_id: String,
    mock: bool,
    zone: TimeZone,
    days: BTreeMap<Date, [Event; 6]>,
}
impl Snapshot {
    pub fn new(location_id: String, mock: bool, days: Vec<DayTimes>) -> Result<Self, CoreError> {
        if location_id.is_empty()
            || location_id.len() > 64
            || !location_id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(CoreError("Invalid stable location identifier"));
        }
        if days.is_empty() || days.len() > 3 {
            return Err(CoreError("Expected one to three covered dates"));
        }
        let zone = TimeZone::get("Asia/Kuwait")
            .map_err(|_| CoreError("Asia/Kuwait timezone unavailable"))?;
        let mut result = BTreeMap::new();
        for day in days {
            let events: Vec<_> = day
                .times
                .iter()
                .zip(EventKind::ALL)
                .map(|(time, kind)| {
                    day.date
                        .to_datetime(*time)
                        .to_zoned(zone.clone())
                        .map(|zoned| Event {
                            date: day.date,
                            kind,
                            at: zoned.timestamp(),
                        })
                        .map_err(|_| CoreError("Invalid local event time"))
                })
                .collect::<Result<_, _>>()?;
            let events: [Event; 6] = events
                .try_into()
                .map_err(|_| CoreError("Six events required"))?;
            if result.insert(day.date, events).is_some() {
                return Err(CoreError("Duplicate calendar date"));
            }
        }
        let dates: Vec<_> = result.keys().copied().collect();
        if dates
            .windows(2)
            .any(|pair| pair[0].tomorrow().ok() != Some(pair[1]))
        {
            return Err(CoreError("Covered dates must be consecutive"));
        }
        Ok(Self {
            location_id,
            mock,
            zone,
            days: result,
        })
    }
    /// Ignore cache metadata: only event identities and instants affect delivery.
    pub fn same_schedule(&self, other: &Self) -> bool {
        self.location_id == other.location_id && self.mock == other.mock && self.days == other.days
    }
    pub fn location_id(&self) -> &str {
        &self.location_id
    }
    pub fn is_mock(&self) -> bool {
        self.mock
    }
    pub fn day(&self, date: Date) -> Option<&[Event; 6]> {
        self.days.get(&date)
    }
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &Event> + Clone {
        self.days.values().flatten()
    }
}

/// A selectable display time. IDs 0..5 are the six daily times; 6 and 7
/// are informational night markers and can never become scheduler events.
#[derive(Debug, Clone)]
pub struct DisplayTime {
    pub id: u8,
    pub at: Timestamp,
}
/// Night is sunset (Maghrib) through the *next date's* Fajr, never 00:00
/// or the API's STANDARD sunset-to-sunrise midpoint.
pub fn display_times(snapshot: &Snapshot, date: Date) -> Vec<DisplayTime> {
    let Some(day) = snapshot.day(date) else {
        return Vec::new();
    };
    let mut times: Vec<_> = day
        .iter()
        .enumerate()
        .map(|(id, event)| DisplayTime {
            id: id as u8,
            at: event.at,
        })
        .collect();
    if let Some(next) = date.tomorrow().ok().and_then(|d| snapshot.day(d)) {
        let start = day[4].at.as_nanosecond();
        let end = next[0].at.as_nanosecond();
        if end > start {
            for (id, part) in [(6, (end - start) / 2), (7, (end - start) * 2 / 3)] {
                if let Ok(at) = Timestamp::from_nanosecond(start + part) {
                    times.push(DisplayTime { id, at });
                }
            }
        }
    }
    times.sort_by_key(|event| event.at);
    times
}

/// Presentation timeline only. Informational times never enter the scheduler.
pub fn next_display_time(
    snapshot: &Snapshot,
    now: Timestamp,
    extras: [bool; 3],
) -> Option<(Date, DisplayTime)> {
    let today = now.to_zoned(snapshot.zone.clone()).date();
    [today.yesterday().ok(), Some(today), today.tomorrow().ok()]
        .into_iter()
        .flatten()
        .flat_map(|date| {
            display_times(snapshot, date)
                .into_iter()
                .map(move |e| (date, e))
        })
        .filter(|(_, event)| {
            event.at > now
                && match event.id {
                    1 => extras[0],
                    6 => extras[1],
                    7 => extras[2],
                    _ => true,
                }
        })
        .min_by_key(|(_, event)| event.at)
}

/// Current visual period, independent of the next countdown or display selection.
/// Sunrise starts its own period; Isha continues across midnight until Fajr.
pub fn current_period(snapshot: &Snapshot, now: Timestamp) -> Option<EventKind> {
    let today = now.to_zoned(snapshot.zone.clone()).date();
    snapshot.day(today)?;
    Some(
        snapshot
            .events()
            .rev()
            .find(|e| e.at <= now)
            .map_or(EventKind::Isha, |e| e.kind),
    )
}

/// Provider implementations return validated snapshots; the UI never reads raw data.
pub trait PrayerTimesProvider {
    fn snapshot(&self, date: Date) -> Result<Snapshot, CoreError>;
}

#[derive(Debug, Clone, Copy)]
pub struct IqamaMinutes([u16; 5]);
impl IqamaMinutes {
    pub fn new(minutes: [u16; 5]) -> Result<Self, CoreError> {
        if minutes.iter().any(|value| *value > 50) {
            return Err(CoreError("Iqama minutes exceed supported bound of 50"));
        }
        Ok(Self(minutes))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrayerState {
    Waiting {
        next: Event,
        remaining_seconds: u64,
    },
    Iqama {
        prayer: Event,
        until: Timestamp,
        remaining_seconds: u64,
    },
    MissingToday,
    MissingNext,
}

fn remaining(now: Timestamp, until: Timestamp) -> u64 {
    let nanos = until.as_nanosecond() - now.as_nanosecond();
    // Round a positive partial second up; never show zero before the boundary.
    ((nanos.max(0) + 999_999_999) / 1_000_000_000) as u64
}

/// Recompute from the current absolute time; no decrementing counter or side effects.
pub fn derive(clock: &impl Clock, snapshot: &Snapshot, iqama: IqamaMinutes) -> PrayerState {
    let now = clock.now();
    let today = now.to_zoned(snapshot.zone.clone()).date();
    if !snapshot.days.contains_key(&today) {
        return PrayerState::MissingToday;
    }
    let events = snapshot.days.values().flatten();
    let next = events.clone().find(|event| event.at > now);
    let previous = events.rev().find(|event| event.at <= now);
    if let Some(prayer) = previous
        && let Some(index) = prayer.kind.prayer_index()
    {
        let until = prayer
            .at
            .checked_add(SignedDuration::from_secs(i64::from(iqama.0[index]) * 60))
            .unwrap_or(Timestamp::MAX);
        let until = next.map_or(until, |next| until.min(next.at));
        if now < until {
            return PrayerState::Iqama {
                prayer: prayer.clone(),
                until,
                remaining_seconds: remaining(now, until),
            };
        }
    }
    match next {
        Some(next) => PrayerState::Waiting {
            next: next.clone(),
            remaining_seconds: remaining(now, next.at),
        },
        None => PrayerState::MissingNext,
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(test, debug_assertions, feature = "development-preview"))]
pub mod mock;
