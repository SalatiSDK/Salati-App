//! System-wide shortcuts through RegisterHotKey. They work while Salati is
//! hidden in the tray because they belong to a small dedicated thread, not to
//! a window. The thread exists only while at least one shortcut is assigned.
use crate::services::hotkeys::{Hotkey, Modifiers, SLOTS};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
            RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_APPCOMMAND,
            WM_CHAR, WM_DEADCHAR, WM_HOTKEY, WM_KEYDOWN, WM_NCDESTROY, WM_SYSCHAR, WM_SYSDEADCHAR,
            WM_SYSKEYDOWN,
        },
    },
};

/// Result of applying shortcuts: true when the slot is unassigned or registered.
pub type Registered = [bool; SLOTS];

enum Request {
    Set([Option<Hotkey>; SLOTS], mpsc::Sender<Registered>),
    Quit,
}

pub struct Hotkeys {
    thread_id: u32,
    requests: mpsc::Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

fn modifiers(hotkey: &Hotkey) -> HOT_KEY_MODIFIERS {
    let mut value = MOD_NOREPEAT;
    for (on, flag) in [
        (hotkey.ctrl, MOD_CONTROL),
        (hotkey.alt, MOD_ALT),
        (hotkey.shift, MOD_SHIFT),
        (hotkey.win, MOD_WIN),
    ] {
        if on {
            value |= flag;
        }
    }
    value
}

impl Hotkeys {
    /// `pressed(slot)` runs on the shortcut thread; hand work to the UI thread.
    pub fn start(pressed: impl Fn(usize) + Send + 'static) -> std::io::Result<Self> {
        let (requests, inbox) = mpsc::channel::<Request>();
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("salati-hotkeys".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let mut message = MSG::default();
                // SAFETY: plain Win32 calls on this thread's own message queue.
                unsafe {
                    // Create the queue before anyone posts to it.
                    let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                    let _ = ready.send(GetCurrentThreadId());
                    let unregister = || {
                        for id in 1..=SLOTS as i32 {
                            let _ = UnregisterHotKey(None, id);
                        }
                    };
                    while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                        match message.message {
                            WM_HOTKEY if (1..=SLOTS).contains(&message.wParam.0) => {
                                pressed(message.wParam.0 - 1)
                            }
                            WM_APP => {
                                while let Ok(request) = inbox.try_recv() {
                                    match request {
                                        Request::Set(keys, reply) => {
                                            unregister();
                                            let mut done = [true; SLOTS];
                                            for (slot, key) in keys.iter().enumerate() {
                                                if let Some(key) = key {
                                                    done[slot] = RegisterHotKey(
                                                        None,
                                                        slot as i32 + 1,
                                                        modifiers(key),
                                                        u32::from(key.key),
                                                    )
                                                    .is_ok();
                                                }
                                            }
                                            let _ = reply.send(done);
                                        }
                                        Request::Quit => {
                                            unregister();
                                            return;
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    unregister();
                }
            })?;
        let thread_id = started
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| std::io::Error::other("Shortcut thread did not start"))?;
        Ok(Self {
            thread_id,
            requests,
            thread: Some(thread),
        })
    }

    fn post(&self, request: Request) -> bool {
        self.requests.send(request).is_ok()
            // SAFETY: posting a payload-free message to our own live thread.
            && unsafe { PostThreadMessageW(self.thread_id, WM_APP, WPARAM(0), LPARAM(0)) }.is_ok()
    }

    /// Replace every registration; reports which slots Windows accepted.
    pub fn set(&self, keys: [Option<Hotkey>; SLOTS]) -> Registered {
        let (reply, answer) = mpsc::channel();
        let wanted = keys.map(|k| k.is_none());
        if !self.post(Request::Set(keys, reply)) {
            return wanted;
        }
        answer
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or(wanted)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        if self.post(Request::Quit)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

type KeySink = Box<dyn Fn(u16, Modifiers)>;
thread_local! {
    static RECORDER: std::cell::RefCell<Option<KeySink>> = const { std::cell::RefCell::new(None) };
}
const RECORDER_SUBCLASS: usize = 0x5341_4c4b; // "SALK"

fn pressed(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    // SAFETY: reads this thread's keyboard state for the message being handled.
    unsafe { GetKeyState(i32::from(vk.0)) < 0 }
}

unsafe extern "system" fn recorder_hook(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let modifiers = Modifiers {
                ctrl: pressed(VK_CONTROL),
                alt: pressed(VK_MENU),
                shift: pressed(VK_SHIFT),
                win: pressed(VK_LWIN) || pressed(VK_RWIN),
            };
            let key = (wparam.0 & 0xFFFF) as u16;
            if RECORDER.with_borrow(|record| record.as_ref().map(|r| r(key, modifiers)).is_some()) {
                // The key belongs to the recorder: it must not type, move focus,
                // open the window menu or change the system volume.
                return LRESULT(0);
            }
        }
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR | WM_APPCOMMAND
            if RECORDER.with_borrow(Option::is_some) =>
        {
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: removing our own subclass from the window being destroyed.
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(recorder_hook), RECORDER_SUBCLASS) };
        }
        _ => {}
    }
    // SAFETY: forwarding to the next procedure in this window's chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// While recording, every key press in `window` goes to `on_key` as its
/// physical virtual-key code and modifiers, before any layout turns it into a
/// character. `on_key` runs inside the window procedure: defer UI work.
pub fn begin_capture(
    window: &slint::Window,
    on_key: impl Fn(u16, Modifiers) + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = hwnd_of(window).ok_or("Window unavailable for key capture")?;
    RECORDER.set(Some(Box::new(on_key)));
    // SAFETY: the app's own live window on this UI thread; same id updates in place.
    if !unsafe { SetWindowSubclass(hwnd, Some(recorder_hook), RECORDER_SUBCLASS, 0) }.as_bool() {
        RECORDER.set(None);
        return Err("Cannot capture keys".into());
    }
    Ok(())
}

fn hwnd_of(window: &slint::Window) -> Option<HWND> {
    use slint::winit_030::{
        WinitWindowAccessor,
        winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
    };
    window
        .with_winit_window(|native| match native.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        })
        .flatten()
}

/// Development probes: post a real WM_KEYDOWN for `key` to the window, so the
/// physical capture path itself is exercised (modifier state is the live one).
pub fn post_key_down(window: &slint::Window, key: u16) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    hwnd_of(window).is_some_and(|hwnd| {
        // SAFETY: posting a key notification to the app's own window.
        unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(usize::from(key)), LPARAM(1)) }.is_ok()
    })
}

/// Stop recording; keys reach the window normally again.
pub fn end_capture() {
    RECORDER.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_reports_conflicts_and_releases_on_drop() {
        // An unusual chord that no shell or app should own.
        let key = Hotkey::parse("Ctrl+Alt+Shift+Win+F24").unwrap();
        let first = Hotkeys::start(|_| {}).unwrap();
        assert_eq!(first.set([Some(key), None]), [true, true]);
        // A second owner of the same chord is refused: that is the conflict message path.
        let second = Hotkeys::start(|_| {}).unwrap();
        assert_eq!(second.set([None, Some(key)]), [true, false]);
        drop(first);
        // Once released, the chord is free again.
        assert_eq!(second.set([None, Some(key)]), [true, true]);
        assert_eq!(second.set([None, None]), [true, true]);
    }
}
