//! OS integration. Domain prayer logic must not depend on this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopEvent {
    ShowMain,
    TimeChanged,
    Suspending,
    Resumed,
    DeviceChanged,
    /// The installer asked the running Salati to exit before replacing it.
    Quit,
}

#[cfg(target_os = "windows")]
pub mod windows;
