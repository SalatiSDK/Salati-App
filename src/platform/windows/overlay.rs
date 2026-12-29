//! App-owned desktop overlay: no taskbar entry, no activation, placed as the user chose.
use crate::services::alert_placement::{AlertPosition, AlertScreen, Area, Edge, INSET_LOGICAL};
use slint::winit_030::{WinitWindowAccessor, winit};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect, HWND_TOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowLongW, SetWindowPos, WS_CAPTION,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_THICKFRAME,
    },
};

pub const TITLE: &str = "Salati · Alert";

/// Where one alert goes. Resolved once when it is requested, so an alert never
/// jumps to another screen while it is visible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub position: AlertPosition,
    work: Area,
    scale: f32,
}
impl Target {
    pub fn resolve(
        screen: &AlertScreen,
        position: AlertPosition,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let screen = super::displays::resolve(screen).ok_or("No screen is available")?;
        Ok(Self {
            position,
            work: screen.work,
            scale: screen.scale,
        })
    }
    pub fn edge(&self) -> Edge {
        self.position.edge()
    }
    fn origin(&self, rect: RECT) -> (i32, i32) {
        self.position.origin(
            self.work,
            (rect.right - rect.left, rect.bottom - rect.top),
            (INSET_LOGICAL * self.scale).round() as i32,
        )
    }
}
thread_local! { static CREATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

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

pub fn attributes(attributes: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    // Slint calls this hook while creating its adapter, before applying title bindings.
    if super::tray_menu::is_creating() {
        // Drawn tray menu: a focusable tool window without taskbar entry or frame.
        return attributes
            .with_resizable(false)
            .with_fullscreen(None)
            .with_skip_taskbar(true)
            .with_decorations(false)
            // No minimize/maximize/system menu: Win+D or "Show desktop" can
            // never turn it into a classic minimized caption.
            .with_enabled_buttons(winit::window::WindowButtons::empty())
            .with_visible(false);
    }
    if CREATING.get() || attributes.title == TITLE {
        attributes
            .with_active(false)
            .with_resizable(false)
            .with_fullscreen(None)
            .with_skip_taskbar(true)
            .with_decorations(false)
    } else {
        attributes
            .with_resizable(false)
            .with_enabled_buttons(
                winit::window::WindowButtons::MINIMIZE | winit::window::WindowButtons::CLOSE,
            )
            .with_fullscreen(None)
    }
}

pub fn place(
    window: &slint::Window,
    target: &Target,
    progress: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    super::frame::install_alert(window)?;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .with_winit_window(|native| -> Result<(), Box<dyn std::error::Error>> {
            let RawWindowHandle::Win32(handle) = native.window_handle()?.as_raw() else {
                return Err("Overlay requires a Win32 window".into());
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: HWND is borrowed from this live UI-thread winit window. Only
            // this app's alert styles/position are changed; foreground is read only.
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let frame = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                SetWindowLongW(
                    hwnd,
                    GWL_STYLE,
                    (frame & !(WS_CAPTION.0 | WS_THICKFRAME.0)) as i32,
                );
                SetWindowLongW(
                    hwnd,
                    GWL_EXSTYLE,
                    ((style | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0) as i32,
                );
                // Entering a screen with another scale resizes the window during the
                // first move, so the second pass places the final size.
                for _ in 0..2 {
                    let mut rect = RECT::default();
                    GetWindowRect(hwnd, &mut rect)?;
                    let (x, y) = target.origin(rect);
                    SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        x,
                        y,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_FRAMECHANGED,
                    )?;
                }
            }
            Ok(())
        })
        .ok_or("Native overlay window is unavailable")??;
    super::rounding::reveal(window, target.edge(), progress)?;
    Ok(())
}

/// Native acceptance check used only by the explicit overlay smoke probe.
pub fn verify(window: &slint::Window, target: &Target) {
    super::frame::verify_alert_rewrites(window);
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, IsWindowVisible, WS_CAPTION};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .with_winit_window(|native| {
            let RawWindowHandle::Win32(handle) = native.window_handle().unwrap().as_raw() else {
                panic!("Expected Win32 overlay")
            };
            let hwnd = HWND(handle.hwnd.get() as *mut _);
            // SAFETY: read-only checks against this live UI-thread window.
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(style & WS_EX_NOACTIVATE.0, 0);
                assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
                assert_eq!(style & WS_EX_APPWINDOW.0, 0);
                assert_eq!(GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0, 0);
                assert!(
                    IsWindowVisible(hwnd).as_bool(),
                    "Native overlay must be visible"
                );
                assert_ne!(GetForegroundWindow(), hwnd);
                let mut rect = RECT::default();
                GetWindowRect(hwnd, &mut rect).unwrap();
                assert_eq!((rect.left, rect.top), target.origin(rect), "{target:?}");
                let work = target.work;
                assert!(
                    rect.left >= work.left
                        && rect.right <= work.right
                        && rect.top >= work.top
                        && rect.bottom <= work.bottom,
                    "The alert stays inside its screen: {target:?}"
                );
            }
        })
        .expect("Native window must exist during overlay probe");
    super::rounding::verify(window, target.edge());
}
