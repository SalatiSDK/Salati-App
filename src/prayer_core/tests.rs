use super::*;
use std::cell::Cell;

struct FakeClock(Cell<Timestamp>);
impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        self.0.get()
    }
}
fn clock(time: &str) -> FakeClock {
    FakeClock(Cell::new(time.parse().unwrap()))
}
fn day(date: &str, isha: &str) -> DayTimes {
    DayTimes::new(
        date.parse().unwrap(),
        ["05:00", "06:00", "12:00", "15:00", "17:00", isha].map(|time| time.parse().unwrap()),
    )
    .unwrap()
}
fn data() -> Snapshot {
    Snapshot::new(
        "kw-demo-capital".into(),
        true,
        vec![
            day("2026-12-31", "23:50"),
            day("2027-01-01", "19:00"),
            day("2027-01-02", "19:02"),
        ],
    )
    .unwrap()
}
fn iqama(minutes: u16) -> IqamaMinutes {
    IqamaMinutes::new([minutes; 5]).unwrap()
}

#[test]
fn exact_adhan_and_iqama_end_use_inclusive_start_exclusive_end() {
    let data = data();
    let c = clock("2027-01-01T04:59:59.500+03:00");
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Waiting {
            next: Event {
                kind: EventKind::Fajr,
                ..
            },
            remaining_seconds: 1
        }
    ));
    c.0.set("2027-01-01T05:00:00+03:00".parse().unwrap());
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Iqama {
            remaining_seconds: 600,
            ..
        }
    ));
    c.0.set("2027-01-01T05:10:00+03:00".parse().unwrap());
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Waiting {
            next: Event {
                kind: EventKind::Sunrise,
                ..
            },
            remaining_seconds: 3000
        }
    ));
}

#[test]
fn zero_iqama_and_sunrise_do_not_create_iqama_state() {
    let data = data();
    assert!(matches!(
        derive(&clock("2027-01-01T05:00+03:00"), &data, iqama(0)),
        PrayerState::Waiting {
            next: Event {
                kind: EventKind::Sunrise,
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        derive(&clock("2027-01-01T06:00+03:00"), &data, iqama(50)),
        PrayerState::Waiting {
            next: Event {
                kind: EventKind::Dhuhr,
                ..
            },
            ..
        }
    ));
}

#[test]
fn sunrise_cuts_off_overlapping_fajr_iqama() {
    let data = Snapshot::new(
        "kw-demo-capital".into(),
        true,
        vec![
            DayTimes::new(
                "2027-01-01".parse().unwrap(),
                ["05:30", "06:00", "12:00", "15:00", "17:00", "19:00"].map(|s| s.parse().unwrap()),
            )
            .unwrap(),
        ],
    )
    .unwrap();
    assert!(matches!(
        derive(&clock("2027-01-01T05:59:59+03:00"), &data, iqama(50)),
        PrayerState::Iqama {
            remaining_seconds: 1,
            ..
        }
    ));
    assert!(matches!(
        derive(&clock("2027-01-01T06:00+03:00"), &data, iqama(50)),
        PrayerState::Waiting { .. }
    ));
}

#[test]
fn year_boundary_keeps_previous_day_iqama_and_then_targets_actual_next_fajr() {
    let data = data();
    assert!(matches!(
        derive(&clock("2027-01-01T00:00+03:00"), &data, iqama(20)),
        PrayerState::Iqama {
            prayer: Event {
                kind: EventKind::Isha,
                ..
            },
            remaining_seconds: 600,
            ..
        }
    ));
    assert!(
        matches!(derive(&clock("2027-01-01T23:00+03:00"), &data, iqama(10)), PrayerState::Waiting { next: Event { kind: EventKind::Fajr, date, .. }, .. } if date == "2027-01-02".parse::<Date>().unwrap())
    );
}

#[test]
fn missing_data_is_explicit_and_does_not_invent_tomorrow() {
    let data = Snapshot::new(
        "kw-demo-capital".into(),
        true,
        vec![day("2027-01-01", "19:00")],
    )
    .unwrap();
    assert_eq!(
        derive(&clock("2027-01-01T23:00+03:00"), &data, iqama(10)),
        PrayerState::MissingNext
    );
    assert_eq!(
        derive(&clock("2027-01-02T00:00+03:00"), &data, iqama(10)),
        PrayerState::MissingToday
    );
}

#[test]
fn backwards_and_forwards_clock_jumps_rederive_from_absolute_time() {
    let data = data();
    let c = clock("2027-01-01T12:00+03:00");
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Iqama { .. }
    ));
    c.0.set("2027-01-01T11:00+03:00".parse().unwrap());
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Waiting {
            remaining_seconds: 3600,
            ..
        }
    ));
    c.0.set("2027-01-01T16:00+03:00".parse().unwrap());
    assert!(matches!(
        derive(&c, &data, iqama(10)),
        PrayerState::Waiting {
            next: Event {
                kind: EventKind::Maghrib,
                ..
            },
            ..
        }
    ));
}

