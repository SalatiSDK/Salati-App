//! Event-driven overlay lifetime. Playing audio has no display deadline.
use std::time::Duration;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Closed,
    Silent,
    Loading,
    Playing,
    Tail,
}
impl Phase {
    pub fn show(audio: bool) -> Self {
        if audio { Self::Loading } else { Self::Silent }
    }
    pub fn delay(self) -> Option<Duration> {
        match self {
            Self::Loading => Some(Duration::from_secs(30)),
            Self::Silent => Some(Duration::from_secs(8)),
            Self::Tail => Some(Duration::from_millis(1500)),
            Self::Playing | Self::Closed => None,
        }
    }
    pub fn started(&mut self) -> bool {
        if *self == Self::Loading {
            *self = Self::Playing;
            true
        } else {
            false
        }
    }
    pub fn finished(&mut self) -> bool {
        if matches!(self, Self::Loading | Self::Playing) {
            *self = Self::Tail;
            true
        } else {
            false
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_has_no_cutoff_and_terminal_events_get_exactly_one_tail() {
        let mut state = Phase::show(true);
        assert_eq!(state.delay(), Some(Duration::from_secs(30)));
        assert!(state.started());
        assert_eq!(state.delay(), None); // Never the former 8.5-second timeout.
        assert!(!state.started());
        assert!(state.finished());
        assert_eq!(state.delay(), Some(Duration::from_millis(1500)));
        assert!(!state.finished()); // duplicate failure/ended cannot extend it.
        state = Phase::Closed;
        assert!(!state.finished());
        assert!(!state.started());
        let mut failed = Phase::show(true);
        assert!(failed.finished()); // missing/muted/stopped sound cannot hang.
        assert_eq!(Phase::show(false).delay(), Some(Duration::from_secs(8)));
    }
}
