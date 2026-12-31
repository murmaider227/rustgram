//! The places of the chat view that take files: the chat, its scheduled messages, a topic, comments,
//! a saved sublist and the direct messages of a channel.

use egui::{Id, Rect, Ui};
use tg_app_core::history::backend::SendPlace;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{PeerId, PeerKind};

use super::HistoryWidget;
use crate::history::attach_desk::{DeskAction, DeskView, SendTerms};
use crate::history::backend::HistoryBackend;
use crate::history::compose::ComposeMode;
use crate::history::file_entry::{EntryFrame, FilePlace, FileSources};
use crate::history::sections_ui::{DEFAULT_SECTION_NOW_UNIX, HistorySectionKind};
use crate::history::theme::HistoryColors;

/// The field for text of a section.
pub(crate) fn section_field_id(thread: Option<ThreadKey>, scheduled: bool) -> Id {
    Id::unique(("tg_section_field", thread, scheduled))
}

fn field_id(place: FilePlace, in_place: Option<SendPlace>) -> Id {
    if let Some(place) = in_place {
        return section_field_id(Some(place.thread), place.scheduled);
    }
    match place.thread {
        None if !place.scheduled => Id::unique(("tg_compose_input", place.peer_id.0)),
        thread => section_field_id(thread, place.scheduled),
    }
}

impl HistoryWidget {
    /// Connects the file dialog, drag and drop and the clipboard. Without them (demo mode) the attach
    /// button offers sample files.
    pub fn set_file_sources(&mut self, sources: Option<std::sync::Arc<dyn FileSources>>) {
        self.desk.entry.set_sources(sources);
        let connected = self.desk.entry.is_connected();
        self.compose.takes_files = connected;
        self.chat_compose_mut().takes_files = connected;
    }

    /// Something else is open over the chat: files that are dropped or pasted are not for it.
    pub const fn set_files_blocked(&mut self, blocked: bool) {
        self.files_blocked = blocked;
    }

    /// The place of an open section.
    pub(super) const fn section_place(section: HistorySectionKind) -> Option<FilePlace> {
        let (peer_id, thread, scheduled) = match section {
            HistorySectionKind::Scheduled {
                peer_id,
                topic_root_id,
            } => {
                let thread = match topic_root_id {
                    Some(topic_root_id) => Some(ThreadKey::Topic {
                        peer_id,
                        topic_root_id,
                    }),
                    None => None,
                };
                (peer_id, thread, true)
            }
            HistorySectionKind::Replies {
                peer_id,
                root_msg_id,
            } => (
                peer_id,
                Some(ThreadKey::Replies {
                    peer_id,
                    root_msg_id,
                }),
                false,
            ),
            HistorySectionKind::ForumTopicHistory {
                peer_id,
                topic_root_id,
            } => (
                peer_id,
                Some(ThreadKey::Topic {
                    peer_id,
                    topic_root_id,
                }),
                false,
            ),
            HistorySectionKind::SavedSublistHistory {
                peer_id,
                sublist_peer_id,
            } => (
                peer_id,
                Some(ThreadKey::SavedSublist {
                    peer_id,
                    sublist_peer_id,
                }),
                false,
            ),
            _ => return None,
        };
        Some(FilePlace {
            peer_id,
            thread,
            scheduled,
        })
    }

    /// The place of the open direct messages.
    pub(super) fn direct_place(&self, monoforum: PeerId) -> Option<FilePlace> {
        self.monoforum_section
            .active_sublist
            .map(|sublist_peer_id| FilePlace {
                peer_id: monoforum,
                thread: Some(ThreadKey::SavedSublist {
                    peer_id: monoforum,
                    sublist_peer_id,
                }),
                scheduled: false,
            })
    }

    /// Where the emoji panel belongs while the send files box is open: its button.
    #[must_use]
    pub fn files_emoji_button(&self) -> Option<Rect> {
        self.attach_box.as_ref()?.look.emoji_button()
    }

    /// Tells the send files box that the emoji panel is open over it.
    pub fn set_files_emoji_panel_open(&mut self, open: bool) {
        if let Some(attach) = &mut self.attach_box {
            attach.look.panel_open = open;
        }
    }

    /// Tells the message field that the emoji panel is open for it.
    pub fn set_emoji_panel_open(&mut self, open: bool) {
        self.compose.emoji_panel_open = open;
    }

    /// Unread messages of the chats besides the open one, and whether all of them are muted: the
    /// counter at the back arrow of a one-column window (`TopBarWidget::updateUnreadBadge`).
    pub fn set_other_unread(&mut self, count: u32, muted: bool) {
        self.other_unread = (count, muted);
    }

