//! Drawn tray menu plumbing.
//!
//! Slint's tray owns the notification icon; it shows its native menu on a
//! right click. We subclass that tray's hidden message window (in this
//! process only) and open Salati's drawn menu instead. If the hook cannot be
//! installed, the native menu keeps working as the fallback.
use slint::winit_030::{
    WinitWindowAccessor,
    winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        System::Threading::GetCurrentProcessId,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                FindWindowExW, GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetWindowLongPtrW,
                GetWindowThreadProcessId, HWND_MESSAGE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE,
                SIZE_MINIMIZED, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
                WA_INACTIVE, WM_ACTIVATE, WM_ACTIVATEAPP, WM_APP, WM_CONTEXTMENU, WM_NCACTIVATE,
                WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_RBUTTONUP, WM_SIZE, WM_STYLECHANGING,
                WM_SYSCOMMAND, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE,
                WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
            },
        },
    },
    core::w,
};

/// Slint's tray callback message (`WM_APP + 1` in i-slint-core 1.18.1).
const SLINT_TRAY_MESSAGE: u32 = WM_APP + 1;
const TRAY_SUBCLASS: usize = 0x5341_4c54; // "SALT"
const MENU_SUBCLASS: usize = 0x5341_4c4d; // "SALM"

thread_local! {
    static CREATING: Cell<bool> = const { Cell::new(false) };
    static RIGHT_CLICK: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    static DEACTIVATED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    static TRAY_WINDOW: Cell<isize> = const { Cell::new(0) };
}

/// Create the menu window with tool-window attributes (see overlay::attributes).
pub fn creating<T>(create: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CREATING.set(false);
        }
    }
    CREATING.set(true);
    let _reset = Reset;
    create()
}
pub fn is_creating() -> bool {
    CREATING.get()
}

unsafe extern "system" fn tray_hook(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == SLINT_TRAY_MESSAGE {
        let event = (lparam.0 as u32) & 0xFFFF;
        if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
            let handled =
                RIGHT_CLICK.with_borrow(|open| open.as_ref().map(|open| open()).is_some());
            if handled {
                return LRESULT(0);
            }
        }
    }
    if message == WM_NCDESTROY {
        // SAFETY: removing our own subclass from the window being destroyed.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(tray_hook), TRAY_SUBCLASS) };
    }
    // SAFETY: forwarding to the next procedure in this window's chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Route tray right clicks to `open`. Call after the Slint tray exists.
pub fn hook_right_click(open: impl Fn() + 'static) -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: enumerates message-only windows; only windows of this process and
    // this UI thread (where Slint created its tray) are subclassed.
    unsafe {
        let process = GetCurrentProcessId();
        let thread = windows::Win32::System::Threading::GetCurrentThreadId();
        let mut after = None;
        loop {
            let Ok(hwnd) =
                FindWindowExW(Some(HWND_MESSAGE), after, w!("SlintSystemTrayWindow"), None)
            else {
                return Err("Salati's tray window was not found".into());
            };
            let mut owner = 0;
            if GetWindowThreadProcessId(hwnd, Some(&mut owner)) == thread && owner == process {
                if !SetWindowSubclass(hwnd, Some(tray_hook), TRAY_SUBCLASS, 0).as_bool() {
                    return Err("Cannot hook the tray window".into());
                }
                RIGHT_CLICK.set(Some(Box::new(open)));
                TRAY_WINDOW.set(hwnd.0 as isize);
                return Ok(());
            }
            after = Some(hwnd);
        }
    }
}

fn hwnd_of(window: &slint::Window) -> Option<HWND> {
    window
        .with_winit_window(|native| match native.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        })
        .flatten()
}

/// Physical top-left for a menu of `logical` size opened at `cursor`, kept
/// inside the work area. Works with the taskbar on any edge: the menu opens
/// up/left of the pointer and is pushed back inside the visible area.
pub fn menu_origin(cursor: (i32, i32), size: (i32, i32), work: RECT, arabic: bool) -> (i32, i32) {
    let (width, height) = size;
    // Open towards the inside of the screen: left of the pointer by default,
    // right of it when that keeps the menu on screen better (taskbar on the left).
    let mut x = if arabic || cursor.0 + width > work.right {
        cursor.0 - width
    } else {
        cursor.0
    };
    let mut y = cursor.1 - height;
    if y < work.top {
        y = cursor.1; // taskbar at the top: open downwards
    }
    x = x.clamp(work.left, (work.right - width).max(work.left));
    y = y.clamp(work.top, (work.bottom - height).max(work.top));
    (x, y)
}

/// Scale factor and position for a menu of the given logical size at the
/// current pointer. Returns (scale, physical x, physical y).
pub fn place_at_pointer(logical: (f32, f32), arabic: bool) -> Option<(f32, i32, i32)> {
    // SAFETY: read-only queries for the pointer and the monitor under it.
    unsafe {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor).ok()?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x as f32 / 96.0;
        let size = (
            (logical.0 * scale).round() as i32,
            (logical.1 * scale).round() as i32,
        );
        let (x, y) = menu_origin((cursor.x, cursor.y), size, info.rcWork, arabic);
        Some((scale, x, y))
    }
}

