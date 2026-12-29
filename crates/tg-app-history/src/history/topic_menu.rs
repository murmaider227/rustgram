//! The menu of a topic: in the list of topics, on its tab and in its top bar.
//!
//! Port of `Filler::fillChatsListActions` and `Filler::fillRepliesActions` for a topic
//! (`window/window_peer_menu.cpp`).
//!
//! Differs from tdesktop: the link is copied, and the topic edited, from the same menu and not only
//! from its profile and its top bar.

use egui::{Id, Pos2};
use tg_app_core::history::sections_model::{ForumTopic, TopicCommand, TopicMenu};
use tg_app_core::user_error;
use tg_app_info::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use tg_app_info::dialogs::inner::{
    MUTE_FOR_ACTION, MUTE_FOREVER_ACTION, MUTE_SELECT_TONE_ACTION, MUTE_SOUND_TOGGLE_ACTION,
    mute_submenu_rows,
};
use tg_app_info::dialogs::mute_label::{unix_now, unmute_menu_label};
use tg_lang::tr;
use tg_ui::stand_in::PopupMenuStyle;
use tg_ui::tg_style::st;

use super::sections_ui::HistorySectionAction;
use super::*;

/// The menu that is open, and the topic it is about.
#[derive(Debug, Clone, Default)]
pub(super) struct OpenTopicMenu {
    peer_id: PeerId,
    topic_root_id: MsgId,
    menu: EntryMenu,
}

/// What can be done with `topic`, in the order of tdesktop.
fn topic_menu_rows(topic: &ForumTopic, menu: &TopicMenu, now_unix: i64) -> Vec<EntryMenuRow> {
    let mut rows = vec![
        EntryMenuRow::action(
            "new_window",
            tr::lng_context_new_window(),
            Some(st::menu_icon_new_window),
        ),
        EntryMenuRow::ExpandedSeparator,
    ];
    if menu.can_pin {
        rows.push(if topic.is_pinned {
            let label = tr::lng_context_unpin_from_top();
            EntryMenuRow::action("pin", label, Some(st::menu_icon_unpin))
        } else {
            let label = tr::lng_context_pin_to_top();
            EntryMenuRow::action("pin", label, Some(st::menu_icon_pin))
        });
    }
    rows.push(if menu.mute_until.is_some() {
        let label = unmute_menu_label(menu.mute_until, now_unix);
        EntryMenuRow::action("unmute", label, Some(st::menu_icon_unmute))
    } else {
        let label = tr::lng_context_mute();
        let rows = mute_submenu_rows(menu.silent);
        EntryMenuRow::submenu(label, Some(st::menu_icon_mute), rows)
    });
    if topic.unread_count > 0 {
        let label = tr::lng_context_mark_read();
        rows.push(EntryMenuRow::action(
            "read",
            label,
            Some(st::menu_icon_mark_read),
        ));
    }
    if menu.link.is_some() {
        let label = tr::lng_context_copy_topic_link();
        rows.push(EntryMenuRow::action(
            "link",
            label,
            Some(st::menu_icon_copy),
        ));
    }
    if menu.can_edit {
        let label = tr::lng_forum_topic_edit();
        rows.push(EntryMenuRow::action(
            "edit",
            label,
            Some(st::menu_icon_edit),
        ));
    }
    if menu.can_close {
        rows.push(if topic.is_closed {
            let label = tr::lng_forum_topic_reopen();
            EntryMenuRow::action("close", label, Some(st::menu_icon_restart_bot))
        } else {
            let label = tr::lng_forum_topic_close();
            EntryMenuRow::action("close", label, Some(st::menu_icon_block))
        });
    }
    if menu.can_delete {
        let label = tr::lng_forum_topic_delete();
        let icon = Some(st::menu_icon_delete_attention);
        rows.push(EntryMenuRow::attention("delete", label, icon));
    }
    rows
}

impl HistoryWidget {
    /// Opens the menu of a topic at the pointer.
    pub(super) fn open_topic_menu(
        &mut self,
        ctx: &egui::Context,
        peer_id: PeerId,
        topic_root_id: MsgId,
    ) {
        let at = ctx.input(|i| i.pointer.interact_pos());
        let mut menu = EntryMenu::default();
        menu.open_at(ctx, at.unwrap_or(Pos2::ZERO));
        self.topic_menu = Some(OpenTopicMenu {
            peer_id,
            topic_root_id,
            menu,
        });
    }

