//! Synthetic development fixture. Excluded from release builds.
use super::*;

pub struct MockProvider;
impl PrayerTimesProvider for MockProvider {
    fn snapshot(&self, date: Date) -> Result<Snapshot, CoreError> {
        let dates = [
            date.yesterday()
                .map_err(|_| CoreError("Previous date unavailable"))?,
            date,
            date.tomorrow()
                .map_err(|_| CoreError("Next date unavailable"))?,
        ];
        let days = dates
            .into_iter()
            .map(|date| {
                // Deliberately date-dependent: never infer tomorrow from today's times.
                let minute = date.day() % 3;
                let times = [5, 6, 12, 15, 17, 19]
                    .map(|hour| Time::new(hour, minute, 0, 0).expect("Bounded mock time"));
                DayTimes::new(date, times)
            })
            .collect::<Result<_, _>>()?;
        Snapshot::new("kw-demo-capital".into(), true, days)
    }
}
