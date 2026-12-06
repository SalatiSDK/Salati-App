//! A hidden top-level window receives Windows broadcasts without a polling timer.
use super::super::DesktopEvent;
use std::{marker::PhantomData, panic::AssertUnwindSafe, rc::Rc, time::Duration};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HANDLE,
            HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::WindowsAndMessaging::{
            CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW,
            GWLP_USERDATA, GetWindowLongPtrW, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
            PBT_APMSUSPEND, PostMessageW, RegisterClassW, SetWindowLongPtrW, WINDOW_STYLE, WM_APP,
            WM_DEVICECHANGE, WM_NCCREATE, WM_NCDESTROY, WM_POWERBROADCAST, WM_SETTINGCHANGE,
            WM_TIMECHANGE, WNDCLASSW, WS_EX_TOOLWINDOW,
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

const CLASS_NAME: PCWSTR = w!("Salati.Foundation.Host.v1");
const SHOW_MAIN: u32 = WM_APP + 57;
const QUIT_MAIN: u32 = WM_APP + 58;

pub struct InstanceGuard {
    handle: HANDLE,
    _thread_bound: PhantomData<Rc<()>>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: this guard owns the valid handle returned by CreateMutexW.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

pub enum InstanceClaim {
    Primary(InstanceGuard),
    Existing,
}

pub fn claim_instance(key: &str) -> Result<InstanceClaim> {
    let name = HSTRING::from(format!("Local\\SLT4.Salati.{key}"));
    // SAFETY: name remains alive throughout the call; default per-user security.
    let handle = unsafe { CreateMutexW(None, false, &name)? };
    // Must read last-error immediately after successful CreateMutexW.
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let guard = InstanceGuard {
        handle,
        _thread_bound: PhantomData,
    };
    if already_exists {
        drop(guard);
        Ok(InstanceClaim::Existing)
    } else {
        Ok(InstanceClaim::Primary(guard))
    }
}

fn host_title(key: &str) -> HSTRING {
    HSTRING::from(format!("SLT4.Salati.{key}"))
}

/// Only requests that the existing instance show its UI; carries no file paths or commands.
pub fn notify_existing(key: &str) -> Result<()> {
    let title = host_title(key);
    let mut last_error = None;
    // The first process may own the mutex before it finishes creating its host window.
    for _ in 0..200 {
        // SAFETY: both class and title are live terminated UTF-16 strings.
        match unsafe { FindWindowW(CLASS_NAME, &title) } {
            Ok(hwnd) => {
                // SAFETY: the found app-owned HWND receives a message with no pointers.
                return unsafe { PostMessageW(Some(hwnd), SHOW_MAIN, WPARAM(0), LPARAM(0)) };
            }
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(last_error.unwrap_or_else(windows::core::Error::from_thread))
}

/// True while a Salati with this key holds its instance mutex.
pub fn is_running(key: &str) -> bool {
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let name = HSTRING::from(format!("Local\\SLT4.Salati.{key}"));
    // SAFETY: name stays alive for the call; the opened handle is closed at once.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            true
        }
        Err(_) => false,
    }
}

/// Asks a running Salati to exit (used by the installer before an upgrade or
/// uninstall). Returns false when none is running. Carries no data.
pub fn request_quit(key: &str) -> bool {
    let title = host_title(key);
    // SAFETY: both class and title are live terminated UTF-16 strings; the
    // found app-owned HWND receives a message with no pointers.
    match unsafe { FindWindowW(CLASS_NAME, &title) } {
        Ok(hwnd) => unsafe { PostMessageW(Some(hwnd), QUIT_MAIN, WPARAM(0), LPARAM(0)) }.is_ok(),
        Err(_) => false,
    }
}

struct HostState {
    callback: Box<dyn Fn(DesktopEvent)>,
}

/// Must be created, pumped and destroyed on its owning thread.
pub struct DesktopHost {
    hwnd: HWND,
    _state: Box<HostState>,
    _thread_bound: PhantomData<Rc<()>>,
}

impl DesktopHost {
    pub fn new(key: &str, callback: impl Fn(DesktopEvent) + 'static) -> Result<Self> {
        // SAFETY: query the current module; no borrowed pointer is retained.
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None)? }.0);
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // SAFETY: callback and class name have static lifetimes.
        if unsafe { RegisterClassW(&class) } == 0
            && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
        {
            return Err(windows::core::Error::from_thread());
        }
        let mut state = Box::new(HostState {
            callback: Box::new(callback),
        });
        let title = host_title(key);
        // SAFETY: state is heap-stable. It lives until DestroyWindow returns in Drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS_NAME,
                &title,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                Some((&mut *state as *mut HostState).cast()),
            )?
        };
        Ok(Self {
            hwnd,
            _state: state,
            _thread_bound: PhantomData,
        })
    }
}