/// Window styles of the drawn menu: no caption, system menu, sizing frame or
/// minimize/maximize box, so Windows never draws or minimizes a title bar.
fn menu_style(style: isize) -> isize {
    style
        & !((WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME).0 as isize)
}
/// A tool window: no taskbar button, never shown as a minimized caption.
fn menu_extended_style(style: isize) -> isize {
    (style | WS_EX_TOOLWINDOW.0 as isize) & !((WS_EX_APPWINDOW | WS_EX_WINDOWEDGE).0 as isize)
}

unsafe extern "system" fn menu_hook(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let dismiss = || {
        DEACTIVATED.with_borrow(|close| {
            if let Some(close) = close {
                close();
            }
        })
    };
    match message {
        // A click anywhere else (or Alt+Tab) closes the menu.
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => dismiss(),
        WM_ACTIVATEAPP if wparam.0 == 0 => dismiss(),
        // A menu is never minimized or maximized (Win+D, "Show desktop",
        // Aero Shake): it closes instead of becoming a classic caption bar.
        WM_SYSCOMMAND
            if matches!(
                (wparam.0 & 0xFFF0) as u32,
                SC_MINIMIZE | SC_MAXIMIZE | SC_RESTORE
            ) =>
        {
            dismiss();
            return LRESULT(0);
        }
        WM_SIZE if wparam.0 as u32 == SIZE_MINIMIZED => dismiss(),
        WM_STYLECHANGING => {
            // SAFETY: for WM_STYLECHANGING lparam points to the pending STYLESTRUCT.
            let change = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
            let new = change.styleNew as isize;
            change.styleNew = if wparam.0 as i32 == GWL_STYLE.0 {
                menu_style(new)
            } else {
                menu_extended_style(new)
            } as u32;
        }
        // No non-client area at all: nothing for Windows to paint as a caption.
        WM_NCCALCSIZE if wparam.0 != 0 => return LRESULT(0),
        WM_NCPAINT => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        _ => {}
    }
    if message == WM_NCDESTROY {
        // SAFETY: removing our own subclass from the window being destroyed.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(menu_hook), MENU_SUBCLASS) };
    }
    // SAFETY: forwarding to the next procedure in this window's chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Bring the menu to the foreground. If Windows refuses (another app holds the
/// foreground lock), join that app's input queue for the call, the documented
/// way for a window the user just summoned. A menu that never became active
/// would neither close on an outside click nor take the keyboard.
unsafe fn take_foreground(hwnd: HWND) {
    use windows::Win32::{
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::WindowsAndMessaging::{BringWindowToTop, GetForegroundWindow},
    };
    // SAFETY: caller passes the app's own live window on this UI thread; the
    // input queues are detached again before returning.
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        let foreground = GetForegroundWindow();
        let other = GetWindowThreadProcessId(foreground, None);
        let own = GetCurrentThreadId();
        let attached = other != 0 && other != own && AttachThreadInput(own, other, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(own, other, false);
        }
    }
}

/// After `show()`: bring the menu to the front so keyboard input and outside
/// clicks work, and call `close` when it loses activation.
pub fn activate(
    window: &slint::Window,
    close: impl Fn() + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = hwnd_of(window).ok_or("Menu window unavailable")?;
    DEACTIVATED.set(Some(Box::new(close)));
    // SAFETY: the app's own live menu window on this UI thread. The tray click
    // gives this process the right to take the foreground.
    unsafe {
        if !SetWindowSubclass(hwnd, Some(menu_hook), MENU_SUBCLASS, 0).as_bool() {
            return Err("Cannot watch the menu window".into());
        }
        // winit keeps WS_CAPTION and WS_SYSMENU on undecorated windows and
        // hides the caption itself; whenever that fails Windows draws the
        // classic "Salati · Menu" title bar with its buttons.
        // A tool window without them is never minimized or given a title bar,
        // and the hook below keeps these styles from coming back.
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            menu_style(GetWindowLongPtrW(hwnd, GWL_STYLE)),
        );
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            menu_extended_style(GetWindowLongPtrW(hwnd, GWL_EXSTYLE)),
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        take_foreground(hwnd);
    }
    super::rounding::apply(window, false)?;
    Ok(())
}

/// True once tray right clicks are routed to the drawn menu.
pub fn is_hooked() -> bool {
    RIGHT_CLICK.with_borrow(Option::is_some)
}

/// Development probes: deliver the same message Windows sends for a right
/// click on Salati's tray icon.
pub fn simulate_right_click() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let hwnd = TRAY_WINDOW.get();
    // SAFETY: posting a plain notification to this process's own tray window.
    hwnd != 0
        && unsafe {
            PostMessageW(
                Some(HWND(hwnd as *mut _)),
                SLINT_TRAY_MESSAGE,
                WPARAM(0),
                LPARAM(WM_RBUTTONUP as isize),
            )
        }
        .is_ok()
}

