//! Bounded local reads and same-directory atomic replacement.
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub type StoreResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const LIMIT: u64 = 8 * 1024 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn read<T: DeserializeOwned>(path: &Path) -> StoreResult<Option<T>> {
    let file = match open_read(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Local JSON exceeds size limit".into());
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub fn write<T: Serialize>(path: &Path, value: &T) -> StoreResult<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Local JSON exceeds size limit".into());
    }
    let parent = path.parent().ok_or("Storage path has no parent")?;
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .ok_or("Storage path has no file name")?
        .to_string_lossy();
    let temp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut created = false;
    let result = (|| -> StoreResult<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        created = true;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        replace(&temp, path)?;
        Ok(())
    })();
    // Only this call's temporary file can be removed; never the destination.
    if result.is_err() && created {
        let _ = fs::remove_file(&temp);
    }
    result
}

// Retry only known sharing/access conflicts, for at most 310ms, on the I/O caller.
// Parsing/schema failures and other filesystem errors never enter this retry loop.
#[cfg(windows)]
const RETRY_MS: [u64; 6] = [10, 20, 40, 80, 80, 80];
#[cfg(windows)]
fn open_read(path: &Path) -> io::Result<fs::File> {
    let mut attempt = 0;
    loop {
        match fs::File::open(path) {
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && attempt < RETRY_MS.len() =>
            {
                std::thread::sleep(std::time::Duration::from_millis(RETRY_MS[attempt]));
                attempt += 1;
            }
            result => return result,
        }
    }
}
#[cfg(not(windows))]
fn open_read(path: &Path) -> io::Result<fs::File> {
    fs::File::open(path)
}
#[cfg(windows)]
fn replace(source: &Path, destination: &Path) -> StoreResult<()> {
    use windows::{
        Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        },
        core::HSTRING,
    };
    let from = HSTRING::from(source.as_os_str());
    let to = HSTRING::from(destination.as_os_str());
    let mut attempt = 0;
    loop {
        // SAFETY: owned terminated UTF-16 paths, same-directory fully synced temp.
        // A retry reuses those bytes; it never deletes or truncates the destination.
        match unsafe {
            MoveFileExW(
                &from,
                &to,
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => return Ok(()),
            Err(error)
                if matches!(error.code().0 as u32, 0x80070005 | 0x80070020 | 0x80070021)
                    && attempt < RETRY_MS.len() =>
            {
                std::thread::sleep(std::time::Duration::from_millis(RETRY_MS[attempt]));
                attempt += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }
}
#[cfg(not(windows))]
fn replace(source: &Path, destination: &Path) -> StoreResult<()> {
    fs::rename(source, destination)?;
    fs::File::open(destination.parent().ok_or("Missing parent")?)?.sync_all()?;
    Ok(())
}

/// Settings, ledger, diagnostics and support reports live here.
///
/// `%LOCALAPPDATA%\SLT4\Salati`, or `Salati-Development` for development
/// preview builds so test data never mixes with real settings.
pub fn user_directory() -> StoreResult<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable")?;
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME").ok_or("XDG_DATA_HOME unavailable")?;
    Ok(PathBuf::from(base).join("SLT4").join(unpackaged_folder()))
}

fn unpackaged_folder() -> &'static str {
    if cfg!(feature = "development-preview") {
        "Salati-Development"
    } else {
        "Salati"
    }
}

#[cfg(test)]
pub(crate) fn test_directory(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "salati-test-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_replace_roundtrip_and_failed_destination_preserve_previous_data() {
        let folder = test_directory("atomic");
        let file = folder.join("value.json");
        assert!(read::<Vec<u8>>(&file).unwrap().is_none());
        write(&file, &vec![1_u8]).unwrap();
        write(&file, &vec![2_u8, 3]).unwrap();
        assert_eq!(read::<Vec<u8>>(&file).unwrap().unwrap(), vec![2, 3]);
        let directory = folder.join("cannot-replace");
        fs::create_dir(&directory).unwrap();
        assert!(write(&directory, &vec![9_u8]).is_err());
        assert!(directory.is_dir());
        assert_eq!(read::<Vec<u8>>(&file).unwrap().unwrap(), vec![2, 3]);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn corrupt_and_oversized_json_are_rejected_without_rewriting() {
        let folder = test_directory("bad-json");
        let file = folder.join("value.json");
        fs::write(&file, b"{broken").unwrap();
        assert!(read::<serde_json::Value>(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"{broken");
        let big = fs::File::create(&file).unwrap();
        big.set_len(LIMIT + 1).unwrap();
        assert!(read::<serde_json::Value>(&file).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn windows_locked_destination_preserves_old_json_and_cleans_own_temp() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = test_directory("windows-locked");
        let path = folder.join("settings.json");
        write(&path, &vec![1_u8, 2, 3]).unwrap();
        let original = fs::read(&path).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(write(&path, &vec![9_u8]).is_err());
        assert_eq!(
            fs::read_dir(&folder).unwrap().count(),
            1,
            "Only original destination may remain"
        );
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), original);
        write(&path, &vec![4_u8, 5]).unwrap();
        assert_eq!(read::<Vec<u8>>(&path).unwrap().unwrap(), vec![4, 5]);
        fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(all(test, windows))]
mod transient_lock_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    #[test]
    fn short_read_and_replace_locks_recover_without_losing_bytes() {
        let folder = test_directory("short-lock");
        let file = folder.join("value.json");
        write(&file, &vec![1u8, 2]).unwrap();
        for replacing in [false, true] {
            let lock = OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file)
                .unwrap();
            let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
            let signal = ready.clone();
            let release = std::thread::spawn(move || {
                signal.wait();
                std::thread::sleep(std::time::Duration::from_millis(45));
                drop(lock);
            });
            ready.wait();
            if replacing {
                write(&file, &vec![3u8, 4]).unwrap();
            } else {
                assert_eq!(read::<Vec<u8>>(&file).unwrap().unwrap(), vec![1, 2]);
            }
            release.join().unwrap();
        }
        assert_eq!(read::<Vec<u8>>(&file).unwrap().unwrap(), vec![3, 4]);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
