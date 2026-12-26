//! Tells the app that the user logs out or the computer shuts down, so it can quit properly
//! instead of being killed (tdesktop gets this from Qt's session manager and `aboutToQuit`).
//!
//! Windows asks every top-level window with `WM_ENDSESSION`; Linux desktops and systemd send
//! `SIGTERM`. Neither reaches winit's event loop.

use crate::error::Result;

/// Calls `on_end` once, on a thread of its own, when the session ends. The system waits for the
/// callback for a few seconds before it kills the process, so the callback may block until the app
/// has quit. The watcher lives as long as the process.
pub fn watch(on_end: impl FnOnce() + Send + 'static) -> Result<()> {
    platform::watch(Box::new(on_end)).map(drop)
}

type OnEnd = Box<dyn FnOnce() + Send>;

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_ENDSESSION, WNDCLASSEXW,
    };
    use windows::core::{PCWSTR, w};

    use super::OnEnd;
    use crate::error::{PlatformError, Result};

    const CLASS: PCWSTR = w!("RustgramSessionEndWatcher");

    thread_local! {
        static ON_END: RefCell<Option<OnEnd>> = const { RefCell::new(None) };
    }

    /// Returns the handle of the watcher's window.
    pub(super) fn watch(on_end: OnEnd) -> Result<isize> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("tg-session-end".into())
            .spawn(move || {
                ON_END.with(|slot| *slot.borrow_mut() = Some(on_end));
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
                // SAFETY: An invisible top-level window: message-only windows get no
                // `WM_ENDSESSION`.
                let created = unsafe {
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
                .map(|hwnd| hwnd.0 as isize)
                .map_err(|e| PlatformError::from_win("CreateWindowExW(session end)", e));
                let failed = created.is_err();
                let _ = tx.send(created);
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
            .unwrap_or_else(|_| Err(PlatformError::last_win32("session end watcher")))
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // `wparam` is zero when another app stopped the shutdown.
        if msg == WM_ENDSESSION && wparam.0 != 0 {
            let on_end = ON_END.with(|slot| slot.borrow_mut().take());
            if let Some(on_end) = on_end {
                on_end();
            }
            return LRESULT(0);
        }
        // SAFETY: Default handling with the arguments the system passed. It agrees to
        // `WM_QUERYENDSESSION`.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(unix)]
mod platform {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;

    use super::OnEnd;
    use crate::error::Result;

    pub(super) fn watch(on_end: OnEnd) -> Result<()> {
        let mut signals = Signals::new([SIGTERM, SIGINT, SIGHUP])?;
        std::thread::Builder::new()
            .name("tg-session-end".into())
            .spawn(move || {
                if signals.forever().next().is_some() {
                    on_end();
                }
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    #[cfg(windows)]
    #[test]
    fn end_of_the_windows_session_calls_back_once_and_a_cancelled_one_does_not() {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            SendMessageW, WM_ENDSESSION, WM_QUERYENDSESSION,
        };

        let (tx, rx) = mpsc::channel();
        let hwnd = super::platform::watch(Box::new(move || {
            let _ = tx.send(());
        }))
        .expect("watcher");
        let send = |msg, wparam| {
            // SAFETY: The window belongs to this process; only it gets the message.
            unsafe {
                SendMessageW(
                    HWND(hwnd as *mut _),
                    msg,
                    Some(WPARAM(wparam)),
                    Some(LPARAM(0)),
                )
            }
            .0
        };
        assert_eq!(send(WM_QUERYENDSESSION, 0), 1, "the shutdown may go on");
        send(WM_ENDSESSION, 0);
        assert!(rx.try_recv().is_err(), "the shutdown was cancelled");
        send(WM_ENDSESSION, 1);
        rx.recv_timeout(Duration::from_secs(20)).expect("called");
        send(WM_ENDSESSION, 1);
        assert!(rx.recv_timeout(Duration::from_secs(20)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn sigterm_calls_back() {
        let (tx, rx) = mpsc::channel();
        super::watch(move || {
            let _ = tx.send(());
        })
        .expect("watcher");
        signal_hook::low_level::raise(signal_hook::consts::SIGTERM).expect("raise");
        rx.recv_timeout(Duration::from_secs(20)).expect("called");
    }
}
