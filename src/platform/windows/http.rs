//! HTTPS to allowlisted hosts only (`updates::ALLOWED_HOSTS`). Redirects are
//! followed by hand, each target checked against the allowlist. OS TLS
//! verification is never weakened; no Windows credentials are sent.
use crate::storage::StoreResult;
use crate::updates::{MAX_INSTALLER, MAX_METADATA, allowed_https};
use std::{
    ffi::c_void,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR},
};
struct Handle(*mut c_void);
impl Handle {
    fn new(value: *mut c_void) -> StoreResult<Self> {
        if value.is_null() {
            Err(windows::core::Error::from_thread().into())
        } else {
            Ok(Self(value))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
const MAX_REDIRECTS: usize = 5;

/// `latest.json` of the public releases repository; `None` when there is no
/// release yet (404).
pub fn manifest() -> StoreResult<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let status = fetch(
        &crate::updates::manifest_url(),
        MAX_METADATA as u64,
        Duration::from_secs(30),
        &mut |chunk| {
            bytes.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    match status {
        200 => Ok(Some(bytes)),
        404 => Ok(None),
        _ => Err(format!("Release metadata HTTP status {status}").into()),
    }
}

/// Streams `url` into a new file at `destination` and returns (size, SHA-256
/// lowercase hex). The caller compares both with the manifest.
pub fn download(url: &str, limit: u64, destination: &Path) -> StoreResult<(u64, String)> {
    let limit = limit.min(MAX_INSTALLER);
    let mut file = std::fs::File::create_new(destination)?;
    let mut digest = super::digest::Sha256::new()?;
    let mut size = 0_u64;
    let status = fetch(url, limit, Duration::from_secs(600), &mut |chunk| {
        file.write_all(chunk)?;
        digest.update(chunk)?;
        size += chunk.len() as u64;
        Ok(())
    })?;
    if status != 200 {
        return Err(format!("Installer download HTTP status {status}").into());
    }
    file.sync_all()?;
    Ok((size, digest.finish()?))
}

fn fetch(
    url: &str,
    limit: u64,
    deadline: Duration,
    sink: &mut dyn FnMut(&[u8]) -> StoreResult<()>,
) -> StoreResult<u32> {
    let started = Instant::now();
    let agent = HSTRING::from(format!("Salati/{}", env!("CARGO_PKG_VERSION")));
    // SAFETY: RAII handles outlive each synchronous call; no credentials or TLS flags.
    let session = Handle::new(unsafe {
        WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;
    unsafe { WinHttpSetTimeouts(session.0, 8000, 8000, 15000, 30000)? };
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let (host, path) = allowed_https(&url).ok_or("Update address is not allowed")?;
        let (status, location) = request(&session, host, path, limit, started, deadline, sink)?;
        match (status, location) {
            (301 | 302 | 303 | 307 | 308, Some(next)) => url = next,
            (301 | 302 | 303 | 307 | 308, None) => return Err("Redirect without location".into()),
            _ => return Ok(status),
        }
    }
    Err("Too many redirects".into())
}

fn request(
    session: &Handle,
    host: &str,
    path: &str,
    limit: u64,
    started: Instant,
    deadline: Duration,
    sink: &mut dyn FnMut(&[u8]) -> StoreResult<()>,
) -> StoreResult<(u32, Option<String>)> {
    // SAFETY: RAII handles outlive each synchronous call; buffers and UTF-16
    // strings stay valid, null optional headers/body.
    unsafe {
        let connect = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connect.0,
            &HSTRING::from("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
        )?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            Some(&WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH.to_ne_bytes()),
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let mut status = 0_u32;
        let mut size = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut text = vec![0_u16; 4096];
            let mut bytes = (text.len() * 2) as u32;
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(text.as_mut_ptr().cast()),
                &mut bytes,
                std::ptr::null_mut(),
            )
            .is_err()
            {
                return Ok((status, None));
            }
            text.truncate(bytes as usize / 2);
            return Ok((status, Some(String::from_utf16(&text)?)));
        }
        if status != 200 {
            return Ok((status, None));
        }
        let mut total = 0_u64;
        let mut buffer = vec![0_u8; 65536];
        loop {
            if started.elapsed() > deadline {
                return Err("HTTPS request deadline exceeded".into());
            }
            let mut read = 0;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            total += u64::from(read);
            if total > limit {
                return Err("HTTPS response exceeds size limit".into());
            }
            sink(&buffer[..read as usize])?;
        }
        Ok((status, None))
    }
}
