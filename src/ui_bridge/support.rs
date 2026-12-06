use crate::{AudioState, MainWindow};
use slint::{ComponentHandle, Model};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
pub fn connect(main: &MainWindow, directory: PathBuf) {
    let saved = Rc::new(RefCell::new(None::<PathBuf>));
    let weak = main.as_weak();
    let result_path = saved.clone();
    main.on_export_support(move || {
        let Some(main) = weak.upgrade() else {
            return;
        };
        if main.get_support_state() == 1 {
            return;
        }
        let state = salati::support::State {
            synthetic_times: main.get_development_mode(),
            displayed_day_available: main.get_rows().row_count() > 0,
            settings_writable: main.get_settings_writable(),
            ledger_healthy: main.get_ledger_healthy(),
            diagnostics_healthy: main.get_diagnostics_healthy(),
            audio_error: main.get_audio_state() == AudioState::Error,
            startup_error: !main.get_startup_error().is_empty(),
            custom_audio_output: !main.get_audio_output_id().is_empty(),
            volume: main.get_audio_volume().clamp(0, 100) as u8,
            minimize_to_tray: main.get_minimize_to_tray(),
        };
        main.set_support_state(1);
        let folder = directory.join("support");
        let weak = main.as_weak();
        let saved = result_path.clone();
        // Rc remains on the UI thread; only the fixed state and folder enter I/O.
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = salati::support::export(&folder, state).map_err(|_| ());
            let _ = send.send(result);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(main) = weak.upgrade() {
                    main.invoke_support_ready();
                }
            });
        });
        let complete = main.as_weak();
        main.on_support_ready(move || {
            if let Ok(result) = receive.try_recv()
                && let Some(main) = complete.upgrade()
            {
                match result {
                    Ok(path) => {
                        *saved.borrow_mut() = Some(path);
                        main.set_support_state(2);
                    }
                    Err(()) => main.set_support_state(3),
                }
            }
        });
    });
    main.on_open_support_folder(move || {
        if let Some(path) = saved.borrow().as_ref().and_then(|p| p.parent()) {
            // Local report folder, never uploads or invokes a shell command string.
            unsafe {
                let _ = windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    windows::core::w!("open"),
                    &windows::core::HSTRING::from(path.to_string_lossy().as_ref()),
                    None,
                    None,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                );
            }
        }
    });
}
