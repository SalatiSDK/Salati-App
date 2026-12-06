//! Keep WinRT activation factories within a live thread apartment.
use std::sync::OnceLock;
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        System::{
            Com::CoIncrementMTAUsage,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
    },
    core::Result,
};
// windows-rs caches agile activation factories for the process lifetime. Keep
// the MTA runtime alive for that same lifetime even between short-lived workers.
// This one cookie is deliberately process-owned, like windows-core's own MTA
// fallback; OS process teardown releases it after the static factory caches.
static PROCESS_MTA: OnceLock<Result<usize>> = OnceLock::new();
pub(super) fn keep_mta_alive() -> Result<()> {
    PROCESS_MTA
        .get_or_init(|| {
            // SAFETY: one process-scoped usage reference; no COM interface is shared.
            unsafe { CoIncrementMTAUsage().map(|cookie| cookie.0 as usize) }
        })
        .as_ref()
        .map(|_| ())
        .map_err(Clone::clone)
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}
thread_local! {
    static APARTMENT: Result<Apartment> = unsafe {
        match RoInitialize(RO_INIT_MULTITHREADED) {
            Ok(()) => Ok(Apartment(true)),
            Err(error) if error.code() == RPC_E_CHANGED_MODE => Ok(Apartment(false)),
            Err(error) => Err(error),
        }
    };
}
pub fn initialize() -> Result<()> {
    keep_mta_alive()?;
    APARTMENT.with(|apartment| apartment.as_ref().map(|_| ()).map_err(Clone::clone))
}
