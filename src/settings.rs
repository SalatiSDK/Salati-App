use crate::{
    prayer_core::IqamaMinutes,
    services::{
        alert_placement::{AlertPosition, AlertScreen},
        sounds::SoundChoice,
    },
    storage::{self, StoreResult},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Arabic,
    English,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Digits {
    Latin,
    Arabic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HourCycle {
    H12,
    H24,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    pub language: Language,
    pub digits: Digits,
    pub hour_cycle: HourCycle,
    pub location_id: String,
    pub iqama_minutes: [u16; 5],
    pub prayer_alerts: [bool; 5],
    pub muted: bool,
    #[serde(default = "visible_extra_times")]
    pub extra_times: [bool; 3],
    #[serde(default)]
    pub reduce_motion: bool,
    #[serde(default)]
    pub prayer_sounds: [SoundChoice; 5],
    #[serde(default = "default_volume")]
    pub audio_volume: u8,
    /// None preserves the legacy global level until an individual level is edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prayer_volumes: Option<[u8; 5]>,
    #[serde(default)]
    pub audio_output: Option<String>,
    #[serde(default)]
    pub minimize_to_tray: bool,
    /// Look for a new release at start and every six hours. Turning it off
    /// leaves only the manual check, so a mandatory update is found then.
    #[serde(default = "enabled")]
    pub auto_update_check: bool,
    #[serde(default)]
    pub mute_until: Option<i64>,
    pub hijri_offset: i8,
    #[serde(default)]
    pub theme: crate::theme::ThemeMode,
    #[serde(default)]
    pub onboarding_complete: bool,
    /// Global shortcuts: [stop sound now, mute/unmute], e.g. "Ctrl+Alt+S".
    /// None = unassigned (the default; nothing is registered).
    #[serde(default, skip_serializing_if = "no_hotkeys")]
    pub hotkeys: [Option<String>; 2],
    /// One sound and level for the five prayers. None = never chosen: prayers that
    /// already sound the same are shown as one, and nothing is rewritten on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_sound: Option<SharedSound>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub alert_position: AlertPosition,
    #[serde(default, skip_serializing_if = "is_default")]
    pub alert_screen: AlertScreen,
}
/// The shared adhan choice. It is kept while `enabled` is false, and the choices
/// of each prayer are kept while it is true, so switching never loses either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedSound {
    pub enabled: bool,
    pub sound: SoundChoice,
    pub volume: u8,
}
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}
fn no_hotkeys(value: &[Option<String>; 2]) -> bool {
    value.iter().all(Option::is_none)
}
fn visible_extra_times() -> [bool; 3] {
    [true; 3]
}
fn enabled() -> bool {
    true
}
fn default_volume() -> u8 {
    70
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            language: Language::Arabic,
            digits: Digits::Latin,
            hour_cycle: HourCycle::H12,
            location_id: "kw-capital".into(),
            iqama_minutes: [20, 15, 15, 10, 15],
            prayer_alerts: [true; 5],
            muted: false,
            extra_times: visible_extra_times(),
            reduce_motion: false,
            prayer_sounds: Default::default(),
            audio_volume: default_volume(),
            prayer_volumes: None,
            audio_output: None,
            minimize_to_tray: false,
            auto_update_check: true,
            mute_until: None,
            hijri_offset: 0,
            theme: crate::theme::ThemeMode::default(),
            onboarding_complete: false,
            hotkeys: [None, None],
            shared_sound: None,
            alert_position: AlertPosition::default(),
            alert_screen: AlertScreen::default(),
        }
    }
}
impl Settings {
    pub fn validate(&self) -> StoreResult<()> {
        if self.schema_version != 1 {
            return Err("Unsupported settings schema; original file preserved".into());
        }
        if crate::awqaf::region(&self.location_id).is_none() {
            return Err("Unknown Kuwait city".into());
        }
        IqamaMinutes::new(self.iqama_minutes)?;
        if self.audio_volume > 100
            || self
                .prayer_volumes
                .is_some_and(|levels| levels.iter().any(|v| *v > 100))
            || self.shared_sound.is_some_and(|shared| shared.volume > 100)
        {
            return Err("Audio volume must be between 0 and 100".into());
        }
        if self
            .audio_output
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 2048 || id.chars().any(char::is_control))
        {
            return Err("Invalid audio output identifier".into());
        }
        if !self.alert_screen.is_valid() {
            return Err("Invalid alert screen identifier".into());
        }
        if let Some(until) = self.mute_until {
            jiff::Timestamp::from_second(until)?;
        }
        if !(-2..=2).contains(&self.hijri_offset) {
            return Err("Hijri correction must be between -2 and 2".into());
        }
        let mut seen = Vec::new();
        for text in self.hotkeys.iter().flatten() {
            let hotkey = crate::services::hotkeys::Hotkey::parse(text)
                .filter(|h| h.to_string() == *text)
                .ok_or("Invalid keyboard shortcut")?;
            if seen.contains(&hotkey) {
                return Err("The same keyboard shortcut is used twice".into());
            }
            seen.push(hotkey);
        }
        Ok(())
    }
    /// Whether the five prayers use one sound and level.
    pub fn sound_is_shared(&self) -> bool {
        self.shared_sound
            .map_or_else(|| self.prayers_sound_alike(), |shared| shared.enabled)
    }
    fn prayers_sound_alike(&self) -> bool {
        (1..5).all(|i| self.own_sound(i) == self.own_sound(0))
    }
    fn own_sound(&self, index: usize) -> (SoundChoice, u8) {
        (self.prayer_sounds[index], self.own_volume(index))
    }
    /// The shared choice, or the most common one among the prayers before any
    /// shared choice was made (the earliest prayer wins a tie).
    fn shared_or_common(&self) -> SharedSound {
        self.shared_sound.unwrap_or_else(|| {
            let uses = |i: &usize| {
                (0..5)
                    .filter(|other| self.own_sound(*other) == self.own_sound(*i))
                    .count()
            };
            let common = (0..5).rev().max_by_key(uses).unwrap_or(0);
            let (sound, volume) = self.own_sound(common);
            SharedSound {
                enabled: self.sound_is_shared(),
                sound,
                volume,
            }
        })
    }
    /// Switch between one sound for all prayers and a sound for each prayer.
    pub fn share_sound(&mut self, enabled: bool) {
        let shared = self.shared_or_common();
        // Prayers that were never told apart start from the shared choice, so the
        // switch changes nothing that is heard. Individual choices come back as left.
        if !enabled && self.sound_is_shared() && self.prayers_sound_alike() {
            self.prayer_sounds = [shared.sound; 5];
            self.prayer_volumes = Some([shared.volume; 5]);
        }
        self.shared_sound = Some(SharedSound { enabled, ..shared });
    }
    pub fn set_shared_sound(&mut self, sound: SoundChoice) {
        self.shared_sound = Some(SharedSound {
            enabled: true,
            sound,
            ..self.shared_or_common()
        });
    }
    pub fn set_shared_volume(&mut self, volume: u8) {
        self.shared_sound = Some(SharedSound {
            enabled: true,
            volume,
            ..self.shared_or_common()
        });
    }
    /// The sound that plays for this prayer, shared or its own.
    pub fn prayer_sound(&self, index: usize) -> SoundChoice {
        match self.shared_sound {
            Some(shared) if shared.enabled => shared.sound,
            _ => self.prayer_sounds[index],
        }
    }
    /// The level that plays for this prayer, shared or its own.
    pub fn prayer_volume(&self, index: usize) -> u8 {
        match self.shared_sound {
            Some(shared) if shared.enabled => shared.volume,
            _ => self.own_volume(index),
        }
    }
    fn own_volume(&self, index: usize) -> u8 {
        self.prayer_volumes
            .as_ref()
            .and_then(|levels| levels.get(index))
            .copied()
            .unwrap_or(self.audio_volume)
    }
    pub fn muted_at(&self, now: jiff::Timestamp) -> bool {
        self.muted || self.mute_until.is_some_and(|until| now.as_second() < until)
    }
    pub fn load(path: &Path) -> StoreResult<Self> {
        let mut value: Self = storage::read(path)?.unwrap_or_default();
        // Compatibility for earlier valid previews; do not rewrite during load.
        if value.schema_version == 1 && value.iqama_minutes.iter().all(|m| *m <= 120) {
            value.iqama_minutes = value.iqama_minutes.map(|m| m.min(50));
        }
        value.validate()?;
        Ok(value)
    }
    pub fn save(&self, path: &Path) -> StoreResult<()> {
        self.validate()?;
        // Never overwrite a file from a newer app or a corrupt file implicitly.
        if path.exists() {
            Self::load(path)?;
            let previous: Self = storage::read(path)?.ok_or("Settings disappeared")?;
            if previous.iqama_minutes.iter().any(|m| *m > 50) {
                use std::io::{Read, Write};
                let mut bytes = Vec::new();
                std::fs::File::open(path)?
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > 8 * 1024 * 1024 {
                    return Err("Settings backup exceeds bounds".into());
                }
                let backup = path.with_file_name(format!(
                    "settings.pre-iqama-50-{}.json",
                    jiff::Timestamp::now().as_nanosecond()
                ));
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(backup)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
            }
        }
        storage::write(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys_are_optional_canonical_and_distinct() {
        let path = crate::storage::test_directory("hotkeys").join("settings.json");
        let mut settings = Settings::default();
        settings.save(&path).unwrap();
        // Unassigned shortcuts are not written, so older files stay identical.
        assert!(!std::fs::read_to_string(&path).unwrap().contains("hotkeys"));
        settings.hotkeys = [Some("Ctrl+Alt+S".into()), Some("Ctrl+Alt+M".into())];
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        // A single key is a valid shortcut.
        settings.hotkeys = [Some("S".into()), Some("F5".into())];
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        for bad in [
            [Some("Ctrl+Alt+S".into()), Some("Ctrl+Alt+S".into())],
            [Some("ctrl+alt+s".into()), None],
            [None, Some("Hyper+S".into())],
            [Some(String::new()), None],
        ] {
            settings.hotkeys = bad;
            assert!(settings.validate().is_err(), "{:?}", settings.hotkeys);
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
    #[test]
    fn timed_mute_uses_an_absolute_exclusive_end_and_survives_reload() {
        let folder = storage::test_directory("timed-mute");
        let path = folder.join("settings.json");
        let end: jiff::Timestamp = "2026-10-28T16:30:00Z".parse().unwrap();
        let mut settings = Settings {
            mute_until: Some(end.as_second()),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert!(
            loaded.muted_at(
                end.checked_sub(jiff::SignedDuration::from_millis(1))
                    .unwrap()
            )
        );
        assert!(!loaded.muted_at(end));
        settings.muted = true;
        assert!(settings.muted_at(end));
        settings.mute_until = Some(i64::MAX);
        assert!(settings.validate().is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn individual_levels_preserve_legacy_and_other_prayers_without_rewriting_on_load() {
        let folder = storage::test_directory("per-prayer-levels");
        let path = folder.join("settings.json");
        let mut original = Settings {
            audio_volume: 35,
            ..Settings::default()
        };
        original.save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(
            (0..5).map(|i| loaded.prayer_volume(i)).collect::<Vec<_>>(),
            [35; 5]
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        original.prayer_volumes = Some([0, 20, 35, 70, 100]);
        original.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), original);
        original.prayer_volumes.as_mut().unwrap()[1] = 101;
        let before = std::fs::read(&path).unwrap();
        assert!(original.save(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn sound_choices_and_volume_are_independent_bounded_and_preserved() {
        use crate::services::sounds::SoundChoice;
        let folder = storage::test_directory("audio-settings");
        let path = folder.join("settings.json");
        let mut value = Settings {
            audio_volume: 0,
            ..Settings::default()
        };
        value.prayer_sounds[0] = SoundChoice::YaserFaylakawi;
        value.prayer_sounds[4] = SoundChoice::AhmedAlnafis;
        value.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), value);
        value.audio_volume = 100;
        value.save(&path).unwrap();
        value.audio_volume = 101;
        assert!(value.save(&path).is_err());
        let before = std::fs::read(&path).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&before).unwrap();
        json["prayer_sounds"][0] = "../escape.mp3".into();
        storage::write(&path, &json).unwrap();
        let corrupt = std::fs::read(&path).unwrap();
        assert!(Settings::load(&path).is_err());
        assert!(Settings::default().save(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), corrupt);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn preferences_are_independent_and_survive_reload() {
        let folder = storage::test_directory("settings");
        let path = folder.join("settings.json");
        let mut value = Settings::load(&path).unwrap();
        value.language = Language::English;
        value.digits = Digits::Arabic;
        value.hour_cycle = HourCycle::H24;
        value.iqama_minutes = [0, 50, 15, 10, 5];
        value.prayer_alerts[2] = false;
        value.muted = true;
        value.mute_until = Some(1_800_000_000);
        value.theme = crate::theme::ThemeMode::HighContrast;
        value.onboarding_complete = true;
        value.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), value);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn newer_corrupt_and_invalid_settings_never_get_overwritten() {
        let folder = storage::test_directory("settings-future");
        let path = folder.join("settings.json");
        let future = Settings {
            schema_version: 2,
            ..Settings::default()
        };
        storage::write(&path, &future).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(Settings::load(&path).is_err());
        assert!(Settings::default().save(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut invalid = Settings {
            hijri_offset: 3,
            ..Settings::default()
        };
        assert!(invalid.validate().is_err());
        invalid.hijri_offset = 0;
        invalid.iqama_minutes[0] = 51;
        assert!(invalid.validate().is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn first_schema_without_optional_preferences_loads_without_rewriting() {
        let folder = storage::test_directory("settings-pre-theme");
        let path = folder.join("settings.json");
        let mut original = serde_json::to_value(Settings::default()).unwrap();
        original.as_object_mut().unwrap().remove("theme");
        original.as_object_mut().unwrap().remove("prayer_sounds");
        original.as_object_mut().unwrap().remove("audio_volume");
        original.as_object_mut().unwrap().remove("mute_until");
        original
            .as_object_mut()
            .unwrap()
            .remove("onboarding_complete");
        storage::write(&path, &original).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            Settings::load(&path).unwrap().theme,
            crate::theme::ThemeMode::Adaptive
        );
        assert_eq!(Settings::load(&path).unwrap().audio_volume, 70);
        assert_eq!(
            Settings::load(&path).unwrap().prayer_sounds,
            [crate::services::sounds::SoundChoice::MesharyAlafase; 5]
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod shared_sound_tests {
    use super::*;
    const YASER: SoundChoice = SoundChoice::YaserFaylakawi;
    const AHMED: SoundChoice = SoundChoice::AhmedAlnafis;
    fn heard(settings: &Settings) -> Vec<(SoundChoice, u8)> {
        (0..5)
            .map(|i| (settings.prayer_sound(i), settings.prayer_volume(i)))
            .collect()
    }
    #[test]
    fn older_settings_sound_the_same_and_are_not_rewritten() {
        let folder = storage::test_directory("shared-sound");
        let path = folder.join("settings.json");
        let mut settings = Settings::default();
        settings.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for field in ["shared_sound", "alert_position", "alert_screen"] {
            assert!(!text.contains(field), "{field}");
        }
        assert!(Settings::load(&path).unwrap().sound_is_shared());
        // Different prayers open as separate, and keep what they had.
        settings.prayer_sounds[0] = YASER;
        assert!(!settings.sound_is_shared());
        assert_eq!(settings.prayer_sound(0), YASER);
        settings.prayer_sounds = Default::default();
        settings.prayer_volumes = Some([70, 70, 70, 70, 20]);
        assert!(!settings.sound_is_shared());
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn switching_restores_individual_choices_and_the_shared_one() {
        let folder = storage::test_directory("shared-sound-switch");
        let path = folder.join("settings.json");
        let mut settings = Settings {
            prayer_volumes: Some([10, 20, 30, 40, 50]),
            ..Settings::default()
        };
        settings.prayer_sounds[0] = YASER;
        let individual = heard(&settings);
        settings.set_shared_sound(AHMED);
        settings.set_shared_volume(80);
        assert!(settings.sound_is_shared());
        assert_eq!(heard(&settings), [(AHMED, 80); 5]);
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        settings.share_sound(false);
        assert_eq!(heard(&settings), individual);
        settings.share_sound(true);
        assert_eq!(heard(&settings), [(AHMED, 80); 5]);
        settings.set_shared_volume(101);
        assert!(settings.save(&path).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn separating_prayers_that_were_never_told_apart_changes_nothing_heard() {
        let mut settings = Settings::default();
        settings.set_shared_sound(AHMED);
        settings.set_shared_volume(35);
        settings.share_sound(false);
        assert!(!settings.sound_is_shared());
        assert_eq!(heard(&settings), [(AHMED, 35); 5]);
    }
    #[test]
    fn the_first_unification_uses_the_most_common_choice() {
        let mut settings = Settings {
            prayer_sounds: [YASER, AHMED, AHMED, YASER, AHMED],
            ..Settings::default()
        };
        settings.share_sound(true);
        assert_eq!(heard(&settings), [(AHMED, 70); 5]);
        // A tie goes to the earliest prayer.
        let mut tie = Settings {
            prayer_sounds: [YASER, AHMED, AHMED, YASER, SoundChoice::default()],
            ..Settings::default()
        };
        tie.share_sound(true);
        assert_eq!(heard(&tie), [(YASER, 70); 5]);
    }
    #[test]
    fn alert_place_and_screen_roundtrip_and_reject_a_bad_identifier() {
        let folder = storage::test_directory("alert-place");
        let path = folder.join("settings.json");
        let mut settings = Settings {
            alert_position: AlertPosition::BottomCenter,
            alert_screen: AlertScreen::Device("test-screen".into()),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        settings.alert_screen = AlertScreen::Device("x\n".into());
        assert!(settings.save(&path).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod iqama_migration_tests {
    use super::*;
    #[test]
    fn legacy_iqama_is_capped_only_after_preserving_original_on_save() {
        let folder = storage::test_directory("iqama-50");
        let path = folder.join("settings.json");
        let legacy = Settings {
            iqama_minutes: [0, 50, 51, 120, 20],
            ..Settings::default()
        };
        storage::write(&path, &legacy).unwrap();
        let before = std::fs::read(&path).unwrap();
        let updated = Settings::load(&path).unwrap();
        assert_eq!(updated.iqama_minutes, [0, 50, 50, 50, 20]);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        updated.save(&path).unwrap();
        let backups: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p != &path)
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), before);
        assert_eq!(
            Settings::load(&path).unwrap().iqama_minutes,
            updated.iqama_minutes
        );
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod desktop_preferences_tests {
    use super::*;
    #[test]
    fn automatic_update_check_defaults_on_and_roundtrips_off() {
        let folder = storage::test_directory("auto-update-check");
        let path = folder.join("settings.json");
        // Settings saved before the option existed keep checking.
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old.as_object_mut().unwrap().remove("auto_update_check");
        std::fs::write(&path, old.to_string()).unwrap();
        assert!(Settings::load(&path).unwrap().auto_update_check);
        let value = Settings {
            auto_update_check: false,
            ..Default::default()
        };
        value.save(&path).unwrap();
        assert!(!Settings::load(&path).unwrap().auto_update_check);
    }
    #[test]
    fn output_and_tray_preferences_roundtrip_and_reject_invalid_device_ids() {
        let folder = storage::test_directory("desktop-preferences");
        let path = folder.join("settings.json");
        let mut value = Settings {
            minimize_to_tray: true,
            audio_output: Some("test-device-id".into()),
            hijri_offset: -2,
            ..Default::default()
        };
        value.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), value);
        value.hijri_offset = 2;
        value.save(&path).unwrap();
        for id in ["".to_string(), "x\n".into(), "x".repeat(2049)] {
            value.audio_output = Some(id);
            assert!(value.validate().is_err());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
