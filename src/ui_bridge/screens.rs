//! Screen choice for the alert. Screens are read when the page opens or the
//! hardware changes, never on a timer.
use crate::{AlertDisplay, MainWindow};
use salati::{
    platform::windows::displays::{self, Screen},
    services::alert_placement::{AlertScreen, Side, side_of},
};
use slint::ComponentHandle;
use std::rc::Rc;

fn detail(screen: &Screen, main: &Screen, arabic: bool) -> String {
    let place = if screen.main {
        if arabic {
            "الشاشة الأساسية"
        } else {
            "Main screen"
        }
    } else {
        match (side_of(screen.bounds, main.bounds), arabic) {
            (Side::Left, true) => "يسار الأساسية",
            (Side::Right, true) => "يمين الأساسية",
            (Side::Above, true) => "فوق الأساسية",
            (Side::Below, true) => "تحت الأساسية",
            (Side::Left, false) => "Left of the main screen",
            (Side::Right, false) => "Right of the main screen",
            (Side::Above, false) => "Above the main screen",
            (Side::Below, false) => "Below the main screen",
        }
    };
    // The mark keeps width before height inside right-to-left text.
    format!(
        "{place} · \u{200e}{}×{}",
        screen.bounds.width(),
        screen.bounds.height()
    )
}

/// Fill the list and the shape of the drawn screen from the current choice.
pub fn refresh(main: &MainWindow) {
    let screens = displays::screens();
    let arabic = main.get_arabic();
    let rows: Vec<AlertDisplay> = screens
        .iter()
        .enumerate()
        .map(|(index, screen)| AlertDisplay {
            // The main screen is stored by its role, so the alert follows it.
            id: if screen.main {
                AlertScreen::Main.id().into()
            } else {
                screen.id.as_str().into()
            },
            name: if screen.name.is_empty() {
                if arabic {
                    format!("شاشة {}", index + 1)
                } else {
                    format!("Screen {}", index + 1)
                }
            } else {
                screen.name.clone()
            }
            .into(),
            detail: detail(screen, &screens[0], arabic).into(),
        })
        .collect();
    let chosen = AlertScreen::from(main.get_alert_screen().to_string());
    main.set_alert_screen_missing(
        matches!(&chosen, AlertScreen::Device(id) if screens.iter().all(|s| s.id != *id)),
    );
    let shown = match &chosen {
        AlertScreen::Device(id) => screens.iter().find(|s| s.id == *id),
        _ => None,
    }
    .or(screens.first());
    if let Some(screen) = shown {
        main.set_alert_screen_aspect(
            screen.bounds.width().max(1) as f32 / screen.bounds.height().max(1) as f32,
        );
    }
    main.set_alert_displays(Rc::new(slint::VecModel::from(rows)).into());
}

pub fn connect(main: &MainWindow) {
    let weak = main.as_weak();
    main.on_refresh_displays(move || {
        if let Some(main) = weak.upgrade() {
            refresh(&main);
        }
    });
}
