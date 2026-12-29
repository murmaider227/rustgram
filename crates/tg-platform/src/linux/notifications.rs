//! Desktop notifications over D-Bus (`org.freedesktop.Notifications`).
//!
//! Port of `Telegram/SourceFiles/platform/linux/notifications_manager_linux.cpp`. The D-Bus calls run
//! on a thread of their own: a hung notification server must not freeze the window.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

use crate::error::{PlatformError, Result};
use crate::notifications::{
    NotificationId, ToastActivationEvent, ToastContent, file_uri_from_path, format_toast_id_params,
    parse_toast_activation, xml_escape,
};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const ACTION_OPEN: &str = "default";
const ACTION_MARK: &str = "mail-mark-read";
/// The action name KDE turns into a reply field.
const ACTION_REPLY: &str = "inline-reply";

/// Shown notifications and the id the server gave each; `None` while it is being sent.
type Shown = Arc<Mutex<HashMap<NotificationId, Option<u32>>>>;

enum Job {
    Show(Box<ToastContent>),
    Close(u32),
}

pub(crate) struct Toasts {
    shown: Shown,
    jobs: mpsc::Sender<Job>,
    /// "Do not disturb" of the server, as it said last.
    inhibited: Arc<AtomicBool>,
    connection: Option<Connection>,
}

fn dbus_error(err: zbus::Error) -> PlatformError {
    PlatformError::Notification(err.to_string())
}

fn lock(shown: &Shown) -> MutexGuard<'_, HashMap<NotificationId, Option<u32>>> {
    shown.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Toasts {
    pub(crate) fn new<F>(on_activate: F) -> Result<Self>
    where
        F: Fn(ToastActivationEvent) + Send + Sync + 'static,
    {
        let connection = Connection::session().map_err(dbus_error)?;
        let proxy = Proxy::new(&connection, SERVICE, PATH, SERVICE).map_err(dbus_error)?;
        // Also tells whether there is a notification server at all.
        let capabilities: Vec<String> = proxy.call("GetCapabilities", &()).map_err(dbus_error)?;
        let capabilities: HashSet<String> = capabilities.into_iter().collect();
        let shown: Shown = Arc::default();
        let signals = proxy.receive_all_signals().map_err(dbus_error)?;
        std::thread::Builder::new()
            .name("notify-signals".to_owned())
            .spawn({
                let shown = Arc::clone(&shown);
                move || {
                    for message in signals {
                        if let Some(event) = handle_signal(&shown, &message) {
                            on_activate(event);
                        }
                    }
                }
            })?;
        let inhibited = Arc::new(AtomicBool::new(false));
        std::thread::Builder::new()
            .name("notify-inhibited".to_owned())
            .spawn({
                let inhibited = Arc::clone(&inhibited);
                let proxy = proxy.clone();
                move || {
                    // The first one is what it is now. A server without the property says nothing.
                    for change in proxy.receive_property_changed::<bool>("Inhibited") {
                        inhibited.store(change.get().unwrap_or(false), Ordering::Relaxed);
                    }
                }
            })?;
        let (jobs, queue) = mpsc::channel();
        std::thread::Builder::new()
            .name("notify-send".to_owned())
            .spawn({
                let shown = Arc::clone(&shown);
                move || {
                    for job in queue {
                        if let Err(err) = run(&proxy, &capabilities, &shown, job) {
                            tracing::warn!("notification: {err}");
                        }
                    }
                }
            })?;
        Ok(Self {
            shown,
            jobs,
            inhibited,
            connection: Some(connection),
        })
    }

    pub(crate) fn show(&self, content: &ToastContent) -> Result<()> {
        // One that was closed meanwhile does not come back for a quiet change.
        if !content.is_quiet {
            lock(&self.shown).entry(content.id).or_insert(None);
        }
        self.jobs
            .send(Job::Show(Box::new(content.clone())))
            .map_err(|_| PlatformError::Notification("the sending thread is gone".to_owned()))
    }

    pub(crate) fn shown_ids(&self) -> Vec<NotificationId> {
        lock(&self.shown).keys().copied().collect()
    }

    pub(crate) fn clear(&self, matches: impl Fn(&NotificationId) -> bool) {
        lock(&self.shown).retain(|id, server_id| {
            let clear = matches(id);
            if clear && let Some(server_id) = *server_id {
                let _ = self.jobs.send(Job::Close(server_id));
            }
            !clear
        });
    }

    /// Whether the sound and the flash are to be left out (`invokeIfNotInhibited`).
    pub(crate) fn is_inhibited(&self) -> bool {
        self.inhibited.load(Ordering::Relaxed)
    }

    pub(crate) fn active_count(&self) -> usize {
        lock(&self.shown).len()
    }
}

impl Drop for Toasts {
    fn drop(&mut self) {
        // Ends the signal thread; the sending thread ends with its channel.
        if let Some(connection) = self.connection.take() {
            let _ = connection.close();
        }
    }
}

