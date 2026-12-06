use crate::{MainWindow, NotificationState};
use salati::platform::windows::notifications::{Notifications, NotifyResult};
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};

pub fn connect(window: &MainWindow, manager: Rc<RefCell<Option<Notifications>>>) {
    let window_weak = window.as_weak();
    window.on_test_notification(move || {
        let Some(window) = window_weak.upgrade() else {
            return;
        };
        let activated_weak = window_weak.clone();
        let failed_weak = window_weak.clone();
        let result: NotifyResult<NotificationState> = (|| {
            let mut slot = manager.borrow_mut();
            if slot.is_none() {
                *slot = Some(
                    Notifications::new()
                        .map_err(|e| format!("Initialize native notifications: {e}"))?,
                );
            }
            let service = slot.as_mut().expect("Notification service initialized");
            if service
                .allowed()
                .map_err(|e| format!("Query notification permission: {e}"))?
                == Some(false)
            {
                return Ok(NotificationState::Disabled);
            }
            service
                .show_probe(
                    move || {
                        let weak = activated_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak.upgrade() {
                                let _ = window.show();
                                window.window().set_minimized(false);
                            }
                        });
                    },
                    move |message| {
                        eprintln!("Windows notification failure: {message}");
                        let weak = failed_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak.upgrade() {
                                window.set_notification_state(NotificationState::Error);
                            }
                        });
                    },
                )
                .map_err(|e| format!("Send test toast: {e}"))?;
            eprintln!("Notification request accepted for {}", service.app_id());
            Ok(NotificationState::Requested)
        })();
        window.set_notification_state(match result {
            Ok(state) => state,
            Err(error) => {
                eprintln!("Notification request failed: {error}");
                NotificationState::Error
            }
        });
    });
}
