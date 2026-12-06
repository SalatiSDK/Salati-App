//! Downloads the installer named by `latest.json`, verifies its size and
//! SHA-256, and runs it as a silent per-user upgrade.
//! The installer is unsigned, so the manifest digest (served over HTTPS from
//! the same release) is the integrity check.
use crate::{storage::StoreResult, updates::Manifest};
use std::path::PathBuf;

/// `%TEMP%\Salati-Update`: only Salati's own downloaded installers.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("Salati-Update")
}

/// Removes installers left by an earlier update; the running installer cannot
/// delete itself, so the next start cleans up.
pub fn clean() {
    let _ = std::fs::remove_dir_all(folder());
}

/// Downloads and verifies; on any mismatch the file is removed.
pub fn prepare(manifest: &Manifest) -> StoreResult<PathBuf> {
    let folder = folder();
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(crate::updates::installer_name(&manifest.version));
    let _ = std::fs::remove_file(&path);
    let result = super::http::download(&manifest.url, manifest.size, &path);
    match result {
        Ok((size, sha256)) if size == manifest.size && sha256 == manifest.sha256 => Ok(path),
        Ok(_) => {
            let _ = std::fs::remove_file(&path);
            Err("Downloaded installer does not match the release".into())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&path);
            Err(error)
        }
    }
}

/// Starts the silent upgrade. The installer waits for this Salati to exit,
/// replaces the files and starts Salati again (`/RELAUNCH=1`).
pub fn launch(installer: &std::path::Path) -> StoreResult<()> {
    std::process::Command::new(installer)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/RELAUNCH=1",
        ])
        .spawn()?;
    Ok(())
}
