//! Pure presentation choices from Prayer Core state. No separate prayer clock.
use crate::prayer_core::{EventKind, PrayerState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Adaptive,
    Night,
    HighContrast,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub muted: u32,
    pub accent: u32,
}
const fn colors(background: u32, accent: u32) -> Palette {
    Palette {
        background,
        accent,
        foreground: 0xf1f4f8,
        muted: 0xc2d3dc,
    }
}
/// Legacy settings are readable, but presentation always follows Prayer Core.
pub fn palette(_legacy_mode: ThemeMode, state: &PrayerState) -> Palette {
    let kind = match state {
        PrayerState::Waiting { next, .. } => next.kind,
        PrayerState::Iqama { prayer, .. } => prayer.kind,
        _ => return colors(0x142b3b, 0xa8c5e5),
    };
    for_event(kind)
}

/// Delivery owns its event palette even if a later frame advances to another prayer.
pub fn for_event(kind: EventKind) -> Palette {
    // One calm hue per time, spaced around the colour wheel so neighbouring
    // times never share a family.
    match kind {
        EventKind::Fajr => colors(0x382a51, 0xc7acf6), // dawn violet
        EventKind::Sunrise => colors(0x433c19, 0xeedf96), // sunrise gold
        EventKind::Dhuhr => colors(0x214030, 0x9ce2bf), // midday green
        EventKind::Asr => colors(0x4b2a20, 0xf1b8a7),  // afternoon terracotta
        EventKind::Maghrib => colors(0x472436, 0xedabcc), // dusk rose
        EventKind::Isha => colors(0x1c2e4a, 0xabc5ed), // night blue
    }
}

/// Informational night markers have identities without becoming prayer events.
pub fn for_display(id: u8) -> Palette {
    match id {
        0 => for_event(EventKind::Fajr),
        1 => for_event(EventKind::Sunrise),
        2 => for_event(EventKind::Dhuhr),
        3 => for_event(EventKind::Asr),
        4 => for_event(EventKind::Maghrib),
        5 => for_event(EventKind::Isha),
        6 => colors(0x14393d, 0x94d4db), // midnight teal
        7 => colors(0x282c33, 0xd4d8e2), // last third slate
        _ => colors(0x142b3b, 0xa8c5e5),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::prayer_core::Event;
    fn waiting(kind: EventKind) -> PrayerState {
        PrayerState::Waiting {
            next: Event {
                date: "2026-10-28".parse().unwrap(),
                kind,
                at: "2026-10-28T12:00:00Z".parse().unwrap(),
            },
            remaining_seconds: 60,
        }
    }
    #[test]
    fn legacy_choices_follow_core_and_delivery_uses_its_own_prayer() {
        let fajr = waiting(EventKind::Fajr);
        let sunrise = waiting(EventKind::Sunrise);
        assert_ne!(
            palette(ThemeMode::Adaptive, &fajr),
            palette(ThemeMode::Adaptive, &sunrise)
        );
        for fixed in [ThemeMode::Night, ThemeMode::HighContrast] {
            assert_eq!(palette(fixed, &fajr), palette(ThemeMode::Adaptive, &fajr));
            assert_ne!(palette(fixed, &fajr), palette(fixed, &sunrise));
        }
        assert_eq!(
            for_event(EventKind::Fajr),
            palette(ThemeMode::Adaptive, &fajr)
        );
        let PrayerState::Waiting { next, .. } = &fajr else {
            unreachable!()
        };
        let iqama = PrayerState::Iqama {
            prayer: next.clone(),
            until: next.at,
            remaining_seconds: 60,
        };
        assert_eq!(
            palette(ThemeMode::Adaptive, &fajr),
            palette(ThemeMode::Adaptive, &iqama)
        );
    }
    fn luminance(rgb: u32) -> f64 {
        [16, 8, 0]
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(shift, weight)| {
                let channel = f64::from((rgb >> shift) & 255) / 255.0;
                weight
                    * if channel <= 0.04045 {
                        channel / 12.92
                    } else {
                        ((channel + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum()
    }
    #[test]
    fn all_eight_display_identities_are_distinct_and_readable() {
        let mut backgrounds = std::collections::HashSet::new();
        for id in 0..8 {
            let p = for_display(id);
            assert!(backgrounds.insert(p.background));
            for text in [p.foreground, p.muted, p.accent] {
                assert!((luminance(text) + 0.05) / (luminance(p.background) + 0.05) >= 4.5);
            }
        }
    }
    /// OKLab colour, so distances follow what the eye sees.
    fn oklab(rgb: u32) -> [f64; 3] {
        let [r, g, b] = [16, 8, 0].map(|shift| {
            let c = f64::from((rgb >> shift) & 255) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        [
            0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
            1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
            0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
        ]
    }
    fn distance(a: u32, b: u32) -> f64 {
        let (a, b) = (oklab(a), oklab(b));
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).powi(2))
            .sum::<f64>()
            .sqrt()
    }
    #[test]
    fn every_time_has_a_visibly_different_colour() {
        for a in 0..8 {
            for b in a + 1..8 {
                let (pa, pb) = (for_display(a), for_display(b));
                assert!(
                    distance(pa.background, pb.background) >= 0.04,
                    "{a} vs {b} background"
                );
                assert!(distance(pa.accent, pb.accent) >= 0.055, "{a} vs {b} accent");
            }
        }
    }
    #[test]
    fn body_and_accent_text_contrast_exceeds_four_point_five() {
        for mode in [
            ThemeMode::Adaptive,
            ThemeMode::Night,
            ThemeMode::HighContrast,
        ] {
            for kind in [
                EventKind::Fajr,
                EventKind::Sunrise,
                EventKind::Dhuhr,
                EventKind::Asr,
                EventKind::Maghrib,
                EventKind::Isha,
            ] {
                let p = palette(mode, &waiting(kind));
                for text in [p.foreground, p.muted, p.accent] {
                    assert!((luminance(text) + 0.05) / (luminance(p.background) + 0.05) >= 4.5);
                }
            }
        }
        assert!((luminance(0xe5eaf0) + 0.05) / (luminance(0x20394b) + 0.05) >= 4.5);
    }
}
