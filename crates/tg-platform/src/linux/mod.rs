//! Linux versions of the platform services (X11 and Wayland desktops).

pub(crate) mod appearance;
#[cfg(test)]
mod bus_message_tests;
pub mod desktop;
pub(crate) mod notifications;
pub(crate) mod screen_lock;
pub(crate) mod single_instance;
pub(crate) mod system;
pub(crate) mod time_format;
pub(crate) mod tray;
