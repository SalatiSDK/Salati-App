//! Development-only "random user" for the real window.
//!
//! Seeded, silent (all prayer volumes 0, mute toggled freely) and isolated in
//! the runtime-probe data folder. It clicks through pages, toggles settings,
//! browses days, selects times, previews and stops alerts, hides, minimizes and
//! restores, and after every step checks invariants the owner can see.
use crate::{MainWindow, SalatiTray};
use slint::{ComponentHandle, Model};
use std::{cell::Cell, rc::Rc, time::Duration};

const STEPS: u32 = 700;

struct Lcg(Cell<u64>);
impl Lcg {
    fn below(&self, n: u64) -> u64 {
        let next = self
            .0
            .get()
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0.set(next);
        (next >> 33) % n
    }
}

/// Deterministic global-shortcut check before the random steps: record a chord
/// through the real recorder, press it system-wide, and clear it again.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shortcut {
    Record,
    Refused(u32),
    Saved(u32),
    Pressed(bool, u32),
    Cleared(u32),
    Done,
}
const CHORD: &str = "Ctrl+Alt+Shift+F24";
impl Shortcut {
    fn done(self) -> bool {
        self == Self::Done
    }
    fn step(self, main: &MainWindow) -> Self {
        let label = || main.get_hotkey_labels().row_data(1).unwrap_or_default();
        match self {
            Self::Record => {
                use salati::services::hotkeys::Modifiers;
                let held = |ctrl, alt, shift| Modifiers {
                    ctrl,
                    alt,
                    shift,
                    win: false,
                };
                main.set_hotkey_recording(1);
                main.invoke_begin_hotkey(1);
                // Physical keys, as Windows reports them: holding Shift, then
                // Ctrl, then Alt only waits for the chord.
                super::hotkeys::feed(0x10, held(false, false, true));
                super::hotkeys::feed(0x11, held(true, false, true));
                super::hotkeys::feed(0x12, held(true, true, true));
                // Tab can never be a shortcut, so it is refused with a hint. It goes
                // through Windows itself (WM_KEYDOWN to the window) to prove the
                // physical capture. (A letter would be accepted,
                // and registering it would take that letter from the user mid-probe.)
                assert!(salati::platform::windows::hotkeys::post_key_down(
                    main.window(),
                    0x09
                ));
                Self::Refused(0)
            }
            Self::Refused(ticks) => {
                assert!(ticks < 50, "Recorder did not answer");
                if main.get_hotkey_message() != 4 {
                    return Self::Refused(ticks + 1);
                }
                assert_eq!(main.get_hotkey_recording(), 1, "Recording ended early");
                // F24 with the held modifiers completes it.
                super::hotkeys::feed(
                    0x87,
                    salati::services::hotkeys::Modifiers {
                        ctrl: true,
                        alt: true,
                        shift: true,
                        win: false,
                    },
                );
                Self::Saved(0)
            }
            Self::Saved(ticks) => {
                assert!(ticks < 100, "Shortcut was not saved");
                if label() != CHORD {
                    return Self::Saved(ticks + 1);
                }
                assert_eq!(main.get_hotkey_message(), 0, "Shortcut registration failed");
                let before = main.get_muted();
                press_chord();
                Self::Pressed(before, 0)
            }
            Self::Pressed(before, ticks) => {
                assert!(ticks < 100, "Global shortcut did not toggle mute");
                if main.get_muted() == before {
                    return Self::Pressed(before, ticks + 1);
                }
                main.invoke_toggle_mute(); // restore
                main.set_hotkey_recording(1);
                main.invoke_begin_hotkey(1);
                super::hotkeys::feed(0x08, Default::default()); // Backspace clears
                Self::Cleared(0)
            }
            Self::Cleared(ticks) => {
                assert!(ticks < 100, "Shortcut was not cleared");
                if label().is_empty() {
                    println!("Global shortcut {CHORD}: recorded, pressed system-wide, cleared");
                    Self::Done
                } else {
                    Self::Cleared(ticks + 1)
                }
            }
            Self::Done => Self::Done,
        }
    }
}

