//! Fit this app's initial window to its monitor work area, including large text scale.
use slint::winit_030::{WinitWindowAccessor, winit};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::WindowsAndMessaging::GetWindowRect,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn monitor(native: &winit::window::Window) -> Result<(HWND, RECT), Box<dyn std::error::Error>> {
    let RawWindowHandle::Win32(handle) = native.window_handle()?.as_raw() else {
        return Err("Win32 window required".into());
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: live app-owned HWND; read only monitor geometry.
    unsafe {
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
    }
    Ok((hwnd, info.rcWork))
}

pub fn work_area_key(window: &slint::Window) -> Option<(i32, i32, i32, i32)> {
    window
        .with_winit_window(|native| {
            monitor(native)
                .ok()
                .map(|(_, r)| (r.left, r.top, r.right, r.bottom))
        })
        .flatten()
}

pub fn fit(window: &slint::Window) -> Result<(), Box<dyn std::error::Error>> {
    super::frame::install(window)?;
    window
        .with_winit_window(|native| -> Result<(), Box<dyn std::error::Error>> {
            let (_, work) = monitor(native)?;
            let inner = native.inner_size();
            let outer = native.outer_size();
            let frame_width = outer.width.saturating_sub(inner.width);
            let frame_height = outer.height.saturating_sub(inner.height);
            let margin = 12_u32;
            let available_width = ((work.right - work.left).max(1) as u32)
                .saturating_sub(frame_width + 2 * margin)
                .max(1);
            let available_height = ((work.bottom - work.top).max(1) as u32)
                .saturating_sub(frame_height + 2 * margin)
                .max(1);
            let dpi = f64::from(window.scale_factor());
            let base_width = 420.0 * dpi;
            let base_height = 720.0 * dpi;
            let scale = (f64::from(available_width) / base_width)
                .min(f64::from(available_height) / base_height)
                .min(1.0);
            let desired = winit::dpi::PhysicalSize::new(
                (base_width * scale).floor().max(1.0) as u32,
                (base_height * scale).floor().max(1.0) as u32,
            );
            if native.is_decorated() {
                native.set_decorations(false);
            }
            if native.fullscreen().is_some() {
                native.set_fullscreen(None);
            }
            if native.is_maximized() {
                native.set_maximized(false);
            }
            if native.is_resizable() {
                native.set_resizable(false);
            }
            let buttons =
                winit::window::WindowButtons::MINIMIZE | winit::window::WindowButtons::CLOSE;
            if native.enabled_buttons() != buttons {
                native.set_enabled_buttons(buttons);
            }
            let actual = if desired != inner {
                native.request_inner_size(desired).unwrap_or(desired)
            } else {
                inner
            };
            let position = native.outer_position()?;
            let max_x = work.right - (actual.width + frame_width + margin) as i32;
            let max_y = work.bottom - (actual.height + frame_height + margin) as i32;
            let desired_position = winit::dpi::PhysicalPosition::new(
                position.x.clamp(
                    work.left + margin as i32,
                    max_x.max(work.left + margin as i32),
                ),
                position.y.clamp(
                    work.top + margin as i32,
                    max_y.max(work.top + margin as i32),
                ),
            );
            if desired_position != position {
                native.set_outer_position(desired_position);
            }
            Ok(())
        })
        .ok_or("Native main window unavailable")??;
    super::rounding::apply(window)?;
    Ok(())
}

/// Explicit native geometry acceptance only; no desktop screenshot or other window access.
pub fn verify(window: &slint::Window) {
    window
        .with_winit_window(|native| {
            let (hwnd, work) = monitor(native).expect("Monitor geometry");
            assert!(!native.is_resizable());
            assert!(!native.is_maximized() && native.fullscreen().is_none());
            assert!(
                !native
                    .enabled_buttons()
                    .contains(winit::window::WindowButtons::MAXIMIZE)
            );
            let size = native.inner_size();
            let ratio = f64::from(size.width) / f64::from(size.height.max(1));
            assert!(
                (ratio - 420.0 / 720.0).abs() < 0.01,
                "Uniform design proportions"
            );
            use windows::Win32::UI::WindowsAndMessaging::{
                GWL_STYLE, GetWindowLongW, WS_CAPTION, WS_MAXIMIZEBOX, WS_THICKFRAME,
            };
            // SAFETY: read-only style query on this app-owned live HWND.
            let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
            // Validate actual native bits; the backend flag alone missed classic-frame regressions.
            assert!(!native.is_decorated());
            assert_eq!(
                style & (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0),
                0
            );
            let mut rect = RECT::default();
            // SAFETY: read-only geometry of this app's live window.
            unsafe {
                GetWindowRect(hwnd, &mut rect).expect("App window geometry");
            }
            assert!(
                rect.left >= work.left
                    && rect.top >= work.top
                    && rect.right <= work.right
                    && rect.bottom <= work.bottom,
                "Initial app window must fit its monitor work area"
            );
        })
        .expect("Main window must exist");
    super::rounding::verify(window, crate::services::alert_placement::Edge::None);
}
