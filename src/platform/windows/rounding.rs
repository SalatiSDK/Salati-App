//! Rounded app-owned window regions without transparent render surfaces.
use slint::winit_030::{
    WinitWindowAccessor,
    winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
    UI::WindowsAndMessaging::GetWindowRect,
};

pub fn apply(window: &slint::Window, left_only: bool) -> Result<(), Box<dyn std::error::Error>> {
    apply_region(window, left_only, 1.0)
}

pub fn reveal(window: &slint::Window, progress: f32) -> Result<(), Box<dyn std::error::Error>> {
    apply_region(window, true, progress.clamp(0.0, 1.0))
}

fn apply_region(
    window: &slint::Window,
    left_only: bool,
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
                let region = CreateRoundRectRgn(
                    (width as f32 * (1.0 - progress)).round() as i32,
                    0,
                    width + if left_only { radius } else { 1 },
                    height + 1,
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
pub fn verify(window: &slint::Window, left_only: bool) {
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
                let left_corner = PtInRegion(region, 0, 0).as_bool();
                let right_corner = PtInRegion(region, rect.right - rect.left - 1, 0).as_bool();
                let centre = PtInRegion(
                    region,
                    (rect.right - rect.left) / 2,
                    (rect.bottom - rect.top) / 2,
                )
                .as_bool();
                let _ = DeleteObject(region.into());
                assert_ne!(result.0, 0, "Native shape exists");
                assert!(
                    !left_corner && centre,
                    "Left corner is rounded without cutting centre"
                );
                assert_eq!(
                    right_corner, left_only,
                    "Overlay right edge stays flush; main corners are rounded"
                );
            }
        })
        .expect("Live native window");
}
