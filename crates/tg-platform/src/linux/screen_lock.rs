//! The lock screen of a Linux desktop: `ActiveChanged` of its screen saver on the session bus, and
//! `LockedHint` of the session at logind on the system bus. A desktop has one of them or both.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tracing::debug;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{MatchRule, message};

use crate::error::Result;

type OnChange = Box<dyn Fn(bool) + Send + Sync>;

/// The screen savers that tell when they are shown.
const SCREEN_SAVERS: [&str; 4] = [
    "org.freedesktop.ScreenSaver",
    "org.gnome.ScreenSaver",
    "org.cinnamon.ScreenSaver",
    "org.mate.ScreenSaver",
];
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Who says so.
#[derive(Debug, Clone, Copy)]
enum Source {
    ScreenSaver,
    Session,
}

/// Locked is what one of them calls locked.
struct Lock {
    says: Mutex<[bool; 2]>,
    on_change: OnChange,
}

impl Lock {
    fn told(&self, source: Source, locked: bool) {
        let mut says = self.says.lock().unwrap_or_else(PoisonError::into_inner);
        let before = says.contains(&true);
        says[source as usize] = locked;
        let now = says.contains(&true);
        if before != now {
            // With the lock: two changes keep their order.
            (self.on_change)(now);
        }
    }
}

pub(crate) fn watch(on_change: OnChange) -> Result<()> {
    let lock = Arc::new(Lock {
        says: Mutex::default(),
        on_change,
    });
    let session = Arc::clone(&lock);
    std::thread::Builder::new()
        .name("tg-screen-saver".into())
        .spawn(move || {
            let heard = Connection::session().and_then(|bus| hear_screen_saver(&bus, &lock));
            debug!(result = ?heard, "the screen saver is not heard any more");
        })?;
    std::thread::Builder::new()
        .name("tg-session-lock".into())
        .spawn(move || {
            let heard = Connection::system().and_then(|bus| hear_session(&bus, &session));
            debug!(result = ?heard, "logind is not heard any more");
        })?;
    Ok(())
}

fn hear_screen_saver(bus: &Connection, lock: &Lock) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .member("ActiveChanged")?
        .build();
    for message in MessageIterator::for_match_rule(rule, bus, None)? {
        let message = message?;
        let header = message.header();
        let from = header.interface().map(|name| name.as_str());
        if from.is_some_and(|from| SCREEN_SAVERS.contains(&from))
            && let Ok(active) = message.body().deserialize::<bool>()
        {
            lock.told(Source::ScreenSaver, active);
        }
    }
    Ok(())
}

fn hear_session(bus: &Connection, lock: &Lock) -> zbus::Result<()> {
    // `auto` is the session of the caller, but the signals come from its real path.
    let auto = format!("{LOGIND_PATH}/session/auto");
    let id: String = Proxy::new(bus, LOGIND, auto, LOGIND_SESSION)?.get_property("Id")?;
    let manager = Proxy::new(bus, LOGIND, LOGIND_PATH, "org.freedesktop.login1.Manager")?;
    let path: OwnedObjectPath = manager.call("GetSession", &(id,))?;
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(LOGIND)?
        .path(path.clone())?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .build();
    let changes = MessageIterator::for_match_rule(rule, bus, None)?;
    let now: OwnedValue =
        Proxy::new(bus, LOGIND, path, PROPERTIES)?.call("Get", &(LOGIND_SESSION, "LockedHint"))?;
    lock.told(Source::Session, bool::try_from(now).unwrap_or(false));
    for message in changes {
        let message = message?;
        type Changed = (String, HashMap<String, OwnedValue>, Vec<String>);
        let Ok((_, mut changed, _)) = message.body().deserialize::<Changed>() else {
            continue;
        };
        if let Some(locked) = changed.remove("LockedHint")
            && let Ok(locked) = bool::try_from(locked)
        {
            lock.told(Source::Session, locked);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use zbus::blocking::connection;

    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    fn lock() -> (Arc<Lock>, Receiver<bool>) {
        let (tx, rx) = channel();
        let on_change: OnChange = Box::new(move |locked| {
            let _ = tx.send(locked);
        });
        let says = Mutex::default();
        (Arc::new(Lock { says, on_change }), rx)
    }

    #[test]
    fn the_screen_is_locked_while_one_of_them_says_so() {
        let (lock, told) = lock();
        lock.told(Source::Session, false);
        lock.told(Source::ScreenSaver, true);
        lock.told(Source::Session, true);
        lock.told(Source::ScreenSaver, false);
        lock.told(Source::Session, false);
        assert_eq!(told.try_iter().collect::<Vec<_>>(), [true, false]);
    }

    struct Session(bool);

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        #[zbus(property)]
        fn id(&self) -> String {
            "7".to_owned()
        }

        #[zbus(property)]
        fn locked_hint(&self) -> bool {
            self.0
        }

        #[zbus(property)]
        fn set_locked_hint(&mut self, locked: bool) {
            self.0 = locked;
        }
    }

    struct Manager;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        fn get_session(&self, id: String) -> OwnedObjectPath {
            assert_eq!(id, "7");
            OwnedObjectPath::try_from(SESSION).expect("path")
        }
    }

    const SESSION: &str = "/org/freedesktop/login1/session/_37";

    /// With servers of our own on a private bus (`RUSTGRAM_TEST_DBUS=1 dbus-run-session`): the lock
    /// screen of the computer has nothing to do with it.
    #[test]
    fn the_screen_saver_and_logind_are_heard() {
        if std::env::var_os("RUSTGRAM_TEST_DBUS").is_none() {
            println!("skipped: RUSTGRAM_TEST_DBUS is not set");
            return;
        }
        let server = connection::Builder::session()
            .and_then(|bus| bus.serve_at("/org/freedesktop/login1/session/auto", Session(false)))
            .and_then(|bus| bus.serve_at(SESSION, Session(true)))
            .and_then(|bus| bus.serve_at(LOGIND_PATH, Manager))
            .and_then(|bus| bus.name(LOGIND))
            .and_then(connection::Builder::build)
            .expect("server");
        let bus = Connection::session().expect("bus");
        let (hears, told) = lock();
        let (own, lock) = (bus.clone(), Arc::clone(&hears));
        std::thread::spawn(move || hear_session(&own, &lock));
        assert_eq!(told.recv_timeout(WAIT), Ok(true), "locked at the start");
        let session = Proxy::new(&server, LOGIND, SESSION, LOGIND_SESSION).expect("proxy");
        session.set_property("LockedHint", false).expect("unlock");
        assert_eq!(told.recv_timeout(WAIT), Ok(false));

        std::thread::spawn(move || hear_screen_saver(&bus, &hears));
        let says = |interface: &str, active: bool| {
            let nobody = None::<&str>;
            let path = "/org/gnome/ScreenSaver";
            server
                .emit_signal(nobody, path, interface, "ActiveChanged", &(active,))
                .expect("signal");
        };
        // The watcher may not listen yet.
        let locked = (0..200).any(|_| {
            says("org.gnome.ScreenSaver", true);
            told.recv_timeout(Duration::from_millis(50)) == Ok(true)
        });
        assert!(locked);
        says("com.example.Music", false);
        says("org.gnome.ScreenSaver", false);
        assert_eq!(told.recv_timeout(WAIT), Ok(false));
        assert!(told.try_recv().is_err());
    }
}
