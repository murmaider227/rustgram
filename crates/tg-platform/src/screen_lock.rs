//! Whether the screen of the system is locked (`Core::App().screenIsLocked()`).
//!
//! Port origin: `platform/win/main_window_win.cpp` (`WTSRegisterSessionNotification`),
//! `platform/win/integration_win.cpp` (`WM_WTSSESSION_CHANGE`) and
//! `platform/linux/integration_linux.cpp` (`setScreenIsLocked`). Telegram Desktop asks the desktop
//! portal on Linux, which only packaged apps can; here the screen saver and logind are heard.

use crate::error::Result;

type OnChange = Box<dyn Fn(bool) + Send + Sync>;

/// Calls `on_change` with `true` when the screen gets locked and with `false` when it is open again,
/// on a thread of its own. The watcher lives as long as the process.
pub fn watch(on_change: impl Fn(bool) + Send + Sync + 'static) -> Result<()> {
    platform::watch(Box::new(on_change))
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WTS_SESSION_LOCK,
        WTS_SESSION_LOGOFF, WTS_SESSION_LOGON, WTS_SESSION_UNLOCK,
    };
    use windows::core::{PCWSTR, w};

    use super::OnChange;
    use crate::error::{PlatformError, Result};

    const CLASS: PCWSTR = w!("RustgramScreenLockWatcher");

    thread_local! {
        static ON_CHANGE: RefCell<Option<OnChange>> = const { RefCell::new(None) };
    }

    pub(super) fn watch(on_change: OnChange) -> Result<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("tg-screen-lock".into())
            .spawn(move || {
                ON_CHANGE.with(|slot| *slot.borrow_mut() = Some(on_change));
                let watched = open_window();
                let failed = watched.is_err();
                let _ = tx.send(watched);
                if failed {
                    return;
                }
                let mut msg = MSG::default();
                // SAFETY: Message loop of this thread's window.
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    // SAFETY: `msg` was filled by `GetMessageW`.
                    unsafe { DispatchMessageW(&msg) };
                }
            })?;
        rx.recv()
            .unwrap_or_else(|_| Err(PlatformError::last_win32("screen lock watcher")))
    }

    fn open_window() -> Result<()> {
        // SAFETY: Module handle of the current executable.
        let instance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` is valid for the call; registering it twice is harmless.
        unsafe { RegisterClassExW(&class) };
        // SAFETY: An invisible window that is never shown.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(|e| PlatformError::from_win("CreateWindowExW(screen lock)", e))?;
        // SAFETY: `hwnd` is the window of this thread; it lives as long as the process.
        unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            .map_err(|e| PlatformError::from_win("WTSRegisterSessionNotification", e))
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_WTSSESSION_CHANGE {
            let locked = match u32::try_from(wparam.0) {
                Ok(WTS_SESSION_LOCK | WTS_SESSION_LOGOFF) => Some(true),
                Ok(WTS_SESSION_UNLOCK | WTS_SESSION_LOGON) => Some(false),
                _ => None,
            };
            if let Some(locked) = locked {
                ON_CHANGE.with(|slot| {
                    if let Some(on_change) = &*slot.borrow() {
                        on_change(locked);
                    }
                });
            }
            return LRESULT(0);
        }
        // SAFETY: Default handling with the arguments the system passed.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::OnChange;
    use crate::error::Result;

    pub(super) fn watch(on_change: OnChange) -> Result<()> {
        crate::linux::screen_lock::watch(on_change)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::OnChange;
    use crate::error::Result;

    pub(super) fn watch(_: OnChange) -> Result<()> {
        Ok(())
    }
}