    /// Whether the emoji button of the send files box was pressed.
    pub fn take_files_emoji_pressed(&mut self) -> bool {
        let attach = self.attach_box.as_mut();
        attach.is_some_and(|attach| attach.look.take_emoji_pressed())
    }

    /// Takes what came in for `place`, before its fields are shown.
    pub(super) fn begin_files(
        &mut self,
        ui: &Ui,
        rect: Rect,
        place: Option<FilePlace>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        if let Some(owner) = self.desk.open_for()
            && Some(owner) != place
        {
            self.attach_box = None;
            self.desk.close();
        }
        if !self.desk.entry.is_connected() {
            return;
        }
        self.files_frame = self.entry_frame(ui, rect, place);
        // What is pasted while the box is open goes into it.
        let over = self
            .attach_box
            .as_ref()
            .map(|_| tg_ui::over::Over::page(ui.ctx(), super::compose_boxes::FILES_BOX));
        self.desk.entry.begin_frame(ui.ctx(), self.files_frame);
        if let Some(attach) = &mut self.attach_box
            && !self.desk.asks_time()
        {
            attach.take_enter(ui.ctx());
        }
        drop(over);
        let Some(place) = place else {
            return;
        };
        while let Some(arrived) = self.desk.entry.take(place) {
            // Text with a picture of it (a table cell): where no picture fits, the text was meant.
            if !arrived.text_on_cancel.is_empty() && self.why_not_here().is_some() {
                self.add_to_field(&arrived.text_on_cancel, now_secs);
                continue;
            }
            let note = self.why_not_here().or_else(|| {
                let text = self.field_as_markdown();
                let now = files_now(backend, now_secs);
                let note = self.desk.open(
                    place,
                    arrived,
                    &text,
                    &mut self.attach_box,
                    self.is_premium,
                    &*backend,
                    now,
                    ui.ctx(),
                );
                if let Some(attach) = &mut self.attach_box {
                    attach.video_drafts_dir.clone_from(&self.video_drafts_dir);
                }
                note
            });
            if let Some(note) = note {
                self.show_toast(note, now_secs);
            }
        }
    }

    /// Something is open that files are not for.
    pub(super) fn files_are_covered(&self) -> bool {
        self.files_blocked
            || self.inner.is_host_overlay_open()
            || self.poll_box.is_some()
            || self.todo_box.is_some()
            || self.discard_box.is_some()
            || self.cancel_edit_box
            || self.monoforum_section.suggest_box.is_some()
            || self.scheduled_section.schedule_box.is_some()
            || self.scheduled_section.send_now.is_some()
            || self.location_box.is_some()
            || self.contact_box.is_some()
            || self.schedule_box.is_some()
            || self.draft_options.is_some()
            || self.delete_box.is_some()
            || self.report_box.is_some()
            || self.rich_editor.is_some()
            || self.compose_ai_box.is_some()
            || self.sticker_creator_box.is_some()
            || self.search_open
    }

    fn entry_frame(&self, ui: &Ui, rect: Rect, place: Option<FilePlace>) -> EntryFrame {
        let covered = self.files_are_covered();
        let focused = ui.memory(|m| m.focused());
        let in_field =
            place.is_some_and(|place| focused == Some(field_id(place, self.compose.place)));
        let in_caption = self.attach_box.as_ref().is_some_and(|b| b.caption_focused);
        EntryFrame {
            place: place.filter(|_| !covered),
            rect,
            field_active: focused.is_none() || in_field || in_caption,
            is_premium: self.is_premium,
            box_open: self.attach_box.is_some(),
            box_ready: self.attach_box.as_ref().is_some_and(|b| b.shown),
        }
    }

    /// Why files do not fit what the field is doing now.
    pub(super) fn why_not_here(&self) -> Option<String> {
        if matches!(self.compose.mode, ComposeMode::Edit { .. }) {
            return Some(tg_lang::tr::lng_edit_caption_attach());
        }
        self.compose.suggest.is_some().then(|| {
            "Files can't be part of a suggested post here. Remove the offer to send files."
                .to_owned()
        })
    }

    /// Opens the file dialog for `place`, or the sample box where there are no files (demo mode).
    pub(super) fn attach_pressed(
        &mut self,
        place: FilePlace,
        as_photos: Option<bool>,
        backend: &dyn HistoryBackend,
        ctx: &egui::Context,
        now_secs: f64,
    ) {
        if !self.desk.entry.is_connected() {
            let messages_in = place.messages_in(backend);
            self.open_attach_box(backend.slow_mode_state(messages_in).seconds > 0);
            return;
        }
        let now = files_now(backend, now_secs);
        let note = self
            .why_not_here()
            .or_else(|| self.desk.choose(place, as_photos, backend, now, ctx));
        if let Some(note) = note {
            self.show_toast(note, now_secs);
        }
    }