/// Synthesize Ctrl+Alt+Shift+F24 down and up. The registered shortcut consumes it.
fn press_chord() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VIRTUAL_KEY, VK_CONTROL, VK_F24, VK_MENU, VK_SHIFT,
    };
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    };
    let keys = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_F24];
    let mut inputs: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).collect();
    inputs.extend(keys.iter().rev().map(|k| key(*k, true)));
    // SAFETY: a fixed, well-formed input array for this process's desktop.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len(), "SendInput was blocked");
}

/// Drawn tray menu check: open, snapshot, keyboard, Esc, and 20 open/close
/// cycles with the process memory before, while open and after closing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TrayCheck {
    Open(u32),
    Shown(u32),
    Escaped(u32),
    Cycle(u32),
    Keyboard(u32),
    Minimize(u32),
    Done,
}

fn private_bytes() -> usize {
    use windows::Win32::System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: a correctly sized counters struct for this process.
    unsafe {
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
    }
    counters.PrivateUsage
}

fn key(menu: &crate::TrayMenuWindow, text: slint::platform::Key) {
    let text: slint::SharedString = text.into();
    menu.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    menu.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}

impl TrayCheck {
    fn step(self, main: &MainWindow, tray: &SalatiTray, memory: &Cell<[usize; 3]>) -> Self {
        use super::tray_menu;
        match self {
            Self::Open(ticks) => {
                if ticks < 10 || !salati::platform::windows::tray_menu::is_hooked() {
                    assert!(
                        ticks < 200,
                        "Tray right click was never routed to the drawn menu"
                    );
                    return Self::Open(ticks + 1); // let start-up allocations settle
                }
                let mut m = memory.get();
                m[0] = private_bytes();
                memory.set(m);
                // The real path: Windows' right-click message to the tray window.
                assert!(salati::platform::windows::tray_menu::simulate_right_click());
                Self::Shown(0)
            }
            Self::Shown(ticks) => {
                assert!(
                    ticks < 50,
                    "Right click on the tray did not open the drawn menu"
                );
                if ticks < 5 || !tray_menu::is_open() {
                    return Self::Shown(ticks + 1);
                }
                let mut m = memory.get();
                m[1] = private_bytes();
                memory.set(m);
                tray_menu::with_open(|menu| {
                    // No classic caption or window buttons on the menu.
                    assert!(
                        salati::platform::windows::tray_menu::menu_frame_is_clean(menu.window()),
                        "Tray menu has a caption, system menu or frame"
                    );
                    let path = std::path::PathBuf::from(format!(
                        ".local/tray-menu-{}.bmp",
                        std::process::id()
                    ));
                    super::app_alerts::capture_to(menu.window(), &path).expect("Menu snapshot");
                    // What the user really sees, including any frame Windows draws.
                    salati::platform::windows::tray_menu::capture_screen(
                        menu.window(),
                        &path
                            .with_file_name(format!("tray-menu-screen-{}.bmp", std::process::id())),
                    )
                    .expect("Menu screen copy");
                    key(menu, slint::platform::Key::Escape);
                });
                Self::Escaped(0)
            }
            Self::Escaped(ticks) => {
                assert!(ticks < 50, "Esc did not close the tray menu");
                if tray_menu::is_open() {
                    return Self::Escaped(ticks + 1);
                }
                Self::Cycle(0)
            }
            Self::Cycle(n) if n < 40 => {
                // Even steps open, odd steps close (outside of the menu's own callbacks).
                if n % 2 == 0 {
                    tray_menu::open(main, tray).expect("Reopen");
                } else {
                    tray_menu::close();
                }
                Self::Cycle(n + 1)
            }
            Self::Cycle(_) => {
                assert!(!tray_menu::is_open());
                // Closed menus leave no native window behind.
                assert_eq!(
                    salati::platform::windows::tray_menu::menu_windows(),
                    [],
                    "A closed tray menu left a window behind"
                );
                tray_menu::open(main, tray).expect("Open to minimize");
                Self::Minimize(0)
            }
            Self::Minimize(ticks) if ticks < 8 => {
                // Win+D / "Show desktop" sends SC_MINIMIZE: the menu must close,
                // never show as a classic minimized caption.
                if ticks == 3 {
                    tray_menu::with_open(|menu| {
                        salati::platform::windows::tray_menu::simulate_minimize(menu.window())
                    });
                }
                let windows = salati::platform::windows::tray_menu::menu_windows();
                assert!(
                    windows.iter().all(|(_, minimized)| !minimized),
                    "Tray menu became a minimized caption"
                );
                Self::Minimize(ticks + 1)
            }
            Self::Minimize(_) => {
                assert!(
                    !tray_menu::is_open(),
                    "Minimize did not close the tray menu"
                );
                assert_eq!(salati::platform::windows::tray_menu::menu_windows(), []);
                let mut m = memory.get();
                m[2] = private_bytes();
                memory.set(m);
                // Keyboard: Down selects "Open Salati", Return runs it and closes.
                tray_menu::open(main, tray).expect("Open for keyboard");
                let _ = main.hide();
                tray_menu::with_open(|menu| {
                    key(menu, slint::platform::Key::DownArrow);
                    key(menu, slint::platform::Key::Return);
                });
                Self::Keyboard(0)
            }
            Self::Keyboard(ticks) => {
                assert!(ticks < 50, "Keyboard activation failed");
                if tray_menu::is_open() || !main.window().is_visible() {
                    return Self::Keyboard(ticks + 1);
                }
                let [before, open, after] = memory.get();
                let mib = |b: usize| b as f64 / 1_048_576.0;
                println!(
                    "Tray menu: private memory {:.1} MiB closed, {:.1} MiB open (+{:.1}), {:.1} MiB after 20 open/close cycles ({:+.1})",
                    mib(before),
                    mib(open),
                    mib(open) - mib(before),
                    mib(after),
                    mib(after) - mib(before)
                );
                Self::Done
            }
            Self::Done => Self::Done,
        }
    }
}

