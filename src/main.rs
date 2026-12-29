#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
mod ui_bridge;
use slint::{CloseRequestResponse, ComponentHandle};
use std::{cell::Cell, rc::Rc, time::Duration};

slint::include_modules!();

fn quit() {
    if let Err(error) = slint::quit_event_loop() {
        eprintln!("Cannot quit: {error}");
    }
}

#[cfg(target_os = "windows")]
fn verify_demo_palette(alert: &AppAlertWindow) {
    use salati::prayer_core::EventKind;
    let kind = [
        EventKind::Fajr,
        EventKind::Dhuhr,
        EventKind::Asr,
        EventKind::Maghrib,
        EventKind::Isha,
    ]
    .into_iter()
    .find(|kind| {
        alert
            .get_message()
            .contains(salati::application::prayer_name(*kind, false))
    })
    .expect("English simulated prayer identity");
    let expected = salati::theme::for_event(kind);
    let actual = alert.get_palette_background();
    assert_eq!(
        (u32::from(actual.red()) << 16)
            | (u32::from(actual.green()) << 8)
            | u32::from(actual.blue()),
        expected.background
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The pinned backend cannot recreate a suspended hidden overlay through
    // winit_window().await: that accessor waits but does not request creation.
    // Keep its supported hide/show lifecycle. Set process policy before workers.
    #[cfg(windows)]
    unsafe {
        std::env::remove_var("SLINT_DESTROY_WINDOW_ON_HIDE");
    }
    let args: Vec<_> = std::env::args().collect();
    salati::arguments::validate(
        args.iter().skip(1).map(String::as_str),
        cfg!(any(debug_assertions, feature = "development-preview")),
    )?;
    #[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
    if args.iter().any(|arg| arg == "--pixel-smoke-test") {
        return ui_bridge::pixel_probe::run();
    }
    let calculated_preview = cfg!(any(debug_assertions, feature = "development-preview"))
        && args.iter().any(|arg| arg == "--calculated-preview");
    // Normal runs keep a local crash line next to the other diagnostics.
    // Probes panic on purpose and must never write into the user's folder.
    if !calculated_preview
        && !args
            .iter()
            .any(|arg| arg.ends_with("smoke-test") || arg.ends_with("probe"))
        && let Ok(folder) = salati::storage::user_directory()
    {
        salati::diagnostics::record_crashes(folder.join("diagnostics"));
    }
    #[cfg(all(
        target_os = "windows",
        any(debug_assertions, feature = "development-preview")
    ))]
    if args.iter().any(|arg| arg == "--audio-catalog-smoke-test") {
        return salati::platform::windows::audio::verify_local_catalog();
    }
    #[cfg(all(
        target_os = "windows",
        any(debug_assertions, feature = "development-preview")
    ))]
    if args.iter().any(|arg| arg == "--audio-output-smoke-test") {
        return salati::platform::windows::audio::verify_output_routing();
    }
    #[cfg(all(
        target_os = "windows",
        any(debug_assertions, feature = "development-preview")
    ))]
    if args.iter().any(|arg| arg == "--update-check-smoke-test") {
        match salati::platform::windows::http::manifest()
            .map_err(|e| -> Box<dyn std::error::Error> { e })?
        {
            Some(bytes) => {
                let offer = salati::updates::parse_manifest(&bytes, env!("CARGO_PKG_VERSION"))
                    .map_err(|e| -> Box<dyn std::error::Error> { e })?;
                println!(
                    "Release {} (newer={}, mandatory={}, {} bytes)",
                    offer.manifest.version, offer.newer, offer.mandatory, offer.manifest.size
                );
            }
            None => println!(
                "No public release in {} yet",
                salati::updates::RELEASES_REPOSITORY
            ),
        }
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--idle-profile")
        && !calculated_preview
        && !args.iter().any(|arg| arg == "--runtime-preview")
    {
        return Err(
            "Idle profiling requires isolated runtime-preview or calculated-preview storage".into(),
        );
    }
    #[cfg(target_os = "windows")]
    if args.iter().any(|arg| arg == "--register-development") {
        let shortcut = salati::platform::windows::notifications::register_development_identity()?;
        println!(
            "Registered Salati development shortcut: {}",
            shortcut.display()
        );
        return Ok(());
    }
    // Installer: ask the running Salati of this build to exit, wait briefly, done.
    #[cfg(target_os = "windows")]
    if args.iter().any(|arg| arg == "--quit-running") {
        let key = salati::product::INSTANCE_KEY;
        if salati::platform::windows::host::request_quit(key) {
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(100));
                if !salati::platform::windows::host::is_running(key) {
                    break;
                }
            }
        }
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    let instance_key =
        if salati::arguments::isolated_instance(args.iter().skip(1).map(String::as_str)) {
            format!("probe-{}", std::process::id())
        } else {
            salati::product::INSTANCE_KEY.to_string()
        };
    #[cfg(target_os = "windows")]
    let _instance_guard = {
        use salati::platform::windows::host::{InstanceClaim, claim_instance, notify_existing};
        match claim_instance(&instance_key)? {
            InstanceClaim::Primary(guard) => guard,
            InstanceClaim::Existing => {
                if !args.iter().any(|arg| arg == "--start-hidden") {
                    notify_existing(&instance_key)?;
                }
                return Ok(());
            }
        }
    };
    #[cfg(target_os = "windows")]
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(salati::platform::windows::overlay::attributes)
        .select()?;
    let window = MainWindow::new()?;
    #[cfg(target_os = "windows")]
    ui_bridge::connect_geometry(&window);
    #[cfg(target_os = "windows")]
    ui_bridge::startup::connect(&window);
    #[cfg(target_os = "windows")]
    ui_bridge::updates::connect(&window);
    #[cfg(target_os = "windows")]
    ui_bridge::screens::connect(&window);
    window.set_development_team(salati::product::DEVELOPMENT_TEAM.into());
    window.set_developer_ar(salati::product::DEVELOPER_AR.into());
    window.set_developer_en(salati::product::DEVELOPER_EN.into());
    let copy_weak = window.as_weak();
    window.on_open_support(move |index| {
        // The email row only copies the address and
        // confirms it for a moment; it no longer opens mailto (which opened a
        // browser on PCs without a mail app).
        #[cfg(windows)]
        if index == 2
            && salati::platform::windows::clipboard::set_text(salati::product::SUPPORT_EMAIL)
                .is_ok()
            && let Some(main) = copy_weak.upgrade()
        {
            main.set_email_copied(true);
            let weak = copy_weak.clone();
            slint::Timer::single_shot(Duration::from_millis(2500), move || {
                if let Some(main) = weak.upgrade() {
                    main.set_email_copied(false);
                }
            });
        }
        if let Some(url) = salati::product::support(index) {
            #[cfg(windows)]
            // Fixed product URLs, no command line or user-supplied shell text.
            unsafe {
                let _ = windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    windows::core::w!("open"),
                    &windows::core::HSTRING::from(url),
                    None,
                    None,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                );
            }
        }
    });
    let tray = SalatiTray::new()?;
    let alerts = ui_bridge::app_alerts::connect_lazy(&window);
    #[cfg(target_os = "windows")]
    let audio = Rc::new(std::cell::RefCell::new(
        salati::platform::windows::audio::SoundPlayer::default(),
    ));
    #[cfg(target_os = "windows")]
    ui_bridge::audio::connect(&window, &tray, audio.clone());
    #[cfg(target_os = "windows")]
    let notifications = Rc::new(std::cell::RefCell::new(None));
    #[cfg(target_os = "windows")]
    ui_bridge::notifications::connect(&window, notifications.clone());
    #[cfg(target_os = "windows")]
    let _host = {
        use salati::platform::{DesktopEvent, windows::host::DesktopHost};
        let weak = window.as_weak();
        let system_audio = audio.clone();
        DesktopHost::new(&instance_key, move |event| {
            if matches!(
                event,
                DesktopEvent::Suspending | DesktopEvent::DeviceChanged
            ) {
                system_audio.borrow_mut().stop();
            }
            let weak = weak.clone();
            if let Err(error) = slint::invoke_from_event_loop(move || {
                if let Some(window) = weak.upgrade() {
                    if event == DesktopEvent::Quit {
                        window.invoke_quit_app();
                    } else if event == DesktopEvent::ShowMain {
                        if let Err(error) = ui_bridge::show_main(&window) {
                            eprintln!("Restore failed: {error}");
                        }
                    } else {
                        window.set_system_revision(window.get_system_revision().saturating_add(1));
                        if window.get_settings_open()
                            && matches!(window.get_settings_page(), 4 | 5 | 9)
                        {
                            window.invoke_refresh_outputs();
                        }
                        if window.get_settings_open() && window.get_settings_page() == 10 {
                            window.invoke_refresh_displays();
                        }
                    }
                }
            }) {
                eprintln!("Cannot queue desktop event: {error}");
            }
        })?
    };

    let about_weak = window.as_weak();
    let open_about = move || {
        if let Some(main) = about_weak.upgrade() {
            main.set_settings_open(true);
            main.set_alert_status_open(false);
            main.set_settings_page(8);
            if let Err(error) = ui_bridge::show_main(&main) {
                eprintln!("Cannot open About: {error}");
            }
        }
    };
    window.on_open_about(open_about.clone());
    tray.on_open_about(open_about);
    let weak = window.as_weak();
    window.on_minimize_main(move || {
        if let Some(main) = weak.upgrade() {
            main.set_motion_active(false);
            if main.get_minimize_to_tray() {
                if let Err(error) = main.hide() {
                    eprintln!("Cannot minimize to tray: {error}");
                }
            } else {
                main.window().set_minimized(true);
            }
        }
    });
    let window_weak = window.as_weak();
    tray.on_open_main(move || {
        if let Some(window) = window_weak.upgrade()
            && let Err(error) = ui_bridge::show_main(&window)
        {
            eprintln!("Cannot show Salati: {error}");
        }
    });
    let tray_weak = tray.as_weak();
    window.on_language_changed(move |arabic| {
        if let Some(tray) = tray_weak.upgrade() {
            tray.set_arabic(arabic);
        }
    });
    let window_weak = window.as_weak();
    window.on_hide_main(move || {
        if let Some(window) = window_weak.upgrade()
            && {
                window.set_motion_active(false);
                true
            }
            && let Err(error) = window.hide()
        {
            eprintln!("Cannot hide Salati: {error}");
        }
    });
    // Slint's native tray keeps the event loop alive after the last window hides.
    // If tray registration fails, the normal loop can exit instead of stranding
    // an invisible process without a recovery entry.
    let close_weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(main) = close_weak.upgrade() {
            main.set_motion_active(false);
        }
        quit();
        CloseRequestResponse::KeepWindowShown
    });
    tray.on_quit_app(quit);
    window.on_quit_app(quit);
    #[cfg(target_os = "windows")]
    ui_bridge::tray_menu::connect(&window, &tray);

    #[cfg(target_os = "windows")]
    let runtime_probe = calculated_preview
        || args.iter().any(|arg| {
            arg == "--runtime-smoke-test"
                || arg == "--runtime-preview"
                || arg == "--interface-smoke-test"
                || arg == "--chaos-smoke-test"
        });
    #[cfg(target_os = "windows")]
    let _worker = if runtime_probe
        || !args
            .iter()
            .any(|arg| arg.ends_with("smoke-test") || arg.ends_with("probe"))
    {
        match if calculated_preview {
            Ok(std::path::PathBuf::from(".local/calculated-preview"))
        } else if runtime_probe {
            Ok(std::path::PathBuf::from(format!(
                ".local/runtime-probe-{}",
                std::process::id()
            )))
        } else {
            salati::storage::user_directory()
        } {
            Ok(directory) => Some(ui_bridge::runtime::connect(
                &window,
                &tray,
                audio.clone(),
                directory,
                args.iter().any(|arg| arg == "--idle-profile"),
                !runtime_probe || calculated_preview,
            )),
            Err(error) => {
                window.set_status(format!("Storage unavailable: {error}").into());
                None
            }
        }
    } else {
        None
    };

    if !args.iter().any(|argument| argument == "--start-hidden") {
        ui_bridge::show_main(&window)?;
    }
    tray.show()?;

    let smoke_timer = Rc::new(slint::Timer::default());
    let probe_complete = Rc::new(Cell::new(false));
    #[cfg(target_os = "windows")]
    if args.iter().any(|arg| arg == "--placement-smoke-test") {
        let weak = window.as_weak();
        let complete = probe_complete.clone();
        smoke_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(2),
            move || {
                let main = weak.upgrade().expect("Placement window survives");
                salati::platform::windows::frame::verify_rewrites(main.window());
                salati::platform::windows::placement::verify(main.window());
                complete.set(true);
                quit();
            },
        );
    }
    if args.iter().any(|arg| arg == "--idle-profile") {
        let weak = window.as_weak();
        let idle_alerts = alerts.clone();
        let timer = Rc::downgrade(&smoke_timer);
        let ticks = Cell::new(0_u8);
        smoke_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                ticks.set(ticks.get() + 1);
                if let Some(main) = weak.upgrade() {
                    if ticks.get() == 1 {
                        main.invoke_preference_action(12);
                    }
                    if ticks.get() == 5 {
                        if !calculated_preview {
                            assert!(
                                !idle_alerts.initialized(),
                                "Idle Mock profile must not create an alert renderer"
                            );
                        }
                        main.set_motion_active(false);
                        main.hide().expect("Idle profile must hide its own window");
                        if let Some(timer) = timer.upgrade() {
                            timer.stop();
                        }
                    }
                }
            },
        );
    }
    #[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
    let _chaos = args
        .iter()
        .any(|arg| arg == "--chaos-smoke-test")
        .then(|| ui_bridge::chaos_probe::start(&window, &tray, probe_complete.clone()));
    #[cfg(all(windows, any(debug_assertions, feature = "development-preview")))]
    let _placement = args
        .iter()
        .any(|arg| arg == "--alert-placement-smoke-test")
        .then(|| {
            ui_bridge::placement_probe::start(&window, alerts.clone(), probe_complete.clone())
        });
    #[cfg(target_os = "windows")]
    if args.iter().any(|arg| arg == "--interface-smoke-test") {
        let weak = window.as_weak();
        let tray_weak = tray.as_weak();
        let complete = probe_complete.clone();
        let step = Cell::new(0_u8);
        let ticks = Cell::new(0_u16);
        smoke_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                use slint::Model;
                ticks.set(ticks.get() + 1);
                assert!(ticks.get() < 180, "Interface probe timed out");
                let main = weak.upgrade().expect("Interface window survives");
                if step.get() < 26 && main.get_rows().row_count() != 8 {
                    return;
                }
                let capture = |name: &str| {
                    let path = std::path::PathBuf::from(format!(
                        ".local/interface-probe-{}/{name}.bmp",
                        std::process::id()
                    ));
                    ui_bridge::app_alerts::capture_to(main.window(), &path)
                        .expect("Rendered app snapshot");
                };
                match step.get() {
                    0 => {
                        // First-run wizard: every step in both languages, one per
                        // tick so the step indicator's short animation has settled.
                        main.set_onboarding_step(0);
                        step.set(110);
                    }
                    110..=112 => {
                        let page = i32::from(step.get() - 110);
                        capture(&format!("ar-onboarding-{}", page + 1));
                        if page < 2 {
                            main.set_onboarding_step(page + 1);
                        } else {
                            main.set_onboarding_step(0);
                            main.invoke_preference_action(0);
                        }
                        step.set(step.get() + 1);
                    }
                    113 if !main.get_arabic() => step.set(114),
                    114..=116 => {
                        let page = i32::from(step.get() - 114);
                        capture(&format!("en-onboarding-{}", page + 1));
                        if page < 2 {
                            main.set_onboarding_step(page + 1);
                        } else {
                            main.set_onboarding_step(0);
                            main.invoke_preference_action(0);
                        }
                        step.set(if page < 2 { step.get() + 1 } else { 101 });
                    }
                    101 if main.get_arabic() => {
                        main.invoke_preference_action(12);
                        step.set(1);
                    }
                    1 if main.get_onboarding_complete() => {
                        main.set_settings_open(true);
                        main.set_settings_page(0);
                        step.set(2);
                    }
                    2..=10 => {
                        let page = i32::from(step.get() - 2);
                        capture(&format!("ar-{page}"));
                        if page == 4 {
                            hotkey_examples(&main, &capture);
                            sound_and_place_examples(&main, &capture);
                        }
                        if page == 6 {
                            update_examples(&main, &capture);
                        }
                        if page == 8 {
                            // The row's copy confirmation (clipboard itself is not touched here).
                            main.set_email_copied(true);
                            capture("ar-8-email-copied");
                            main.set_email_copied(false);
                        }
                        if page < 8 {
                            main.set_settings_page(page + 1);
                        } else {
                            main.invoke_preference_action(0);
                        }
                        step.set(step.get() + 1);
                    }
                    11 if !main.get_arabic() => {
                        main.set_settings_page(0);
                        step.set(12);
                    }
                    12..=20 => {
                        let page = i32::from(step.get() - 12);
                        capture(&format!("en-{page}"));
                        if page == 4 {
                            hotkey_examples(&main, &capture);
                            sound_and_place_examples(&main, &capture);
                        }
                        if page == 6 {
                            update_examples(&main, &capture);
                        }
                        if page < 8 {
                            main.set_settings_page(page + 1);
                        }
                        step.set(step.get() + 1);
                    }
                    21 => {
                        main.set_settings_open(false);
                        main.invoke_minimize_main();
                        step.set(22);
                    }
                    22 => {
                        use slint::winit_030::WinitWindowAccessor;
                        assert_eq!(
                            main.window()
                                .with_winit_window(|native| native.is_minimized()),
                            Some(Some(true))
                        );
                        tray_weak
                            .upgrade()
                            .expect("Tray survives")
                            .invoke_open_main();
                        step.set(23);
                    }
                    23 => {
                        main.set_pointer_active(true);
                        main.set_keyboard_mode(true);
                        ui_bridge::show_main(&main).expect("Restore succeeds");
                        assert!(
                            !main.get_pointer_active() && !main.get_keyboard_mode(),
                            "restore clears stale pointer and focus highlights"
                        );
                        salati::platform::windows::placement::verify(main.window());
                        capture("en-home");
                        main.invoke_select_time(0);
                        step.set(200);
                    }
                    200..=207 if main.get_selected_time() == i32::from(step.get() - 200) => {
                        // One capture per time's colour identity.
                        let id = step.get() - 200;
                        capture(&format!("en-time-{id}"));
                        if id < 7 {
                            main.invoke_select_time(i32::from(id + 1));
                            step.set(step.get() + 1);
                        } else {
                            main.invoke_select_time(2);
                            step.set(24);
                        }
                    }
                    24 if main.get_selected_time() == 2 => {
                        assert_eq!(main.get_motif(), 1);
                        capture("en-selected-dhuhr");
                        assert!(!main.get_countdown().starts_with("--"));
                        main.invoke_select_time(5);
                        step.set(25);
                    }
                    25 if main.get_selected_time() == 5 => {
                        assert_eq!(main.get_motif(), 0);
                        capture("en-selected-isha");
                        for index in 0..3 {
                            main.invoke_set_extra_time(index, false);
                        }

                        assert!(main.invoke_valid_iqama_input("٥٠".into()));
                        assert!(!main.invoke_valid_iqama_input("1e2".into()));
                        main.invoke_set_iqama_text(0, "٥٠".into());
                        main.invoke_set_iqama_text(0, "51".into());
                        main.invoke_set_iqama(0, 51); // UI bridge must reject out-of-range input.
                        step.set(26);
                    }
                    26 if main.get_rows().row_count() == 5
                        && main.get_iqamas().row_data(0) == Some(50) =>
                    {
                        assert_eq!(
                            (0..5)
                                .map(|i| main.get_rows().row_data(i).unwrap().id)
                                .collect::<Vec<_>>(),
                            vec![0, 2, 3, 4, 5]
                        );
                        capture("en-five-prayers");
                        main.invoke_preference_action(9);
                        step.set(126);
                    }
                    126 if main.get_browsing() => {
                        // No caption, a "Back to today" pill.
                        assert!(main.get_state_label().is_empty());
                        capture("en-browsing");
                        main.invoke_preference_action(7);
                        step.set(27);
                    }
                    27 if main.get_selected_time() == -1 => {
                        main.invoke_set_minimize_to_tray(true);
                        main.invoke_set_hijri_offset(2);
                        step.set(28);
                    }
                    28 if main.get_minimize_to_tray() && main.get_hijri_offset() == 2 => {
                        main.invoke_minimize_main();
                        step.set(29);
                    }
                    29 => {
                        assert!(
                            !main.window().is_visible(),
                            "Minimize to tray hides the main window"
                        );
                        tray_weak
                            .upgrade()
                            .expect("Tray survives")
                            .invoke_open_main();
                        step.set(30);
                    }
                    30 => {
                        assert!(main.window().is_visible());
                        main.invoke_set_minimize_to_tray(false);
                        step.set(31);
                    }
                    31 if !main.get_minimize_to_tray() => {
                        main.invoke_export_support();
                        step.set(32);
                    }
                    32 if main.get_support_state() == 2 => {
                        let folder = std::path::PathBuf::from(format!(
                            ".local/runtime-probe-{}/support",
                            std::process::id()
                        ));
                        let reports = std::fs::read_dir(folder)
                            .unwrap()
                            .collect::<Result<Vec<_>, _>>()
                            .unwrap();
                        assert_eq!(reports.len(), 1);
                        let report: serde_json::Value =
                            serde_json::from_slice(&std::fs::read(reports[0].path()).unwrap())
                                .unwrap();
                        assert_eq!(report["schema_version"], 1);
                        assert_eq!(report["state"]["synthetic_times"], true);
                        complete.set(true);
                        quit();
                    }
                    _ => {}
                }
            },
        );
    }
    if args.iter().any(|arg| arg == "--runtime-smoke-test") {
        let weak = window.as_weak();
        let alert_weak = alerts.ensure()?.as_weak();
        let complete = probe_complete.clone();
        let step = Cell::new(0_u8);
        let ticks = Cell::new(0_u8);
        let first_alert_message = std::cell::RefCell::new(slint::SharedString::new());
        smoke_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                use slint::Model;
                ticks.set(ticks.get() + 1);
                assert!(
                    ticks.get() < 100,
                    "Runtime integration timed out at step {}, writable={}, status={}",
                    step.get(),
                    weak.upgrade().is_some_and(|w| w.get_settings_writable()),
                    weak.upgrade()
                        .map(|w| w.get_status().to_string())
                        .unwrap_or_default()
                );
                let main = weak.upgrade().expect("Main survives");
                match step.get() {
                    0 if main.get_rows().row_count() == 8 => {
                        assert!(main.get_development_mode());
                        assert!(main.get_settings_writable() && main.get_ledger_healthy());
                        main.set_settings_open(true);
                        main.set_alert_status_open(true);
                        main.invoke_startup_action(false);
                        main.invoke_preference_action(12);
                        assert_ne!(main.get_countdown(), "--:--:--");
                        main.invoke_preference_action(1);
                        step.set(1);
                    }
                    1 if main.get_digits_label() == "٠١٢٣" && !main.get_startup_busy() => {
                        assert!(main.get_onboarding_complete());
                        assert_ne!(main.get_startup_state(), 0);
                        assert_ne!(main.get_startup_state(), 7, "Startup query failed");
                        main.set_alert_status_open(false);
                        main.set_settings_open(false);
                        main.invoke_preference_action(2);
                        main.invoke_set_iqama(0, 7);
                        main.invoke_set_sound(0, 5);
                        main.invoke_set_prayer_volume(0, 35);
                        main.invoke_set_prayer_volume(4, 0);
                        main.invoke_set_hijri_offset(1);
                        step.set(2);
                    }
                    2 if main.get_clock_label() == "24h"
                        && main.get_iqamas().row_data(0) == Some(7)
                        && main.get_hijri_offset() == 1
                        && main.get_sound_choices().row_data(0) == Some(5)
                        && main.get_audio_volume() == 35
                        && main.get_theme_label() == "حسب الصلاة" =>
                    {
                        assert_ne!(main.get_hijri_label(), "--");
                        main.invoke_preference_action(9);
                        step.set(3);
                    }
                    3 if main.get_browsing() => {
                        assert_eq!(main.get_countdown(), "--:--:--");
                        main.invoke_preference_action(7);
                        step.set(4);
                    }
                    4 if !main.get_browsing() => {
                        main.invoke_preference_action(0);
                        step.set(5);
                    }
                    5 if !main.get_arabic() => {
                        main.invoke_preference_action(5);
                        step.set(6);
                    }
                    6 if alert_weak
                        .upgrade()
                        .expect("Alert survives")
                        .window()
                        .is_visible() =>
                    {
                        verify_demo_palette(&alert_weak.upgrade().expect("Alert survives"));
                        first_alert_message
                            .replace(alert_weak.upgrade().expect("Alert survives").get_message());
                        let file = std::path::PathBuf::from(format!(
                            ".local/runtime-probe-{}/settings.json",
                            std::process::id()
                        ));
                        let saved =
                            salati::settings::Settings::load(&file).expect("Saved settings");
                        assert_eq!(saved.iqama_minutes[0], 7);
                        assert_eq!(saved.prayer_volume(0), 35);
                        assert_eq!(saved.prayer_volume(4), 0);
                        assert_eq!(saved.prayer_volume(1), 70);
                        assert_eq!(
                            saved.prayer_sounds[0],
                            salati::services::sounds::SoundChoice::YaserFaylakawi
                        );
                        assert_eq!(
                            saved.prayer_sounds[1],
                            salati::services::sounds::SoundChoice::MesharyAlafase
                        );
                        assert_eq!(saved.hijri_offset, 1);
                        assert_eq!(saved.theme, salati::theme::ThemeMode::Adaptive);
                        assert!(saved.onboarding_complete);
                        main.invoke_preference_action(13);
                        step.set(7);
                    }
                    7 if main.get_muted() && !main.get_mute_until_label().is_empty() => {
                        main.invoke_toggle_mute();
                        step.set(8);
                    }
                    8 if !main.get_muted() && main.get_mute_until_label().is_empty() => {
                        let path = std::path::PathBuf::from(format!(
                            ".local/runtime-probe-{}/settings.json",
                            std::process::id()
                        ));
                        let saved = salati::settings::Settings::load(&path).expect("Saved unmute");
                        assert!(!saved.muted && saved.mute_until.is_none());
                        alert_weak
                            .upgrade()
                            .expect("Alert survives")
                            .invoke_dismiss();
                        main.invoke_preference_action(6);
                        main.invoke_preference_action(5);
                        step.set(9);
                    }
                    9 if alert_weak
                        .upgrade()
                        .expect("Alert survives")
                        .window()
                        .is_visible() =>
                    {
                        verify_demo_palette(&alert_weak.upgrade().expect("Alert survives"));
                        assert_ne!(
                            *first_alert_message.borrow(),
                            alert_weak.upgrade().expect("Alert survives").get_message()
                        );
                        complete.set(true);
                        quit();
                    }
                    _ => {}
                }
            },
        );
    }
    if args.iter().any(|argument| argument == "--smoke-test") {
        let complete = probe_complete.clone();
        smoke_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(2),
            move || {
                complete.set(true);
                quit();
            },
        );
    } else if args
        .iter()
        .any(|argument| argument == "--lifecycle-smoke-test")
    {
        let window_weak = window.as_weak();
        let step = Cell::new(0_u8);
        let tray_weak = tray.as_weak();
        let complete = probe_complete.clone();
        smoke_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(500),
            move || {
                let Some(window) = window_weak.upgrade() else {
                    std::process::exit(2);
                };
                match step.get() {
                    0 => {
                        window.hide().expect("Lifecycle probe hide failed");
                        assert!(!window.window().is_visible());
                    }
                    1 => {
                        tray_weak
                            .upgrade()
                            .expect("Tray must survive hidden window")
                            .invoke_open_main();
                        assert!(window.window().is_visible());
                    }
                    _ => {
                        #[cfg(target_os = "windows")]
                        salati::platform::windows::placement::verify(window.window());
                        complete.set(true);
                        quit();
                    }
                }
                step.set(step.get() + 1);
            },
        );
    }

    #[cfg(target_os = "windows")]
    if args.iter().any(|argument| argument == "--audio-smoke-test") {
        let mut player = audio.borrow_mut();
        player.play_preview()?;
        player.play_preview()?;
        player.set_muted(true);
        assert_eq!(
            player.play_preview(),
            Err(salati::platform::windows::audio::AudioError::Muted)
        );
        player.set_muted(false);
        player.play_preview()?;
        drop(player);
        let player = audio.clone();
        let complete = probe_complete.clone();
        smoke_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(200),
            move || {
                player.borrow_mut().stop();
                complete.set(true);
                quit();
            },
        );
    }
    #[cfg(target_os = "windows")]
    if args.iter().any(|argument| {
        argument == "--notification-smoke-test" || argument == "--notification-probe"
    }) {
        window.invoke_test_notification();
        if window.get_notification_state() != NotificationState::Requested {
            return Err("Windows notification request was not accepted".into());
        }
        if args
            .iter()
            .any(|argument| argument == "--notification-smoke-test")
        {
            let complete = probe_complete.clone();
            let manager = notifications.clone();
            smoke_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_secs(5),
                move || {
                    let received = manager
                        .borrow()
                        .as_ref()
                        .is_some_and(|service| service.probe_in_history().unwrap_or(false));
                    eprintln!("Test toast found in Windows history: {received}");
                    complete.set(received);
                    quit();
                },
            );
        }
    }
    if args
        .iter()
        .any(|argument| argument == "--app-alert-smoke-test")
    {
        window.set_audio_volume(0); // Native overlay QA must remain silent.
        window.set_prayer_volumes(std::rc::Rc::new(slint::VecModel::from(vec![0; 5])).into());
        window.hide()?;
        let window_weak = window.as_weak();
        let lazy_alerts = alerts.clone();
        let smoke_timer = smoke_timer.clone();
        let probe_complete = probe_complete.clone();
        let capture = args.iter().any(|arg| arg == "--capture-overlay");
        slint::Timer::single_shot(Duration::ZERO, move || {
            let window = window_weak.upgrade().expect("Main window must survive");
            window.invoke_test_app_alert();
            window.invoke_stop_audio();
            let complete = probe_complete.clone();
            let step = Cell::new(9_u8);
            let ticks = Cell::new(0_u8);
            let observed_end = Cell::new(None::<std::time::Instant>);
            let long_start = Cell::new(None::<std::time::Instant>);
            // Every catalog entry is an embedded full-length recording.
            let long_audio = true;
            if long_audio {
                window.set_sound_choices(
                    std::rc::Rc::new(slint::VecModel::from(vec![0, 0, 0, 0, 1])).into(),
                );
            }
            smoke_timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
                ticks.set(ticks.get()+1);
                assert!(ticks.get()<240,"Overlay playback probe timed out");
                if step.get()==9 {
                    assert!(!lazy_alerts.initialized(),"Stop must cancel the first lazy request before creation");
                    assert_eq!(window.get_audio_prayer_index(),-1);
                    window.invoke_test_app_alert();window.invoke_test_app_alert();observed_end.set(None);step.set(0);
                    return;
                }
                assert!(lazy_alerts.initialized(),"First real request must create the alert without probe pre-initialization");
                let app_alert=lazy_alerts.ensure().expect("Initialized alert must survive");
                if matches!(step.get(),0|5|6) && window.get_audio_state()==AudioState::Stopped && observed_end.get().is_none() {
                    observed_end.set(Some(std::time::Instant::now()));
                }
                match step.get() {
                    0 => {
                        assert!(app_alert.window().is_visible());
                        #[cfg(target_os="windows")] salati::platform::windows::overlay::verify(app_alert.window(),&lazy_alerts.target().expect("Resolved screen"));
                        assert!(!window.window().is_visible());
                        if capture { ui_bridge::app_alerts::capture(app_alert.window()).expect("Overlay snapshot failed"); }
                        if observed_end.get().is_some() { step.set(1); }
                    }
                    1 => {
                        let elapsed=observed_end.get().unwrap().elapsed();
                        if elapsed<Duration::from_secs(1) { assert!(app_alert.window().is_visible(),"Natural end keeps a tail"); }
                        if !app_alert.window().is_visible() { assert!(elapsed>=Duration::from_secs(1)); step.set(2); }
                    }
                    2 => { window.invoke_test_prayer_alert(1); step.set(3); }
                    3 => {
                        assert_eq!(app_alert.get_motif(),1);
                        assert!(app_alert.get_message().contains("الظهر"));
                        let p=salati::theme::for_event(salati::prayer_core::EventKind::Dhuhr);
                        assert_eq!(app_alert.get_palette_background(),slint::Color::from_rgb_u8((p.background>>16)as u8,(p.background>>8)as u8,p.background as u8));
                        app_alert.invoke_open_main(); step.set(4);
                    }
                    4 if !app_alert.window().is_visible() => {
                        assert!(window.window().is_visible());
                        window.set_motion_active(false);window.hide().expect("Hide failed");
                        observed_end.set(None);long_start.set(Some(std::time::Instant::now()));
                        window.invoke_test_prayer_alert(4);step.set(5);
                    }
                    5 => {
                        assert_eq!(app_alert.get_motif(),0);
                        assert!(app_alert.get_message().contains("العشاء"));
                        if long_audio {
                            assert!(app_alert.window().is_visible(),"Long recording must keep the overlay visible");
                            if long_start.get().unwrap().elapsed()>=Duration::from_millis(9500) {
                                assert_eq!(window.get_audio_state(),AudioState::Requested);
                                println!("Long local audio remained visible beyond the former 8.5-second cutoff"); step.set(6);
                            }
                        } else {step.set(6);}
                    }
                    6 => {
                        if let Some(ended)=observed_end.get() {
                            if ended.elapsed()<Duration::from_secs(1) {assert!(app_alert.window().is_visible(),"Audio-end tail cannot close early");}
                            if !app_alert.window().is_visible() {
                                assert!(ended.elapsed()>=Duration::from_secs(1));
                                println!("Natural MediaEnded and delayed overlay exit verified; long_audio={long_audio}");
                                window.set_sound_prayer_index(0);
                                window.set_sound_choices(std::rc::Rc::new(slint::VecModel::from(vec![0,if long_audio {1}else{0},0,0,0])).into());
                                let p=salati::theme::for_event(salati::prayer_core::EventKind::Dhuhr);
                                let color=|rgb:u32|slint::Color::from_rgb_u8((rgb>>16)as u8,(rgb>>8)as u8,rgb as u8);
                                assert!(window.invoke_scheduled_alert("Dhuhr scheduled probe".into(),color(p.background),color(p.foreground),color(p.muted),color(p.accent),1,1,true));
                                assert_eq!(window.get_sound_prayer_index(),0);
                                observed_end.set(None);step.set(7);
                            }
                        } else {assert!(app_alert.window().is_visible(),"Playing audio has no display deadline");}
                    }
                    7 if app_alert.window().is_visible() => {
                        assert_eq!(window.get_sound_prayer_index(),0,"Scheduled audio cannot change the editor");
                        if long_audio {assert_eq!(window.get_audio_prayer_index(),1);assert_eq!(window.get_audio_state(),AudioState::Requested);}
                        window.invoke_stop_audio();step.set(8);
                    }
                    8 if !app_alert.window().is_visible() => {
                        println!("Scheduled audio used its event prayer without changing the sound editor");complete.set(true);quit();
                    }
                    _=>{}
                }
            });
        });
    } else if args.iter().any(|argument| argument == "--app-alert-probe") {
        window.hide()?;
        let weak = window.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            weak.upgrade()
                .expect("Main window must survive")
                .invoke_test_app_alert();
        });
    }
    slint::run_event_loop()?;
    #[cfg(target_os = "windows")]
    if args
        .iter()
        .any(|argument| argument == "--notification-smoke-test")
        && window.get_notification_state() != NotificationState::Requested
    {
        return Err("Windows later rejected the notification".into());
    }
    #[cfg(target_os = "windows")]
    drop(notifications.borrow_mut().take());
    #[cfg(target_os = "windows")]
    audio.borrow_mut().stop();
    if args.iter().any(|argument| {
        argument == "--smoke-test"
            || argument == "--lifecycle-smoke-test"
            || argument == "--audio-smoke-test"
            || argument == "--notification-smoke-test"
            || argument == "--app-alert-smoke-test"
            || argument == "--runtime-smoke-test"
            || argument == "--placement-smoke-test"
            || argument == "--alert-placement-smoke-test"
            || argument == "--interface-smoke-test"
            || argument == "--chaos-smoke-test"
    }) && !probe_complete.get()
    {
        return Err("Probe exited before completing all lifecycle steps".into());
    }
    // Explicitly drop platform resources before returning from the process.
    alerts.stop();
    tray.hide()?;
    window.hide()?;
    Ok(())
}

