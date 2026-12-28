//! Topics are created and changed in the background: the bar above the list stays open and shows
//! that it works, and closes when the server agreed (`EditForumTopicBox`,
//! `boxes/peers/edit_forum_topic_box.cpp`).

use tg_app_core::user_error;

use super::chat_work::about;
use super::sections_ui::{HistorySectionAction, NewTopic};
use super::*;

const SAVE_TOPIC: &str = "save topic";

impl HistoryWidget {
    /// Tells the list of topics whether its bar is being saved.
    pub(super) fn begin_topics(&mut self, peer_id: PeerId) {
        let bar = about(SAVE_TOPIC, peer_id, MsgId(0));
        self.forum_topics
            .set_saving(self.chat_work.is_waiting(&bar));
    }

    /// Does what was clicked in the list of topics; gives back what is not about them.
    pub(super) fn topic_action(
        &mut self,
        action: HistorySectionAction,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistorySectionAction> {
        match action {
            HistorySectionAction::CreateTopic { peer_id, topic } => {
                let NewTopic { title, color, icon } = topic.clone();
                self.ask_later(
                    backend,
                    about(SAVE_TOPIC, peer_id, MsgId(0)),
                    Some(peer_id),
                    now_secs,
                    move |b| b.create_forum_topic(peer_id, title, color, icon),
                    move |view, _, answer, now_secs| {
                        let error = answer.map(drop).err();
                        let error = error.map(|raw| user_error::box_error("create topic", &raw));
                        let topics = &mut view.forum_topics;
                        let told = topics.created(peer_id, &topic, error.as_deref());
                        view.topic_answered(error, told, "Forum topic created", now_secs);
                    },
                );
            }
            HistorySectionAction::SaveTopic { peer_id, topic } => {
                let (id, title, icon) = topic.clone();
                self.ask_later(
                    backend,
                    about(SAVE_TOPIC, peer_id, MsgId(0)),
                    Some(peer_id),
                    now_secs,
                    move |b| b.edit_forum_topic(peer_id, id, Some(title), Some(icon.unwrap_or(0))),
                    move |view, _, answer, now_secs| {
                        let error = answer.map(drop).err();
                        let error = error.map(|raw| user_error::box_error("edit topic", &raw));
                        let topics = &mut view.forum_topics;
                        let told = topics.saved(peer_id, &topic, error.as_deref());
                        view.topic_answered(error, told, "Forum topic updated", now_secs);
                    },
                );
            }
            HistorySectionAction::ToggleTopicClosed {
                peer_id,
                topic_root_id,
            } => {
                if let Err(raw) = backend.toggle_forum_topic_closed(peer_id, topic_root_id) {
                    self.show_toast(user_error::toast_error("close topic", &raw), now_secs);
                }
            }
            action => return Some(action),
        }
        None
    }

    /// The bar tells its own error while it is on screen.
    fn topic_answered(
        &mut self,
        failure: Option<String>,
        bar_tells: bool,
        done: &str,
        now_secs: f64,
    ) {
        match failure {
            None => self.show_toast(done, now_secs),
            Some(text) if !(bar_tells && self.shows_topics()) => {
                self.show_toast(text, now_secs);
            }
            Some(_) => {}
        }
    }

    const fn shows_topics(&self) -> bool {
        matches!(
            self.active_section,
            Some(HistorySectionKind::ForumTopics { .. })
        )
    }
}
