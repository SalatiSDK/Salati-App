//! Background-owned settings, clock and scheduling; UI receives immutable frames.
#[cfg(any(debug_assertions, feature = "development-preview"))]
use crate::prayer_core::PrayerTimesProvider;
use crate::{
    prayer_core::{self, Clock, EventKind, IqamaMinutes, PrayerState, Snapshot},
    scheduler::{DeliveryPolicy, LedgerStore, Outcome, Record, Scheduler},
    settings::{Digits, HourCycle, Language, Settings},
};
use jiff::{Timestamp, civil::Date};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub enum Action {
    Language,
    Digits,
    HourCycle,
    Location,
    LocationIndex(usize),
    Mute(bool),
    MuteForThirtyMinutes,
    Hijri(i8),
    CompleteOnboarding,
    Iqama(usize, u16),
    Alert(usize, bool),
    Sound(usize, crate::services::sounds::SoundChoice),
    Volume(u8),
    PrayerVolume(usize, u8),
    /// One sound for all prayers (true) or one for each prayer (false).
    ShareSound(bool),
    SharedSound(crate::services::sounds::SoundChoice),
    SharedVolume(u8),
    AlertPosition(crate::services::alert_placement::AlertPosition),
    AlertScreen(crate::services::alert_placement::AlertScreen),
    AudioOutput(Option<String>),
    MinimizeToTray(bool),
    AutoUpdateCheck(bool),
    /// Global shortcut slot (0 stop sound, 1 mute) and its canonical text.
    Hotkey(usize, Option<String>),
    ExtraTime(usize, bool),
    ReduceMotion(bool),
    SelectTime(u8),
    Browse(i8),
    Today,
    Simulate,
    EndSimulation,
    Refresh,
    RefreshCalendar,
    RetryStorage,
    Stop,
}
impl Action {
    pub fn invalidates_delivery(&self) -> bool {
        matches!(
            self,
            Self::RetryStorage
                | Self::Location
                | Self::LocationIndex(..)
                | Self::Mute(..)
                | Self::MuteForThirtyMinutes
                | Self::Iqama(..)
                | Self::Alert(..)
                | Self::Sound(..)
                | Self::Volume(..)
                | Self::PrayerVolume(..)
                | Self::ShareSound(..)
                | Self::SharedSound(..)
                | Self::SharedVolume(..)
                | Self::AudioOutput(..)
                | Self::Simulate
                | Self::EndSimulation
        )
    }
}
pub enum Command {
    Action(Action),
    Completed(Record, Outcome, Outcome),
    ProfileVisibility(bool),
}
#[derive(Clone)]
pub struct Row {
    pub id: u8,
    pub name: String,
    pub time: String,
    pub active: bool,
    pub next: bool,
}
pub struct Frame {
    pub settings: Settings,
    pub data_mock: bool,
    pub source_label: &'static str,
    pub data_detail: &'static str,
    pub date: String,
    pub hijri: String,
    pub hijri_offset: i8,
    pub countdown: String,
    pub selected_time: i32,
    pub motif: i32,
    pub state: String,
    pub rows: Vec<Row>,
    pub status: String,
    pub simulation: bool,
    pub browsing: bool,
    pub viewing_today: bool,
    pub settings_writable: bool,
    pub ledger_healthy: bool,
    pub palette: crate::theme::Palette,
    pub diagnostics_healthy: bool,
    pub onboarding_complete: bool,
    pub effective_muted: bool,
    pub mute_until_label: String,
    pub generation: u64,
    pub processed_actions: u64,
}
pub enum Update {
    Frame(Box<Frame>),
    Delivery(Record, u64),
}
pub struct Worker {
    pub sender: Sender<Command>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Action(Action::Stop));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
struct At(Timestamp);
impl Clock for At {
    fn now(&self) -> Timestamp {
        self.0
    }
}

pub fn spawn(directory: PathBuf, publish: impl Fn(Update) + Send + 'static) -> Worker {
    spawn_mode(directory, false, publish)
}
/// The embedded Ministry of Awqaf perpetual timetable. It needs no network or
/// disk and has no fallback to development Mock, including preview builds.
pub fn spawn_calculated(directory: PathBuf, publish: impl Fn(Update) + Send + 'static) -> Worker {
    spawn_mode(directory, true, publish)
}
fn spawn_mode(directory: PathBuf, live: bool, publish: impl Fn(Update) + Send + 'static) -> Worker {
    let (sender, receiver) = mpsc::channel();
    let handle = thread::spawn(move || run(directory, receiver, live, publish));
    Worker {
        sender,
        handle: Some(handle),
    }
}

