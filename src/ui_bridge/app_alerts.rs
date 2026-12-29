//! App-owned overlay with bounded native reveal animation and no focus changes.
use crate::{AppAlertWindow, MainWindow};
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
use salati::platform::windows::overlay::Target;
use salati::services::{
    alert_lifetime::Phase,
    alert_placement::{AlertPosition, AlertScreen},
};
pub struct AlertTimers {
    presentation: Cell<u64>,
    phase: Cell<Phase>,
    expiry: Timer,
    motion: Timer,
    /// Resolved for the current presentation; kept while it is visible.
    #[cfg(target_os = "windows")]
    target: Cell<Option<Target>>,
}
impl AlertTimers {
    #[cfg(target_os = "windows")]
    pub fn target(&self) -> Option<Target> {
        self.target.get()
    }
    pub fn stop(&self) {
        self.presentation
            .set(self.presentation.get().wrapping_add(1));
        self.phase.set(Phase::Closed);
        self.expiry.stop();
        self.motion.stop();
    }
}
/// The place chosen in Settings. An unknown value falls back to the default place.
fn chosen_position(main: &MainWindow) -> AlertPosition {
    AlertPosition::from_index(main.get_alert_position()).unwrap_or_default()
}
fn reveal(timers: &AlertTimers, alert: &AppAlertWindow, amount: f32) {
    alert.set_reveal(amount);
    #[cfg(target_os = "windows")]
    if let Some(target) = timers.target.get()
        && let Err(error) =
            salati::platform::windows::rounding::reveal(alert.window(), target.edge(), amount)
    {
        eprintln!("Cannot reveal overlay: {error}");
    }
}
fn animate(timers: &Rc<AlertTimers>, alert: &AppAlertWindow, closing: bool, motion: bool) {
    timers.motion.stop();
    if !motion {
        reveal(timers, alert, if closing { 0.0 } else { 1.0 });
        if closing {
            alert.set_motion_active(false);
            let _ = alert.hide();
        }
        return;
    }
    let from = alert.get_reveal();
    let target = if closing { 0.0 } else { 1.0 };
    let started = Instant::now();
    let weak = alert.as_weak();
    let state = Rc::downgrade(timers);
    timers
        .motion
        .start(TimerMode::Repeated, Duration::from_millis(15), move || {
            let Some(timers) = state.upgrade() else {
                return;
            };
            let Some(alert) = weak.upgrade() else {
                timers.motion.stop();
                return;
            };
            let t = (started.elapsed().as_secs_f32() / 0.180).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            reveal(&timers, &alert, from + (target - from) * eased);
            if t >= 1.0 {
                timers.motion.stop();
                if closing {
                    alert.set_motion_active(false);
                    let _ = alert.hide();
                } else {
                    // A screen with another scale can resize the alert after Show.
                    #[cfg(target_os = "windows")]
                    if let Some(target) = timers.target.get()
                        && let Err(error) =
                            salati::platform::windows::overlay::place(alert.window(), &target, 1.0)
                    {
                        eprintln!("Cannot settle alert: {error}");
                    }
                }
            }
        });
}
fn arm_expiry(timers: &Rc<AlertTimers>, main: &MainWindow, alert: &AppAlertWindow) {
    timers.expiry.stop();
    let Some(delay) = timers.phase.get().delay() else {
        return;
    };
    let state = Rc::downgrade(timers);
    let weak = alert.as_weak();
    let main_weak = main.as_weak();
    timers.expiry.start(TimerMode::SingleShot, delay, move || {
        let (Some(timers), Some(main), Some(alert)) =
            (state.upgrade(), main_weak.upgrade(), weak.upgrade())
        else {
            return;
        };
        match timers.phase.get() {
            Phase::Loading => {
                // Only a decoder that never opened is timed out. Playing has no timer.
                timers.phase.set(Phase::Tail);
                main.invoke_stop_audio();
                arm_expiry(&timers, &main, &alert);
            }
            Phase::Silent | Phase::Tail => {
                timers.phase.set(Phase::Closed);
                animate(&timers, &alert, true, motion_allowed(&main));
            }
            _ => {}
        }
    });
}
fn motion_allowed(main: &MainWindow) -> bool {
    if main.get_reduce_motion() {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        salati::platform::windows::rounding::animations_enabled()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

#[cfg(target_os = "windows")]
fn prepare_alert_frame(alert: &AppAlertWindow) {
    use slint::winit_030::WinitWindowAccessor;
    if alert.window().with_winit_window(|_| ()).is_some()
        && let Err(error) = salati::platform::windows::frame::install_alert(alert.window())
    {
        eprintln!("Cannot prepare alert frame: {error}");
    }
}
fn show_prepared(
    timers: &Rc<AlertTimers>,
    main: &MainWindow,
    alert: &AppAlertWindow,
    motion: bool,
    audio_prayer: Option<i32>,
) -> bool {
    let start = if motion { 0.0 } else { 1.0 };
    #[cfg(target_os = "windows")]
    let Some(target) = timers.target.get() else {
        eprintln!("Cannot prepare alert: no screen was resolved");
        return false;
    };
    #[cfg(target_os = "windows")]
    if let Err(error) = salati::platform::windows::overlay::place(alert.window(), &target, start) {
        eprintln!("Cannot prepare alert: {error}");
        return false;
    }
    reveal(timers, alert, start);
    alert.window().set_minimized(false);
    if let Err(error) = alert.show() {
        eprintln!("Cannot show alert: {error}");
        return false;
    }
    #[cfg(target_os = "windows")]
    if let Err(error) = salati::platform::windows::overlay::place(alert.window(), &target, start) {
        eprintln!("Cannot position alert: {error}");
        let _ = alert.hide();
        return false;
    }
    timers.phase.set(Phase::show(audio_prayer.is_some()));
    reveal(timers, alert, start);
    animate(timers, alert, false, motion);
    arm_expiry(timers, main, alert);
    if let Some(index) = audio_prayer {
        main.invoke_play_prayer_audio(index);
    }
    true
}
pub fn connect(main: &MainWindow, alert: &AppAlertWindow) -> Rc<AlertTimers> {
    let timers = Rc::new(AlertTimers {
        presentation: Cell::new(0),
        phase: Cell::new(Phase::Closed),
        expiry: Timer::default(),
        motion: Timer::default(),
        #[cfg(target_os = "windows")]
        target: Cell::new(None),
    });
    let state = Rc::downgrade(&timers);
    let alert_weak = alert.as_weak();
    let main_weak = main.as_weak();
    let dismiss = move || {
        let (Some(timers), Some(main), Some(alert)) =
            (state.upgrade(), main_weak.upgrade(), alert_weak.upgrade())
        else {
            return;
        };
        timers
            .presentation
            .set(timers.presentation.get().wrapping_add(1));
        timers.phase.set(Phase::Closed);
        timers.expiry.stop();
        main.invoke_stop_audio();
        animate(&timers, &alert, true, motion_allowed(&main));
    };
    alert.on_dismiss(dismiss.clone());
    let close = dismiss.clone();
    alert.window().on_close_requested(move || {
        close();
        CloseRequestResponse::KeepWindowShown
    });
    let main_weak = main.as_weak();
    let close = dismiss.clone();
    alert.on_open_main(move || {
        close();
        if let Some(main) = main_weak.upgrade()
            && let Err(e) = super::show_main(&main)
        {
            eprintln!("Cannot open Salati: {e}");
        }
    });
    let main_weak = main.as_weak();
    alert.on_stop_audio(move || {
        if let Some(main) = main_weak.upgrade() {
            main.invoke_stop_audio();
        }
    });
    let state = Rc::downgrade(&timers);
    let weak = alert.as_weak();
    main.on_cancel_pending_alert(move || {
        if let Some(timers) = state.upgrade() {
            timers
                .presentation
                .set(timers.presentation.get().wrapping_add(1));
            if timers.phase.get() == Phase::Closed
                && let Some(alert) = weak.upgrade()
            {
                alert.set_motion_active(false);
            }
        }
    });
    let state = Rc::downgrade(&timers);
    main.on_audio_started(move || {
        if let Some(timers) = state.upgrade() {
            let mut phase = timers.phase.get();
            if phase.started() {
                timers.phase.set(phase);
                timers.expiry.stop();
            }
        }
    });
    let state = Rc::downgrade(&timers);
    let main_weak = main.as_weak();
    let alert_weak = alert.as_weak();
    main.on_audio_finished(move || {
        if let (Some(timers), Some(main), Some(alert)) =
            (state.upgrade(), main_weak.upgrade(), alert_weak.upgrade())
        {
            let mut phase = timers.phase.get();
            if phase.finished() {
                timers.phase.set(phase);
                arm_expiry(&timers, &main, &alert);
            }
        }
    });
    let main_weak = main.as_weak();
    let alert_weak = alert.as_weak();
    let state = Rc::downgrade(&timers);
    let present = move |message: slint::SharedString,
                        manual: bool,
                        palette: Option<[slint::Color; 4]>,
                        motif: Option<i32>,
                        audio_prayer: Option<i32>| {
        let (Some(timers), Some(main), Some(alert)) =
            (state.upgrade(), main_weak.upgrade(), alert_weak.upgrade())
        else {
            return false;
        };
        timers.phase.set(Phase::Closed);
        timers.expiry.stop();
        timers.motion.stop();
        main.invoke_stop_audio();
        let presentation = timers.presentation.get().wrapping_add(1);
        timers.presentation.set(presentation);
        // Preparation is still Closed; stale stop completions cannot start a tail.

        let [bg, fg, muted, accent] = palette.unwrap_or([
            main.get_palette_background(),
            main.get_palette_foreground(),
            main.get_palette_muted(),
            main.get_palette_accent(),
        ]);
        alert.set_palette_background(bg);
        alert.set_palette_foreground(fg);
        alert.set_palette_muted(muted);
        alert.set_palette_accent(accent);
        alert.set_arabic(main.get_arabic());
        alert.set_preview(manual || main.get_development_mode());
        alert.set_motif(motif.unwrap_or(main.get_motif()));
        alert.set_motion_active(motion_allowed(&main));
        alert.set_message(message);
        let motion = motion_allowed(&main);
        let position = chosen_position(&main);
        alert.set_edge(position.edge().index());
        #[cfg(target_os = "windows")]
        match Target::resolve(
            &AlertScreen::from(main.get_alert_screen().to_string()),
            position,
        ) {
            Ok(target) => timers.target.set(Some(target)),
            Err(error) => {
                eprintln!("Cannot choose a screen for the alert: {error}");
                return false;
            }
        }
        alert.set_reveal(if motion { 0.0 } else { 1.0 });
        #[cfg(target_os = "windows")]
        prepare_alert_frame(&alert);
        let revision = main.get_system_revision();
        #[cfg(target_os = "windows")]
        {
            use slint::winit_030::WinitWindowAccessor;
            let weak = alert.as_weak();
            let main_weak = main.as_weak();
            let state = Rc::downgrade(&timers);
            slint::spawn_local(async move {
                let (Some(alert), Some(main), Some(timers)) =
                    (weak.upgrade(), main_weak.upgrade(), state.upgrade())
                else {
                    return;
                };
                if timers.presentation.get() != presentation
                    || main.get_system_revision() != revision
                {
                    return;
                }
                // The pinned backend resets native attributes on suspend. Create the
                // new HWND while hidden, then install NOACTIVATE/TOOLWINDOW before Show.
                match alert.window().winit_window().await {
                    Ok(native) => {
                        drop(native);
                        if timers.presentation.get() != presentation
                            || main.get_system_revision() != revision
                        {
                            return;
                        }
                        let _ = show_prepared(&timers, &main, &alert, motion, audio_prayer);
                    }
                    Err(error) => eprintln!("Cannot prepare alert window: {error}"),
                }
            })
            .expect("Overlay uses UI thread");
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (revision, presentation);
            return show_prepared(&timers, &main, &alert, motion, audio_prayer);
        }
        #[cfg(target_os = "windows")]
        true // accepted for UI-thread presentation, never evidence of being heard
    };
    let preview = present.clone();
    let weak = main.as_weak();
    main.on_test_prayer_alert(move |index| {
        let Some(main) = weak.upgrade() else {
            return;
        };
        let Some(kind) = [
            salati::prayer_core::EventKind::Fajr,
            salati::prayer_core::EventKind::Dhuhr,
            salati::prayer_core::EventKind::Asr,
            salati::prayer_core::EventKind::Maghrib,
            salati::prayer_core::EventKind::Isha,
        ]
        .get(index as usize)
        .copied() else {
            return;
        };
        main.set_sound_prayer_index(index);
        let p = salati::theme::for_event(kind);
        let color =
            |rgb: u32| slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let name = salati::application::prayer_name(kind, main.get_arabic());
        let message = if main.get_arabic() {
            format!("تجربة تنبيه {name}")
        } else {
            format!("{name} alert preview")
        };
        preview(
            message.into(),
            true,
            Some([
                color(p.background),
                color(p.foreground),
                color(p.muted),
                color(p.accent),
            ]),
            Some(salati::application::motif_for(
                salati::application::kind_id(kind),
            )),
            Some(index),
        );
    });
    // The place preview is silent: it shows where, not how it sounds.
    let place_preview = present.clone();
    main.on_preview_placement(move || {
        place_preview("".into(), true, None, None, None);
    });
    // Legacy QA/onboarding entry uses the current prayer editor rather than a global voice.
    let weak = main.as_weak();
    main.on_test_app_alert(move || {
        if let Some(main) = weak.upgrade() {
            main.invoke_test_prayer_alert(main.get_sound_prayer_index());
        }
    });
    main.on_scheduled_alert(
        move |message, bg, fg, muted, accent, motif, prayer, audio| {
            present(
                message,
                false,
                Some([bg, fg, muted, accent]),
                Some(motif),
                audio.then_some(prayer),
            )
        },
    );
    timers
}

/// Explicit developer QA only; captures this app's rendered pixels, not the desktop.
pub fn capture(window: &slint::Window) -> Result<(), Box<dyn std::error::Error>> {
    capture_to(window, std::path::Path::new(".local/overlay-preview.bmp"))
}

pub fn capture_to(
    window: &slint::Window,
    path: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let pixels = window.take_snapshot()?;
    let width = pixels.width();
    let height = pixels.height();
    let bytes = width * height * 4;
    let mut header = vec![0_u8; 54];
    header[..2].copy_from_slice(b"BM");
    header[2..6].copy_from_slice(&(54 + bytes).to_le_bytes());
    header[10..14].copy_from_slice(&54_u32.to_le_bytes());
    header[14..18].copy_from_slice(&40_u32.to_le_bytes());
    header[18..22].copy_from_slice(&width.to_le_bytes());
    header[22..26].copy_from_slice(&(-(height as i32)).to_le_bytes());
    header[26..28].copy_from_slice(&1_u16.to_le_bytes());
    header[28..30].copy_from_slice(&32_u16.to_le_bytes());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(path)?;
    file.write_all(&header)?;
    for pixel in pixels.as_slice() {
        file.write_all(&[pixel.b, pixel.g, pixel.r, 255])?;
    }
    Ok(())
}

/// Keep the second native renderer out of the normal startup/hidden footprint.
/// First-use proxies dispatch on the next UI turn, before replacing callbacks.
pub struct LazyAlerts {
    main: slint::Weak<MainWindow>,
    current: RefCell<Option<(AppAlertWindow, Rc<AlertTimers>)>>,
    serial: Cell<u64>,
    stopped: Cell<bool>,
}
impl LazyAlerts {
    pub fn initialized(&self) -> bool {
        self.current.borrow().is_some()
    }
    #[cfg(target_os = "windows")]
    pub fn target(&self) -> Option<Target> {
        self.current.borrow().as_ref()?.1.target()
    }
    pub fn ensure(&self) -> Result<AppAlertWindow, Box<dyn std::error::Error>> {
        if let Some((alert, _)) = self.current.borrow().as_ref() {
            return Ok(alert.clone_strong());
        }
        if self.stopped.get() {
            return Err("Alert manager stopped".into());
        }
        let main = self.main.upgrade().ok_or("Main component closed")?;
        #[cfg(windows)]
        let alert = salati::platform::windows::overlay::creating(AppAlertWindow::new)?;
        #[cfg(not(windows))]
        let alert = AppAlertWindow::new()?;
        let timers = connect(&main, &alert);
        self.current.replace(Some((alert.clone_strong(), timers)));
        Ok(alert)
    }
    fn dispatch(self: &Rc<Self>, action: impl FnOnce(&MainWindow) + 'static) -> bool {
        if self.stopped.get() {
            return false;
        }
        let Some(main) = self.main.upgrade() else {
            return false;
        };
        let serial = self.serial.get().wrapping_add(1);
        self.serial.set(serial);
        let revision = main.get_system_revision();
        let weak = Rc::downgrade(self);
        Timer::single_shot(Duration::ZERO, move || {
            let Some(host) = weak.upgrade() else {
                return;
            };
            let Some(main) = host.main.upgrade() else {
                return;
            };
            if host.stopped.get()
                || host.serial.get() != serial
                || main.get_system_revision() != revision
            {
                return;
            }
            match host.ensure() {
                Ok(_) => action(&main),
                Err(error) => eprintln!("Cannot create alert: {error}"),
            }
        });
        true
    }
    pub fn stop(&self) {
        self.stopped.set(true);
        self.serial.set(self.serial.get().wrapping_add(1));
        if let Some((alert, timers)) = self.current.borrow().as_ref() {
            timers.stop();
            alert.set_motion_active(false);
            if let Err(error) = alert.hide() {
                eprintln!("Cannot hide alert: {error}");
            }
        }
    }
}
pub fn connect_lazy(main: &MainWindow) -> Rc<LazyAlerts> {
    let host = Rc::new(LazyAlerts {
        main: main.as_weak(),
        current: RefCell::new(None),
        serial: Cell::new(0),
        stopped: Cell::new(false),
    });
    let weak = Rc::downgrade(&host);
    main.on_cancel_pending_alert(move || {
        if let Some(host) = weak.upgrade() {
            host.serial.set(host.serial.get().wrapping_add(1));
        }
    });
    let weak = Rc::downgrade(&host);
    main.on_test_prayer_alert(move |index| {
        if let Some(host) = weak.upgrade() {
            host.dispatch(move |main| main.invoke_test_prayer_alert(index));
        }
    });
    let weak = Rc::downgrade(&host);
    main.on_preview_placement(move || {
        if let Some(host) = weak.upgrade() {
            host.dispatch(|main| main.invoke_preview_placement());
        }
    });
    let weak = main.as_weak();
    main.on_test_app_alert(move || {
        if let Some(main) = weak.upgrade() {
            main.invoke_test_prayer_alert(main.get_sound_prayer_index());
        }
    });
    let weak = Rc::downgrade(&host);
    main.on_scheduled_alert(move |message, bg, fg, muted, accent, motif, index, audio| {
        weak.upgrade().is_some_and(|host| {
            host.dispatch(move |main| {
                let _ = main
                    .invoke_scheduled_alert(message, bg, fg, muted, accent, motif, index, audio);
            })
        })
    });
    host
}
