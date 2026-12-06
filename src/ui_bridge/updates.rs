use crate::MainWindow;
use salati::updates::state;
use slint::ComponentHandle;
use std::rc::Rc;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

/// Marker kept while a mandatory update is pending, so Salati stays stopped
/// after a restart or while offline until the update is installed. GitHub
/// builds write the minimum supported version into it, so an installed update
/// lifts the gate even offline.
fn gate_marker() -> Option<std::path::PathBuf> {
    salati::storage::user_directory()
        .ok()
        .map(|folder| folder.join("update-required"))
}

fn remember_minimum(minimum: Option<&str>) {
    if let Some(marker) = gate_marker() {
        if let Some(text) = minimum {
            let _ = marker
                .parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&marker, text.as_bytes()));
        } else {
            let _ = std::fs::remove_file(marker);
        }
    }
}

pub fn connect(main: &MainWindow) {
    main.set_app_version(env!("CARGO_PKG_VERSION").into());
    github(main);
}

thread_local! {
    /// The newer release last offered; read and written on the UI thread only.
    static OFFERED: RefCell<Option<salati::updates::Manifest>> = const { RefCell::new(None) };
}

/// `latest.json` from the public releases repository.
fn github(main: &MainWindow) {
    salati::platform::windows::self_update::clean();
    let current = env!("CARGO_PKG_VERSION");
    if let Some(marker) = gate_marker() {
        match std::fs::read_to_string(&marker) {
            Ok(minimum) if salati::updates::gate_applies(&minimum, current) => {
                main.set_update_state(state::AVAILABLE);
                main.set_update_required(true);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(marker);
            }
            Err(_) => {}
        }
    }
    let weak = main.as_weak();
    let last = Cell::new(None::<Instant>);
    main.on_check_updates(move || {
        let Some(main) = weak.upgrade() else { return };
        if matches!(main.get_update_state(), state::CHECKING | state::INSTALLING) {
            return;
        }
        if last
            .get()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
        {
            main.set_update_state(state::TOO_SOON);
            return;
        }
        last.set(Some(Instant::now()));
        github_check(&main, true);
    });
    let weak = main.as_weak();
    main.on_install_update(move || {
        if let Some(main) = weak.upgrade() {
            github_install(&main);
        }
    });
    // Release builds check 20 s after start, then every six hours. Development
    // builds check only when asked, so review builds never offer production.
    if cfg!(any(debug_assertions, feature = "development-preview")) {
        return;
    }
    let timer = Rc::new(slint::Timer::default());
    let weak = main.as_weak();
    let repeat = Rc::downgrade(&timer);
    timer.start(
        slint::TimerMode::Repeated,
        salati::updates::FIRST_CHECK,
        move || {
            // Off in Settings: only the manual check runs.
            if let Some(main) = weak.upgrade()
                && main.get_auto_update_check()
            {
                github_check(&main, false);
            }
            if let Some(timer) = repeat.upgrade()
                && timer.interval() != salati::updates::CHECK_EVERY
            {
                timer.set_interval(salati::updates::CHECK_EVERY);
            }
        },
    );
    std::mem::forget(timer); // lives for the whole process
}

fn github_check(main: &MainWindow, manual: bool) {
    if matches!(main.get_update_state(), state::CHECKING | state::INSTALLING) {
        return;
    }
    if manual {
        main.set_update_state(state::CHECKING);
    }
    let weak = main.as_weak();
    std::thread::spawn(move || {
        let result = salati::platform::windows::http::manifest()
            .and_then(|bytes| {
                bytes
                    .map(|b| salati::updates::parse_manifest(&b, env!("CARGO_PKG_VERSION")))
                    .transpose()
            })
            .map_err(|_| ());
        let _ = slint::invoke_from_event_loop(move || {
            let Some(main) = weak.upgrade() else { return };
            match result {
                Ok(Some(offer)) if offer.newer => {
                    let m = &offer.manifest;
                    main.set_latest_version(m.version.as_str().into());
                    main.set_update_notes_ar(salati::updates::bullet_list(&m.notes_ar).into());
                    main.set_update_notes_en(salati::updates::bullet_list(&m.notes_en).into());
                    main.set_update_state(state::AVAILABLE);
                    main.set_update_required(offer.mandatory);
                    remember_minimum(
                        offer
                            .mandatory
                            .then_some(m.minimum_supported_version.as_str()),
                    );
                    if offer.mandatory {
                        // Stop anything already playing; nothing new starts while gated.
                        main.invoke_stop_audio();
                        super::show_main(&main).ok();
                    }
                    OFFERED.with(|o| *o.borrow_mut() = Some(offer.manifest));
                }
                Ok(Some(_)) => {
                    OFFERED.with(|o| *o.borrow_mut() = None);
                    main.set_update_state(state::UP_TO_DATE);
                    main.set_update_required(false);
                    remember_minimum(None);
                }
                Ok(None) => {
                    if manual {
                        main.set_update_state(state::NO_RELEASE);
                    }
                }
                // Offline or blocked: a remembered gate stays; a background
                // failure stays quiet, a manual one says so.
                Err(()) => {
                    if manual {
                        main.set_update_state(state::FAILED);
                    }
                }
            }
        });
    });
}

/// Downloads, verifies and starts the installer, then exits so it can
/// replace the files; the installer starts Salati again.
fn github_install(main: &MainWindow) {
    if main.get_update_state() == state::INSTALLING {
        return;
    }
    let Some(manifest) = OFFERED.with(|o| o.borrow().clone()) else {
        // Gated from an earlier run: check first, then the button works.
        github_check(main, true);
        return;
    };
    main.set_update_state(state::INSTALLING);
    let weak = main.as_weak();
    std::thread::spawn(move || {
        use salati::platform::windows::self_update;
        let ok = self_update::prepare(&manifest)
            .and_then(|installer| self_update::launch(&installer))
            .is_ok();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(main) = weak.upgrade() {
                if ok {
                    main.invoke_stop_audio();
                    main.invoke_quit_app();
                } else {
                    main.set_update_state(state::INSTALL_FAILED);
                }
            }
        });
    });
}
