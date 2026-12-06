//! Global keyboard shortcuts for "stop sound now" and "mute".
//! Platform-independent: parsing, display and the
//! recorder's rules. Windows registration and key capture live in
//! `platform::windows::hotkeys`.
//!
//! The recorder works on the *physical* Windows virtual-key code plus the
//! modifier state, never on the produced character: Shift+3 is "Shift+3"
//! (not "#") on every keyboard layout, Arabic included.
//!
//! A shortcut is stored as text such as `Ctrl+Shift+S`, which stays readable in
//! settings.json and round-trips exactly.

use std::fmt;

/// Settings slots: 0 = stop sound now, 1 = mute/unmute.
pub const SLOTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows virtual-key code.
    pub key: u16,
}

/// Named keys a shortcut may use. Letters and digits are their ASCII codes and
/// F1–F24 are 0x70–0x87; everything else is listed here with its stored name.
/// Punctuation keys use their US-layout names; they are the same physical keys
/// on every layout.
const NAMED: &[(u16, &str)] = &[
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x13, "Pause"),
    (0x91, "ScrollLock"),
    (0x6A, "NumMultiply"),
    (0x6B, "NumAdd"),
    (0x6D, "NumSubtract"),
    (0x6E, "NumDecimal"),
    (0x6F, "NumDivide"),
    (0xAD, "VolumeMute"),
    (0xAE, "VolumeDown"),
    (0xAF, "VolumeUp"),
    (0xB0, "MediaNext"),
    (0xB1, "MediaPrevious"),
    (0xB2, "MediaStop"),
    (0xB3, "MediaPlayPause"),
    (0xBA, ";"),
    (0xBB, "="),
    (0xBC, ","),
    (0xBD, "-"),
    (0xBE, "."),
    (0xBF, "/"),
    (0xC0, "`"),
    (0xDB, "["),
    (0xDC, "\\"),
    (0xDD, "]"),
    (0xDE, "'"),
];

fn key_name(key: u16) -> Option<String> {
    match key {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(key as u8).to_string()),
        0x60..=0x69 => Some(format!("Num{}", key - 0x60)),
        0x70..=0x87 => Some(format!("F{}", key - 0x6F)),
        _ => NAMED
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, n)| n.to_string()),
    }
}

fn key_from_name(name: &str) -> Option<u16> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(c.to_ascii_uppercase() as u16);
    }
    let upper = name.to_ascii_uppercase();
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0x6F + n);
    }
    if let Some(n) = upper
        .strip_prefix("NUM")
        .and_then(|n| n.parse::<u16>().ok())
        && n <= 9
    {
        return Some(0x60 + n);
    }
    NAMED
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name))
        .map(|(k, _)| *k)
}

impl Hotkey {
    /// Allowed as a global shortcut: any key the recorder knows, alone or with
    /// modifiers.
    pub fn is_allowed(&self) -> bool {
        key_name(self.key).is_some()
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: 0,
        };
        // Split on '+' joining parts; the key itself is never "+" (it is "=" or NumAdd).
        let mut parts = text.split('+').map(str::trim).peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                hotkey.key = key_from_name(part)?;
                break;
            }
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" => &mut hotkey.ctrl,
                "alt" => &mut hotkey.alt,
                "shift" => &mut hotkey.shift,
                "win" => &mut hotkey.win,
                _ => return None,
            };
            if *flag {
                return None; // repeated modifier
            }
            *flag = true;
        }
        hotkey.is_allowed().then_some(hotkey)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.win, "Win+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&key_name(self.key).unwrap_or_default())
    }
}

/// What the recorder does with one key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    /// A modifier on its own: keep waiting for the full chord.
    Waiting,
    /// Esc: leave the shortcut unchanged.
    Cancel,
    /// Backspace or Delete without modifiers: remove the shortcut.
    Clear,
    /// A key a shortcut cannot use (Enter, Tab, Caps Lock, …).
    Unsupported,
    Set(Hotkey),
}