#[test]
fn validates_order_duplicates_location_bounds_and_offline_kuwait_timezone() {
    assert!(
        Snapshot::new(
            "kw-demo".into(),
            true,
            vec![day("2027-01-01", "19:00"), day("2027-01-03", "19:00")]
        )
        .is_err()
    );
    assert!(DayTimes::new("2027-01-01".parse().unwrap(), ["06:00".parse().unwrap(); 6]).is_err());
    assert!(
        Snapshot::new(
            "kw-demo".into(),
            true,
            vec![day("2027-01-01", "19:00"), day("2027-01-01", "19:00")]
        )
        .is_err()
    );
    assert!(Snapshot::new("../invalid".into(), true, vec![day("2027-01-01", "19:00")]).is_err());
    assert!(IqamaMinutes::new([51; 5]).is_err());
    let data = data();
    assert!(data.is_mock());
    assert_eq!(data.location_id(), "kw-demo-capital");
    assert_eq!(
        data.days[&"2027-01-01".parse::<Date>().unwrap()][0].at,
        "2027-01-01T02:00Z".parse::<Timestamp>().unwrap()
    );
}

#[test]
fn mock_provider_marks_data_and_uses_each_dates_actual_fixture() {
    let data = mock::MockProvider
        .snapshot("2027-01-01".parse().unwrap())
        .unwrap();
    assert!(data.is_mock());
    assert!(
        matches!(derive(&clock("2027-01-01T23:00+03:00"), &data, iqama(10)), PrayerState::Waiting { next: Event { kind: EventKind::Fajr, at, .. }, .. } if at == "2027-01-02T05:02+03:00".parse::<Timestamp>().unwrap())
    );
}

#[test]
fn iqama_accepts_only_zero_through_fifty() {
    assert!(IqamaMinutes::new([0; 5]).is_ok());
    assert!(IqamaMinutes::new([50; 5]).is_ok());
    assert!(IqamaMinutes::new([51; 5]).is_err());
}

#[test]
fn night_markers_use_next_fajr_and_never_join_scheduled_events() {
    let data = data();
    let date = "2027-01-01".parse().unwrap();
    let display = display_times(&data, date);
    assert_eq!(display.len(), 8);
    // 17:00 to tomorrow's 05:00 = 12 hours.
    assert_eq!(
        display[6].at,
        "2027-01-01T23:00+03:00".parse::<Timestamp>().unwrap()
    );
    assert_eq!(
        display[7].at,
        "2027-01-02T01:00+03:00".parse::<Timestamp>().unwrap()
    );
    assert_eq!(data.day(date).unwrap().len(), 6);
    let last = display_times(&data, "2027-01-02".parse().unwrap());
    assert_eq!(last.len(), 6, "Missing next Fajr cannot invent night times");
}

#[test]
fn visible_timeline_visits_night_markers_and_rolls_to_next_day() {
    let date = "2026-10-29".parse().unwrap();
    let snapshot = mock::MockProvider.snapshot(date).unwrap();
    let night = display_times(&snapshot, date);
    let isha = night.iter().find(|e| e.id == 5).unwrap().at;
    let (anchor, midnight) = next_display_time(&snapshot, isha, [true; 3]).unwrap();
    assert_eq!(anchor, date);
    assert_eq!(midnight.id, 6);
    let (_, third) = next_display_time(&snapshot, midnight.at, [true; 3]).unwrap();
    assert_eq!(third.id, 7);
    let (anchor, fajr) = next_display_time(&snapshot, third.at, [true; 3]).unwrap();
    assert_eq!(anchor, date.tomorrow().unwrap());
    assert_eq!(fajr.id, 0);
    let (anchor, fajr) = next_display_time(&snapshot, isha, [false; 3]).unwrap();
    assert_eq!((anchor, fajr.id), (date.tomorrow().unwrap(), 0));
    // A marker after civil midnight belongs to the preceding sunset's night.
    let third = night.iter().find(|e| e.id == 7).unwrap();
    let before = third
        .at
        .checked_sub(jiff::SignedDuration::from_secs(1))
        .unwrap();
    let (anchor, next) = next_display_time(&snapshot, before, [true; 3]).unwrap();
    assert_eq!((anchor, next.id), (date, 7));
}

#[test]
fn current_visual_period_changes_at_current_events_not_the_next_countdown() {
    struct PeriodClock(Timestamp);
    impl Clock for PeriodClock {
        fn now(&self) -> Timestamp {
            self.0
        }
    }
    let date = "2026-10-30".parse().unwrap();
    let snapshot = mock::MockProvider.snapshot(date).unwrap();
    for event in snapshot.day(date).unwrap() {
        assert_eq!(current_period(&snapshot, event.at), Some(event.kind));
        assert_eq!(
            current_period(
                &snapshot,
                event.at.checked_add(SignedDuration::from_secs(1)).unwrap()
            ),
            Some(event.kind)
        );
    }
    let midnight = "2026-10-30T00:30+03:00".parse().unwrap();
    assert_eq!(current_period(&snapshot, midnight), Some(EventKind::Isha));
    let dhuhr = snapshot.day(date).unwrap()[2]
        .at
        .checked_add(SignedDuration::from_secs(60))
        .unwrap();
    assert_eq!(current_period(&snapshot, dhuhr), Some(EventKind::Dhuhr));
    assert!(
        matches!(derive(&PeriodClock(dhuhr),&snapshot,IqamaMinutes::new([0;5]).unwrap()),PrayerState::Waiting{next,..} if next.kind==EventKind::Asr)
    );
}