fn run(
    proxy: &Proxy<'_>,
    capabilities: &HashSet<String>,
    shown: &Shown,
    job: Job,
) -> zbus::Result<()> {
    let content = match job {
        Job::Close(server_id) => return proxy.call("CloseNotification", &(server_id,)),
        Job::Show(content) => content,
    };
    let Some(replaces) = lock(shown).get(&content.id).map(|id| id.unwrap_or(0)) else {
        return Ok(()); // Cleared before it was sent.
    };
    let body = body_text(&content, capabilities.contains("body-markup"));
    let actions = action_list(&content, capabilities);
    let mut hints: HashMap<&str, Value<'_>> = HashMap::from([
        ("desktop-entry", Value::from(super::desktop::DESKTOP_ID)),
        ("category", Value::from("im.received")),
        // The app plays its own sound.
        ("suppress-sound", Value::from(true)),
    ]);
    if !content.options.hide_name_and_photo
        && let Some(image) = &content.image_path
    {
        hints.insert("image-path", Value::from(file_uri_from_path(image)));
    }
    if capabilities.contains(ACTION_REPLY) {
        hints.insert(
            "x-kde-reply-placeholder-text",
            Value::from(content.reply_placeholder.as_str()),
        );
    }
    let server_id: u32 = match proxy.call(
        "Notify",
        &(
            "Rustgram",
            replaces,
            super::desktop::DESKTOP_ID,
            content.title.as_str(),
            body.as_str(),
            actions,
            hints,
            -1_i32,
        ),
    ) {
        Ok(id) => id,
        Err(err) => {
            lock(shown).remove(&content.id);
            return Err(err);
        }
    };
    let still_wanted = lock(shown)
        .get_mut(&content.id)
        .map(|slot| *slot = Some(server_id))
        .is_some();
    if still_wanted {
        Ok(())
    } else {
        proxy.call("CloseNotification", &(server_id,))
    }
}

fn body_text(content: &ToastContent, markup: bool) -> String {
    let text = |s: &str| if markup { xml_escape(s) } else { s.to_owned() };
    match content.subtitle.as_deref().filter(|s| !s.is_empty()) {
        Some(subtitle) if markup => {
            format!("<b>{}</b>\n{}", text(subtitle), text(&content.message))
        }
        Some(subtitle) => format!("{subtitle}\n{}", content.message),
        None => text(&content.message),
    }
}

/// Pairs of action key and label, as the specification wants them.
fn action_list<'a>(content: &'a ToastContent, capabilities: &HashSet<String>) -> Vec<&'a str> {
    if !capabilities.contains("actions") {
        return Vec::new();
    }
    let mut actions = vec![ACTION_OPEN, ""];
    if !content.options.hide_mark_as_read {
        actions.extend([ACTION_MARK, content.mark_as_read_label.as_str()]);
    }
    if !content.options.hide_reply_button && capabilities.contains(ACTION_REPLY) {
        actions.extend([ACTION_REPLY, content.send_label.as_str()]);
    }
    actions
}

fn handle_signal(shown: &Shown, message: &zbus::Message) -> Option<ToastActivationEvent> {
    let header = message.header();
    let body = message.body();
    match header.member()?.as_str() {
        "ActionInvoked" => {
            let (server_id, action): (u32, String) = body.deserialize().ok()?;
            let kind = match action.as_str() {
                ACTION_OPEN => "open",
                ACTION_MARK => "mark",
                // The text comes with `NotificationReplied`.
                _ => return None,
            };
            activation(find(shown, server_id)?, kind, None)
        }
        "NotificationReplied" => {
            let (server_id, text): (u32, String) = body.deserialize().ok()?;
            activation(find(shown, server_id)?, "reply", Some(text))
        }
        "NotificationClosed" => {
            let (server_id, _reason): (u32, u32) = body.deserialize().ok()?;
            lock(shown).retain(|_, id| *id != Some(server_id));
            None
        }
        _ => None,
    }
}

fn find(shown: &Shown, server_id: u32) -> Option<NotificationId> {
    lock(shown)
        .iter()
        .find(|(_, id)| **id == Some(server_id))
        .map(|(id, _)| *id)
}

fn activation(
    id: NotificationId,
    kind: &str,
    reply: Option<String>,
) -> Option<ToastActivationEvent> {
    let arguments = format!(
        "action={kind}&{}",
        format_toast_id_params(std::process::id(), &id)
    );
    let input: Vec<(String, String)> = reply
        .map(|text| ("fastReply".to_owned(), text))
        .into_iter()
        .collect();
    parse_toast_activation(&arguments, &input)
}

#[cfg(test)]
#[path = "notifications_bus_tests.rs"]
mod bus_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::{ContextId, ToastAction};

    fn id() -> NotificationId {
        NotificationId {
            context: ContextId {
                session_id: 1,
                peer_id: 2,
                topic_root_id: 0,
                monoforum_peer_id: 0,
            },
            msg_id: 3,
        }
    }

    fn capabilities(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn markup_in_a_message_is_shown_as_text() {
        let mut content = ToastContent::simple(id(), "Chat", "<b>1 & 2</b>");
        content.subtitle = Some("A <i>".to_owned());
        assert_eq!(
            body_text(&content, true),
            "<b>A &lt;i&gt;</b>\n&lt;b&gt;1 &amp; 2&lt;/b&gt;"
        );
        assert_eq!(body_text(&content, false), "A <i>\n<b>1 & 2</b>");
    }

    #[test]
    fn only_actions_the_server_knows_are_offered() {
        let content = ToastContent::simple(id(), "Chat", "text");
        assert!(action_list(&content, &capabilities(&["body"])).is_empty());
        assert_eq!(
            action_list(&content, &capabilities(&["actions"])),
            ["default", "", ACTION_MARK, "Mark as read"]
        );
        let all = action_list(&content, &capabilities(&["actions", ACTION_REPLY]));
        assert_eq!(all[4..], [ACTION_REPLY, "Send"]);
    }

    #[test]
    fn activations_carry_the_message_and_the_reply() {
        let event = activation(id(), "reply", Some("ok".to_owned())).unwrap();
        assert_eq!(event.id, id());
        assert_eq!(event.action, ToastAction::Reply("ok".to_owned()));
        let event = activation(id(), "open", None).unwrap();
        assert_eq!(event.action, ToastAction::Open);
    }
}