    /// Shows the box and the drop areas of `place`, and sends.
    pub(super) fn end_files(
        &mut self,
        ui: &mut Ui,
        place: Option<FilePlace>,
        colors: &HistoryColors,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some(place) = place else {
            return;
        };
        let was_open = self.attach_box.is_some();
        let field = self.compose.place;
        if let Some(attach) = &mut self.attach_box {
            attach.has_emoji_panel = true;
        }
        self.show_files_box(ui, place, colors, backend, now_secs);
        if was_open && self.attach_box.is_none() {
            // The person goes on writing (`HistoryWidget::setInnerFocus`).
            ui.memory_mut(|m| m.request_focus(field_id(place, field)));
        }
        if let Some(text) = self.desk.text_back(&self.attach_box) {
            self.add_to_field(&text, now_secs);
        }
        if self.desk.entry.is_connected() {
            self.desk.entry.paint_drag(ui, self.files_frame, colors);
        }
    }

    fn show_files_box(
        &mut self,
        ui: &mut Ui,
        place: FilePlace,
        colors: &HistoryColors,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        if self.attach_box.is_none() {
            return;
        }
        let summary = backend.peer_info(place.peer_id).map(|info| info.summary);
        let kind = summary.as_ref().map_or(PeerKind::User, |s| s.kind);
        let is_saved = summary.as_ref().is_some_and(|s| s.is_saved_messages);
        let view = DeskView {
            place,
            now_unix: files_now(backend, now_secs),
            title: summary.as_ref().map_or("", |s| s.title.as_str()),
            is_saved,
            can_when_online: kind == PeerKind::User && !is_saved,
        };
        match self.desk.show_box(ui, &view, &mut self.attach_box, colors) {
            Some(DeskAction::Submit(files, at)) => {
                if !self.check_caption_length_limit(&files.caption) {
                    return;
                }
                let terms = self.terms();
                let done = self.desk.send(
                    &files,
                    at,
                    place,
                    &terms,
                    &mut self.attach_box,
                    backend,
                    view.now_unix,
                );
                if !done.messages.is_empty() {
                    self.files_sent(done.took_text, backend);
                }
                if self.open_place.is_none() && at.is_none() {
                    for message in done.messages {
                        self.inner.append_message(message, kind);
                    }
                }
                if let Some(note) = done.note {
                    self.show_toast(note, now_secs);
                    return;
                }
                match (done.refused, at) {
                    (Some(error), _) => self.show_send_failure(&error, kind, &*backend, now_secs),
                    (None, Some(at)) => self.show_toast(
                        crate::history::sections_model::format_schedule_badge(at),
                        now_secs,
                    ),
                    (None, None) => self.show_toast("Files sent", now_secs),
                }
            }
            Some(DeskAction::Stash) if self.open_place.is_none() => {
                self.stash_box_files(place.peer_id, backend, now_secs);
            }
            Some(DeskAction::Stash) => {
                self.show_toast("Files can only be stashed in the chat itself.", now_secs);
            }
            Some(DeskAction::CaptionLimit) => {
                self.open_premium_limits(crate::business::model::PremiumLimitKind::CaptionLength);
            }
            Some(DeskAction::Note(note)) => self.show_toast(note, now_secs),
            None => {}
        }
    }

    fn terms(&self) -> SendTerms {
        let (reply_to, reply_quote) = self.compose.reply_target();
        SendTerms {
            reply_to,
            reply_quote,
            silent: self.compose.silent_mode,
            send_as: self.compose.send_as.selected,
        }
    }

    /// The text of the field, as Markdown.
    fn field_as_markdown(&self) -> String {
        tg_app_core::history::sections_model::text_with_entities_to_markdown(
            &self.compose.field_text(),
        )
    }

    fn add_to_field(&mut self, text: &str, now_secs: f64) {
        let now_ms = (now_secs * 1000.0).max(0.0) as u64;
        self.compose.insert_text(text, now_ms);
    }

    /// Files went out from the field: with them the reply, and the text if it was the caption.
    pub(super) fn files_sent(&mut self, with_text: bool, backend: &mut dyn HistoryBackend) {
        if with_text {
            self.compose.clear_after_send();
            self.drop_used_draft(backend);
        } else if self.compose.reply_target().0.is_some() {
            self.compose.cancel_mode();
        }
        if let Some(open) = &mut self.open_place {
            open.list.show_what_was_sent();
        }
    }
}

fn files_now(backend: &dyn HistoryBackend, now_secs: f64) -> i64 {
    backend
        .current_unix_time()
        .unwrap_or_else(|| i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64)
}
