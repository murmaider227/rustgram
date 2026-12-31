//! Light or dark and the accent color of a Linux desktop: `org.freedesktop.appearance` of the
//! settings portal.
//!
//! Port of `IsDarkMode` in `Telegram/SourceFiles/platform/linux/specific_linux.cpp` and of
//! `_darkModeWatcher` in `integration_linux.cpp`.

use std::sync::{Mutex, Once, OnceLock, PoisonError};

use tracing::debug;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, message};

use crate::system_info::RgbaColor;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";
const ACCENT_COLOR: &str = "accent-color";

/// `QPalette::Highlight` of a desktop that names no color (`qt_fusionPalette` in Qt).
const QT_HIGHLIGHT: RgbaColor = RgbaColor {
    r: 48,
    g: 140,
    b: 198,
    a: 255,
};

/// What the desktop says; `None` is what it does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Appearance {
    dark: Option<bool>,
    accent: Option<RgbaColor>,
    /// It was asked, or there is nobody to ask.
    is_asked: bool,
}

impl Appearance {
    fn told(&mut self, key: &str, value: &Value<'_>) {
        match key {
            COLOR_SCHEME => self.dark = color_scheme(value),
            ACCENT_COLOR => self.accent = accent_color(value),
            _ => {}
        }
    }

    /// `ChatBackground::start`: a desktop that does not say it is as light as the palette of Qt.
    fn is_dark(self) -> Option<bool> {
        self.dark.or(self.is_asked.then_some(false))
    }

    /// `SystemAccentColor`: the palette of Qt always has one.
    fn accent_or_qt(self) -> Option<RgbaColor> {
        self.accent.or(self.is_asked.then_some(QT_HIGHLIGHT))
    }
}

static NOW: Mutex<Appearance> = Mutex::new(Appearance {
    dark: None,
    accent: None,
    is_asked: false,
});

static ON_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Calls `told` after each change, from another thread. Only the first one is kept.
pub(crate) fn on_change(told: Box<dyn Fn() + Send + Sync>) {
    let _ = ON_CHANGE.set(told);
}

/// The first question starts the watching, so nobody is asked in a program that never reads it.
fn now() -> Appearance {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("tg-appearance".into())
            .spawn(|| {
                let heard = Connection::session().and_then(|bus| watch(&bus, &NOW));
                debug!(result = ?heard, "the look of the desktop is not heard any more");
                asked(&NOW);
            });
        if let Err(err) = spawned {
            debug!(%err, "the look of the desktop is not watched");
        }
    });
    *NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn is_dark_mode() -> Option<bool> {
    now().is_dark()
}

pub(crate) fn accent() -> Option<RgbaColor> {
    now().accent_or_qt()
}

/// The desktop has said what it says.
fn asked(now: &Mutex<Appearance>) {
    let mut now = now.lock().unwrap_or_else(PoisonError::into_inner);
    let is_new = !std::mem::replace(&mut now.is_asked, true);
    drop(now);
    if is_new && let Some(told) = ON_CHANGE.get() {
        told();
    }
}

fn watch(bus: &Connection, now: &Mutex<Appearance>) -> zbus::Result<()> {
    let tell = |key: &str, value: &Value<'_>| {
        let mut now = now.lock().unwrap_or_else(PoisonError::into_inner);
        let before = *now;
        now.told(key, value);
        let changed = *now != before;
        drop(now);
        if changed && let Some(told) = ON_CHANGE.get() {
            told();
        }
    };
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(PORTAL)?
        .path(PORTAL_PATH)?
        .interface(SETTINGS)?
        .member("SettingChanged")?
        .build();
    let changes = MessageIterator::for_match_rule(rule, bus, None)?;
    let portal = Proxy::new(bus, PORTAL, PORTAL_PATH, SETTINGS)?;
    for key in [COLOR_SCHEME, ACCENT_COLOR] {
        // `ReadOne` is missing in old portals; `Read` puts the value in one more variant.
        let value: zbus::Result<OwnedValue> = portal
            .call("ReadOne", &(APPEARANCE, key))
            .or_else(|_| portal.call("Read", &(APPEARANCE, key)));
        match value {
            Ok(value) => tell(key, &value),
            Err(err) => debug!(%err, key, "the desktop does not say it"),
        }
    }
    asked(now);
    for message in changes {
        let message = message?;
        let body = message.body();
        if let Ok((group, key, value)) = body.deserialize::<(&str, &str, Value<'_>)>()
            && group == APPEARANCE
        {
            tell(key, &value);
        }
    }
    Ok(())
}

fn plain<'a, 'v>(value: &'a Value<'v>) -> &'a Value<'v> {
    match value {
        Value::Value(inner) => plain(inner),
        value => value,
    }
}

