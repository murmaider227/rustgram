//! The lock screen of the system, as every window sees it (`Core::App().screenIsLocked()`).
//!
//! The state is with the egui context and not in a global: a test has a screen of its own.

/// Behind the lock screen nobody sees anything: no message counts as seen or is marked as read.
#[must_use]
pub fn is_screen_locked(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(id())).unwrap_or(false)
}

/// `Application::setScreenIsLocked`. May be called from any thread.
pub fn set_screen_locked(ctx: &egui::Context, locked: bool) {
    ctx.data_mut(|data| data.insert_temp(id(), locked));
    // What came meanwhile is read when somebody is back.
    ctx.request_repaint();
}

fn id() -> egui::Id {
    egui::Id::unique("system_screen_locked")
}
