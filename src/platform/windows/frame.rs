//! Enforce this app's custom frame across native style changes on the UI thread.
use slint::winit_030::{
    WinitWindowAccessor,
    winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const SUBCLASS_ID: usize = 0x53414c41;
const FRAME: u32 = WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0;
const EDGE: u32 = WS_EX_WINDOWEDGE.0 | WS_EX_CLIENTEDGE.0 | WS_EX_DLGMODALFRAME.0;

unsafe extern "system" fn frame_guard(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // Both NCCALCSIZE forms retain the complete rectangle as client content.
    // No pointer dereference is needed: Windows already supplied the proposed bounds.
    if message == WM_NCCALCSIZE || message == WM_NCPAINT {
        return LRESULT(0);
    }
    if message == WM_NCACTIVATE {
        // Keep backend activation/focus handling, but suppress DefWindowProc's
        // legacy caption repaint even when composition/capture changes state.
        return unsafe { DefSubclassProc(hwnd, message, wparam, LPARAM(-1)) };
    }
    if message == WM_PRINT {
        // App content capture must not request stock non-client decoration.
        return unsafe {
            DefSubclassProc(
                hwnd,
                message,
                wparam,
                LPARAM(lparam.0 & !(PRF_NONCLIENT as isize)),
            )
        };
    }
    if message == WM_STYLECHANGING
        && lparam.0 != 0
        && (wparam.0 as i32 == GWL_STYLE.0 || wparam.0 as i32 == GWL_EXSTYLE.0)
    {
        // SAFETY: Windows supplies a writable STYLESTRUCT for the duration of this
        // message on the same UI thread. No retained pointer or recursive style write.
        let proposed = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
        match wparam.0 as i32 {
            value if value == GWL_STYLE.0 => proposed.styleNew &= !FRAME,
            value if value == GWL_EXSTYLE.0 => {
                proposed.styleNew = extended_style(proposed.styleNew, data != 0)
            }
            _ => {}
        }
        return LRESULT(0);
    }
    if message == WM_NCDESTROY {
        // SAFETY: remove only our callback while the app's HWND is still alive.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(frame_guard), id);
        }
    }
    // SAFETY: all unhandled messages continue through the existing subclass chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn extended_style(style: u32, alert: bool) -> u32 {
    let bare = style & !EDGE;
    if alert {
        (bare | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0
    } else {
        bare
    }
}
pub fn install(window: &slint::Window) -> Result<(), Box<dyn std::error::Error>> {
    install_kind(window, false)
}
pub fn install_alert(window: &slint::Window) -> Result<(), Box<dyn std::error::Error>> {
    install_kind(window, true)
}
fn install_kind(window: &slint::Window, alert: bool) -> Result<(), Box<dyn std::error::Error>> {
    window
        .with_winit_window(|native| -> Result<(), Box<dyn std::error::Error>> {
            let RawWindowHandle::Win32(handle) = native.window_handle()?.as_raw() else {
                return Err("Win32 window required".into());
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: the app owns this UI-thread HWND. Same callback/id updates an
            // existing installation, and WM_NCDESTROY removes it without heap state.
            unsafe {
                if !SetWindowSubclass(hwnd, Some(frame_guard), SUBCLASS_ID, usize::from(alert))
                    .as_bool()
                {
                    return Err("Cannot install custom-frame guard".into());
                }
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                let extended = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let desired_extended = extended_style(extended, alert);
                if style & FRAME != 0 || extended != desired_extended {
                    SetWindowLongW(hwnd, GWL_STYLE, (style & !FRAME) as i32);
                    SetWindowLongW(hwnd, GWL_EXSTYLE, desired_extended as i32);
                    SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                    )?;
                }
                if GetWindowLongW(hwnd, GWL_STYLE) as u32 & FRAME != 0 {
                    return Err("Native frame remained enabled".into());
                }
            }
            Ok(())
        })
        .ok_or("Native window unavailable")??;
    Ok(())
}

/// Exercise real style rewrites; no external windows or system settings touched.
pub fn verify_rewrites(window: &slint::Window) {
    verify_kind(window, false);
}
pub fn verify_alert_rewrites(window: &slint::Window) {
    verify_kind(window, true);
}
fn verify_kind(window: &slint::Window, alert: bool) {
    window
        .with_winit_window(|native| {
            let RawWindowHandle::Win32(handle) = native.window_handle().unwrap().as_raw() else {
                panic!("Win32 window required")
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            for _ in 0..24 {
                // SAFETY: mutate only this explicit probe's own HWND on its UI thread.
                unsafe {
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    let extended = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                    SetWindowLongW(hwnd, GWL_STYLE, (style | FRAME) as i32);
                    let proposed = if alert {
                        (extended | EDGE | WS_EX_APPWINDOW.0)
                            & !(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0)
                    } else {
                        extended | EDGE
                    };
                    SetWindowLongW(hwnd, GWL_EXSTYLE, proposed as i32);
                    SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                    )
                    .unwrap();
                    assert_eq!(
                        GetWindowLongW(hwnd, GWL_STYLE) as u32 & FRAME,
                        0,
                        "Actual Windows caption/resize/maximize bits must stay clear"
                    );
                    if alert {
                        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                        assert_eq!(
                            style & (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0),
                            WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0
                        );
                        assert_eq!(style & WS_EX_APPWINDOW.0, 0);
                    }
                    assert_eq!(
                        GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & EDGE,
                        0,
                        "Native edge must stay clear"
                    );
                }
            }
        })
        .expect("Live probe window");
}
