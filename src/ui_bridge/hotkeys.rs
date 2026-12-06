//! Global shortcuts for "stop sound now" and "mute".
//! The recorder lives in the Alerts & sound page; registrations follow the
//! saved settings of every frame and run the same commands as the buttons.
use crate::MainWindow;
use salati::{
    application::Action,
    platform::windows::hotkeys::{Hotkeys, begin_capture, end_capture},
    services::hotkeys::{Capture, Hotkey, Modifiers, SLOTS},
};
use slint::{ComponentHandle, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
pub struct Controller {
    /// Present only while at least one shortcut is assigned.
    service: RefCell<Option<Hotkeys>>,
    saved: RefCell<[Option<String>; SLOTS]>,
    recording: Cell<bool>,
}

fn parsed(texts: &[Option<String>; SLOTS]) -> [Option<Hotkey>; SLOTS] {
    texts.clone().map(|t| t.and_then(|t| Hotkey::parse(&t)))
}

impl Controller {
    /// Register `keys`, starting or stopping the shortcut thread as needed.
    fn apply(&self, main: &MainWindow, keys: [Option<Hotkey>; SLOTS]) -> [bool; SLOTS] {
        let mut service = self.service.borrow_mut();
        if keys.iter().all(Option::is_none) {
            *service = None; // joins and releases every registration
            return [true; SLOTS];
        }
        if service.is_none() {
            let weak = main.as_weak();
            match Hotkeys::start(move |slot| {
                let _ = weak.upgrade_in_event_loop(move |main| match slot {
                    0 => main.invoke_stop_audio(),
                    _ => main.invoke_toggle_mute(),
                });
            }) {
                Ok(started) => *service = Some(started),
                Err(error) => {
                    eprintln!("Keyboard shortcuts unavailable: {error}");
                    return keys.map(|k| k.is_none());
                }
            }
        }
        service.as_ref().map_or([false; SLOTS], |s| s.set(keys))
    }

    fn show(&self, main: &MainWindow, registered: [bool; SLOTS]) {
        let saved = self.saved.borrow();
        main.set_hotkey_labels(
            Rc::new(VecModel::from(
                saved
                    .iter()
                    .map(|t| t.clone().unwrap_or_default().into())
                    .collect::<Vec<slint::SharedString>>(),
            ))
            .into(),
        );
        match registered.iter().position(|ok| !ok) {
            Some(slot) => {
                main.set_hotkey_slot_error(slot as i32);
                main.set_hotkey_message(3);
            }
            None => {
                main.set_hotkey_slot_error(-1);
                main.set_hotkey_message(0);
            }
        }
    }

    /// Follow the saved settings of a frame (start-up, edits, other windows).
    pub fn sync(&self, main: &MainWindow, texts: &[Option<String>; SLOTS]) {
        if *self.saved.borrow() == *texts {
            return;
        }
        *self.saved.borrow_mut() = texts.clone();
        let registered = if self.recording.get() {
            [true; SLOTS] // re-applied when recording ends
        } else {
            self.apply(main, parsed(texts))
        };
        self.show(main, registered);
    }
}

/// One physical key press while recording `slot`. Returns true when recording ends.
fn record(
    main: &MainWindow,
    controller: &Controller,
    send: &dyn Fn(Action),
    slot: usize,
    key: u16,
    modifiers: Modifiers,
) -> bool {
    match salati::services::hotkeys::capture(key, modifiers) {
        Capture::Waiting => false,
        Capture::Cancel => true,
        Capture::Clear => {
            send(Action::Hotkey(slot, None));
            true
        }
        Capture::Unsupported => {
            main.set_hotkey_message(4);
            false
        }
        Capture::Set(hotkey) => {
            let others = parsed(&controller.saved.borrow());
            if others
                .iter()
                .enumerate()
                .any(|(i, other)| i != slot && *other == Some(hotkey))
            {
                main.set_hotkey_message(2);
                return false;
            }
            // Check the chord with Windows now, so a conflict is reported
            // while the user is still recording.
            let mut probe = [None; SLOTS];
            probe[slot] = Some(hotkey);
            let free = controller.apply(main, probe)[slot];
            controller.apply(main, [None; SLOTS]);
            if !free {
                main.set_hotkey_message(3);
                main.set_hotkey_slot_error(slot as i32);
                return false;
            }
            send(Action::Hotkey(slot, Some(hotkey.to_string())));
            true
        }
    }
}

type KeySink = Rc<dyn Fn(u16, Modifiers)>;
thread_local! {
    /// Development probes feed physical keys through the same path as Windows.
    static FEED: RefCell<Option<KeySink>> = const { RefCell::new(None) };
}

/// Development probes: deliver one physical key press to the active recorder.
#[cfg(any(debug_assertions, feature = "development-preview"))]
pub fn feed(key: u16, modifiers: Modifiers) {
    if let Some(feed) = FEED.with_borrow(Clone::clone) {
        feed(key, modifiers);
    }
}

pub fn connect(
    main: &MainWindow,
    controller: Rc<Controller>,
    send: impl Fn(Action) + Clone + 'static,
) {
    main.set_hotkey_labels(Rc::new(VecModel::from(vec![slint::SharedString::new(); SLOTS])).into());
    let begin = controller.clone();
    let weak = main.as_weak();
    main.on_begin_hotkey(move |slot| {
        let Some(main) = weak.upgrade() else { return };
        if !(0..SLOTS as i32).contains(&slot) {
            return;
        }
        // Pause the registrations so the current chord reaches the recorder.
        begin.recording.set(true);
        begin.apply(&main, [None; SLOTS]);
        main.set_hotkey_message(0);
        main.set_hotkey_slot_error(-1);
        let (weak, controller, send) = (main.as_weak(), begin.clone(), send.clone());
        let on_key: KeySink = Rc::new(move |key, modifiers| {
            // Runs inside the window procedure: continue on the next loop turn.
            let (weak, controller, send) = (weak.clone(), controller.clone(), send.clone());
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                let Some(main) = weak.upgrade() else { return };
                if !controller.recording.get() {
                    return;
                }
                if record(&main, &controller, &send, slot as usize, key, modifiers) {
                    main.invoke_end_hotkey();
                }
            });
        });
        FEED.set(Some(on_key.clone()));
        if let Err(error) = begin_capture(main.window(), move |k, m| on_key(k, m)) {
            eprintln!("Keyboard shortcut recorder unavailable: {error}");
            main.set_hotkey_message(6);
        }
    });
    let end = controller;
    let weak = main.as_weak();
    main.on_end_hotkey(move || {
        let Some(main) = weak.upgrade() else { return };
        end_capture();
        FEED.set(None);
        end.recording.set(false);
        main.set_hotkey_recording(-1);
        let registered = end.apply(&main, parsed(&end.saved.borrow()));
        end.show(&main, registered);
    });
}