/// 1 is dark; 0 (no preference) and 2 are light, as in `IsDarkMode`.
fn color_scheme(value: &Value<'_>) -> Option<bool> {
    match plain(value) {
        Value::U32(scheme) => Some(*scheme == 1),
        _ => None,
    }
}

/// Red, green and blue from 0 to 1; a number outside of that means that no color is set.
fn accent_color(value: &Value<'_>) -> Option<RgbaColor> {
    let Value::Structure(color) = plain(value) else {
        return None;
    };
    let part = |value: &Value<'_>| match value {
        Value::F64(part) if (0.0..=1.0).contains(part) => Some((part * 255.0).round() as u8),
        _ => None,
    };
    let [r, g, b] = color.fields() else {
        return None;
    };
    Some(RgbaColor {
        r: part(r)?,
        g: part(g)?,
        b: part(b)?,
        a: 255,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use zbus::blocking::connection;

    use super::*;

    const BLUE: RgbaColor = RgbaColor {
        r: 0,
        g: 128,
        b: 255,
        a: 255,
    };

    #[test]
    fn the_values_of_the_portal_are_read() {
        assert_eq!(color_scheme(&Value::U32(0)), Some(false));
        assert_eq!(color_scheme(&Value::U32(1)), Some(true));
        assert_eq!(color_scheme(&Value::U32(2)), Some(false));
        let nested = Value::Value(Box::new(Value::U32(1)));
        assert_eq!(color_scheme(&nested), Some(true), "`Read` nests it");
        assert_eq!(color_scheme(&Value::from("dark")), None);
        assert_eq!(accent_color(&Value::from((0.0, 0.5, 1.0))), Some(BLUE));
        assert_eq!(accent_color(&Value::from((-1.0, -1.0, -1.0))), None);
        assert_eq!(accent_color(&Value::from((0.0, f64::NAN, 1.0))), None);
        assert_eq!(accent_color(&Value::from((0.0, 1.0))), None);
        assert_eq!(accent_color(&Value::U32(1)), None);
    }

    #[test]
    fn a_desktop_that_says_nothing_has_the_palette_of_qt() {
        let mut now = Appearance::default();
        assert_eq!(now.is_dark(), None, "it was not asked yet");
        assert_eq!(now.accent_or_qt(), None);
        now.is_asked = true;
        assert_eq!(now.is_dark(), Some(false));
        assert_eq!(now.accent_or_qt(), Some(QT_HIGHLIGHT));
        now.told(COLOR_SCHEME, &Value::U32(1));
        now.told(ACCENT_COLOR, &Value::from((0.0, 0.5, 1.0)));
        assert_eq!(now.is_dark(), Some(true));
        assert_eq!(now.accent_or_qt(), Some(BLUE));
    }

    struct Portal;

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, group: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
            assert_eq!(group, APPEARANCE);
            let value = match key {
                COLOR_SCHEME => Value::U32(1),
                _ => return Err(zbus::fdo::Error::Failed("not found".to_owned())),
            };
            value
                .try_to_owned()
                .map_err(|err| zbus::fdo::Error::Failed(err.to_string()))
        }
    }

    /// With a portal of our own on a private bus (`RUSTGRAM_TEST_DBUS=1 dbus-run-session`).
    #[test]
    fn a_change_of_the_desktop_is_heard() {
        if std::env::var_os("RUSTGRAM_TEST_DBUS").is_none() {
            println!("skipped: RUSTGRAM_TEST_DBUS is not set");
            return;
        }
        static HEARD: Mutex<Appearance> = Mutex::new(Appearance {
            dark: None,
            accent: None,
            is_asked: false,
        });
        let server = connection::Builder::session()
            .and_then(|bus| bus.serve_at(PORTAL_PATH, Portal))
            .and_then(|bus| bus.name(PORTAL))
            .and_then(connection::Builder::build)
            .expect("portal");
        let bus = Connection::session().expect("bus");
        std::thread::spawn(move || watch(&bus, &HEARD));
        let wait = |dark, accent| {
            let until = Instant::now() + Duration::from_secs(10);
            while {
                let now = *HEARD.lock().expect("lock");
                (now.dark, now.accent) != (dark, accent)
            } {
                assert!(Instant::now() < until, "not heard: {dark:?} {accent:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(Some(true), None);
        let says = |group: &str, key: &str, value: Value<'_>| {
            let body = (group, key, value);
            server
                .emit_signal(None::<&str>, PORTAL_PATH, SETTINGS, "SettingChanged", &body)
                .expect("signal");
        };
        says("org.gnome.desktop.interface", COLOR_SCHEME, Value::U32(2));
        says(APPEARANCE, ACCENT_COLOR, Value::from((0.0, 0.5, 1.0)));
        wait(Some(true), Some(BLUE));
        says(APPEARANCE, COLOR_SCHEME, Value::U32(2));
        says(APPEARANCE, ACCENT_COLOR, Value::from((2.0, 2.0, 2.0)));
        wait(Some(false), None);
    }
}
