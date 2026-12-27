//! The places of the chat view that take files: the chat, its scheduled messages, a topic, comments,
//! a saved sublist and the direct messages of a channel.

use egui::{Id, Rect, Ui};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{PeerId, PeerKind};

use super::HistoryWidget;
use crate::history::attach_desk::{AttachButton, DeskAction, DeskView, SendTerms};
use crate::history::backend::HistoryBackend;
use crate::history::compose::ComposeMode;
use crate::history::file_entry::{EntryFrame, FilePlace, FileSources};
use crate::history::sections_ui::{DEFAULT_SECTION_NOW_UNIX, HistorySectionKind};
use crate::history::theme::HistoryColors;

/// The field for text of a section.
pub(crate) fn section_field_id(thread: Option<ThreadKey>, scheduled: bool) -> Id {
    Id::unique(("tg_section_field", thread, scheduled))
}

fn field_id(place: FilePlace) -> Id {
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
        for button in self.section_buttons() {
            button.shown = connected;
        }
    }

    /// Something else is open over the chat: files that are dropped or pasted are not for it.
    pub const fn set_files_blocked(&mut self, blocked: bool) {
        self.files_blocked = blocked;
    }

    fn section_buttons(&mut self) -> [&mut AttachButton; 5] {
        [
            &mut self.scheduled_section.attach,
            &mut self.replies_section.attach,
            &mut self.forum_topic_history.attach,
            &mut self.saved_sublists.attach,
            &mut self.monoforum_section.attach,
        ]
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
        self.desk.entry.begin_frame(ui.ctx(), self.files_frame);
        if let Some(attach) = &mut self.attach_box
            && !self.desk.asks_time()
        {
            attach.take_enter(ui.ctx());
        }
        let Some(place) = place else {
            return;
        };
        while let Some(arrived) = self.desk.entry.take(place) {
            // Text with a picture of it (a table cell): where no picture fits, the text was meant.
            if !arrived.text_on_cancel.is_empty() && self.why_not_here(place).is_some() {
                self.add_to_field(place, &arrived.text_on_cancel, now_secs);
                continue;
            }
            let note = self.why_not_here(place).or_else(|| {
                let text = self.field_of(place);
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

    fn entry_frame(&self, ui: &Ui, rect: Rect, place: Option<FilePlace>) -> EntryFrame {
        let covered = self.files_blocked
            || self.inner.is_host_overlay_open()
            || self.poll_box.is_some()
            || self.location_box.is_some()
            || self.contact_box.is_some()
            || self.schedule_box.is_some()
            || self.delete_box.is_some()
            || self.report_box.is_some()
            || self.rich_editor.is_some()
            || self.compose_ai_box.is_some()
            || self.sticker_creator_box.is_some()
            || self.search_open;
        let focused = ui.memory(|m| m.focused());
        let in_field = place.is_some_and(|place| focused == Some(field_id(place)));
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
    fn why_not_here(&self, place: FilePlace) -> Option<String> {
        if place == FilePlace::chat(place.peer_id)
            && matches!(self.compose.mode, ComposeMode::Edit { .. })
        {
            return Some(tg_lang::tr::lng_edit_caption_attach());
        }
        let direct = self.direct_place(place.peer_id) == Some(place);
        (direct && self.monoforum_section.pending_suggest.is_some()).then(|| {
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
            self.open_attach_box(backend.slow_mode_state(place.peer_id).seconds > 0);
            return;
        }
        let now = files_now(backend, now_secs);
        let note = self
            .why_not_here(place)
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
        let pressed = self
            .section_buttons()
            .into_iter()
            .find_map(|button| button.pressed.take());
        let Some(place) = place else {
            return;
        };
        if let Some(as_photos) = pressed {
            self.attach_pressed(place, as_photos, &*backend, ui.ctx(), now_secs);
        }
        let was_open = self.attach_box.is_some();
        if let Some(attach) = &mut self.attach_box {
            attach.has_emoji_panel = true;
        }
        self.show_files_box(ui, place, colors, backend, now_secs);
        if was_open && self.attach_box.is_none() {
            // The person goes on writing (`HistoryWidget::setInnerFocus`).
            ui.memory_mut(|m| m.request_focus(field_id(place)));
        }
        if let Some(text) = self.desk.text_back(&self.attach_box) {
            self.add_to_field(place, &text, now_secs);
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
                let terms = self.terms_of(place);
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
                    self.files_sent(place, done.took_text, backend);
                }
                if place.thread.is_none() && at.is_none() {
                    for message in done.messages {
                        self.inner.append_message(message, kind);
                    }
                }
                if let Some(note) = done.note {
                    self.show_toast(note, now_secs);
                    return;
                }
                match (done.refused, at) {
                    (Some(error), _) => self.show_send_failure(&error, kind, now_secs),
                    (None, Some(at)) => self.show_toast(
                        crate::history::sections_model::format_schedule_badge(at),
                        now_secs,
                    ),
                    (None, None) => self.show_toast("Files sent", now_secs),
                }
            }
            Some(DeskAction::Stash) if place == FilePlace::chat(place.peer_id) => {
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

    fn terms_of(&self, place: FilePlace) -> SendTerms {
        match place.thread {
            None if !place.scheduled => {
                let (reply_to, reply_quote) = self.compose.reply_target();
                SendTerms {
                    reply_to,
                    reply_quote,
                    silent: self.compose.silent_mode,
                    send_as: self.compose.send_as.selected,
                }
            }
            Some(ThreadKey::Replies { .. }) => SendTerms {
                reply_to: self
                    .replies_section
                    .reply_to_comment
                    .as_ref()
                    .map(|(id, _)| *id),
                send_as: self.replies_section.selected_send_as,
                ..SendTerms::default()
            },
            _ => SendTerms::default(),
        }
    }

    /// The text of the field, as Markdown.
    fn field_of(&self, place: FilePlace) -> String {
        match place.thread {
            _ if place.scheduled => self.scheduled_section.compose_text.clone(),
            None | Some(ThreadKey::Main(_)) => {
                tg_app_core::history::sections_model::text_with_entities_to_markdown(
                    &self.compose.field_text(),
                )
            }
            Some(ThreadKey::Topic { .. }) => self.forum_topic_history.compose_text.clone(),
            Some(ThreadKey::Replies { .. }) => self.replies_section.compose_text.clone(),
            Some(ThreadKey::SavedSublist { .. })
                if self.direct_place(place.peer_id) == Some(place) =>
            {
                self.monoforum_section.compose_text.clone()
            }
            Some(ThreadKey::SavedSublist { .. }) => {
                self.saved_sublists.sublist_compose_text.clone()
            }
        }
    }

    fn add_to_field(&mut self, place: FilePlace, text: &str, now_secs: f64) {
        let field = match place.thread {
            _ if place.scheduled => &mut self.scheduled_section.compose_text,
            None | Some(ThreadKey::Main(_)) => {
                let now_ms = (now_secs * 1000.0).max(0.0) as u64;
                self.compose.insert_text(text, now_ms);
                return;
            }
            Some(ThreadKey::Topic { .. }) => &mut self.forum_topic_history.compose_text,
            Some(ThreadKey::Replies { .. }) => &mut self.replies_section.compose_text,
            Some(ThreadKey::SavedSublist { .. })
                if self.direct_place(place.peer_id) == Some(place) =>
            {
                &mut self.monoforum_section.compose_text
            }
            Some(ThreadKey::SavedSublist { .. }) => &mut self.saved_sublists.sublist_compose_text,
        };
        field.push_str(text);
    }

    /// Files went out from `place`: with them the reply, and the text if it was the caption.
    fn files_sent(&mut self, place: FilePlace, with_text: bool, backend: &mut dyn HistoryBackend) {
        match place.thread {
            _ if place.scheduled => {
                if with_text {
                    self.scheduled_section.compose_text.clear();
                }
            }
            None | Some(ThreadKey::Main(_)) => {
                if with_text {
                    self.compose.clear_after_send();
                    self.forget_sent_draft(place.peer_id, backend);
                } else if self.compose.reply_target().0.is_some() {
                    self.compose.cancel_mode();
                }
            }
            Some(key @ ThreadKey::Topic { .. }) => {
                if with_text {
                    self.forum_topic_history.field_sent(key, backend);
                }
            }
            Some(key @ ThreadKey::Replies { .. }) => {
                self.replies_section.field_sent(key, with_text, backend);
            }
            Some(ThreadKey::SavedSublist { .. }) => {
                if with_text {
                    if self.direct_place(place.peer_id) == Some(place) {
                        self.monoforum_section.field_sent();
                    } else {
                        self.saved_sublists.sublist_compose_text.clear();
                    }
                }
            }
        }
    }
}

fn files_now(backend: &dyn HistoryBackend, now_secs: f64) -> i64 {
    backend
        .current_unix_time()
        .unwrap_or_else(|| i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64)
}
