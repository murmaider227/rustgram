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
    Notify { replaces: u32, title: String },
    Close(u32),
}

struct Server {
    calls: Sender<Call>,
    last_id: u32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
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
        _body: String,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let _ = self.calls.send(Call::Notify {
            replaces: replaces_id,
            title: summary,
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
        .serve_at(PATH, Server { calls, last_id: 0 })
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
}