    /// Shows the menu that is open, and does what was chosen in it.
    pub(super) fn show_topic_menu(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn HistoryBackend,
        colors: &HistoryColors,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let mut open = self.topic_menu.take()?;
        let (peer_id, id) = (open.peer_id, open.topic_root_id);
        // Another chat was opened, or the topic is gone.
        let shown = self
            .active_section
            .map_or(self.active_peer, HistorySectionKind::peer_id);
        if shown != peer_id {
            return None;
        }
        let topics = backend.forum_topics(peer_id);
        let topic = topics.iter().find(|t| t.root_id == id)?;
        let menu = backend.topic_menu(peer_id, id)?;
        let rows = topic_menu_rows(topic, &menu, unix_now());
        let ui_colors = colors.ui_colors();
        let chosen = open.menu.show(
            ctx,
            Id::unique("tg_topic_menu"),
            &rows,
            &PopupMenuStyle::from_tg(&st::popup_menu_with_icons, &ui_colors),
            &tg_ui::theme::ColorsResolver(&ui_colors),
        );
        if open.menu.is_open() {
            self.topic_menu = Some(open);
        }
        let command = |command| HistoryAction::TopicCommand {
            peer_id,
            topic_root_id: id,
            command,
        };
        match chosen?.as_str() {
            "pin" => {
                let pinned = topics.iter().filter(|t| t.is_pinned).count();
                if !topic.is_pinned && pinned >= menu.pinned_limit {
                    let limit = i32::try_from(menu.pinned_limit).unwrap_or(i32::MAX);
                    let text = tr::lng_forum_pin_limit(limit).replace("**", "");
                    self.show_toast(text, now_secs);
                } else if let Err(raw) = backend.toggle_forum_topic_pin(peer_id, id) {
                    self.show_toast(user_error::toast_error("pin topic", &raw), now_secs);
                }
            }
            "read" => {
                let topic = ThreadKey::Topic {
                    peer_id,
                    topic_root_id: id,
                };
                backend.mark_place_read(SendPlace::thread(topic), menu.last_message);
            }
            "link" => {
                ctx.copy_text(menu.link.unwrap_or_default());
                let text = if menu.is_public {
                    tr::lng_channel_public_link_copied()
                } else {
                    tr::lng_context_about_private_link()
                };
                self.show_toast(text, now_secs);
            }
            "edit" => {
                self.active_section = Some(HistorySectionKind::ForumTopics { peer_id });
                self.forum_topics.edit(peer_id, topic);
            }
            "close" => {
                let action = HistorySectionAction::ToggleTopicClosed {
                    peer_id,
                    topic_root_id: id,
                };
                let _ = self.topic_action(action, backend, now_secs);
            }
            "delete" => {
                return Some(HistoryAction::AskDeleteTopic {
                    peer_id,
                    topic_root_id: id,
                });
            }
            "new_window" => return Some(command(TopicCommand::NewWindow)),
            MUTE_FOR_ACTION => return Some(command(TopicCommand::MuteFor)),
            MUTE_SELECT_TONE_ACTION => {
                return Some(command(TopicCommand::SelectTone {
                    silent: menu.silent,
                }));
            }
            MUTE_SOUND_TOGGLE_ACTION => {
                if let Err(raw) = backend.set_topic_sound_enabled(peer_id, id, menu.silent) {
                    self.show_toast(user_error::toast_error("mute topic", &raw), now_secs);
                }
            }
            mute @ ("unmute" | MUTE_FOREVER_ACTION) => {
                let seconds = if mute == "unmute" { 0 } else { i32::MAX };
                if let Err(raw) = backend.mute_topic(peer_id, id, seconds) {
                    self.show_toast(user_error::toast_error("mute topic", &raw), now_secs);
                }
            }
            _ => {}
        }
        None
    }

    /// A topic was deleted: its page goes back to the list (`ForumTopic::destroyed`).
    pub fn leave_deleted_topic(&mut self, peer_id: PeerId, topic_root_id: MsgId) {
        let page = HistorySectionKind::ForumTopicHistory {
            peer_id,
            topic_root_id,
        };
        if self.active_section == Some(page) {
            self.active_section = Some(HistorySectionKind::ForumTopics { peer_id });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(topic: &ForumTopic, menu: &TopicMenu) -> Vec<String> {
        let rows = topic_menu_rows(topic, menu, 0);
        rows.iter()
            .filter_map(|r| r.id().map(str::to_owned))
            .collect()
    }

    #[test]
    fn the_menu_offers_what_the_rights_allow() {
        let mut topic = ForumTopic {
            root_id: MsgId(7),
            unread_count: 2,
            ..ForumTopic::default()
        };
        let mut menu = TopicMenu {
            link: Some("https://t.me/c/1/7".to_owned()),
            ..TopicMenu::default()
        };
        let mute = format!("submenu:{}", tr::lng_context_mute());
        assert_eq!(
            ids(&topic, &menu),
            ["new_window", mute.as_str(), "read", "link"]
        );
        menu.can_pin = true;
        menu.can_edit = true;
        menu.can_close = true;
        menu.can_delete = true;
        menu.mute_until = Some(i32::MAX);
        topic.unread_count = 0;
        assert_eq!(
            ids(&topic, &menu),
            [
                "new_window",
                "pin",
                "unmute",
                "link",
                "edit",
                "close",
                "delete"
            ]
        );
        let label = |topic: &ForumTopic, at: usize| {
            topic_menu_rows(topic, &menu, 0)[at]
                .label()
                .map(str::to_owned)
        };
        assert_eq!(label(&topic, 6), Some(tr::lng_forum_topic_close()));
        topic.is_closed = true;
        topic.is_pinned = true;
        assert_eq!(label(&topic, 6), Some(tr::lng_forum_topic_reopen()));
        assert_eq!(label(&topic, 2), Some(tr::lng_context_unpin_from_top()));
    }
}