impl Drop for DesktopHost {
    fn drop(&mut self) {
        // SAFETY: !Send guard ensures destruction on the owner thread; state is still alive.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: Windows supplies CREATESTRUCTW synchronously for WM_NCCREATE.
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
    } else if message == WM_NCDESTROY {
        // No message can dereference the state through this HWND after teardown.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }
    let event = match message {
        SHOW_MAIN => Some(DesktopEvent::ShowMain),
        QUIT_MAIN => Some(DesktopEvent::Quit),
        WM_TIMECHANGE | WM_SETTINGCHANGE => Some(DesktopEvent::TimeChanged),
        WM_DEVICECHANGE => Some(DesktopEvent::DeviceChanged),
        WM_POWERBROADCAST if wparam.0 == PBT_APMSUSPEND as usize => Some(DesktopEvent::Suspending),
        WM_POWERBROADCAST
            if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize
                || wparam.0 == PBT_APMRESUMESUSPEND as usize =>
        {
            Some(DesktopEvent::Resumed)
        }
        _ => None,
    };
    if let Some(event) = event {
        // SAFETY: pointer is set at creation and cleared before the boxed state is dropped.
        let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const HostState;
        if !state.is_null()
            && std::panic::catch_unwind(AssertUnwindSafe(|| {
                unsafe { &*state }.callback.as_ref()(event);
            }))
            .is_err()
        {
            eprintln!("Salati Windows event callback panicked");
        }
    }
    // SAFETY: forward unhandled/notification messages without retaining borrowed data.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        sync::atomic::{AtomicU64, Ordering},
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };

    fn key() -> String {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            "test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn kernel_mutex_prevents_duplicate_instance_and_releases_on_drop() {
        let key = key();
        let InstanceClaim::Primary(first) = claim_instance(&key).unwrap() else {
            panic!("First claim must own the instance");
        };
        assert!(matches!(
            claim_instance(&key).unwrap(),
            InstanceClaim::Existing
        ));
        drop(first);
        assert!(matches!(
            claim_instance(&key).unwrap(),
            InstanceClaim::Primary(_)
        ));
    }

    #[test]
    fn native_dispatch_delivers_clock_resume_suspend_device_and_restore_requests() {
        let key = key();
        let received = Rc::new(RefCell::new(Vec::new()));
        let output = received.clone();
        let host = DesktopHost::new(&key, move |event| output.borrow_mut().push(event)).unwrap();
        received.borrow_mut().clear(); // Ignore any creation-time OS broadcasts.
        // These messages test dispatch without sleeping the PC or changing its clock.
        unsafe {
            PostMessageW(Some(host.hwnd), WM_TIMECHANGE, WPARAM(0), LPARAM(0)).unwrap();
            PostMessageW(
                Some(host.hwnd),
                WM_POWERBROADCAST,
                WPARAM(PBT_APMSUSPEND as usize),
                LPARAM(0),
            )
            .unwrap();
            PostMessageW(
                Some(host.hwnd),
                WM_POWERBROADCAST,
                WPARAM(PBT_APMRESUMEAUTOMATIC as usize),
                LPARAM(0),
            )
            .unwrap();
            PostMessageW(Some(host.hwnd), WM_DEVICECHANGE, WPARAM(0), LPARAM(0)).unwrap();
        }
        notify_existing(&key).unwrap();
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, Some(host.hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        assert_eq!(
            *received.borrow(),
            [
                DesktopEvent::TimeChanged,
                DesktopEvent::Suspending,
                DesktopEvent::Resumed,
                DesktopEvent::DeviceChanged,
                DesktopEvent::ShowMain,
            ]
        );
    }
}