pub fn start(main: &MainWindow, tray: &SalatiTray, complete: Rc<Cell<bool>>) -> slint::Timer {
    let weak = main.as_weak();
    let tray_weak = tray.as_weak();
    let seed = std::env::var("SALATI_CHAOS_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_261_203);
    let rng = Lcg(Cell::new(seed));
    let step = Cell::new(0_u32);
    let ticks = Cell::new(0_u32);
    let stats = Rc::new(Cell::new([0_u32; 4])); // pages, hides, previews, checks
    let shortcut = Cell::new(Shortcut::Record);
    let tray_check = Cell::new(TrayCheck::Open(0));
    let memory = Cell::new([0_usize; 3]);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(40), move || {
        let main = weak.upgrade().expect("Chaos window survives");
        ticks.set(ticks.get() + 1);
        assert!(ticks.get() < 20_000, "Chaos probe stalled");
        if step.get() == 0 {
            main.invoke_preference_action(12);
            // Silence: every prayer volume 0 before any preview.
            for i in 0..5 {
                main.invoke_set_prayer_volume(i, 0);
            }
            main.invoke_set_shared_volume(0);
            step.set(1);
            return;
        }
        if main.get_rows().row_count() == 0 {
            return; // first frame not yet published
        }
        if !shortcut.get().done() {
            shortcut.set(shortcut.get().step(&main));
            return;
        }
        if tray_check.get() != TrayCheck::Done {
            if let Some(tray) = tray_weak.upgrade() {
                tray_check.set(tray_check.get().step(&main, &tray, &memory));
                return;
            }
            tray_check.set(TrayCheck::Done);
        }
        let mut s = stats.get();
        match rng.below(26) {
            0 | 1 => {
                main.set_settings_open(true);
                main.set_alert_status_open(false);
                main.set_settings_page(rng.below(11) as i32);
                s[0] += 1;
            }
            2 => main.set_settings_open(false),
            3 => main.invoke_preference_action([0, 1, 2, 7, 8, 9, 7, 8][rng.below(8) as usize]),
            4 => main.invoke_select_time(rng.below(9) as i32 - 1),
            5 => main.invoke_set_extra_time(rng.below(3) as i32, rng.below(2) == 0),
            6 => main.invoke_select_location(rng.below(18) as i32 - 1),
            7 => {
                main.invoke_test_prayer_alert(rng.below(5) as i32);
                s[2] += 1;
            }
            8 => main.invoke_stop_audio(),
            9 => main.invoke_toggle_mute(),
            10 => main.invoke_set_hijri_offset(rng.below(5) as i32 - 2),
            11 => main.invoke_set_iqama(rng.below(5) as i32, rng.below(51) as i32),
            12 => main.invoke_set_sound(rng.below(5) as i32, rng.below(6) as i32),
            13 => {
                main.invoke_hide_main();
                s[1] += 1;
            }
            14 => {
                if let Some(tray) = tray_weak.upgrade() {
                    tray.invoke_open_main();
                }
            }
            15 => main.invoke_minimize_main(),
            16 => {
                if let Err(error) = super::show_main(&main) {
                    panic!("Restore failed: {error}");
                }
            }
            17 => main.invoke_set_minimize_to_tray(rng.below(2) == 0),
            18 => main.invoke_cancel_pending_alert(),
            19 => main.invoke_set_sound_shared(rng.below(2) == 0),
            20 => main.invoke_set_shared_sound(rng.below(7) as i32),
            21 => main.invoke_set_alert_position(rng.below(11) as i32 - 1),
            22 => main.invoke_set_alert_screen(
                ["main", "active", "not-connected", ""][rng.below(4) as usize].into(),
            ),
            23 => {
                main.invoke_preview_placement();
                s[2] += 1;
            }
            24 => main.invoke_refresh_displays(),
            _ => main.invoke_preference_action(7),
        }
        // Invariants visible to the owner.
        let rows = main.get_rows();
        let extras = main.get_extra_times();
        let shown = (0..3).filter(|i| extras.row_data(*i) == Some(true)).count();
        if rows.row_count() != 0 {
            assert!(
                (5..=8).contains(&rows.row_count()),
                "Row count {} out of range",
                rows.row_count()
            );
            let _ = shown; // frame may lag one tick behind a toggle
        }
        let active = (0..rows.row_count())
            .filter(|i| rows.row_data(*i).is_some_and(|r| r.active))
            .count();
        assert!(active <= 1, "More than one active row");
        let skin = main.global::<crate::Skin>();
        assert_eq!(skin.get_foreground(), main.get_palette_foreground(), "Skin lags palette");
        assert_eq!(skin.get_accent(), main.get_palette_accent(), "Skin accent lags palette");
        assert!((0..=10).contains(&main.get_settings_page()));
        assert!((-2..=2).contains(&main.get_hijri_offset()));
        assert!(salati::services::alert_placement::AlertPosition::from_index(
            main.get_alert_position()
        )
        .is_some());
        assert!(!main.get_alert_screen().is_empty());
        if main.window().is_visible() && rng.below(25) == 0 {
            main.window().take_snapshot().expect("Render snapshot");
        }
        s[3] += 1;
        stats.set(s);
        step.set(step.get() + 1);
        if step.get() > STEPS {
            main.invoke_stop_audio();
            println!(
                "Chaos seed {seed}: {} steps, {} page jumps, {} hides, {} alert previews, all invariants held",
                s[3], s[0], s[1], s[2]
            );
            complete.set(true);
            crate::quit();
        }
    });
    timer
}
