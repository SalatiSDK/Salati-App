//! Connected screens, read only when asked for. No polling and no retained state.
use crate::services::alert_placement::{AlertScreen, Area};
use windows::{
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
            DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
            DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
            QueryDisplayConfig,
        },
        Foundation::{ERROR_SUCCESS, LPARAM, POINT, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY,
            MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{GetForegroundWindow, MONITORINFOF_PRIMARY},
        },
    },
    core::BOOL,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Stable device identity; survives restarts and re-ordering.
    pub id: String,
    /// Model name reported by the screen; empty when it reports none.
    pub name: String,
    pub main: bool,
    pub bounds: Area,
    pub work: Area,
    pub scale: f32,
}

fn area(rect: RECT) -> Area {
    Area {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}
fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end]).trim().into()
}

unsafe extern "system" fn collect(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    found: LPARAM,
) -> BOOL {
    // SAFETY: `found` is the live Vec passed by `monitors` for this synchronous call.
    unsafe { (*(found.0 as *mut Vec<HMONITOR>)).push(monitor) };
    BOOL(1)
}
fn monitors() -> Vec<HMONITOR> {
    let mut found: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback runs only during this call and receives the local Vec.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut found as *mut Vec<HMONITOR> as isize),
        );
    }
    found
}

/// (system name of the source, stable identity, model name) of active screens.
fn identities() -> Vec<(String, String, String)> {
    let mut paths = Vec::<DISPLAYCONFIG_PATH_INFO>::new();
    let mut modes = Vec::<DISPLAYCONFIG_MODE_INFO>::new();
    let mut ready = false;
    // The arrangement can change between the two calls; then ask once more.
    for _ in 0..3 {
        let (mut path_count, mut mode_count) = (0, 0);
        // SAFETY: both calls receive live counters and buffers of exactly that size.
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != ERROR_SUCCESS
            {
                return Vec::new();
            }
            paths.resize(path_count as usize, Default::default());
            modes.resize(mode_count as usize, Default::default());
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            ) == ERROR_SUCCESS
            {
                paths.truncate(path_count as usize);
                ready = true;
                break;
            }
        }
    }
    if !ready {
        return Vec::new();
    }
    paths
        .iter()
        .filter_map(|path| {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            // SAFETY: each header states the size of the live struct that contains it.
            let read = unsafe {
                DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
                    && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0
            };
            let id = text(&target.monitorDevicePath);
            (read && !id.is_empty()).then(|| {
                (
                    text(&source.viewGdiDeviceName),
                    id,
                    text(&target.monitorFriendlyDeviceName),
                )
            })
        })
        .collect()
}

fn describe(monitor: HMONITOR, identities: &[(String, String, String)]) -> Option<Screen> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: read-only queries into live local structs of the declared size.
    unsafe {
        if !GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    let device = text(&info.szDevice);
    let known = identities.iter().find(|(source, ..)| *source == device);
    Some(Screen {
        id: known.map_or_else(|| device.clone(), |(_, id, _)| id.clone()),
        name: known.map_or_else(String::new, |(.., name)| name.clone()),
        main: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        bounds: area(info.monitorInfo.rcMonitor),
        work: area(info.monitorInfo.rcWork),
        scale: dpi as f32 / 96.0,
    })
}

/// Connected screens: the main one first, then from left to right.
pub fn screens() -> Vec<Screen> {
    let identities = identities();
    let mut screens: Vec<Screen> = monitors()
        .into_iter()
        .filter_map(|monitor| describe(monitor, &identities))
        .collect();
    screens.sort_by_key(|s| (!s.main, s.bounds.left, s.bounds.top));
    screens
}

/// The screen for this choice now. A missing screen falls back to the main one.
pub fn resolve(choice: &AlertScreen) -> Option<Screen> {
    if let AlertScreen::Device(id) = choice
        && let Some(screen) = screens().into_iter().find(|screen| screen.id == *id)
    {
        return Some(screen);
    }
    // SAFETY: read-only queries; the foreground window is never changed.
    let monitor = unsafe {
        match choice {
            AlertScreen::Active => {
                MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY)
            }
            _ => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
        }
    };
    describe(monitor, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_choice_resolves_to_a_connected_screen() {
        let all = screens();
        // A build agent without a desktop may have no screen at all.
        if all.is_empty() {
            return;
        }
        assert!(all[0].main && all.iter().filter(|s| s.main).count() == 1);
        for screen in &all {
            assert!(screen.work.width() > 0 && screen.work.height() > 0);
            let choice = AlertScreen::from(screen.id.clone());
            assert!(choice.is_valid());
            assert_eq!(resolve(&choice).unwrap().bounds, screen.bounds);
        }
        for choice in [
            AlertScreen::Main,
            AlertScreen::Device("not-connected".into()),
        ] {
            assert_eq!(resolve(&choice).unwrap().bounds, all[0].bounds);
        }
        assert!(resolve(&AlertScreen::Active).is_some());
    }
}
