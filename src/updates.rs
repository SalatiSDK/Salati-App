//! GitHub update manifest. Pure parsing and decisions; the
//! network, download and installer launch live in `platform::windows`.
use crate::storage::StoreResult;
pub const MAX_METADATA: usize = 128 * 1024;
/// Public releases repository: installers and `latest.json` only, never source.
/// The single place that names it.
pub const RELEASES_REPOSITORY: &str = "SalatiSDK/Salati-App";
/// Largest installer the app will download.
pub const MAX_INSTALLER: u64 = 64 * 1024 * 1024;
/// Hosts an update request may reach, including GitHub's download redirects.
pub const ALLOWED_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
pub fn manifest_url() -> String {
    format!("https://github.com/{RELEASES_REPOSITORY}/releases/latest/download/latest.json")
}
pub fn installer_url(version: &str) -> String {
    format!(
        "https://github.com/{RELEASES_REPOSITORY}/releases/download/v{version}/Salati-Setup-{version}.exe"
    )
}
pub fn installer_name(version: &str) -> String {
    format!("Salati-Setup-{version}.exe")
}
/// `https://host/path` with an allowed host → (host, path). Anything else,
/// including credentials, ports, other schemes and relative URLs, is refused.
pub fn allowed_https(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    if !ALLOWED_HOSTS.contains(&host) || path.bytes().any(|b| b <= b' ' || b == b'#' || b >= 0x7f) {
        return None;
    }
    Some((host, path))
}
fn version(value: &str) -> StoreResult<[u32; 3]> {
    let value = value.strip_prefix('v').unwrap_or(value);
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|p| {
            p.is_empty()
                || p.len() > 9
                || !p.bytes().all(|b| b.is_ascii_digit())
                || (p.len() > 1 && p.starts_with('0'))
        })
    {
        return Err("Unsupported release version".into());
    }
    Ok([parts[0].parse()?, parts[1].parse()?, parts[2].parse()?])
}
/// True when `value` is a newer X.Y.Z than `current`; false for anything invalid.
pub fn is_newer(value: &str, current: &str) -> bool {
    matches!((version(value), version(current)), (Ok(a), Ok(b)) if a > b)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub date: String,
    pub notes_ar: Vec<String>,
    pub notes_en: Vec<String>,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub minimum_supported_version: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub manifest: Manifest,
    /// The release is newer than this build.
    pub newer: bool,
    /// This build is below the minimum supported version: Salati stops until updated.
    pub mandatory: bool,
}
fn notes(raw: &serde_json::Value) -> StoreResult<Vec<String>> {
    let list = raw.as_array().ok_or("Release notes missing")?;
    if list.is_empty() || list.len() > 20 {
        return Err("Unexpected release notes".into());
    }
    list.iter()
        .map(|n| {
            n.as_str()
                .filter(|t| !t.trim().is_empty() && t.chars().count() <= 300)
                .map(|t| t.trim().to_string())
                .ok_or_else(|| "Unexpected release note".into())
        })
        .collect()
}
/// Parses `latest.json`. The installer URL must be exactly the release asset of
/// the same version in [`RELEASES_REPOSITORY`]; size and SHA-256 are checked
/// again against the downloaded bytes.
pub fn parse_manifest(bytes: &[u8], current: &str) -> StoreResult<Offer> {
    if bytes.len() > MAX_METADATA {
        return Err("Release metadata exceeds limit".into());
    }
    let raw: serde_json::Value = serde_json::from_slice(bytes)?;
    let text = |key: &str| -> StoreResult<String> {
        Ok(raw[key]
            .as_str()
            .ok_or("Release field missing")?
            .to_string())
    };
    let release = text("version")?;
    let minimum = text("minimum_supported_version")?;
    let (numbers, floor) = (version(&release)?, version(&minimum)?);
    if release.starts_with('v') || minimum.starts_with('v') || floor > numbers {
        return Err("Unexpected release version".into());
    }
    let date = text("date")?;
    let d = date.as_bytes();
    if d.len() != 10
        || d[4] != b'-'
        || d[7] != b'-'
        || !d
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return Err("Unexpected release date".into());
    }
    let url = text("url")?;
    if url != installer_url(&release) {
        return Err("Unexpected release destination".into());
    }
    let sha256 = text("sha256")?;
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("Unexpected installer digest".into());
    }
    let size = raw["size"].as_u64().ok_or("Installer size missing")?;
    if size == 0 || size > MAX_INSTALLER {
        return Err("Unexpected installer size".into());
    }
    let current_numbers = version(current)?;
    let newer = numbers > current_numbers;
    Ok(Offer {
        newer,
        mandatory: newer && current_numbers < floor,
        manifest: Manifest {
            version: release,
            date,
            notes_ar: notes(&raw["notes_ar"])?,
            notes_en: notes(&raw["notes_en"])?,
            url,
            sha256,
            size,
            minimum_supported_version: minimum,
        },
    })
}
/// A remembered mandatory gate (the minimum version text) still applies only
/// while this build is older, so an installed update is never locked offline.
pub fn gate_applies(remembered: &str, current: &str) -> bool {
    is_newer(remembered.trim(), current)
}
/// Bullet list for the update row.
pub fn bullet_list(notes: &[String]) -> String {
    notes
        .iter()
        .map(|n| format!("• {n}"))
        .collect::<Vec<_>>()
        .join("\n")
}
/// App page update row states (ui/home.slint `update-state`).
pub mod state {
    pub const CHECKING: i32 = 1;
    pub const UP_TO_DATE: i32 = 2;
    pub const NO_RELEASE: i32 = 4;
    pub const TOO_SOON: i32 = 6;
    /// A newer release is available.
    pub const AVAILABLE: i32 = 7;
    pub const INSTALLING: i32 = 8;
    pub const INSTALL_FAILED: i32 = 10;
    pub const FAILED: i32 = 5;
}

