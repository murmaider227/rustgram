//! Runs the notifications against a server of our own on a private session bus:
//! `RUSTGRAM_TEST_DBUS=1 dbus-run-session -- cargo test -p tg-platform`. Without the variable the test is
//! skipped, so it never talks to the desktop of the person running it.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use zbus::blocking::{Connection, connection};
use zbus::zvariant::OwnedValue;

use super::*;
use crate::notifications::{ContextId, ToastAction};

const WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Notify {
        replaces: u32,
        title: String,
    },
    /// The buttons and the picture of a notification without a text of its own.
    Bare {
        replaces: u32,
        text: String,
        actions: Vec<String>,
        has_picture: bool,
    },
    Close(u32),
}

/// What a notification tells while the program is locked.
const HIDDEN: &str = "a new message";

struct Server {
    calls: Sender<Call>,
    last_id: u32,
    inhibited: bool,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[zbus(property)]
    fn inhibited(&self) -> bool {
        self.inhibited
    }

    #[zbus(property)]
    fn set_inhibited(&mut self, inhibited: bool) {
        self.inhibited = inhibited;
    }

    fn get_capabilities(&self) -> Vec<String> {
        ["actions", "body-markup", ACTION_REPLY]
            .map(str::to_owned)
            .to_vec()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the signature of the D-Bus method"
    )]
    fn notify(
        &mut self,
        _app_name: String,
        replaces_id: u32,
        _icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let _ = self.calls.send(if body == HIDDEN {
            Call::Bare {
                replaces: replaces_id,
                text: format!("{summary}: {body}"),
                actions,
                has_picture: hints.contains_key("image-path"),
            }
        } else {
            Call::Notify {
                replaces: replaces_id,
                title: summary,
            }
        });
        if replaces_id != 0 {
            return replaces_id;
        }
        self.last_id += 1;
        self.last_id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.calls.send(Call::Close(id));
    }
}

fn start_server() -> (Connection, Receiver<Call>) {
    let (calls, received) = channel();
    let connection = connection::Builder::session()
        .unwrap()
        .serve_at(
            PATH,
            Server {
                calls,
                last_id: 0,
                inhibited: true,
            },
        )
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .build()
        .unwrap();
    (connection, received)
}

fn message(msg_id: i32, title: &str) -> ToastContent {
    let context = ContextId {
        session_id: 1,
        peer_id: 2,
        topic_root_id: 0,
        monoforum_peer_id: 0,
    };
    ToastContent::simple(NotificationId { context, msg_id }, title, "text")
}

#[test]
fn notifications_are_shown_replaced_answered_and_closed() {
    if std::env::var_os("RUSTGRAM_TEST_DBUS").is_none() {
        println!("skipped: RUSTGRAM_TEST_DBUS is not set");
        return;
    }
    let (server, calls) = start_server();
    let (events, activated) = channel();
    let toasts = Toasts::new(move |event| {
        let _ = events.send(event);
    })
    .unwrap();

    // "Do not disturb" is known from the start and followed.
    let until = |wanted: bool| {
        let started = std::time::Instant::now();
        while toasts.is_inhibited() != wanted {
            assert!(started.elapsed() < WAIT, "still {}", !wanted);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    until(true);
    let properties = Proxy::new(&server, SERVICE, PATH, SERVICE).unwrap();
    properties.set_property("Inhibited", false).unwrap();
    until(false);

    let notify = |replaces, title: &str| Call::Notify {
        replaces,
        title: title.to_owned(),
    };
    toasts.show(&message(10, "first")).unwrap();
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), notify(0, "first"));
    toasts.show(&message(10, "edited")).unwrap();
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), notify(1, "edited"));
    toasts.show(&message(11, "second")).unwrap();
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), notify(0, "second"));
    assert_eq!(toasts.active_count(), 2);

    // The answer to `Notify` may still be on its way; the signal counts once the id is known.
    let reply = (2_u32, "on my way");
    let event = loop {
        server
            .emit_signal(None::<&str>, PATH, SERVICE, "NotificationReplied", &reply)
            .unwrap();
        if let Ok(event) = activated.recv_timeout(Duration::from_millis(200)) {
            break event;
        }
    };
    assert_eq!(event.id.msg_id, 11);
    assert_eq!(event.action, ToastAction::Reply("on my way".to_owned()));

    toasts.clear(|id| id.msg_id == 10);
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), Call::Close(1));
    assert_eq!(toasts.active_count(), 1);

    // The program is locked: what is on the screen tells nothing any more, and stays there once.
    let manager = crate::notifications::ToastManager::from(toasts);
    let mut with_picture = message(11, "second");
    with_picture.image_path = Some("/tmp/face.png".into());
    manager.show(&with_picture).unwrap();
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), notify(2, "second"));
    manager.hide_text("Rustgram", HIDDEN);
    let bare = Call::Bare {
        replaces: 2,
        text: format!("Rustgram: {HIDDEN}"),
        actions: vec![ACTION_OPEN.to_owned(), String::new()],
        has_picture: false,
    };
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), bare);
    assert_eq!(manager.active_count(), 1);
    manager.clear_all();
    assert_eq!(calls.recv_timeout(WAIT).unwrap(), Call::Close(2));
    manager.hide_text("Rustgram", HIDDEN);
    // It may be closed twice when the answer to `Notify` was still on its way, and nothing opens.
    while let Ok(call) = calls.recv_timeout(Duration::from_millis(100)) {
        assert_eq!(call, Call::Close(2));
    }
}
