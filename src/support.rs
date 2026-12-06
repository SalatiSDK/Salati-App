//! Whitelisted local support snapshot. Raw logs, paths and device IDs never enter it.
use crate::storage::StoreResult;
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Serialize)]
pub struct State {
    pub synthetic_times: bool,
    pub displayed_day_available: bool,
    pub settings_writable: bool,
    pub ledger_healthy: bool,
    pub diagnostics_healthy: bool,
    pub audio_error: bool,
    pub startup_error: bool,
    pub custom_audio_output: bool,
    pub volume: u8,
    pub minimize_to_tray: bool,
}
#[derive(Serialize)]
struct Report {
    schema_version: u8,
    app_version: &'static str,
    platform: &'static str,
    created_at: String,
    state: State,
}
pub fn export(folder: &Path, state: State) -> StoreResult<PathBuf> {
    if state.volume > 100 {
        return Err("Invalid support volume".into());
    }
    let at = jiff::Timestamp::now();
    let report = Report {
        schema_version: 1,
        app_version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        created_at: at.to_string(),
        state,
    };
    let bytes = serde_json::to_vec_pretty(&report)?;
    if bytes.len() > 8192 {
        return Err("Support report exceeds bounds".into());
    }
    fs::create_dir_all(folder)?;
    let path = folder.join(format!(
        "Salati-support-{}-{}.json",
        at.as_nanosecond(),
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path); // Only this newly created incomplete report.
        return Err(error.into());
    }
    Ok(path)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_is_bounded_local_and_cannot_include_raw_paths_or_device_metadata() {
        let folder = crate::storage::test_directory("support-report");
        let state = State {
            synthetic_times: false,
            displayed_day_available: true,
            settings_writable: true,
            ledger_healthy: false,
            diagnostics_healthy: true,
            audio_error: true,
            startup_error: false,
            custom_audio_output: true,
            volume: 35,
            minimize_to_tray: true,
        };
        // Put potentially sensitive text in a raw journal: exporter must never read it.
        fs::write(folder.join("errors.jsonl"),br#"{"path":"C:\Users\PrivateName","device":"private-mixer-id","token":"private-test-token"}"#).unwrap();
        let first = export(&folder, state).unwrap();
        let before = fs::read(&first).unwrap();
        let second = export(&folder, state).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), before);
        let value: serde_json::Value = serde_json::from_slice(&before).unwrap();
        assert_eq!(value["state"]["volume"], 35);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value.as_object().unwrap().len(), 5);
        let text = String::from_utf8(before).unwrap();
        for secret in [
            "PrivateName",
            "private-mixer-id",
            "private-test-token",
            "errors.jsonl",
        ] {
            assert!(!text.contains(secret));
        }
        assert!(text.len() < 8192);
        assert!(
            export(
                &folder,
                State {
                    volume: 101,
                    ..state
                }
            )
            .is_err()
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
