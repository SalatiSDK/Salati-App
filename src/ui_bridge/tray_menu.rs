//! Drawn tray menu. One window at a time, created when
//! the tray icon is right-clicked and destroyed as soon as it closes, so it
//! costs nothing while unused.
use crate::{MainWindow, SalatiTray, TrayMenuWindow};
use salati::platform::windows::tray_menu;
use slint::{ComponentHandle, PhysicalPosition};
use std::{cell::RefCell, time::Duration};

thread_local! {
    static OPEN: RefCell<Option<TrayMenuWindow>> = const { RefCell::new(None) };
}

/// Hide and drop the menu on the next event-loop turn (never inside its own
/// callbacks or window procedure).
pub fn close() {
    slint::Timer::single_shot(Duration::ZERO, || {
        tray_menu::release();
        if let Some(menu) = OPEN.take() {
            let _ = menu.hide();
        }
    });
}

#[cfg(any(debug_assertions, feature = "development-preview"))]
pub fn is_open() -> bool {
    OPEN.with_borrow(Option::is_some)
}

/// Development probes: run `f` with the open menu window.
#[cfg(any(debug_assertions, feature = "development-preview"))]
pub fn with_open<T>(f: impl FnOnce(&TrayMenuWindow) -> T) -> Option<T> {
    OPEN.with_borrow(|menu| menu.as_ref().map(f))
}

pub fn open(main: &MainWindow, tray: &SalatiTray) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(menu) = OPEN.take() {
        tray_menu::release();
        let _ = menu.hide();
    }
    let menu = tray_menu::creating(TrayMenuWindow::new)?;
    menu.set_arabic(tray.get_arabic());
    menu.set_muted(tray.get_muted());
    menu.set_playing(tray.get_playing());
    menu.set_palette_background(main.get_palette_background());
    menu.set_palette_foreground(main.get_palette_foreground());
    menu.set_palette_accent(main.get_palette_accent());
    let then = |action: fn(&SalatiTray)| {
        let tray = tray.as_weak();
        move || {
            close();
            if let Some(tray) = tray.upgrade() {
                action(&tray);
            }
        }
    };
    menu.on_open_main(then(|t| t.invoke_open_main()));
    menu.on_stop_audio(then(|t| t.invoke_stop_audio()));
    menu.on_toggle_mute(then(|t| t.invoke_toggle_mute()));
    menu.on_quit_app(then(|t| t.invoke_quit_app()));
    menu.on_dismiss(close);
    let logical = (232.0, menu.get_menu_height()); // width fixed in tray-menu.slint
    if let Some((_, x, y)) = tray_menu::place_at_pointer(logical, menu.get_arabic()) {
        menu.window().set_position(PhysicalPosition::new(x, y));
    }
    menu.show()?;
    // The native window appears on the next event-loop turn; focus and watch it then.
    let weak = menu.as_weak();
    slint::spawn_local(async move {
        use slint::winit_030::WinitWindowAccessor;
        let Some(menu) = weak.upgrade() else { return };
        let ready = menu.window().winit_window().await.map(drop);
        if let Err(error) = ready
            .map_err(|e| e.to_string())
            .and_then(|()| tray_menu::activate(menu.window(), close).map_err(|e| e.to_string()))
        {
            eprintln!("Cannot focus the Salati menu: {error}");
        }
    })?;
    OPEN.set(Some(menu));
    Ok(())
}

pub fn connect(main: &MainWindow, tray: &SalatiTray) {
    // Slint creates the tray's window once the event loop runs; try for a few seconds.
    let main = main.as_weak();
    let tray = tray.as_weak();
    let attempts = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let timer = std::rc::Rc::new(slint::Timer::default());
    let retry = timer.clone();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(250),
        move || {
            let (main, tray) = (main.clone(), tray.clone());
            let hooked = tray_menu::hook_right_click(move || {
                if let (Some(main), Some(tray)) = (main.upgrade(), tray.upgrade())
                    && let Err(error) = open(&main, &tray)
                {
                    eprintln!("Cannot open the Salati menu: {error}");
                    close();
                }
            });
            attempts.set(attempts.get() + 1);
            match hooked {
                Ok(()) => retry.stop(),
                Err(error) if attempts.get() >= 40 => {
                    // The native menu in ui/tray.slint stays as the fallback.
                    eprintln!("Drawn tray menu unavailable: {error}");
                    retry.stop();
                }
                Err(_) => {}
            }
        },
    );
    std::mem::forget(timer); // lives until it stops itself
}
