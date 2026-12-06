//! Local, bounded error journal. Never uploads; the UI thread does not write it.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

const LIMIT: u64 = 1024 * 1024;

pub struct Journal {
    folder: PathBuf,
    last: Option<String>,
    limit: u64,
}
impl Journal {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            last: None,
            limit: LIMIT,
        }
    }
    pub fn clear_repeat(&mut self) {
        self.last = None;
    }
    /// Duplicate failures are suppressed even if disk access fails, until the
    /// error changes or clears. No retry loop and no one-second heartbeat log.
    pub fn record(&mut self, detail: &str) -> io::Result<bool> {
        let message: String = detail.chars().take(512).collect();
        if self.last.as_ref() == Some(&message) {
            return Ok(false);
        }
        self.last = Some(message.clone());
        let mut bytes = serde_json::to_vec(&serde_json::json!({
            "at": jiff::Timestamp::now().to_string(),
            "category": "runtime_error",
            "message": message,
        }))?;
        bytes.push(b'\n');
        if bytes.len() as u64 > self.limit {
            return Err(io::Error::other("Diagnostic record exceeds size limit"));
        }
        fs::create_dir_all(&self.folder)?;
        let active = self.folder.join("errors.jsonl");
        let size = match fs::metadata(&active) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        if size + bytes.len() as u64 > self.limit {
            let older = self.folder.join("errors.2.jsonl");
            match fs::remove_file(&older) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            let previous = self.folder.join("errors.1.jsonl");
            match fs::rename(&previous, &older) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::rename(&active, &previous)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(active)?;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(true)
    }
}

/// Record a panic (crash) in the same bounded local journal, then run the
/// previous hook. Local only; nothing is uploaded (Store checklist, crash handling).
pub fn record_crashes(folder: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = crash_message(
            info.payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str)),
            info.location().map(|at| (at.file(), at.line())),
        );
        let _ = Journal::new(folder.clone()).record(&message);
        previous(info);
    }));
}

fn crash_message(payload: Option<&str>, location: Option<(&str, u32)>) -> String {
    let location = location
        .map(|(file, line)| format!(" at {file}:{line}"))
        .unwrap_or_default();
    format!(
        "crash v{}: {}{location}",
        env!("CARGO_PKG_VERSION"),
        payload.unwrap_or("non-text panic")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotates_three_bounded_files_and_preserves_json_record_boundaries() {
        let folder = crate::storage::test_directory("diagnostics");
        let mut journal = Journal {
            folder: folder.clone(),
            last: None,
            limit: 2048,
        };
        for i in 0..15 {
            assert!(
                journal
                    .record(&format!("{i}: {}", "ع\n\"".repeat(300)))
                    .unwrap()
            );
        }
        let files: Vec<_> = fs::read_dir(&folder).unwrap().collect();
        assert_eq!(files.len(), 3);
        for entry in files {
            let file = entry.unwrap();
            assert!(file.metadata().unwrap().len() <= 2048);
            for line in fs::read_to_string(file.path()).unwrap().lines() {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                assert!(value["message"].as_str().unwrap().chars().count() <= 512);
            }
        }
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn repeats_and_disk_failures_do_not_cause_heartbeat_writes() {
        let folder = crate::storage::test_directory("diagnostics-repeat");
        let mut journal = Journal::new(folder.clone());
        assert!(journal.record("Settings: invalid JSON").unwrap());
        let path = folder.join("errors.jsonl");
        let original = fs::read(&path).unwrap();
        assert!(!journal.record("Settings: invalid JSON").unwrap());
        assert_eq!(fs::read(&path).unwrap(), original);
        journal.clear_repeat();
        assert!(journal.record("Settings: invalid JSON").unwrap());
        let blocked = folder.join("not-a-directory");
        fs::write(&blocked, b"preserve").unwrap();
        let mut failed = Journal::new(blocked.clone());
        assert!(failed.record("Save rejected").is_err());
        assert!(!failed.record("Save rejected").unwrap());
        assert_eq!(fs::read(blocked).unwrap(), b"preserve");
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn crash_message_names_version_reason_and_source_line() {
        let text = crash_message(Some("boom"), Some(("src/main.rs", 7)));
        assert!(text.starts_with("crash v"));
        assert!(text.ends_with(": boom at src/main.rs:7"));
        assert!(crash_message(None, None).ends_with("non-text panic"));
    }
}
