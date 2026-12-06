//! Product attribution and support links.

pub const DEVELOPMENT_TEAM: &str = "Salati SDK";

/// Single-instance key. Development and production builds keep separate data
/// folders, so they must not share a key either: a running review build would
/// otherwise make the real app exit silently at sign-in (final QA, 5 December
/// 2026). The development value is unchanged so existing review builds still
/// recognise each other.
pub const INSTANCE_KEY: &str = if cfg!(any(debug_assertions, feature = "development-preview")) {
    "desktop-development-v1"
} else {
    "desktop-v1"
};
/// Developer credit shown in About.
pub const DEVELOPER_AR: &str = "سلطان متعب عبدالله الشمري";
pub const DEVELOPER_EN: &str = "Sultan Mutaib Abdullah Alshammari";

// Official support links and email.
pub const DISCORD: &str = "https://discord.gg/Fehfy6CNXt";
pub const X: &str = "https://x.com/salatikw";
pub const SUPPORT_EMAIL: &str = "support@salatikw.com";
/// Links opened by the About rows. The email row (index 2) only copies
/// [`SUPPORT_EMAIL`]; it opens nothing.
pub fn support(index: i32) -> Option<&'static str> {
    match index {
        0 => Some(DISCORD),
        1 => Some(X),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn instance_key_matches_the_build() {
        let development = cfg!(any(debug_assertions, feature = "development-preview"));
        assert_eq!(super::INSTANCE_KEY == "desktop-v1", !development);
        assert_eq!(super::INSTANCE_KEY == "desktop-development-v1", development);
    }

    #[test]
    fn support_links_are_fixed_and_bounded() {
        // The email row copies the address and launches nothing.
        assert!(super::support(2).is_none());
        assert!(super::support(-1).is_none() && super::support(3).is_none());
        for i in 0..2 {
            assert!(super::support(i).unwrap().starts_with("https://"));
        }
    }
}
