//! A pull past the end of a topic leads to the next topic with unread messages
//! (`FindNextUnreadTopic` in `history/history_view_pull_to_next_channel.cpp`,
//! `ChatWidget::setupTopicViewer` in `history/view/history_view_chat_section.cpp`).

use egui::{Rect, Ui};
use tg_app_core::history::backend::{HistoryBackend, ServerList};
use tg_app_core::history::sections_model::ForumTopic;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use super::HistoryWidget;
use super::sections_ui::{
    HistorySectionAction, HistorySectionKind, by_place, paint_forum_topic_icon,
};
use super::theme::HistoryColors;

/// The icon grows with the pull and shows its letter from this size on.
const ICON_WITH_LETTER: f32 = 20.0;

/// The first topic of the list, muted or not, with unread messages.
fn next_unread_topic(mut topics: Vec<ForumTopic>, current: MsgId) -> Option<ForumTopic> {
    topics.sort_by(by_place);
    topics
        .into_iter()
        .find(|topic| topic.root_id != current && topic.unread_count > 0)
}

impl HistoryWidget {
    /// Runs the gesture over the messages of the topic `place`, which are painted already.
    pub(super) fn pull_to_next_topic(
        &mut self,
        ui: &mut Ui,
        place: (PeerId, MsgId),
        backend: &dyn HistoryBackend,
        colors: &HistoryColors,
    ) -> Option<HistorySectionAction> {
        let (peer_id, current) = place;
        let list = self.open_place.as_mut()?;
        // What comes next is looked for once, when somebody pulls at the end of the topic: it does
        // not change under the fingers.
        let pulled = self.pull_next_channel.is_pulled();
        let mut active = list.inner().is_at_history_bottom();
        if !pulled {
            self.pull_topic = None;
        } else if active && self.pull_topic.as_ref().is_none_or(|(of, _)| *of != place) {
            let next = next_unread_topic(backend.forum_topics(peer_id), current);
            let topics = ServerList::Topics(peer_id);
            if next.is_none() && backend.list_total(topics).is_some() {
                // It may be in a page that is not here (`Forum::requestTopics`).
                backend.load_more_of_list(topics);
                active = false;
            } else {
                self.pull_topic = Some((place, next));
            }
        }
        let next = self.pull_topic.as_ref();
        let next = next
            .filter(|(of, _)| *of == place)
            .and_then(|(_, next)| next.clone());
        let group = match &next {
            None if pulled => backend.peer_info(peer_id).map(|peer| peer.summary.title),
            _ => None,
        };
        let ctx = ui.ctx().clone();
        let icons = &mut self.pull_topic_icons;
        let mut paint = |painter: &egui::Painter, rect: Rect| {
            if let Some(topic) = &next {
                if rect.width() < ICON_WITH_LETTER {
                    // Its letter would not fit yet.
                    let [r, g, b] = topic.icon_rgb();
                    let color = egui::Color32::from_rgb(r, g, b);
                    painter.circle_filled(rect.center(), rect.width() * 0.5, color);
                    return;
                }
                paint_forum_topic_icon(painter, &ctx, icons, topic, rect, colors);
            }
        };
        let to = self.pull_next_channel.show_topic(
            ui,
            list.list_rect,
            (place, active),
            next.as_ref(),
            group.as_deref().unwrap_or_default(),
            &mut paint,
            colors,
            list.inner().reduced_motion(),
        );
        let now = ui.ctx().input(|i| i.time);
        let lifted = self.pull_next_channel.content_shift(now);
        list.inner_mut().set_bottom_stretch(lifted);
        // Read meanwhile on another device: there is nothing to go for.
        let unread = |id: &MsgId| {
            let topics = backend.forum_topics(peer_id);
            topics
                .iter()
                .any(|topic| topic.root_id == *id && topic.unread_count > 0)
        };
        to.filter(unread).map(|topic_root_id| {
            HistorySectionAction::OpenSection(HistorySectionKind::ForumTopicHistory {
                peer_id,
                topic_root_id,
            })
        })
    }

    /// The hint over the field of the topic, painted after it.
    pub(super) fn paint_topic_pull_hint(&self, ui: &mut Ui, rect: Rect, colors: &HistoryColors) {
        if let Some(list) = &self.open_place {
            let below = Rect::from_min_max(list.list_rect.left_bottom(), rect.max);
            self.pull_next_channel.paint_hint(ui, below, colors);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(id: i32, date: i32, unread_count: u32, is_pinned: bool) -> ForumTopic {
        ForumTopic {
            root_id: MsgId(id),
            peer_id: PeerId::from_channel(7),
            title: format!("Topic {id}"),
            icon_color: 0,
            custom_emoji: None,
            is_general: false,
            is_pinned,
            is_closed: false,
            muted: true,
            unread_count,
            unread_mentions: 0,
            last_sender: String::new(),
            last_preview: String::new(),
            last_date_unix: date,
            draft_preview: None,
        }
    }

    #[test]
    fn the_first_unread_topic_of_the_list_comes_next() {
        let topics = || {
            vec![
                topic(1, 10, 2, false),
                topic(2, 30, 0, false),
                topic(3, 20, 5, false),
                topic(4, 1, 1, true),
            ]
        };
        let next = |topics, current| next_unread_topic(topics, MsgId(current)).map(|t| t.root_id.0);
        assert_eq!(next(topics(), 2), Some(4), "pinned ones stand first");
        assert_eq!(next(topics(), 4), Some(3), "then by the last message");
        assert_eq!(next(vec![topic(1, 10, 2, false)], 1), None);
    }
}
