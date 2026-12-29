//! Rounded app-owned window regions without transparent render surfaces.
use crate::services::alert_placement::Edge;
use slint::winit_030::{
    WinitWindowAccessor,
    winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
    UI::WindowsAndMessaging::GetWindowRect,
};

/// Round every corner of a complete window.
pub fn apply(window: &slint::Window) -> Result<(), Box<dyn std::error::Error>> {
    reveal(window, Edge::None, 1.0)
}

/// Show the part of an alert that has entered from `edge` at `progress`.
pub fn reveal(
    window: &slint::Window,
    edge: Edge,
    progress: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    window
        .with_winit_window(|native| -> Result<(), Box<dyn std::error::Error>> {
            let RawWindowHandle::Win32(handle) = native.window_handle()?.as_raw() else {
                return Err("Win32 window required".into());
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: live UI-thread app window; SetWindowRgn takes ownership only on success.
            unsafe {
                let mut rect = RECT::default();
                GetWindowRect(hwnd, &mut rect)?;
                let width = (rect.right - rect.left).max(1);
                let height = (rect.bottom - rect.top).max(1);
                let radius = ((f64::from(width) / 420.0) * 14.0).round().max(1.0) as i32;
                let shape = edge.shape(width, height, radius, progress);
                let region = CreateRoundRectRgn(
                    shape.left,
                    shape.top,
                    shape.right,
                    shape.bottom,
                    radius * 2,
                    radius * 2,
                );
                if region.0.is_null() {
                    return Err("Cannot allocate rounded region".into());
                }
                if SetWindowRgn(hwnd, Some(region), true) == 0 {
                    let _ = DeleteObject(region.into());
                    return Err("Cannot apply rounded region".into());
                }
            }
            Ok(())
        })
        .ok_or("Native window unavailable")??;
    Ok(())
}

/// Read the Windows animation preference; failure conservatively disables motion.
pub fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;
    let mut enabled = BOOL(0);
    // SAFETY: API writes one BOOL into a live local value; no system settings are changed.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && enabled.as_bool()
    }
}

/// Read-only acceptance of the actual native shape, not just a Slint radius value.
pub fn verify(window: &slint::Window, edge: Edge) {
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, GetWindowRgn, PtInRegion};
    window
        .with_winit_window(|native| {
            let RawWindowHandle::Win32(handle) = native.window_handle().unwrap().as_raw() else {
                panic!("Win32 window required")
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: read-only app geometry; this temporary region stays caller-owned.
            unsafe {
                let mut rect = RECT::default();
                GetWindowRect(hwnd, &mut rect).unwrap();
                let region = CreateRectRgn(0, 0, 0, 0);
                assert!(!region.0.is_null());
                let result = GetWindowRgn(hwnd, region);
                let (right, bottom) = (rect.right - rect.left - 1, rect.bottom - rect.top - 1);
                // Whether Windows draws each corner: only square corners are drawn.
                let corners = [(0, 0), (right, 0), (0, bottom), (right, bottom)]
                    .map(|(x, y)| PtInRegion(region, x, y).as_bool());
                let centre = PtInRegion(region, right / 2, bottom / 2).as_bool();
                let _ = DeleteObject(region.into());
                assert_ne!(result.0, 0, "Native shape exists");
                assert!(centre, "Rounding does not cut the centre");
                let (l, r, t, b) = (
                    edge == Edge::Left,
                    edge == Edge::Right,
                    edge == Edge::Top,
                    edge == Edge::Bottom,
                );
                assert_eq!(
                    corners,
                    [l || t, r || t, l || b, r || b],
                    "{edge:?}: the attached side is square and every other corner is rounded"
                );
            }
        })
        .expect("Live native window");
}
