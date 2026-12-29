//! Explicit developer QA: the real alert window in every place on every
//! connected screen, silent, with native position and shape checks.
use super::app_alerts::LazyAlerts;
use crate::MainWindow;
use salati::{
    platform::windows::{displays, overlay, tray_menu},
    services::alert_placement::AlertPosition,
};
use slint::ComponentHandle;
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const PLACES: usize = AlertPosition::ALL.len();

pub fn start(main: &MainWindow, alerts: Rc<LazyAlerts>, complete: Rc<Cell<bool>>) -> slint::Timer {
    let weak = main.as_weak();
    let mut choices: Vec<String> = displays::screens()
        .into_iter()
        .map(|screen| {
            if screen.main {
                "main".into()
            } else {
                screen.id
            }
        })
        .collect();
    let connected = choices.len();
    choices.push("active".into());
    choices.push("not-connected".into()); // must fall back to the main screen
    let step = Cell::new(0_usize);
    let requested = Cell::new(None::<Instant>);
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(20), move || {
        let main = weak.upgrade().expect("Placement probe window survives");
        let (choice, place) = (step.get() / PLACES, step.get() % PLACES);
        let Some(screen) = choices.get(choice) else {
            println!(
                "Alert placement: {PLACES} places on {connected} connected screens, the active screen and a missing screen verified"
            );
            complete.set(true);
            return crate::quit();
        };
        let position = AlertPosition::ALL[place];
        let Some(since) = requested.get() else {
            main.set_arabic(choice % 2 == 0);
            main.set_alert_screen(screen.into());
            main.set_alert_position(position.index() as i32);
            main.invoke_preview_placement();
            requested.set(Some(Instant::now()));
            return;
        };
        assert!(since.elapsed() < Duration::from_secs(5), "Alert did not appear");
        if since.elapsed() < Duration::from_millis(350) || !alerts.initialized() {
            return; // the opening motion takes 180 ms
        }
        let alert = alerts.ensure().expect("Alert survives");
        if !alert.window().is_visible() || alert.get_reveal() < 1.0 {
            return;
        }
        let target = alerts.target().expect("A screen was resolved");
        assert_eq!(target.position, position);
        assert_eq!(alert.get_edge(), position.edge().index());
        overlay::verify(alert.window(), &target);
        if choice < 2 {
            let path = PathBuf::from(format!(
                ".local/alert-placement-{}/{choice}-{place}.bmp",
                std::process::id()
            ));
            let screen_copy = path.with_file_name(format!("{choice}-{place}-screen.bmp"));
            super::app_alerts::capture_to(alert.window(), &path).expect("Alert snapshot");
            tray_menu::capture_screen(alert.window(), &screen_copy).expect("Alert screen copy");
            // What is on the screen must be what was drawn, on all four sides. A part
            // left unpainted after the reveal shows the accent line of the last place.
            if edges(&path) != edges(&screen_copy) {
                assert!(
                    since.elapsed() < Duration::from_secs(2),
                    "The screen shows a stale alert: {position:?}"
                );
                return; // the last repaint may still be on its way
            }
        }
        requested.set(None);
        step.set(step.get() + 1);
    });
    timer
}

/// Colours just inside the middle of the left, right, top and bottom sides of a
/// 32-bit top-down bitmap written by the two capture helpers.
fn edges(path: &std::path::Path) -> [[u8; 3]; 4] {
    let file = std::fs::read(path).expect("Alert capture");
    let field = |at: usize| i32::from_le_bytes(file[at..at + 4].try_into().expect("Header"));
    let (width, height) = (field(18) as usize, field(22).unsigned_abs() as usize);
    [
        (1, height / 2),
        (width - 2, height / 2),
        (width / 2, 1),
        (width / 2, height - 2),
    ]
    .map(|(x, y)| {
        let at = 54 + (y * width + x) * 4;
        [file[at], file[at + 1], file[at + 2]]
    })
}
