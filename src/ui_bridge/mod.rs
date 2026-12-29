pub mod app_alerts;
#[cfg(target_os = "windows")]
pub mod audio;
#[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
pub mod chaos_probe;
#[cfg(target_os = "windows")]
pub mod hotkeys;
#[cfg(target_os = "windows")]
pub mod notifications;
#[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
pub mod pixel_probe;
#[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
pub mod placement_probe;
#[cfg(target_os = "windows")]
pub mod runtime;
#[cfg(target_os = "windows")]
pub mod screens;
#[cfg(target_os = "windows")]
pub mod startup;
#[cfg(target_os = "windows")]
pub mod tray_menu;

#[cfg(target_os = "windows")]
fn prepare_main_frame(main: &crate::MainWindow) {
    use slint::{ComponentHandle, winit_030::WinitWindowAccessor};
    if main.window().with_winit_window(|_| ()).is_none() {
        // Suspend-on-hide creates a new HWND; fit its current monitor again.
        main.set_window_fitted(false);
        return;
    }
    if let Err(error) = salati::platform::windows::frame::install(main.window()) {
        main.set_window_fitted(false);
        eprintln!("Cannot prepare custom frame: {error}");
    }
}
/// Restore the main window, fitting only its first actual presentation.
pub fn show_main(main: &crate::MainWindow) -> Result<(), slint::PlatformError> {
    use slint::ComponentHandle;
    main.set_pointer_active(false);
    main.set_keyboard_mode(false);
    main.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    #[cfg(target_os = "windows")]
    prepare_main_frame(main);
    main.show()?;
    #[cfg(target_os = "windows")]
    prepare_main_frame(main);
    main.window().set_minimized(false);
    #[cfg(target_os = "windows")]
    main.set_motion_active(salati::platform::windows::rounding::animations_enabled());
    #[cfg(target_os = "windows")]
    if !main.get_window_fitted() {
        main.set_window_fitted(true);
        let weak = main.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let Some(main) = weak.upgrade() else { return };
            if !main.window().is_visible() {
                main.set_window_fitted(false);
                return;
            }
            use slint::winit_030::WinitWindowAccessor;
            slint::spawn_local(async move {
                let result = match main.window().winit_window().await {
                    Ok(native) => {
                        drop(native);
                        salati::platform::windows::placement::fit(main.window())
                    }
                    Err(error) => Err(error.into()),
                };
                if let Err(error) = result {
                    main.set_window_fitted(false);
                    eprintln!("Window fit failed: {error}");
                }
            })
            .expect("Window fitting uses the UI thread");
        });
    }
    Ok(())
}

/// Event-driven DPI/monitor fitting; no polling and no retained native window Arc.
#[cfg(target_os = "windows")]
pub fn connect_geometry(main: &crate::MainWindow) {
    use slint::{
        ComponentHandle,
        winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
    };
    let weak = main.as_weak();
    let pending = std::rc::Rc::new(std::cell::Cell::new(false));
    let last_monitor = std::cell::Cell::new(None);
    main.window().on_winit_window_event(move |window, event| {
        if let Some(main) = weak.upgrade() {
            let minimized = matches!(event, WindowEvent::Resized(..))
                && window
                    .with_winit_window(|native| native.is_minimized().unwrap_or(false))
                    .unwrap_or(false);
            let clear = matches!(
                event,
                WindowEvent::Focused(false)
                    | WindowEvent::Occluded(true)
                    | WindowEvent::CursorLeft { .. }
            ) || minimized;
            if clear {
                main.set_pointer_active(false);
                main.set_keyboard_mode(false);
                let weak = main.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(main) = weak.upgrade() {
                        main.window()
                            .dispatch_event(slint::platform::WindowEvent::PointerExited);
                    }
                });
            } else if matches!(
                event,
                WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
            ) {
                main.set_pointer_active(true);
                main.set_keyboard_mode(false);
            } else if matches!(event, WindowEvent::KeyboardInput { .. }) {
                main.set_keyboard_mode(true);
                main.set_pointer_active(false);
            }
            match event {
                WindowEvent::Focused(focused) => main.set_motion_active(
                    *focused
                        && window.is_visible()
                        && salati::platform::windows::rounding::animations_enabled(),
                ),
                WindowEvent::Occluded(occluded) => main.set_motion_active(
                    !*occluded
                        && window.is_visible()
                        && salati::platform::windows::rounding::animations_enabled(),
                ),
                WindowEvent::Resized(..) => {
                    let minimized = window
                        .with_winit_window(|native| native.is_minimized().unwrap_or(false))
                        .unwrap_or(true);
                    main.set_motion_active(
                        !minimized
                            && window.is_visible()
                            && salati::platform::windows::rounding::animations_enabled(),
                    );
                }
                _ => {}
            }
        }
        let relevant = match event {
            WindowEvent::Resized(..) => true,
            WindowEvent::ScaleFactorChanged { .. } => true,
            WindowEvent::Moved(..) => {
                let monitor = salati::platform::windows::placement::work_area_key(window);
                let changed = last_monitor.replace(monitor) != monitor;
                changed && monitor.is_some()
            }
            _ => false,
        };
        if relevant
            && window.is_visible()
            && window
                .with_winit_window(|native| !native.is_minimized().unwrap_or(false))
                .unwrap_or(false)
            && !pending.replace(true)
        {
            let pending = pending.clone();
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                pending.set(false);
                if let Some(main) = weak.upgrade()
                    && main.window().is_visible()
                    && let Err(error) = salati::platform::windows::placement::fit(main.window())
                {
                    eprintln!("Monitor fit failed: {error}");
                }
            });
        }
        EventResult::Propagate
    });
}

#[cfg(target_os = "windows")]
pub mod updates;

#[cfg(target_os = "windows")]
pub mod support;