/// How often Salati checks again while it keeps running.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);
/// First check after start-up, so launch and the first frame stay quick.
pub const FIRST_CHECK: std::time::Duration = std::time::Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_check_comes_before_the_repeat() {
        assert!(FIRST_CHECK < CHECK_EVERY);
    }
    fn manifest(version: &str, minimum: &str) -> serde_json::Value {
        serde_json::json!({
            "version": version,
            "date": "2026-12-10",
            "notes_ar": ["ملاحظة"],
            "notes_en": ["A note"],
            "url": installer_url(version),
            "sha256": "ab".repeat(32),
            "size": 4_000_000,
            "minimum_supported_version": minimum,
        })
    }
    fn bytes(v: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(v).unwrap()
    }
    #[test]
    fn manifest_decides_normal_and_mandatory_updates() {
        let offer = parse_manifest(&bytes(&manifest("1.1.0", "1.0.0")), "1.0.0").unwrap();
        assert!(offer.newer && !offer.mandatory);
        assert_eq!(offer.manifest.size, 4_000_000);
        let offer = parse_manifest(&bytes(&manifest("1.2.0", "1.1.0")), "1.0.0").unwrap();
        assert!(offer.newer && offer.mandatory);
        let offer = parse_manifest(&bytes(&manifest("1.0.0", "1.0.0")), "1.0.0").unwrap();
        assert!(!offer.newer && !offer.mandatory);
        // Versions compare numerically, not as text.
        assert!(
            parse_manifest(&bytes(&manifest("0.10.0", "0.1.0")), "0.9.0")
                .unwrap()
                .newer
        );
        // A remembered gate lifts once the installed build reaches it.
        assert!(gate_applies("1.1.0", "1.0.0"));
        assert!(!gate_applies("1.1.0\n", "1.1.0"));
        assert!(!gate_applies("garbage", "1.0.0"));
        assert_eq!(bullet_list(&["a".into(), "b".into()]), "• a\n• b");
    }
    #[test]
    fn manifest_rejects_untrusted_or_malformed_fields() {
        let reject =
            |v: serde_json::Value| assert!(parse_manifest(&bytes(&v), "1.0.0").is_err(), "{v}");
        for (key, value) in [
            (
                "url",
                serde_json::json!("https://example.com/Salati-Setup-1.1.0.exe"),
            ),
            ("url", serde_json::json!(installer_url("1.0.9"))),
            (
                "url",
                serde_json::json!(
                    "https://github.com/example/Salati/releases/download/v1.1.0/Salati-Setup-1.1.0.exe"
                ),
            ),
            ("sha256", serde_json::json!("AB".repeat(32))),
            ("sha256", serde_json::json!("ab")),
            ("size", serde_json::json!(0)),
            ("size", serde_json::json!(MAX_INSTALLER + 1)),
            ("date", serde_json::json!("10-12-2026")),
            ("notes_ar", serde_json::json!([])),
            ("notes_en", serde_json::json!("text")),
            ("minimum_supported_version", serde_json::json!("1.2.0")),
            ("version", serde_json::json!("v1.1.0")),
        ] {
            let mut v = manifest("1.1.0", "1.0.0");
            v[key] = value;
            reject(v);
        }
        for tag in ["../escape", "1.1.0-beta", "01.1.0", "1.1", "1.2.3.4"] {
            reject(manifest(tag, "1.0.0"));
        }
        assert!(parse_manifest(&vec![b' '; MAX_METADATA + 1], "1.0.0").is_err());
    }
    #[test]
    fn only_allowlisted_https_hosts_are_reachable() {
        assert_eq!(
            allowed_https(&manifest_url()),
            Some((
                "github.com",
                "/SalatiSDK/Salati-App/releases/latest/download/latest.json"
            ))
        );
        assert!(allowed_https("https://release-assets.githubusercontent.com/x?sig=1").is_some());
        assert!(allowed_https("https://objects.githubusercontent.com/x").is_some());
        for url in [
            "http://github.com/x",
            "https://evil.com/x",
            "https://github.com.evil.com/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://github.com",
            "/relative",
            "https://github.com/a b",
        ] {
            assert!(allowed_https(url).is_none(), "{url}");
        }
    }
}