/// Interface probe: the shortcut rows with a lone letter and a lone F key, and
/// the recorder while it waits for keys. Display only: nothing is registered
/// with Windows, so the probe never takes a key away from the user.
#[cfg(target_os = "windows")]
fn hotkey_examples(main: &MainWindow, capture: &dyn Fn(&str)) {
    use salati::services::hotkeys::Hotkey;
    let label = |text: &str| Hotkey::parse(text).expect("Example shortcut").to_string();
    let prefix = if main.get_arabic() { "ar" } else { "en" };
    let labels = |values: [String; 2]| {
        std::rc::Rc::new(slint::VecModel::from(
            values.map(slint::SharedString::from).to_vec(),
        ))
        .into()
    };
    main.set_hotkey_labels(labels([label("A"), label("F5")]));
    capture(&format!("{prefix}-hotkeys-single-keys"));
    main.set_hotkey_recording(1);
    capture(&format!("{prefix}-hotkeys-recording"));
    main.set_hotkey_recording(-1);
    main.set_hotkey_labels(labels([String::new(), String::new()]));
}

/// Interface probe: both adhan modes, long output names and the alert place page.
/// Display only, with example devices; the frame restores the real values.
#[cfg(target_os = "windows")]
fn sound_and_place_examples(main: &MainWindow, capture: &dyn Fn(&str)) {
    let arabic = main.get_arabic();
    let prefix = if arabic { "ar" } else { "en" };
    let motion = main.get_motion_active();
    main.set_motion_active(false); // capture final positions, not the glide
    let outputs = main.get_audio_outputs();
    let names = [
        "Speakers (Studio Mixer Duo Chat)",
        "Speakers (Studio Mixer Duo Main Stereo)",
        "Headphones (Wireless Conference Headset Professional Edition Stereo)",
        "Headset",
    ];
    let labels = salati::services::device_names::labels(&names.map(str::to_string));
    let examples: Vec<AudioOutput> = labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| AudioOutput {
            id: format!("example-{i}").into(),
            name: label.title.into(),
            detail: label.detail.into(),
            fallback: i == 0,
        })
        .collect();
    main.set_audio_outputs(std::rc::Rc::new(slint::VecModel::from(examples)).into());
    main.set_audio_output_id("example-1".into());
    ui_bridge::audio::sync_output_name(main);
    let shared = main.get_sound_shared();
    for (mode, name) in [(true, "shared"), (false, "separate")] {
        main.set_sound_shared(mode);
        main.set_settings_page(4);
        capture(&format!("{prefix}-sound-{name}"));
        // The adhan part is below the fold of the 720-high window.
        main.invoke_scroll_settings(430.0);
        capture(&format!("{prefix}-sound-{name}-list"));
        main.invoke_scroll_settings(0.0);
        main.set_settings_page(7);
        capture(&format!("{prefix}-choose-{name}"));
    }
    main.set_sound_shared(shared);
    main.set_settings_page(9);
    capture(&format!("{prefix}-outputs"));
    main.set_audio_output_id("".into());
    main.set_audio_outputs(outputs);
    ui_bridge::audio::sync_output_name(main);
    let position = main.get_alert_position();
    let screens = main.get_alert_displays();
    main.set_settings_page(10);
    capture(&format!("{prefix}-place-one-screen"));
    main.set_alert_displays(
        std::rc::Rc::new(slint::VecModel::from(vec![
            AlertDisplay {
                id: "main".into(),
                name: "Wide Monitor 27".into(),
                detail: if arabic {
                    "الشاشة الأساسية · \u{200e}2560×1440"
                } else {
                    "Main screen · 2560×1440"
                }
                .into(),
            },
            AlertDisplay {
                id: "example".into(),
                name: "Tall Monitor 24".into(),
                detail: if arabic {
                    "يسار الأساسية · \u{200e}1080×1920"
                } else {
                    "Left of the main screen · 1080×1920"
                }
                .into(),
            },
        ]))
        .into(),
    );
    for place in [2, 1, 3, 6] {
        main.set_alert_position(place);
        capture(&format!("{prefix}-place-{place}"));
    }
    main.set_alert_screen("example".into());
    main.set_alert_screen_aspect(0.5625);
    capture(&format!("{prefix}-place-tall-screen"));
    main.set_alert_screen("main".into());
    main.set_alert_screen_aspect(1.78);
    main.set_alert_position(position);
    main.set_alert_displays(screens);
    main.set_motion_active(motion);
    main.set_settings_page(4);
}

/// Store update states drawn without asking the Store:
/// the settings row, then the mandatory gate and its failure line.
#[cfg(target_os = "windows")]
fn update_examples(main: &MainWindow, capture: &dyn Fn(&str)) {
    use salati::updates::state;
    let prefix = if main.get_arabic() { "ar" } else { "en" };
    main.set_latest_version("1.1.0".into());
    main.set_update_notes_ar(
        "• مثال على ملاحظة إصدار
• ملاحظة ثانية"
            .into(),
    );
    main.set_update_notes_en(
        "• Example release note
• A second note"
            .into(),
    );
    main.set_update_state(state::AVAILABLE);
    capture(&format!("{prefix}-update-available"));
    main.set_update_required(true);
    capture(&format!("{prefix}-update-required"));
    main.set_update_state(state::INSTALL_FAILED);
    capture(&format!("{prefix}-update-required-failed"));
    main.set_update_required(false);
    main.set_update_state(0);
    main.set_latest_version("".into());
    main.set_update_notes_ar("".into());
    main.set_update_notes_en("".into());
}
