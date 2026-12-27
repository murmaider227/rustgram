//! Where the pointer is on the screen. While files are dragged over a window the system sends it no
//! pointer events, so it has to be asked.

/// The pointer in pixels of the whole desktop; `None` where the system does not tell (Wayland).
#[must_use]
pub fn position() -> Option<(f64, f64)> {
    imp::position()
}

/// The window of this application that the person works in (`HWND`); `None` if it is another program's, and
/// on other systems.
#[must_use]
pub fn active_window() -> Option<std::num::NonZeroIsize> {
    imp::active_window()
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    };

    pub fn active_window() -> Option<std::num::NonZeroIsize> {
        // SAFETY: plain query without arguments.
        let window = unsafe { GetForegroundWindow() };
        let mut process = 0;
        // SAFETY: `process` lives through the call; a null or closed window is answered with 0.
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        std::num::NonZeroIsize::new(window.0 as isize).filter(|_| process == std::process::id())
    }

    pub fn position() -> Option<(f64, f64)> {
        let mut point = POINT::default();
        // SAFETY: `point` lives through the call, which only writes to it.
        unsafe { GetCursorPos(&mut point) }.ok()?;
        Some((f64::from(point.x), f64::from(point.y)))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::OnceLock;

    pub const fn active_window() -> Option<std::num::NonZeroIsize> {
        None
    }

    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, Window};
    use x11rb::rust_connection::RustConnection;

    pub fn position() -> Option<(f64, f64)> {
        static SERVER: OnceLock<Option<(RustConnection, Window)>> = OnceLock::new();
        let (server, root) = SERVER.get_or_init(connect).as_ref()?;
        let pointer = server.query_pointer(*root).ok()?.reply().ok()?;
        Some((f64::from(pointer.root_x), f64::from(pointer.root_y)))
    }

    fn connect() -> Option<(RustConnection, Window)> {
        let (server, screen) = x11rb::connect(None).ok()?;
        let root = server.setup().roots.get(screen)?.root;
        Some((server, root))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub const fn position() -> Option<(f64, f64)> {
        None
    }

    pub const fn active_window() -> Option<std::num::NonZeroIsize> {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    /// `xvfb-run -a cargo test -p tg-platform pointer -- --ignored`.
    #[test]
    #[ignore = "needs an X server"]
    fn the_x_server_tells_where_the_pointer_is() {
        let (x, y) = super::position().expect("the pointer");
        assert!(x >= 0.0 && y >= 0.0);
    }
}
