//! Per-user start with Windows: Salati's own value under HKCU\...\Run.
use windows::core::{Error, HSTRING, Result};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Unknown,
    PortableEnabled,
    PortableDisabled,
}
impl State {
    /// Codes shared with the interface (`startup-state`).
    pub fn code(self) -> i32 {
        match self {
            Self::Unknown => 7,
            Self::PortableEnabled => 8,
            Self::PortableDisabled => 9,
        }
    }
}
pub async fn query() -> Result<State> {
    portable_query(RUN_KEY)
}
/// Called on Slint's UI thread only after an explicit settings-button action.
pub async fn toggle() -> Result<State> {
    let enabled = portable_query(RUN_KEY)? != State::PortableEnabled;
    portable_write(RUN_KEY, enabled)?;
    portable_query(RUN_KEY)
}
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PORTABLE_VALUE: &str = "SLT4.Salati";
fn bad_command() -> Error {
    Error::from_hresult(windows::core::HRESULT(0x80070057_u32 as i32))
}
fn portable_command(exe: &std::path::Path) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    if !exe.is_absolute() {
        return Err(bad_command());
    }
    let path: Vec<_> = exe.as_os_str().encode_wide().collect();
    if path.iter().any(|c| matches!(*c, 0 | 10 | 13 | 34)) {
        return Err(bad_command());
    }
    let mut command = vec![34];
    command.extend(path);
    command.extend("\" --start-hidden".encode_utf16());
    if command.len() > 260 {
        return Err(bad_command());
    }
    command.push(0);
    Ok(command)
}
fn portable_read(subkey: &str) -> Result<Option<Vec<u16>>> {
    use windows::Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*};
    let mut text = [0_u16; 261];
    let mut bytes = (text.len() * 2) as u32;
    // SAFETY: bounded UTF-16 output buffer, REG_SZ only, no expansion or execution.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            &HSTRING::from(PORTABLE_VALUE),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    status.ok()?;
    if bytes < 2 || bytes as usize > text.len() * 2 || !bytes.is_multiple_of(2) {
        return Err(bad_command());
    }
    let text = text[..bytes as usize / 2].to_vec();
    if text.last() != Some(&0) {
        return Err(bad_command());
    }
    Ok(Some(text))
}
/// The running EXE: the installer keeps it at the same path across upgrades.
fn startup_executable() -> Result<std::path::PathBuf> {
    std::env::current_exe().map_err(|_| bad_command())
}
fn portable_query(subkey: &str) -> Result<State> {
    let command = portable_command(&startup_executable()?)?;
    Ok(if portable_read(subkey)?.as_ref() == Some(&command) {
        State::PortableEnabled
    } else {
        State::PortableDisabled
    })
}
fn portable_write(subkey: &str, enabled: bool) -> Result<()> {
    use windows::{
        Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*},
        core::PCWSTR,
    };
    if !enabled {
        // SAFETY: delete only Salati's own value, never the Run key or other entries.
        let result = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(subkey),
                &HSTRING::from(PORTABLE_VALUE),
            )
        };
        return if result == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            result.ok()
        };
    }
    let command = portable_command(&startup_executable()?)?;
    let mut key = HKEY::default();
    // SAFETY: HKCU only, set-value access, no machine-wide key or elevation.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    }
    .ok()?;
    let bytes: Vec<u8> = command.into_iter().flat_map(u16::to_le_bytes).collect();
    let result = unsafe {
        RegSetValueExW(
            key,
            &HSTRING::from(PORTABLE_VALUE),
            None,
            REG_SZ,
            Some(&bytes),
        )
    }
    .ok();
    let _ = unsafe { RegCloseKey(key) };
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_registration_roundtrips_in_an_isolated_key_and_quotes_paths() {
        let key = format!(
            "Software\\SLT4\\Salati\\StartupTest-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        );
        assert_eq!(portable_query(&key).unwrap(), State::PortableDisabled);
        portable_write(&key, true).unwrap();
        assert_eq!(portable_query(&key).unwrap(), State::PortableEnabled);
        portable_write(&key, false).unwrap();
        assert_eq!(portable_query(&key).unwrap(), State::PortableDisabled);
        unsafe {
            windows::Win32::System::Registry::RegDeleteKeyW(
                windows::Win32::System::Registry::HKEY_CURRENT_USER,
                &HSTRING::from(key),
            )
        }
        .ok()
        .unwrap();
        let command =
            portable_command(std::path::Path::new(r"C:\Program Files\صلاتي\salati.exe")).unwrap();
        assert_eq!(
            String::from_utf16(&command[..command.len() - 1]).unwrap(),
            "\"C:\\Program Files\\صلاتي\\salati.exe\" --start-hidden"
        );
        for path in [
            "relative.exe".to_string(),
            format!("C:\\{}\\salati.exe", "a".repeat(260)),
            "C:\\bad\"quote.exe".into(),
        ] {
            assert!(portable_command(std::path::Path::new(&path)).is_err());
        }
    }
    #[test]
    fn state_codes_match_the_interface() {
        // ui/home.slint enables the toggle for 8 and 9 and shows it on for 8.
        assert_eq!(State::PortableEnabled.code(), 8);
        assert_eq!(State::PortableDisabled.code(), 9);
        assert_eq!(State::Unknown.code(), 7);
    }
}