/// Development probes: every native "Salati · Menu" window of this process,
/// as (visible, minimized). A closed menu must leave none behind.
pub fn menu_windows() -> Vec<(bool, bool)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsIconic, IsWindowVisible,
    };
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> windows::core::BOOL {
        // SAFETY: `found` is the Vec passed below; this runs synchronously.
        unsafe {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == GetCurrentProcessId() {
                let mut text = [0_u16; 64];
                let length = GetWindowTextW(hwnd, &mut text) as usize;
                if String::from_utf16_lossy(&text[..length]) == "Salati · Menu" {
                    let found = &mut *(found.0 as *mut Vec<(bool, bool)>);
                    found.push((IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool()));
                }
            }
        }
        true.into()
    }
    let mut found: Vec<(bool, bool)> = Vec::new();
    // SAFETY: enumeration with a callback that only reads window properties.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)) };
    found
}

/// Development probes: the open menu has no caption, system menu or
/// minimize box, is a tool window, and its window is exactly its client area.
pub fn menu_frame_is_clean(window: &slint::Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    hwnd_of(window).is_some_and(|hwnd| {
        // SAFETY: read-only queries on the app's own window.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let extended = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let (mut outer, mut inner) = (RECT::default(), RECT::default());
            let sized =
                GetWindowRect(hwnd, &mut outer).is_ok() && GetClientRect(hwnd, &mut inner).is_ok();
            style == menu_style(style)
                && extended == menu_extended_style(extended)
                && sized
                && outer.right - outer.left == inner.right
                && outer.bottom - outer.top == inner.bottom
        }
    })
}

/// Development probes: the menu as it really appears on screen, frame and
/// all (a desktop copy of its window rectangle), as a top-down 32-bit BMP.
pub fn capture_screen(window: &slint::Window, path: &std::path::Path) -> std::io::Result<()> {
    use windows::Win32::{
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap,
            CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
            ReleaseDC, SRCCOPY, SelectObject,
        },
        UI::WindowsAndMessaging::GetWindowRect,
    };
    let hwnd = hwnd_of(window).ok_or_else(|| std::io::Error::other("No menu window"))?;
    let mut rect = RECT::default();
    // SAFETY: GDI copy of a desktop rectangle into our own bitmap; every
    // object created here is released before returning.
    let pixels = unsafe {
        GetWindowRect(hwnd, &mut rect).map_err(std::io::Error::other)?;
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap.into());
        let _ = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            rect.left,
            rect.top,
            SRCCOPY,
        );
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0_u8; (width * height * 4) as usize];
        SelectObject(memory, previous);
        GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        (width, height, pixels)
    };
    let (width, height, pixels) = pixels;
    let mut header = vec![0_u8; 54];
    header[..2].copy_from_slice(b"BM");
    header[2..6].copy_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
    header[10..14].copy_from_slice(&54_u32.to_le_bytes());
    header[14..18].copy_from_slice(&40_u32.to_le_bytes());
    header[18..22].copy_from_slice(&width.to_le_bytes());
    header[22..26].copy_from_slice(&(-height).to_le_bytes());
    header[26..28].copy_from_slice(&1_u16.to_le_bytes());
    header[28..30].copy_from_slice(&32_u16.to_le_bytes());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, [header, pixels].concat())
}

/// Development probes: what Windows does to every window on Win+D / "Show
/// desktop" or a taskbar minimize.
pub fn simulate_minimize(window: &slint::Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SC_MINIMIZE, SendMessageW, WM_SYSCOMMAND};
    hwnd_of(window).is_some_and(|hwnd| {
        // SAFETY: a standard system command to the app's own window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SYSCOMMAND,
                Some(WPARAM(SC_MINIMIZE as usize)),
                None,
            )
        };
        true
    })
}

/// Forget the close callback once the menu is gone.
pub fn release() {
    DEACTIVATED.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn menu_stays_inside_the_work_area_for_every_taskbar_edge() {
        let size = (300, 260);
        // Bottom taskbar, pointer at the tray in the corner: opens up and left.
        assert_eq!(menu_origin((1900, 1060), size, SCREEN, false), (1600, 780));
        // Top taskbar: opens downwards.
        let top = RECT {
            top: 40,
            bottom: 1080,
            ..SCREEN
        };
        assert_eq!(menu_origin((1900, 20), size, top, false), (1600, 40));
        // Left taskbar: opens to the right of the pointer.
        let left = RECT { left: 60, ..SCREEN };
        assert_eq!(menu_origin((30, 1000), size, left, false), (60, 740));
        // Right taskbar: opens to the left.
        let right = RECT {
            right: 1860,
            ..SCREEN
        };
        assert_eq!(menu_origin((1890, 1000), size, right, false), (1560, 740));
        // Second monitor to the left (negative coordinates).
        let second = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert_eq!(menu_origin((-10, 1060), size, second, false), (-310, 780));
        // Arabic opens to the left of the pointer when there is room.
        assert_eq!(menu_origin((900, 1060), size, SCREEN, true), (600, 780));
    }
}