pub fn prayer_name(kind: EventKind, arabic: bool) -> &'static str {
    match (kind, arabic) {
        (EventKind::Fajr, true) => "الفجر",
        (EventKind::Sunrise, true) => "الشروق",
        (EventKind::Dhuhr, true) => "الظهر",
        (EventKind::Asr, true) => "العصر",
        (EventKind::Maghrib, true) => "المغرب",
        (EventKind::Isha, true) => "العشاء",
        (EventKind::Fajr, false) => "Fajr",
        (EventKind::Sunrise, false) => "Sunrise",
        (EventKind::Dhuhr, false) => "Dhuhr",
        (EventKind::Asr, false) => "Asr",
        (EventKind::Maghrib, false) => "Maghrib",
        (EventKind::Isha, false) => "Isha",
    }
}
pub fn digits(value: impl AsRef<str>, style: Digits) -> String {
    value
        .as_ref()
        .chars()
        .map(|c| {
            if style == Digits::Arabic && c.is_ascii_digit() {
                char::from_u32('٠' as u32 + c as u32 - '0' as u32).unwrap()
            } else {
                c
            }
        })
        .collect()
}
pub fn format_countdown(seconds: u64) -> String {
    if seconds < 3600 {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}
fn format_display_date(date: Date, today: Date, arabic: bool) -> String {
    let mut label = format!("{} {}", date.day(), gregorian_month(date.month(), arabic));
    if date.year() != today.year() {
        label.push_str(&format!(" {}", date.year()));
    }
    label
}
fn gregorian_month(month: i8, arabic: bool) -> &'static str {
    let names = if arabic {
        [
            "يناير",
            "فبراير",
            "مارس",
            "أبريل",
            "مايو",
            "يونيو",
            "يوليو",
            "أغسطس",
            "سبتمبر",
            "أكتوبر",
            "نوفمبر",
            "ديسمبر",
        ]
    } else {
        [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]
    };
    names[(month - 1) as usize]
}
fn hijri_month(month: i32, arabic: bool) -> &'static str {
    let names = if arabic {
        [
            "محرم",
            "صفر",
            "ربيع الأول",
            "ربيع الآخر",
            "جمادى الأولى",
            "جمادى الآخرة",
            "رجب",
            "شعبان",
            "رمضان",
            "شوال",
            "ذو القعدة",
            "ذو الحجة",
        ]
    } else {
        [
            "Muharram",
            "Safar",
            "Rabi I",
            "Rabi II",
            "Jumada I",
            "Jumada II",
            "Rajab",
            "Shaban",
            "Ramadan",
            "Shawwal",
            "Dhul Qadah",
            "Dhul Hijjah",
        ]
    };
    names.get((month - 1) as usize).copied().unwrap_or("—")
}
fn date_suffix(event_date: Date, today: Date, arabic: bool) -> &'static str {
    match event_date.cmp(&today) {
        std::cmp::Ordering::Greater => {
            if arabic {
                " · غداً"
            } else {
                " · tomorrow"
            }
        }
        std::cmp::Ordering::Less => {
            if arabic {
                " · أمس"
            } else {
                " · yesterday"
            }
        }
        std::cmp::Ordering::Equal => "",
    }
}
pub fn kind_id(kind: EventKind) -> u8 {
    match kind {
        EventKind::Fajr => 0,
        EventKind::Sunrise => 1,
        EventKind::Dhuhr => 2,
        EventKind::Asr => 3,
        EventKind::Maghrib => 4,
        EventKind::Isha => 5,
    }
}
pub fn display_name(id: u8, arabic: bool) -> &'static str {
    match (id, arabic) {
        (6, true) => "منتصف الليل",
        (6, false) => "Midnight",
        (7, true) => "الثلث الأخير",
        (7, false) => "Last third",
        (0, _) => prayer_name(EventKind::Fajr, arabic),
        (1, _) => prayer_name(EventKind::Sunrise, arabic),
        (2, _) => prayer_name(EventKind::Dhuhr, arabic),
        (3, _) => prayer_name(EventKind::Asr, arabic),
        (4, _) => prayer_name(EventKind::Maghrib, arabic),
        _ => prayer_name(EventKind::Isha, arabic),
    }
}
/// Only one or two decimal digits, in Latin or Arabic, within the iqama domain.
/// No signs, exponents, separators, control characters, trimming or coercion.
pub fn parse_iqama_input(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 4 {
        return None;
    }
    let mut value = 0_u16;
    let mut count = 0;
    for ch in text.chars() {
        let digit = match ch {
            '0'..='9' => ch as u32 - '0' as u32,
            '٠'..='٩' => ch as u32 - '٠' as u32,
            _ => return None,
        };
        count += 1;
        if count > 2 {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(digit as u16)?;
    }
    (value <= 50).then_some(value)
}

/// The automatic colour identity, from the real clock (never the browsed day).
///
/// The app wears the colour
/// of the time it is waiting for. During a prayer's iqama countdown it keeps
/// that prayer's colour until the iqama ends, then moves to the next time.
/// Otherwise it is the next *visible* time: the same row the list marks as
/// next, so showing or hiding extra times can only move the colour to the row
/// that becomes next, never back to a time that has already passed.
pub fn visual_identity(
    data: &Snapshot,
    now: Timestamp,
    iqama: [u16; 5],
    shown: [bool; 3],
) -> Option<u8> {
    let state = prayer_core::derive(&At(now), data, IqamaMinutes::new(iqama).ok()?);
    match state {
        PrayerState::Iqama { prayer, .. } => Some(kind_id(prayer.kind)),
        PrayerState::Waiting { next, .. } => Some(
            prayer_core::next_display_time(data, now, shown)
                .map_or(kind_id(next.kind), |(_, event)| event.id),
        ),
        PrayerState::MissingToday | PrayerState::MissingNext => None,
    }
}
pub fn motif_for(id: u8) -> i32 {
    match id {
        2 | 3 => 1,
        1 | 4 => 2,
        _ => 0,
    }
}
/// The live display day follows the visible timeline, not civil midnight.
/// Browsing and selection permissions must use this same anchor, including night markers.
fn display_context(
    civil_today: Date,
    state: Option<&PrayerState>,
    next_date: Option<Date>,
    browsed: Option<Date>,
) -> (Date, Date, bool) {
    let live = match state {
        Some(PrayerState::Iqama { prayer, .. }) => prayer.date,
        _ => next_date.unwrap_or(civil_today),
    };
    let selected = browsed.unwrap_or(live);
    (live, selected, selected != live)
}

fn rows_for(
    data: &Snapshot,
    selected: Date,
    derived: &PrayerState,
    settings: &Settings,
    browsing: bool,
) -> Vec<Row> {
    let active = match derived {
        PrayerState::Waiting { next, .. } => Some((next.kind, next.date)),
        PrayerState::Iqama { prayer, .. } => Some((prayer.kind, prayer.date)),
        _ => None,
    };
    let arabic = settings.language == Language::Arabic;
    prayer_core::display_times(data, selected)
        .into_iter()
        .filter(|event| match event.id {
            1 => settings.extra_times[0],
            6 => settings.extra_times[1],
            7 => settings.extra_times[2],
            _ => true,
        })
        .map(|event| {
            let time = event.at.in_tz("Asia/Kuwait").expect("Zone");
            let hour = time.hour();
            let formatted = if settings.hour_cycle == HourCycle::H24 {
                format!("{:02}:{:02}", hour, time.minute())
            } else {
                format!(
                    "{}:{:02} {}",
                    if hour % 12 == 0 { 12 } else { hour % 12 },
                    time.minute(),
                    if hour < 12 {
                        if settings.digits == Digits::Arabic {
                            "ص"
                        } else {
                            "AM"
                        }
                    } else if settings.digits == Digits::Arabic {
                        "م"
                    } else {
                        "PM"
                    }
                )
            };
            Row {
                id: event.id,
                name: display_name(event.id, arabic).into(),
                time: digits(formatted, settings.digits),
                next: false,
                active: !browsing
                    && active
                        .is_some_and(|(kind, date)| date == selected && kind_id(kind) == event.id),
            }
        })
        .collect()
}
fn snapshot(date: Date, location: &str) -> Result<Snapshot, String> {
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    {
        let base = prayer_core::mock::MockProvider
            .snapshot(date)
            .map_err(|e| e.to_string())?;
        let dates = [
            date.yesterday().map_err(|e| e.to_string())?,
            date,
            date.tomorrow().map_err(|e| e.to_string())?,
        ];
        let days = dates
            .into_iter()
            .map(|date| {
                let times = base
                    .day(date)
                    .expect("Mock coverage")
                    .each_ref()
                    .map(|event| {
                        event
                            .at
                            .in_tz("Asia/Kuwait")
                            .expect("Kuwait available")
                            .time()
                    });
                prayer_core::DayTimes::new(date, times)
            })
            .collect::<Result<_, _>>()
            .map_err(|e: prayer_core::CoreError| e.to_string())?;
        Snapshot::new(location.into(), true, days).map_err(|e| e.to_string())
    }
    #[cfg(not(any(debug_assertions, feature = "development-preview")))]
    {
        let _ = (date, location);
        Err("لا توجد مواقيت فعلية موثقة / Verified calendar unavailable".into())
    }
}

fn run(directory: PathBuf, receiver: Receiver<Command>, live: bool, publish: impl Fn(Update)) {
    let mut journal = crate::diagnostics::Journal::new(directory.join("diagnostics"));
    let mut diagnostics_healthy = true;
    let settings_path = directory.join("settings.json");
    let (mut settings, mut status, mut writable) = match Settings::load(&settings_path) {
        Ok(value) => (value, String::new(), true),
        Err(e) => (Settings::default(), format!("Settings: {e}"), false),
    };
    let initial = Timestamp::now();
    let mut onboarding_complete = settings.onboarding_complete;
    let mut scheduler = Scheduler::new(initial);
    let mut ledger = LedgerStore::open(
        &directory.join(if live {
            "calculated-events.json"
        } else {
            "demo-events.json"
        }),
        initial,
    )
    .map_err(|e| e.to_string());
    let mut ledger_healthy = ledger.is_ok();
    if let Err(error) = &ledger {
        if journal.record(&format!("Ledger: {error}")).is_err() {
            diagnostics_healthy = false;
        }
        if status.is_empty() {
            status = format!("Ledger: {error}");
        }
    }
    let mut simulation: Option<(Timestamp, Instant)> = None;
    let mut browse: Option<Date> = None;
    let mut selected_time: Option<(Date, u8)> = None;
    let mut processed_actions = 0_u64;
    let mut hijri_cache: Option<(Date, i8, Language, String)> = None;
    let mut cached: Option<(Date, String, Snapshot)> = None;
    let mut last_muted = settings.muted_at(initial);
    let mut profile_was_hidden = false;
    let mut profile_restored = false;
    loop {
        // Preferences use the real wall clock, independently of the prayer demo clock.
        let preference_now = Timestamp::now();
        if writable
            && settings
                .mute_until
                .is_some_and(|until| until <= preference_now.as_second())
        {
            let mut updated = settings.clone();
            updated.mute_until = None;
            match updated.save(&settings_path) {
                Ok(()) => settings = updated,
                Err(error) => {
                    status = format!("Mute expiry save: {error}");
                    writable = false;
                }
            }
        }
        let effective_muted = settings.muted_at(preference_now);
        let now = simulation.map_or_else(Timestamp::now, |(at, started)| {
            at.checked_add(jiff::SignedDuration::from_millis(
                started.elapsed().as_millis() as i64,
            ))
            .unwrap_or(at)
        });
        if last_muted != effective_muted {
            scheduler.reconfigure(now);
            last_muted = effective_muted;
        }
        let today = match now.in_tz("Asia/Kuwait") {
            Ok(z) => z.date(),
            Err(_) => break,
        };
        let region = crate::awqaf::region(&settings.location_id).expect("Validated city");
        if cached
            .as_ref()
            .is_none_or(|(date, location, _)| *date != today || *location != settings.location_id)
        {
            cached = if live {
                crate::awqaf::snapshot(region, today).map_err(|e| e.to_string())
            } else {
                snapshot(today, &settings.location_id)
            }
            .ok()
            .map(|data| (today, settings.location_id.clone(), data));
        }
        if let Some((_, _, data)) = &cached
            && (simulation.is_some() || (live && !data.is_mock() && onboarding_complete))
            && writable
        {
            match &mut ledger {
                Ok(ledger) => match scheduler.tick(
                    scheduler.generation(),
                    now,
                    data,
                    DeliveryPolicy {
                        enabled: settings.prayer_alerts,
                        muted: effective_muted,
                        automatic_audio_allowed: live && simulation.is_none() && !data.is_mock(),
                        audio_levels: std::array::from_fn(|index| settings.prayer_volume(index)),
                        visual_allowed: true,
                    },
                    ledger,
                ) {
                    Ok(Some(record))
                        if record.visual == Outcome::Reserved
                            || record.audio == Outcome::Reserved =>
                    {
                        ledger_healthy = true;
                        publish(Update::Delivery(record, scheduler.generation()))
                    }
                    Ok(_) => ledger_healthy = true,
                    Err(e) => {
                        ledger_healthy = false;
                        status = format!("Scheduler: {e}");
                    }
                },
                Err(e) => status = format!("Ledger: {e}"),
            }
        }
        let arabic = settings.language == Language::Arabic;
        let derived = cached.as_ref().map(|(_, _, data)| {
            prayer_core::derive(
                &At(now),
                data,
                IqamaMinutes::new(settings.iqama_minutes).expect("Validated settings"),
            )
        });
        let next_display = cached.as_ref().and_then(|(_, _, data)| {
            prayer_core::next_display_time(data, now, settings.extra_times)
        });
        let (_, selected, browsing) = display_context(
            today,
            derived.as_ref(),
            next_display.as_ref().map(|(date, _)| *date),
            browse,
        );
        let viewed = if selected != today {
            if live {
                crate::awqaf::snapshot(region, selected).ok()
            } else {
                snapshot(selected, &settings.location_id).ok()
            }
        } else {
            None
        };
        // Never present today's snapshot as a missing historical/future day.
        let display_data = if selected != today {
            viewed.as_ref()
        } else {
            cached.as_ref().map(|(_, _, data)| data)
        };
        let mut countdown = "--:--:--".to_string();
        let mut state = if arabic {
            "المواقيت الفعلية غير متوفرة"
        } else {
            "Verified calendar unavailable"
        }
        .to_string();
        let mut rows = Vec::new();
        let mut motif = 0;
        let mut palette = crate::theme::palette(settings.theme, &PrayerState::MissingToday);
        if let Some((_, _, data)) = &cached {
            let derived = prayer_core::derive(
                &At(now),
                data,
                IqamaMinutes::new(settings.iqama_minutes).expect("Settings validated"),
            );
            if let Some(id) =
                visual_identity(data, now, settings.iqama_minutes, settings.extra_times)
            {
                palette = crate::theme::for_display(id);
                motif = motif_for(id);
            }
            rows = display_data.map_or_else(Vec::new, |view| {
                rows_for(view, selected, &derived, &settings, browsing)
            });
            match derived {
                PrayerState::Waiting {
                    next,
                    remaining_seconds,
                } => {
                    countdown = format_countdown(remaining_seconds);
                    state = if arabic {
                        format!(
                            "باقي على {}{}",
                            prayer_name(next.kind, true),
                            date_suffix(next.date, today, true)
                        )
                    } else {
                        format!(
                            "Until {}{}",
                            prayer_name(next.kind, false),
                            date_suffix(next.date, today, false)
                        )
                    };
                }
                PrayerState::Iqama {
                    prayer,
                    remaining_seconds,
                    ..
                } => {
                    countdown = format_countdown(remaining_seconds);
                    state = if arabic {
                        format!(
                            "باقي على إقامة {}{}",
                            prayer_name(prayer.kind, true),
                            date_suffix(prayer.date, today, true)
                        )
                    } else {
                        format!(
                            "Until {} iqama{}",
                            prayer_name(prayer.kind, false),
                            date_suffix(prayer.date, today, false)
                        )
                    };
                }
                PrayerState::MissingToday => {}
                PrayerState::MissingNext => {
                    state = if arabic {
                        "مواقيت الغد غير متوفرة"
                    } else {
                        "Tomorrow's times unavailable"
                    }
                    .into()
                }
            }
        }
        if cached.is_none() {
            rows = display_data.map_or_else(Vec::new, |view| {
                rows_for(
                    view,
                    selected,
                    &PrayerState::MissingToday,
                    &settings,
                    browsing,
                )
            });
        }
        if !matches!(derived, Some(PrayerState::Iqama { .. }))
            && let Some((_, event)) = &next_display
        {
            let nanos = (event.at.as_nanosecond() - now.as_nanosecond()).max(0);
            countdown = format_countdown(((nanos + 999_999_999) / 1_000_000_000) as u64);
            state = if arabic {
                format!("باقي على {}", display_name(event.id, true))
            } else {
                format!("Until {}", display_name(event.id, false))
            };
            for row in &mut rows {
                row.active = false;
            }
        }
        if let Some((date, event)) = &next_display {
            for row in &mut rows {
                row.next = selected == *date && row.id == event.id;
                if selected_time.is_none() && !matches!(derived, Some(PrayerState::Iqama { .. })) {
                    row.active = !browsing && row.next;
                }
            }
        }
        if browsing {
            countdown = "--:--:--".into();
            // No caption; the "Back to today" pill explains the state.
            state = String::new();
        }
        if browsing || selected_time.is_some_and(|(date, _)| date != selected) {
            selected_time = None;
        }
        if let Some((date, id)) = selected_time {
            if let Some(event) = display_data.and_then(|data| {
                prayer_core::display_times(data, date)
                    .into_iter()
                    .find(|e| e.id == id && rows.iter().any(|row| row.id == id))
            }) {
                // A validated selection previews this time's identity only. Delivery and
                // the automatic fallback continue to use the real prayer clock.
                palette = crate::theme::for_display(id);
                motif = motif_for(id);
                let delta = event.at.as_second() - now.as_second();
                countdown = format_countdown(delta.unsigned_abs());
                state = match (arabic, delta.cmp(&0)) {
                    (true, std::cmp::Ordering::Greater) => {
                        format!("باقي على {}", display_name(id, true))
                    }
                    (true, std::cmp::Ordering::Less) => {
                        format!("مضى على {}", display_name(id, true))
                    }
                    (true, _) => format!("حان وقت {}", display_name(id, true)),
                    (false, std::cmp::Ordering::Greater) => {
                        format!("Until {}", display_name(id, false))
                    }
                    (false, std::cmp::Ordering::Less) => {
                        format!("Since {}", display_name(id, false))
                    }
                    (false, _) => format!("{} now", display_name(id, false)),
                };
                for row in &mut rows {
                    row.active = row.id == id;
                }
            } else {
                selected_time = None;
            }
        }
        let data_mock = !live && demo_available();
        let source_label = if live {
            if arabic {
                "المواقيت الدائمة"
            } else {
                "Perpetual timetable"
            }
        } else if arabic {
            "بيانات تجريبية · Mock"
        } else {
            "Development data · Mock"
        };
        let data_detail = if live {
            match (cached.is_some(), arabic) {
                (true, true) => "المواقيت الدائمة · مضمنة في التطبيق",
                (true, false) => "Perpetual timetable · built in",
                (false, true) => "تعذر قراءة جدول المواقيت المضمن",
                (false, false) => "Built-in timetable could not be read",
            }
        } else if arabic {
            "محاكاة معزولة · ليست للاستخدام اليومي"
        } else {
            "Isolated simulation · not for daily use"
        };
        let normal = if live {
            data_detail
        } else if simulation.is_some() {
            if arabic {
                "محاكاة · إشعار تجريبي صامت"
            } else {
                "Simulation · silent demo alert"
            }
        } else if demo_available() {
            if arabic {
                "بيانات تجريبية · التنبيهات التلقائية متوقفة"
            } else {
                "Demo data · automatic alerts disabled"
            }
        } else {
            if arabic {
                "أضف تقويماً موثقاً قبل الاستخدام"
            } else {
                "A verified calendar is required"
            }
        };
        if hijri_cache
            .as_ref()
            .is_none_or(|(date, offset, language, _)| {
                *date != selected
                    || *offset != settings.hijri_offset
                    || *language != settings.language
            })
        {
            #[cfg(windows)]
            let value = selected
                .at(12, 0, 0, 0)
                .in_tz("Asia/Kuwait")
                .ok()
                .and_then(|date| {
                    crate::platform::windows::hijri::for_instant(
                        date.timestamp(),
                        settings.hijri_offset,
                    )
                    .ok()
                })
                .map(|(_year, month, day)| format!("{day} {}", hijri_month(month, arabic)))
                .unwrap_or_else(|| "--".into());
            #[cfg(not(windows))]
            let value = "--".into();
            hijri_cache = Some((selected, settings.hijri_offset, settings.language, value));
        }
        if status.is_empty() {
            journal.clear_repeat();
        } else if let Err(error) = journal.record(&status) {
            diagnostics_healthy = false;
            eprintln!("Local diagnostics unavailable: {error}");
        }
        publish(Update::Frame(Box::new(Frame {
            settings: settings.clone(),
            data_mock,
            source_label,
            data_detail,
            date: digits(
                format_display_date(selected, today, arabic),
                settings.digits,
            ),
            hijri: digits(
                &hijri_cache.as_ref().expect("Hijri cached").3,
                settings.digits,
            ),
            hijri_offset: settings.hijri_offset,
            countdown: digits(countdown, settings.digits),
            selected_time: selected_time.map_or(-1, |(_, id)| i32::from(id)),
            motif,
            state,
            rows,
            status: if status.is_empty() {
                normal.into()
            } else {
                status.clone()
            },
            simulation: simulation.is_some(),
            browsing,
            viewing_today: !browsing,
            settings_writable: writable,
            ledger_healthy,
            palette,
            diagnostics_healthy,
            onboarding_complete,
            effective_muted,
            mute_until_label: settings
                .mute_until
                .filter(|_| effective_muted && !settings.muted)
                .and_then(|until| Timestamp::from_second(until).ok())
                .and_then(|until| until.in_tz("Asia/Kuwait").ok())
                .map(|until| {
                    digits(
                        format!(
                            "{:02}:{:02}:{:02} · Asia/Kuwait",
                            until.hour(),
                            until.minute(),
                            until.second()
                        ),
                        settings.digits,
                    )
                })
                .unwrap_or_default(),
            generation: scheduler.generation(),
            processed_actions,
        })));
        let command = match receiver.recv_timeout(Duration::from_secs(1)) {
            Ok(command) => command,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        if matches!(&command, Command::Action(_)) {
            processed_actions += 1;
        }
        match command {
            Command::ProfileVisibility(visible) => {
                profile_restored |= visible && profile_was_hidden;
                profile_was_hidden |= !visible;
                let value = serde_json::json!({"processId": std::process::id(), "visible": visible, "restoredAfterHide": profile_restored, "calculatedCalendar": live, "calendarCoverage": cached.is_some(), "mockData": !live && demo_available()});
                if let Err(error) =
                    crate::storage::write(&directory.join("profile-visibility.json"), &value)
                {
                    status = format!("Profile visibility: {error}");
                }
            }
            Command::Completed(record, visual, audio) => {
                if let Ok(ledger) = &mut ledger
                    && let Err(e) = ledger.complete(&record.id, visual, audio)
                {
                    ledger_healthy = false;
                    status = format!("Ledger completion: {e}");
                }
            }
            Command::Action(Action::Stop) => break,
            Command::Action(Action::SelectTime(id)) if id < 8 && !browsing => {
                selected_time = if selected_time == Some((selected, id)) {
                    None
                } else {
                    Some((selected, id))
                };
            }
            Command::Action(Action::Browse(offset)) => {
                browse = Some(
                    selected
                        .checked_add(jiff::Span::new().days(i64::from(offset)))
                        .unwrap_or(selected),
                );
                selected_time = None;
            }
            Command::Action(Action::Today) => {
                browse = None;
                selected_time = None;
            }
            Command::Action(Action::RetryStorage) => match Settings::load(&settings_path) {
                Ok(loaded) => {
                    settings = loaded;
                    onboarding_complete = settings.onboarding_complete;
                    writable = true;
                    status.clear();
                    simulation = None;
                    selected_time = None;
                    browse = None;
                    cached = None;
                    scheduler.reconfigure(Timestamp::now());
                }
                Err(error) => {
                    writable = false;
                    status = format!("Settings retry: {error}");
                }
            },
            Command::Action(Action::Refresh) => cached = None,
            Command::Action(Action::RefreshCalendar) => cached = None,
            Command::Action(Action::EndSimulation) => {
                simulation = None;
                browse = None;
                cached = None;
                scheduler.reconfigure(Timestamp::now());
            }
            Command::Action(Action::Simulate) if live => {
                status = "Simulation is isolated from the calculated calendar".into();
            }
            Command::Action(Action::Simulate) => {
                if !writable {
                    status = if arabic {
                        "تعذر بدء المحاكاة: راجع حالة حفظ الإعدادات"
                    } else {
                        "Simulation blocked: check settings storage"
                    }
                    .into();
                    continue;
                }
                let Ok(history) = &ledger else {
                    status = if arabic {
                        "تعذر بدء المحاكاة: سجل منع التكرار غير متاح"
                    } else {
                        "Simulation blocked: delivery ledger unavailable"
                    }
                    .into();
                    continue;
                };
                if let Some((_, _, data)) = &cached
                    && let Some(next) = data.events().find(|event| {
                        let Some(index) = event.kind.prayer_index() else {
                            return false;
                        };
                        event.at > now
                            && settings.prayer_alerts[index]
                            && !history.records().iter().any(|record| {
                                record.id.location == data.location_id()
                                    && record.id.date == event.date.to_string()
                                    && record.id.prayer == event.kind
                            })
                    })
                {
                    let start = next
                        .at
                        .checked_sub(jiff::SignedDuration::from_secs(3))
                        .unwrap_or(now);
                    simulation = Some((start, Instant::now()));
                    browse = None;
                    scheduler.reconfigure(start);
                    status.clear();
                } else {
                    status = if arabic {"لا توجد مواعيد مفعّلة غير مجرّبة ضمن الجدول؛ يمكنك تجربة شريط التنبيه من الإعدادات"} else {"No untested enabled times remain in this calendar; preview the overlay in Settings"}.into();
                }
            }
            Command::Action(action) => {
                let reschedule = action.invalidates_delivery();
                let mut updated = settings.clone();
                match action {
                    Action::Language => {
                        updated.language = if arabic {
                            Language::English
                        } else {
                            Language::Arabic
                        }
                    }
                    Action::Digits => {
                        updated.digits = if settings.digits == Digits::Latin {
                            Digits::Arabic
                        } else {
                            Digits::Latin
                        }
                    }
                    Action::HourCycle => {
                        updated.hour_cycle = if settings.hour_cycle == HourCycle::H12 {
                            HourCycle::H24
                        } else {
                            HourCycle::H12
                        }
                    }
                    Action::Location => {
                        let current = crate::awqaf::REGIONS
                            .iter()
                            .position(|r| r.id == region.id)
                            .unwrap_or(0);
                        updated.location_id = crate::awqaf::REGIONS
                            [(current + 1) % crate::awqaf::REGIONS.len()]
                        .id
                        .into();
                    }
                    Action::LocationIndex(index) => {
                        if let Some(region) = crate::awqaf::REGIONS.get(index) {
                            updated.location_id = region.id.into();
                        } else {
                            continue;
                        }
                    }
                    Action::Mute(value) => {
                        updated.muted = value;
                        updated.mute_until = None;
                    }
                    Action::MuteForThirtyMinutes => {
                        updated.muted = false;
                        updated.mute_until = Some(preference_now.as_second().saturating_add(1800));
                    }
                    Action::ExtraTime(index, show) if index < 3 => {
                        updated.extra_times[index] = show;
                        selected_time = None;
                    }
                    Action::ReduceMotion(reduce) => updated.reduce_motion = reduce,
                    Action::Hijri(offset) => updated.hijri_offset = offset,
                    Action::CompleteOnboarding => {
                        onboarding_complete = true;
                        updated.onboarding_complete = true;
                    }
                    Action::Iqama(index, value) if index < 5 => {
                        updated.iqama_minutes[index] = value.min(50)
                    }
                    Action::Sound(index, sound) if index < 5 => {
                        updated.prayer_sounds[index] = sound
                    }
                    Action::PrayerVolume(index, volume) if index < 5 && volume <= 100 => {
                        updated
                            .prayer_volumes
                            .get_or_insert([updated.audio_volume; 5])[index] = volume;
                        updated.muted = false;
                        updated.mute_until = None;
                    }
                    Action::ShareSound(shared) => updated.share_sound(shared),
                    Action::SharedSound(sound) => updated.set_shared_sound(sound),
                    Action::SharedVolume(volume) if volume <= 100 => {
                        updated.set_shared_volume(volume);
                        updated.muted = false;
                        updated.mute_until = None;
                    }
                    Action::AlertPosition(position) => updated.alert_position = position,
                    Action::AlertScreen(screen) if screen.is_valid() => {
                        updated.alert_screen = screen
                    }
                    Action::Volume(volume) if volume <= 100 => {
                        updated.audio_volume = volume;
                        // An explicit level change supersedes legacy/tray mute state.
                        updated.muted = false;
                        updated.mute_until = None;
                    }
                    Action::AudioOutput(output) => updated.audio_output = output,
                    Action::MinimizeToTray(value) => updated.minimize_to_tray = value,
                    Action::AutoUpdateCheck(value) => updated.auto_update_check = value,
                    Action::Hotkey(slot, text) if slot < crate::services::hotkeys::SLOTS => {
                        updated.hotkeys[slot] = text
                    }
                    Action::Alert(index, value) if index < 5 => {
                        updated.prayer_alerts[index] = value
                    }
                    _ => continue,
                }
                if !writable {
                    status = "Settings file needs repair; original preserved".into();
                    continue;
                }
                if updated == settings {
                    continue; // Still acknowledge the action on the next frame; no redundant flush.
                }
                let location_changed = updated.location_id != settings.location_id;
                match updated.save(&settings_path) {
                    Ok(()) => {
                        settings = updated;
                        status.clear();
                        if reschedule {
                            scheduler.reconfigure(now);
                        }
                        if location_changed {
                            cached = None;
                        }
                    }
                    Err(e) => {
                        status = format!("Settings save: {e}");
                        writable = false;
                    }
                }
            }
        }
    }
}

pub const fn demo_available() -> bool {
    cfg!(any(debug_assertions, feature = "development-preview"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_never_highlights_a_same_named_prayer_from_another_date() {
        use crate::prayer_core::PrayerTimesProvider;
        let today: Date = "2027-01-01".parse().unwrap();
        let data = prayer_core::mock::MockProvider.snapshot(today).unwrap();
        let after_isha = data.day(today).unwrap()[5]
            .at
            .checked_add(jiff::SignedDuration::from_secs(7200))
            .unwrap();
        let derived =
            prayer_core::derive(&At(after_isha), &data, IqamaMinutes::new([20; 5]).unwrap());
        let PrayerState::Waiting { next, .. } = &derived else {
            panic!("Expected tomorrow's Fajr")
        };
        assert_eq!(next.date, today.tomorrow().unwrap());
        assert_eq!(date_suffix(next.date, today, true), " · غداً");
        assert!(
            rows_for(&data, today, &derived, &Settings::default(), false)
                .iter()
                .all(|row| !row.active)
        );
        assert!(
            rows_for(&data, next.date, &derived, &Settings::default(), true)
                .iter()
                .all(|row| !row.active)
        );
        let days = [today.yesterday().unwrap(), today]
            .into_iter()
            .map(|date| {
                prayer_core::DayTimes::new(
                    date,
                    ["05:00", "06:00", "12:00", "15:00", "18:00", "23:50"]
                        .map(|time| time.parse().unwrap()),
                )
                .unwrap()
            })
            .collect();
        let data = Snapshot::new("kw-demo-capital".into(), true, days).unwrap();
        let derived = prayer_core::derive(
            &At("2027-01-01T00:05+03:00".parse().unwrap()),
            &data,
            IqamaMinutes::new([20; 5]).unwrap(),
        );
        assert!(matches!(&derived,PrayerState::Iqama{prayer,..} if prayer.date<today));
        assert!(
            rows_for(&data, today, &derived, &Settings::default(), false)
                .iter()
                .all(|row| !row.active)
        );
        let derived = prayer_core::derive(
            &At("2027-01-01T04:59+03:00".parse().unwrap()),
            &data,
            IqamaMinutes::new([20; 5]).unwrap(),
        );
        let rows = rows_for(&data, today, &derived, &Settings::default(), false);
        assert!(rows[0].active && rows.iter().filter(|row| row.active).count() == 1);
    }
    #[test]
    fn independent_digits_do_not_change_non_digits() {
        assert_eq!(digits("Fajr 05:02 PM", Digits::Arabic), "Fajr ٠٥:٠٢ PM");
        assert_eq!(digits("05:02", Digits::Latin), "05:02");
    }
    #[test]
    fn expired_temporary_mute_is_cleared_on_worker_and_persisted() {
        let folder = crate::storage::test_directory("worker-mute-expiry");
        let path = folder.join("settings.json");
        Settings {
            mute_until: Some(Timestamp::now().as_second() + 1),
            ..Settings::default()
        }
        .save(&path)
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |update| {
            let _ = tx.send(update);
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut expired = false;
        while Instant::now() < deadline {
            if let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap()
                && !frame.effective_muted
                && frame.settings.mute_until.is_none()
            {
                expired = true;
                break;
            }
        }
        drop(worker);
        assert!(expired);
        assert_eq!(Settings::load(&path).unwrap().mute_until, None);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn build_mode_never_silently_introduces_mock_into_ordinary_release() {
        let value = snapshot("2026-10-28".parse().unwrap(), "kw-demo-capital");
        if demo_available() {
            assert!(value.unwrap().is_mock());
        } else {
            assert!(value.is_err());
        }
    }
    #[test]
    fn corrupt_settings_and_ledger_are_reported_without_overwriting() {
        let folder = crate::storage::test_directory("worker-corrupt");
        let settings_path = folder.join("settings.json");
        let ledger_path = folder.join("demo-events.json");
        std::fs::write(&settings_path, b"{invalid settings").unwrap();
        std::fs::write(&ledger_path, b"{invalid ledger").unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |update| {
            let _ = tx.send(update);
        });
        let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("Expected frame")
        };
        assert!(!frame.settings_writable && !frame.ledger_healthy);
        worker.sender.send(Command::Action(Action::Digits)).unwrap();
        let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("Expected frame")
        };
        assert!(!frame.settings_writable && !frame.ledger_healthy);
        assert_eq!(frame.settings.digits, Digits::Latin);
        worker
            .sender
            .send(Command::Action(Action::CompleteOnboarding))
            .unwrap();
        let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("Expected frame")
        };
        assert!(frame.onboarding_complete);
        assert!(!frame.settings.onboarding_complete && !frame.settings_writable);
        drop(worker);
        assert_eq!(std::fs::read(&settings_path).unwrap(), b"{invalid settings");
        assert_eq!(std::fs::read(&ledger_path).unwrap(), b"{invalid ledger");
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    fn restarting_demo_selects_another_event_without_erasing_delivery_history() {
        let folder = crate::storage::test_directory("worker-repeat-demo");
        let mut settings = Settings::default();
        settings.prayer_alerts[0] = false;
        settings.save(&folder.join("settings.json")).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |update| {
            let _ = tx.send(update);
        });
        let mut ids = Vec::new();
        for _ in 0..2 {
            worker
                .sender
                .send(Command::Action(Action::Simulate))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(7);
            while Instant::now() < deadline {
                if let Ok(Update::Delivery(record, _)) = rx.recv_timeout(Duration::from_secs(2)) {
                    assert_ne!(
                        record.id.prayer,
                        EventKind::Fajr,
                        "Explicit simulation must respect disabled prayers"
                    );
                    ids.push(record.id.clone());
                    worker
                        .sender
                        .send(Command::Completed(
                            record,
                            Outcome::Requested,
                            Outcome::Skipped,
                        ))
                        .unwrap();
                    break;
                }
            }
            worker
                .sender
                .send(Command::Action(Action::EndSimulation))
                .unwrap();
        }
        drop(worker);
        assert_eq!(
            ids.len(),
            2,
            "A second explicit demo must select an unprocessed future event"
        );
        assert_ne!(ids[0], ids[1]);
        let ledger = LedgerStore::open(&folder.join("demo-events.json"), Timestamp::now()).unwrap();
        assert_eq!(ledger.records().len(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    fn disabled_demo_calendar_explains_why_simulation_cannot_start() {
        let folder = crate::storage::test_directory("worker-disabled-demo");
        Settings {
            prayer_alerts: [false; 5],
            ..Settings::default()
        }
        .save(&folder.join("settings.json"))
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |update| {
            let _ = tx.send(update);
        });
        worker
            .sender
            .send(Command::Action(Action::Simulate))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut explained = false;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
                Update::Frame(frame) if frame.processed_actions >= 1 => {
                    assert!(!frame.simulation);
                    assert!(frame.status.contains("لا توجد مواعيد"));
                    explained = true;
                    break;
                }
                Update::Delivery(..) => panic!("Disabled calendar must not deliver"),
                _ => {}
            }
        }
        drop(worker);
        assert!(explained);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    fn browsing_during_simulation_keeps_live_delivery_and_persisted_preferences() {
        let folder = crate::storage::test_directory("worker");
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |update| {
            let _ = tx.send(update);
        });
        let initial = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(initial,Update::Frame(frame) if frame.rows.len()==8));
        worker.sender.send(Command::Action(Action::Digits)).unwrap();
        worker
            .sender
            .send(Command::Action(Action::MuteForThirtyMinutes))
            .unwrap();
        worker
            .sender
            .send(Command::Action(Action::Simulate))
            .unwrap();
        worker
            .sender
            .send(Command::Action(Action::Browse(1)))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut saw_browse = false;
        let mut delivered = false;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
                Update::Frame(frame) => {
                    if frame.browsing {
                        assert!(
                            frame.effective_muted,
                            "Prayer simulation must not advance the preference clock"
                        );
                        assert_eq!(frame.countdown, "--:--:--");
                        saw_browse = true;
                    }
                }
                Update::Delivery(record, _) => {
                    assert_eq!(record.audio, Outcome::Skipped);
                    worker
                        .sender
                        .send(Command::Completed(
                            record,
                            Outcome::Requested,
                            Outcome::Skipped,
                        ))
                        .unwrap();
                    delivered = true;
                    break;
                }
            }
        }
        assert!(saw_browse && delivered);
        drop(worker);
        assert_eq!(
            Settings::load(&folder.join("settings.json"))
                .unwrap()
                .digits,
            Digits::Arabic
        );
        let ledger = LedgerStore::open(&folder.join("demo-events.json"), Timestamp::now()).unwrap();
        assert_eq!(ledger.records().len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod display_format_tests {
    use super::*;
    #[test]
    fn iqama_input_accepts_only_bounded_decimal_digits() {
        for (text, value) in [("0", 0), ("50", 50), ("٢٥", 25), ("٠", 0), ("٥٠", 50)] {
            assert_eq!(parse_iqama_input(text), Some(value));
        }
        for text in [
            "", "51", "٥١", "-1", "+2", " 2", "2 ", "1.5", "1e1", "1\n", "1\0", "100", "000",
            "NaN", "∞", "١/٢",
        ] {
            assert_eq!(parse_iqama_input(text), None, "{text:?}");
        }
        assert_eq!(parse_iqama_input(&"1".repeat(10000)), None);
    }

    use crate::prayer_core::PrayerTimesProvider;
    #[test]
    fn distant_years_remain_identifiable_without_cluttering_current_dates() {
        let today = "2026-10-30".parse().unwrap();
        assert_eq!(format_display_date(today, today, true), "30 أكتوبر");
        assert_eq!(
            format_display_date("2025-10-30".parse().unwrap(), today, true),
            "30 أكتوبر 2025"
        );
        assert_eq!(
            format_display_date("2027-01-01".parse().unwrap(), today, false),
            "1 January 2027"
        );
    }
    #[test]
    fn countdown_omits_empty_hours_without_losing_seconds() {
        assert_eq!(format_countdown(0), "0:00");
        assert_eq!(format_countdown(540), "9:00");
        assert_eq!(format_countdown(3599), "59:59");
        assert_eq!(format_countdown(3600), "1:00:00");
        assert_eq!(format_countdown(3601), "1:00:01");
    }
    #[test]
    fn latin_numbers_use_am_pm_even_with_arabic_labels() {
        let date = "2026-10-29".parse().unwrap();
        let data = crate::prayer_core::mock::MockProvider
            .snapshot(date)
            .unwrap();
        let settings = Settings::default();
        let rows = rows_for(&data, date, &PrayerState::MissingToday, &settings, false);
        assert!(rows[0].time.ends_with("AM"));
        assert!(rows[2].time.ends_with("PM"));
        let settings = Settings {
            digits: Digits::Arabic,
            ..settings
        };
        let rows = rows_for(&data, date, &PrayerState::MissingToday, &settings, false);
        assert!(rows[0].time.ends_with('ص'));
    }
}

#[cfg(test)]
mod selectable_time_tests {
    use super::*;
    use crate::prayer_core::PrayerTimesProvider;
    #[test]
    fn hiding_extra_times_never_hides_an_obligatory_prayer() {
        let date = "2026-10-29".parse().unwrap();
        let data = crate::prayer_core::mock::MockProvider
            .snapshot(date)
            .unwrap();
        let settings = Settings {
            extra_times: [false; 3],
            ..Settings::default()
        };
        let rows = rows_for(&data, date, &PrayerState::MissingToday, &settings, false);
        assert_eq!(
            rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![0, 2, 3, 4, 5]
        );
    }
    #[test]
    fn selection_is_presentation_only_and_today_restores_automatic_countdown() {
        let folder = crate::storage::test_directory("selection");
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |u| {
            let _ = tx.send(u);
        });
        let Update::Frame(first) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("initial frame")
        };
        let generation = first.generation;
        worker
            .sender
            .send(Command::Action(Action::SelectTime(2)))
            .unwrap();
        let Update::Frame(selected) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("selected frame")
        };
        assert_eq!(
            selected.selected_time,
            if demo_available() { 2 } else { -1 }
        );
        assert_eq!(selected.generation, generation);
        assert_eq!(selected.settings, first.settings);
        assert_eq!(selected.countdown.starts_with("--"), !demo_available());
        if !demo_available() {
            assert!(selected.rows.is_empty());
        }
        if demo_available() {
            // Cover all six identities through the real worker/selection path.
            for kind in [
                EventKind::Fajr,
                EventKind::Sunrise,
                EventKind::Asr,
                EventKind::Maghrib,
                EventKind::Isha,
                EventKind::Dhuhr,
            ] {
                let id = kind_id(kind);
                worker
                    .sender
                    .send(Command::Action(Action::SelectTime(id)))
                    .unwrap();
                let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
                    panic!("theme selection frame")
                };
                assert_eq!(frame.selected_time, i32::from(id));
                assert_eq!(frame.palette, crate::theme::for_event(kind));
                assert_eq!(frame.motif, motif_for(id));
                assert_eq!(frame.generation, generation);
                assert_eq!(frame.settings, first.settings);
                assert_eq!(
                    frame
                        .rows
                        .iter()
                        .filter(|row| row.next)
                        .map(|row| row.id)
                        .collect::<Vec<_>>(),
                    first
                        .rows
                        .iter()
                        .filter(|row| row.next)
                        .map(|row| row.id)
                        .collect::<Vec<_>>()
                );
            }
            // Clicking the selected row again restores the live identity.
            worker
                .sender
                .send(Command::Action(Action::SelectTime(2)))
                .unwrap();
            let Update::Frame(restored) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
                panic!("restored frame")
            };
            assert_eq!(restored.selected_time, -1);
            assert_eq!(restored.palette, first.palette);
            assert_eq!(restored.motif, first.motif);
        }
        worker.sender.send(Command::Action(Action::Today)).unwrap();
        let Update::Frame(automatic) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("automatic frame")
        };
        assert_eq!(automatic.selected_time, -1);
        assert_eq!(automatic.palette, first.palette);
        assert_eq!(automatic.motif, first.motif);
        assert_eq!(automatic.generation, generation);
        drop(worker);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod storage_recovery_tests {
    use super::*;
    #[test]
    fn explicit_retry_revalidates_repaired_settings_without_overwriting_or_replaying_changes() {
        let folder = crate::storage::test_directory("settings-recovery");
        let path = folder.join("settings.json");
        std::fs::write(&path, b"{broken").unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |u| {
            let _ = tx.send(u);
        });
        let Update::Frame(first) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("frame")
        };
        assert!(!first.settings_writable);
        worker
            .sender
            .send(Command::Action(Action::RetryStorage))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut rejected = false;
        while Instant::now() < deadline {
            if let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(2)).unwrap()
                && frame.processed_actions >= 1
            {
                assert!(!frame.settings_writable);
                rejected = true;
                break;
            }
        }
        assert!(rejected);
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
        let repaired = Settings {
            language: Language::English,
            ..Settings::default()
        };
        let bytes = serde_json::to_vec_pretty(&repaired).unwrap();
        std::fs::write(&path, &bytes).unwrap(); // Explicit external repair, never an app overwrite.
        worker
            .sender
            .send(Command::Action(Action::RetryStorage))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut recovered = false;
        while Instant::now() < deadline {
            if let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(2)).unwrap()
                && frame.processed_actions >= 2
            {
                assert!(frame.settings_writable);
                assert_eq!(frame.settings.language, Language::English);
                assert!(frame.generation > first.generation);
                recovered = true;
                break;
            }
        }
        assert!(recovered);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        drop(worker);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod day_browsing_tests {
    use super::*;
    #[test]
    fn colour_is_the_time_waited_for_or_the_prayer_until_its_iqama() {
        use crate::prayer_core::{PrayerTimesProvider, mock::MockProvider};
        // Mock day: Fajr 05:00, Sunrise 06:00, Dhuhr 12:00, Asr 15:00, Maghrib 17:00,
        // Isha 19:00, Midnight 23:00, Last third 01:00. Iqama 20/15/15/10/15 minutes.
        const IQAMA: [u16; 5] = [20, 15, 15, 10, 15];
        // (time, all extras shown, all extras hidden)
        let cases = [
            ("2026-10-30T01:30+03:00", 0, 0), // after the last third, Fajr is next
            ("2026-10-30T04:59+03:00", 0, 0),
            ("2026-10-30T05:10+03:00", 0, 0), // Fajr iqama countdown
            ("2026-10-30T05:25+03:00", 1, 2), // iqama over: sunrise, or Dhuhr if hidden
            ("2026-10-30T06:30+03:00", 2, 2),
            ("2026-10-30T10:00+03:00", 2, 2), // example: 10:00 wears Dhuhr
            ("2026-10-30T12:10+03:00", 2, 2), // Dhuhr iqama
            ("2026-10-30T12:20+03:00", 3, 3),
            ("2026-10-30T16:00+03:00", 4, 4),
            ("2026-10-30T17:05+03:00", 4, 4), // Maghrib iqama
            ("2026-10-30T17:20+03:00", 5, 5),
            ("2026-10-30T19:10+03:00", 5, 5), // Isha iqama
            ("2026-10-30T19:20+03:00", 6, 0), // after Isha: midnight, or tomorrow's Fajr
            ("2026-10-30T23:30+03:00", 7, 0),
            ("2026-10-31T00:30+03:00", 7, 0),
        ];
        for (instant, shown, hidden) in cases {
            let now: Timestamp = instant.parse().unwrap();
            let data = MockProvider
                .snapshot(now.in_tz("Asia/Kuwait").unwrap().date())
                .unwrap();
            assert_eq!(
                visual_identity(&data, now, IQAMA, [true; 3]),
                Some(shown),
                "{instant}"
            );
            assert_eq!(
                visual_identity(&data, now, IQAMA, [false; 3]),
                Some(hidden),
                "{instant}"
            );
        }
    }

    #[test]
    fn toggling_extra_times_only_ever_moves_the_colour_to_the_next_visible_row() {
        use crate::prayer_core::{PrayerTimesProvider, mock::MockProvider};
        const IQAMA: [u16; 5] = [20, 15, 15, 10, 15];
        let combos: Vec<[bool; 3]> = (0..8)
            .map(|bits| [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0])
            .collect();
        // Every 5 minutes of three days, including after Isha and before Fajr,
        // with extra times switched on and off in every order.
        for day in ["2026-10-30", "2026-10-31", "2026-12-31"] {
            let date: Date = day.parse().unwrap();
            let data = MockProvider.snapshot(date).unwrap();
            for minute in (0..24 * 60).step_by(5) {
                let now = date
                    .at((minute / 60) as i8, (minute % 60) as i8, 0, 0)
                    .in_tz("Asia/Kuwait")
                    .unwrap()
                    .timestamp();
                let state = prayer_core::derive(&At(now), &data, IqamaMinutes::new(IQAMA).unwrap());
                for (index, shown) in combos.iter().chain(combos.iter().rev()).enumerate() {
                    let id = visual_identity(&data, now, IQAMA, *shown).unwrap();
                    let at = format!("{day} {minute} min {shown:?} #{index}");
                    match &state {
                        // The prayer keeps its colour until its iqama ends, whatever is shown.
                        PrayerState::Iqama { prayer, .. } => {
                            assert_eq!(id, kind_id(prayer.kind), "{at}")
                        }
                        _ => {
                            let (_, next) =
                                prayer_core::next_display_time(&data, now, *shown).unwrap();
                            assert_eq!(id, next.id, "{at}: colour is not the row marked next");
                            assert!(next.at > now, "{at}: colour of a past time");
                            let visible = match id {
                                1 => shown[0],
                                6 => shown[1],
                                7 => shown[2],
                                _ => true,
                            };
                            assert!(visible, "{at}: hidden time coloured the app");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hiding_and_restoring_night_rows_changes_live_day_and_colour_follows_the_next_row() {
        use crate::prayer_core::{PrayerTimesProvider, mock::MockProvider};
        for day in ["2026-10-30", "2026-10-31", "2026-12-31"] {
            let date: Date = day.parse().unwrap();
            for offset in [0, 1] {
                let civil = if offset == 0 {
                    date
                } else {
                    date.tomorrow().unwrap()
                };
                let now = civil
                    .at(if offset == 0 { 23 } else { 0 }, 30, 0, 0)
                    .in_tz("Asia/Kuwait")
                    .unwrap()
                    .timestamp();
                let data = MockProvider.snapshot(civil).unwrap();
                // No iqama: the night colour comes from the real clock alone.
                let state =
                    prayer_core::derive(&At(now), &data, IqamaMinutes::new([0; 5]).unwrap());
                assert!(matches!(state, PrayerState::Waiting { .. }));
                // 23:30 / 00:30: midnight has passed, the last third is next.
                assert_eq!(visual_identity(&data, now, [0; 5], [true; 3]), Some(7));
                for extras in [
                    [true, true, true],
                    [true, false, false],
                    [true, true, false],
                    [true, false, true],
                    [true, true, true],
                ] {
                    let next = prayer_core::next_display_time(&data, now, extras).unwrap();
                    let (live, shown, browsing) =
                        display_context(civil, Some(&state), Some(next.0), None);
                    assert_eq!(live, next.0);
                    assert_eq!(shown, live);
                    assert!(!browsing);
                    // The colour is the row marked next.
                    let expected = if extras[2] { 7 } else { 0 };
                    assert_eq!(visual_identity(&data, now, [0; 5], extras), Some(expected));
                    if extras[2] {
                        assert_eq!(live, date);
                        assert_eq!(next.1.id, 7);
                    } else {
                        assert_eq!(live, date.tomorrow().unwrap());
                        assert_eq!(next.1.id, 0);
                    }
                }
            }
        }
    }

    #[test]
    fn live_day_return_and_selection_follow_fajr_and_night_anchors_across_boundaries() {
        use crate::prayer_core::{PrayerTimesProvider, mock::MockProvider};
        for date in ["2026-10-30", "2026-10-31", "2026-12-31"] {
            let civil: Date = date.parse().unwrap();
            let data = MockProvider.snapshot(civil).unwrap();
            let now = civil
                .at(23, 30, 0, 0)
                .in_tz("Asia/Kuwait")
                .unwrap()
                .timestamp();
            let state = prayer_core::derive(&At(now), &data, IqamaMinutes::new([0; 5]).unwrap());
            let next = prayer_core::next_display_time(&data, now, [true, false, false]).unwrap();
            let tomorrow = civil.tomorrow().unwrap();
            assert_eq!(next.0, tomorrow);
            assert_eq!(next.1.id, 0);
            assert_eq!(
                display_context(civil, Some(&state), Some(next.0), None),
                (tomorrow, tomorrow, false)
            );
            for viewed in [
                civil.yesterday().unwrap(),
                civil,
                tomorrow.tomorrow().unwrap(),
            ] {
                assert_eq!(
                    display_context(civil, Some(&state), Some(next.0), Some(viewed)),
                    (tomorrow, viewed, true)
                );
                // Today clears the explicit browse and returns to Fajr's actual row date.
                assert_eq!(
                    display_context(civil, Some(&state), Some(next.0), None).1,
                    tomorrow
                );
            }
            assert!(!display_context(civil, Some(&state), Some(next.0), Some(tomorrow)).2);
        }
        let civil: Date = "2026-10-31".parse().unwrap();
        let data = MockProvider.snapshot(civil).unwrap();
        let now = civil
            .at(0, 10, 0, 0)
            .in_tz("Asia/Kuwait")
            .unwrap()
            .timestamp();
        let state = prayer_core::derive(&At(now), &data, IqamaMinutes::new([0; 5]).unwrap());
        let next = prayer_core::next_display_time(&data, now, [true; 3]).unwrap();
        assert_eq!(next.1.id, 7);
        let previous = civil.yesterday().unwrap();
        assert_eq!(
            display_context(civil, Some(&state), Some(next.0), None),
            (previous, previous, false)
        );
        assert!(display_context(civil, Some(&state), Some(next.0), Some(civil)).2);
    }

    #[test]
    fn browsing_has_no_one_day_limit_and_other_dates_cannot_be_selected() {
        let folder = crate::storage::test_directory("day-navigation");
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |u| {
            let _ = tx.send(u);
        });
        let frame = |target| {
            // Bound the whole wait, including unrelated heartbeat frames. Native
            // calendar initialization on a shared runner is not a 3-second SLA.
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(!remaining.is_zero(), "worker did not reach action {target}");
                if let Update::Frame(frame) = rx.recv_timeout(remaining).unwrap()
                    && frame.processed_actions >= target
                {
                    break frame;
                }
            }
        };
        let first = frame(0);
        worker
            .sender
            .send(Command::Action(Action::Browse(-30)))
            .unwrap();
        let past = frame(1);
        assert!(past.browsing && !past.viewing_today);
        assert_ne!(past.date, first.date);
        assert_eq!(past.countdown, "--:--:--");
        worker
            .sender
            .send(Command::Action(Action::SelectTime(0)))
            .unwrap();
        let ignored = frame(2);
        assert_eq!(ignored.selected_time, -1);
        assert_eq!(ignored.countdown, "--:--:--");
        assert_eq!(ignored.generation, first.generation);
        worker
            .sender
            .send(Command::Action(Action::Browse(60)))
            .unwrap();
        let future = frame(3);
        assert!(future.browsing && !future.viewing_today);
        assert_ne!(future.date, past.date);
        worker.sender.send(Command::Action(Action::Today)).unwrap();
        assert!(!frame(4).browsing);
        drop(worker);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod awqaf_runtime_tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn awqaf_worker_needs_no_network_or_disk_calendar_and_never_substitutes_mock() {
        let folder = crate::storage::test_directory("awqaf-worker");
        // Shared Windows CI can spend several seconds initializing the native
        // calendar. This is a correctness check, not a startup benchmark.
        let (tx, rx) = mpsc::channel();
        let worker = spawn_calculated(folder.clone(), move |u| {
            let _ = tx.send(u);
        });
        let Update::Frame(frame) = rx.recv_timeout(Duration::from_secs(15)).unwrap() else {
            panic!("frame")
        };
        assert!(!frame.data_mock);
        assert!(frame.rows.len() >= 6);
        assert!(frame.source_label.contains("المواقيت الدائمة"));
        assert!(frame.data_detail.contains("المواقيت الدائمة"));
        // The app will cover more than one source: user-visible text names none.
        for text in [frame.source_label, frame.data_detail] {
            assert!(
                !text.contains("الأوقاف") && !text.contains("Awqaf") && !text.contains("Ministry")
            );
        }
        assert!(!folder.join("calendar").exists());
        worker
            .sender
            .send(Command::ProfileVisibility(false))
            .unwrap();
        let profile = folder.join("profile-visibility.json");
        let deadline = Instant::now() + Duration::from_secs(15);
        while !profile.exists() && Instant::now() < deadline {
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
        let proof: serde_json::Value = crate::storage::read(&profile).unwrap().unwrap();
        assert_eq!(proof["calculatedCalendar"], true);
        assert_eq!(proof["calendarCoverage"], true);
        assert_eq!(proof["mockData"], false);
        drop(worker);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod volume_mute_compatibility_tests {
    use super::*;
    #[test]
    fn explicit_volume_change_clears_legacy_mute_without_replaying_delivery() {
        let folder = crate::storage::test_directory("volume-unmute");
        let path = folder.join("settings.json");
        Settings {
            muted: true,
            mute_until: Some(Timestamp::now().as_second() + 1800),
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = spawn(folder.clone(), move |u| {
            let _ = tx.send(u);
        });
        let Update::Frame(first) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("frame")
        };
        assert!(first.effective_muted);
        worker
            .sender
            .send(Command::Action(Action::Volume(25)))
            .unwrap();
        let Update::Frame(next) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("frame")
        };
        assert!(!next.effective_muted);
        assert_eq!(next.settings.audio_volume, 25);
        assert_eq!(next.settings.mute_until, None);
        assert!(next.generation > first.generation);
        drop(worker);
        let saved = Settings::load(&path).unwrap();
        assert!(!saved.muted && saved.mute_until.is_none());
        assert_eq!(saved.audio_volume, 25);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

/// A seeded "random user" against the real worker.
/// Every frame after every action must keep the product invariants.
#[cfg(test)]
mod chaos_tests {
    use super::*;
    use crate::services::{alert_placement::AlertPosition, sounds::SoundChoice};

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn random_action(rng: &mut Lcg) -> Action {
        match rng.below(29) {
            0 => Action::Language,
            1 => Action::Digits,
            2 => Action::HourCycle,
            3 => Action::Location,
            4 => Action::LocationIndex(rng.below(20) as usize),
            5 | 6 => Action::ExtraTime(rng.below(4) as usize, rng.below(2) == 0),
            7 | 8 => Action::SelectTime(rng.below(10) as u8),
            9 => Action::Browse([-1, 1, -1, 1, -7, 7, -31, 31, -120, 120][rng.below(10) as usize]),
            10 => Action::Today,
            11 => Action::Iqama(rng.below(6) as usize, rng.below(80) as u16),
            12 => Action::Alert(rng.below(6) as usize, rng.below(2) == 0),
            13 => Action::Sound(
                rng.below(6) as usize,
                SoundChoice::ALL[rng.below(6) as usize],
            ),
            14 => Action::PrayerVolume(rng.below(6) as usize, rng.below(120) as u8),
            15 => Action::Volume(rng.below(120) as u8),
            16 => Action::Mute(rng.below(2) == 0),
            17 => Action::MuteForThirtyMinutes,
            18 => Action::Hijri(rng.below(7) as i8 - 3),
            19 => Action::Refresh,
            20 => Action::RefreshCalendar,
            21 => Action::MinimizeToTray(rng.below(2) == 0),
            22 => Action::CompleteOnboarding,
            23 => Action::ShareSound(rng.below(2) == 0),
            24 => Action::SharedSound(SoundChoice::ALL[rng.below(6) as usize]),
            25 => Action::SharedVolume(rng.below(120) as u8),
            26 => Action::AlertPosition(AlertPosition::ALL[rng.below(8) as usize]),
            27 => Action::AlertScreen(
                ["main", "active", "test-screen", ""][rng.below(4) as usize]
                    .to_string()
                    .into(),
            ),
            _ => Action::Browse(if rng.below(2) == 0 { -1 } else { 1 }),
        }
    }

    fn check(frame: &Frame, step: usize) {
        let s = &frame.settings;
        let shown = s.extra_times.iter().filter(|v| **v).count();
        assert_eq!(frame.rows.len(), 5 + shown, "step {step}: row count");
        let mut ids: Vec<u8> = frame.rows.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), frame.rows.len(), "step {step}: duplicate rows");
        assert!(
            frame
                .rows
                .iter()
                .all(|r| !r.time.is_empty() && !r.name.is_empty())
        );
        assert!(
            frame.rows.iter().filter(|r| r.active).count() <= 1,
            "step {step}: more than one active row"
        );
        assert!(
            s.iqama_minutes.iter().all(|m| *m <= 50),
            "step {step}: iqama"
        );
        assert!((-2..=2).contains(&s.hijri_offset), "step {step}: hijri");
        assert!(s.audio_volume <= 100);
        assert!(s.prayer_volumes.is_none_or(|v| v.iter().all(|x| *x <= 100)));
        assert!((0..5).all(|i| s.prayer_volume(i) <= 100));
        assert!(s.alert_screen.is_valid(), "step {step}: alert screen");
        assert!(
            crate::awqaf::region(&s.location_id).is_some(),
            "step {step}: region"
        );
        assert!(!frame.data_mock, "step {step}: production path showed Mock");
        assert_eq!(
            frame.viewing_today, !frame.browsing,
            "step {step}: day state"
        );
        if frame.browsing {
            assert_eq!(
                frame.selected_time, -1,
                "step {step}: selection while browsing"
            );
            assert!(
                frame.countdown.starts_with("--"),
                "step {step}: countdown while browsing"
            );
        }
        if frame.selected_time < 0 {
            // Automatic colour = the time being waited for.
            let region = crate::awqaf::region(&s.location_id).unwrap();
            let expected = |at: Timestamp| {
                let today = at.in_tz("Asia/Kuwait").unwrap().date();
                let data = crate::awqaf::snapshot(region, today).unwrap();
                visual_identity(&data, at, s.iqama_minutes, s.extra_times)
                    .map(crate::theme::for_display)
            };
            let now = Timestamp::now();
            let earlier = now.checked_sub(jiff::SignedDuration::from_secs(3)).unwrap();
            assert!(
                expected(now) == Some(frame.palette) || expected(earlier) == Some(frame.palette),
                "step {step}: palette does not follow the time being waited for"
            );
        }
    }

    #[test]
    fn seeded_random_user_never_breaks_frames_settings_or_colours() {
        for seed in [7_u64, 2026, 1_202_312] {
            let folder = crate::storage::test_directory(&format!("chaos-{seed}"));
            let (tx, rx) = mpsc::channel();
            let worker = spawn_calculated(folder.clone(), move |u| {
                let _ = tx.send(u);
            });
            let frame = |target: u64| {
                let deadline = Instant::now() + Duration::from_secs(15);
                loop {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    assert!(
                        !remaining.is_zero(),
                        "worker stalled before action {target}"
                    );
                    if let Update::Frame(frame) = rx.recv_timeout(remaining).unwrap()
                        && frame.processed_actions >= target
                    {
                        break frame;
                    }
                }
            };
            check(&frame(0), 0);
            let mut rng = Lcg(seed);
            for step in 1..=150_usize {
                worker
                    .sender
                    .send(Command::Action(random_action(&mut rng)))
                    .unwrap();
                check(&frame(step as u64), step);
            }
            // Return to today: selection cleared, live colours restored.
            worker.sender.send(Command::Action(Action::Today)).unwrap();
            let today = frame(151);
            check(&today, 151);
            assert!(!today.browsing);
            drop(worker);
            // Whatever the user did, the saved file reloads to the last frame.
            let saved = Settings::load(&folder.join("settings.json")).unwrap();
            assert_eq!(saved, today.settings, "seed {seed}: saved settings differ");
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn corrupt_or_hostile_settings_files_never_crash_the_worker() {
        for (name, bytes) in [
            ("empty", b"".as_slice()),
            ("garbage", b"\xff\xfe not json".as_slice()),
            ("array", b"[1,2,3]".as_slice()),
            (
                "huge-iqama",
                br#"{"schema_version":1,"iqama_minutes":[999,0,0,0,0]}"#.as_slice(),
            ),
            (
                "unknown-region",
                br#"{"schema_version":1,"location_id":"mars"}"#.as_slice(),
            ),
            ("future-schema", br#"{"schema_version":99}"#.as_slice()),
        ] {
            let folder = crate::storage::test_directory(&format!("chaos-file-{name}"));
            std::fs::write(folder.join("settings.json"), bytes).unwrap();
            let (tx, rx) = mpsc::channel();
            let worker = spawn_calculated(folder.clone(), move |u| {
                let _ = tx.send(u);
            });
            let Update::Frame(first) = rx.recv_timeout(Duration::from_secs(15)).unwrap() else {
                panic!("{name}: no frame")
            };
            // A bad file is never overwritten and the app still shows times.
            assert!(!first.rows.is_empty(), "{name}: no prayer rows");
            worker
                .sender
                .send(Command::Action(Action::Language))
                .unwrap();
            drop(worker);
            assert_eq!(
                std::fs::read(folder.join("settings.json")).unwrap(),
                bytes,
                "{name}"
            );
            std::fs::remove_dir_all(folder).unwrap();
        }
    }
}