/// Modifier state at the moment of the key press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Turn one physical key press (virtual-key code + modifiers) into a recorder decision.
pub fn capture(key: u16, modifiers: Modifiers) -> Capture {
    let plain = !(modifiers.ctrl || modifiers.alt || modifiers.shift || modifiers.win);
    match key {
        // Shift, Ctrl, Alt (generic, left and right) and both Windows keys.
        0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C => return Capture::Waiting,
        0x1B => return Capture::Cancel,
        0x08 if plain => return Capture::Clear,
        _ => {}
    }
    let hotkey = Hotkey {
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        win: modifiers.win,
        key,
    };
    if hotkey.is_allowed() {
        Capture::Set(hotkey)
    } else {
        Capture::Unsupported
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool, win: bool) -> Modifiers {
        Modifiers {
            ctrl,
            alt,
            shift,
            win,
        }
    }
    const SHIFT: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: true,
        win: false,
    };

    #[test]
    fn text_round_trips_exactly() {
        for text in [
            "Ctrl+Alt+S",
            "Ctrl+Shift+M",
            "Alt+F4",
            "F9",
            "Shift+F12",
            "Alt+Win+Pause",
            "Ctrl+Alt+Shift+Win+0",
            "Ctrl+PageDown",
            "Alt+Space",
            "Shift+3",
            "Shift+A",
            "Pause",
            "Insert",
            "ScrollLock",
            "VolumeMute",
            "MediaPlayPause",
            "Ctrl+Num5",
            "Ctrl+NumAdd",
            "Ctrl+;",
            "Ctrl+=",
            "Alt+\\",
            "Ctrl+Delete",
            "S",
            "3",
            "Space",
            "Left",
            "Num5",
            ";",
            "Delete",
        ] {
            let hotkey = Hotkey::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(hotkey.to_string(), text);
        }
        // Case and spacing are forgiven, output is canonical.
        assert_eq!(
            Hotkey::parse(" ctrl + alt + s ").unwrap().to_string(),
            "Ctrl+Alt+S"
        );
        assert_eq!(
            Hotkey::parse("Shift+Ctrl+x").unwrap().to_string(),
            "Ctrl+Shift+X"
        );
    }

    #[test]
    fn malformed_text_is_rejected() {
        for text in [
            "",
            "Ctrl",
            "Ctrl+",
            "Ctrl+Ctrl+S",
            "Hyper+S",
            "Ctrl+F25",
            "Ctrl+F0",
            "Ctrl+Num10",
            "Ctrl+Esc",
            "Ctrl+SS",
        ] {
            assert!(Hotkey::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn recorder_waits_for_the_full_chord() {
        // Holding Shift, then Ctrl, then the left/right variants and Win: still waiting.
        for vk in [
            0x10, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C,
        ] {
            assert_eq!(capture(vk, SHIFT), Capture::Waiting, "{vk:#x}");
        }
        assert_eq!(
            capture(0x53, mods(true, false, true, false)),
            Capture::Set(Hotkey::parse("Ctrl+Shift+S").unwrap())
        );
        assert_eq!(
            capture(0x1B, mods(true, false, false, false)),
            Capture::Cancel
        );
        assert_eq!(capture(0x08, Modifiers::default()), Capture::Clear);
        // Delete is a real shortcut, alone or in a chord.
        assert_eq!(
            capture(0x2E, Modifiers::default()),
            Capture::Set(Hotkey::parse("Delete").unwrap())
        );
        assert_eq!(
            capture(0x2E, mods(true, false, false, false)),
            Capture::Set(Hotkey::parse("Ctrl+Delete").unwrap())
        );
    }

    #[test]
    fn shift_with_any_key_records_the_physical_key() {
        // Shift+3 types "#" but records as the key that was pressed.
        let shift3 = capture(0x33, SHIFT);
        assert_eq!(shift3, Capture::Set(Hotkey::parse("Shift+3").unwrap()));
        assert_eq!(
            capture(0x41, SHIFT),
            Capture::Set(Hotkey::parse("Shift+A").unwrap())
        );
        assert_eq!(
            capture(0x74, SHIFT),
            Capture::Set(Hotkey::parse("Shift+F5").unwrap())
        );
        assert_eq!(
            capture(0xBA, SHIFT),
            Capture::Set(Hotkey::parse("Shift+;").unwrap())
        );
    }

    #[test]
    fn any_normal_key_works_alone() {
        for (vk, text) in [
            (0x70, "F1"),
            (0x87, "F24"),
            (0x13, "Pause"),
            (0x91, "ScrollLock"),
            (0x2D, "Insert"),
            (0xAD, "VolumeMute"),
            (0xB3, "MediaPlayPause"),
        ] {
            assert_eq!(
                capture(vk, Modifiers::default()),
                Capture::Set(Hotkey::parse(text).unwrap()),
                "{text}"
            );
        }
        // Letters, digits, Space, arrows, numpad and symbols too.
        for (vk, text) in [
            (0x41, "A"),
            (0x33, "3"),
            (0x20, "Space"),
            (0x25, "Left"),
            (0x65, "Num5"),
            (0xBA, ";"),
        ] {
            assert_eq!(
                capture(vk, Modifiers::default()),
                Capture::Set(Hotkey::parse(text).unwrap()),
                "{text}"
            );
        }
        // Enter, Tab and Caps Lock are never shortcuts.
        for vk in [0x0D, 0x09, 0x14] {
            assert_eq!(
                capture(vk, mods(true, false, false, false)),
                Capture::Unsupported
            );
        }
    }
}
