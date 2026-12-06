//! Display-only Umm al-Qura conversion in Kuwait's timezone, with explicit correction.
use jiff::Timestamp;
use windows::{
    Foundation::DateTime,
    Globalization::{Calendar, CalendarIdentifiers},
    core::HSTRING,
};

pub fn for_instant(
    now: Timestamp,
    correction: i8,
) -> Result<(i32, i32, i32), Box<dyn std::error::Error>> {
    if !(-2..=2).contains(&correction) {
        return Err("Hijri correction out of range".into());
    }
    super::winrt::initialize()?;
    let calendar = Calendar::new()?;
    calendar.ChangeCalendarSystem(&CalendarIdentifiers::UmAlQura()?)?;
    calendar.ChangeTimeZone(&HSTRING::from("Asia/Kuwait"))?;
    let ticks = (now.as_nanosecond() / 100) + 116_444_736_000_000_000_i128;
    calendar.SetDateTime(DateTime {
        UniversalTime: i64::try_from(ticks)?,
    })?;
    calendar.AddDays(i32::from(correction))?;
    Ok((calendar.Year()?, calendar.Month()?, calendar.Day()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_ramadan_reference_and_kuwait_midnight_and_correction() {
        // Saudi Press Agency: 11 March 2024 == 1 Ramadan 1445 (Umm al-Qura).
        assert_eq!(
            for_instant("2024-03-11T00:00+03:00".parse().unwrap(), 0).unwrap(),
            (1445, 9, 1)
        );
        let before = "2024-03-10T20:59:59Z".parse().unwrap();
        let after = "2024-03-10T21:00Z".parse().unwrap();
        assert_ne!(
            for_instant(before, 0).unwrap(),
            for_instant(after, 0).unwrap()
        );
        assert_eq!(
            for_instant(before, 1).unwrap(),
            for_instant(after, 0).unwrap()
        );
        assert_eq!(
            for_instant(after, -1).unwrap(),
            for_instant(before, 0).unwrap()
        );
        assert!(for_instant(after, 3).is_err());
        for _ in 0..3 {
            assert_eq!(
                std::thread::spawn(
                    || for_instant("2024-03-11T00:00+03:00".parse().unwrap(), 0).unwrap()
                )
                .join()
                .unwrap(),
                (1445, 9, 1)
            );
        }
    }
    #[test]
    fn cached_factories_survive_short_lived_worker_turnover() {
        for _ in 0..24 {
            assert_eq!(
                std::thread::spawn(|| {
                    for_instant("2024-03-11T00:00+03:00".parse().unwrap(), 0).unwrap()
                })
                .join()
                .unwrap(),
                (1445, 9, 1)
            );
        }
    }
}
