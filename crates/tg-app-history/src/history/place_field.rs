//! One field per place. [`HistoryWidget::compose`] is always the field on screen; its owner is
//! [`HistoryWidget::field_place`]. While a topic, comments, saved or direct messages or the
//! scheduled messages are open, the field of the chat waits in [`FieldState`] with everything that
//! was begun in it, and comes back with the chat (`HistoryView::ComposeControls` is a member of
//! `ChatWidget` and `ScheduledWidget`, one for each).
//!
//! What is typed in a place is its draft: stored when the place is left and a moment after the
//! typing stops, and loaded when the place opens (`ComposeControls::saveFieldToHistoryLocalDraft`,
//! `applyDraft`). A recording ends when its place is left.

use egui::{FontId, Rect, Ui};
use tg_app_core::history::backend::{SendPlace, TypingAction};

use super::compose::ComposeMode;
use super::field_events::Outgoing;
use super::place_list::PlaceLook;
use super::*;

/// A field with everything that was begun in it.
#[derive(Default)]
pub(super) struct FieldState {
    compose: ComposeControls,
    draft_sync: draft_sync::DraftSync,
    edits: edit_drafts::EditDrafts,
    schedule_box: Option<ScheduleBoxState>,
    draft_options: Option<Box<draft_options::DraftOptionsBox>>,
    waiting_for_time: Option<Outgoing>,
    poll_box: Option<CreatePollBoxState>,
    location_box: Option<LocationPickerBoxState>,
    contact_box: Option<ShareContactBoxState>,
    todo_box: Option<todo::EditTodoListBoxState>,
    compose_ai_box: Option<ComposeAiBoxState>,
    inline_results: InlineResultsPanel,
    last_inline_compose_text: String,
    bot_commands_open: bool,
    bot_commands_opened_by_slash: bool,
    bot_commands_dismissed_for: Option<String>,
    bot_attach_open: bool,
}

/// What is at the bottom of a place where nothing can be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadOnly {
    /// The reason (`Controls::WriteRestriction`).
    Why(String),
    /// A button: to join, or to mute a channel (`BottomControls`).
    Button,
}

impl FieldState {
    pub(super) const fn compose_ai_box_mut(&mut self) -> Option<&mut ComposeAiBoxState> {
        self.compose_ai_box.as_mut()
    }

    pub(super) const fn inline_results_mut(&mut self) -> &mut InlineResultsPanel {
        &mut self.inline_results
    }
}

impl HistoryWidget {
    fn swap_field(&mut self, other: &mut FieldState) {
        use std::mem::swap;
        swap(&mut self.compose, &mut other.compose);
        swap(&mut self.draft_sync, &mut other.draft_sync);
        swap(&mut self.edits, &mut other.edits);
        swap(&mut self.schedule_box, &mut other.schedule_box);
        swap(&mut self.draft_options, &mut other.draft_options);
        swap(&mut self.waiting_for_time, &mut other.waiting_for_time);
        swap(&mut self.poll_box, &mut other.poll_box);
        swap(&mut self.location_box, &mut other.location_box);
        swap(&mut self.contact_box, &mut other.contact_box);
        swap(&mut self.todo_box, &mut other.todo_box);
        swap(&mut self.compose_ai_box, &mut other.compose_ai_box);
        swap(&mut self.inline_results, &mut other.inline_results);
        swap(
            &mut self.last_inline_compose_text,
            &mut other.last_inline_compose_text,
        );
        swap(&mut self.bot_commands_open, &mut other.bot_commands_open);
        swap(
            &mut self.bot_commands_opened_by_slash,
            &mut other.bot_commands_opened_by_slash,
        );
        swap(
            &mut self.bot_commands_dismissed_for,
            &mut other.bot_commands_dismissed_for,
        );
        swap(&mut self.bot_attach_open, &mut other.bot_attach_open);
    }

    /// Runs `with` while the field of the chat is in [`Self::compose`], whatever is on screen.
    pub(super) fn with_chat_field<R>(&mut self, with: impl FnOnce(&mut Self) -> R) -> R {
        let Some(mut waiting) = self.chat_field.take() else {
            return with(self);
        };
        self.swap_field(&mut waiting);
        let done = with(self);
        self.swap_field(&mut waiting);
        self.chat_field = Some(waiting);
        done
    }

    /// The field of the chat, also while a place is open.
    pub fn chat_compose_mut(&mut self) -> &mut ComposeControls {
        match &mut self.chat_field {
            Some(waiting) => &mut waiting.compose,
            None => &mut self.compose,
        }
    }

    /// The field on screen ends its recording and tells the others so.
    fn put_field_away(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend) {
        if self.compose.is_recording() {
            backend.send_typing_in(place, TypingAction::Cancel);
        }
        self.compose.put_away();
        self.bot_commands_open = false;
        self.bot_attach_open = false;
        self.inline_results.visible = false;
    }

    /// Closes one menu or box over the field of a place, for Escape; `false` when there is none.
    pub(super) fn close_over_field(&mut self) -> bool {
        let compose = &mut self.compose;
        let menus = [
            &mut compose.attach_menu_open,
            &mut compose.send_menu_open,
            &mut compose.send_as.open,
            &mut compose.effects.open,
            &mut self.bot_attach_open,
            &mut self.bot_commands_open,
            &mut self.inline_results.visible,
        ];
        let mut closed = false;
        for menu in menus {
            closed |= std::mem::take(menu);
        }
        closed |= compose.link_dialog.take().is_some();
        closed |= compose.mention_autocomplete.dismiss();
        if compose.quick_reply_autocomplete.is_visible() {
            compose.quick_reply_autocomplete.dismiss(&compose.text);
            closed = true;
        }
        if self.schedule_box.take().is_some() {
            // As its "Cancel": what waited for the time is back.
            if let Some(out) = self.waiting_for_time.take() {
                self.no_time_for(out);
            }
            return true;
        }
        closed
            || self.draft_options.take().is_some()
            || self.poll_box.take().is_some()
            || self.todo_box.take().is_some()
            || self.location_box.take().is_some()
            || self.contact_box.take().is_some()
            || self.compose_ai_box.take().is_some()
            || self.monoforum_section.suggest_box.take().is_some()
            || self.monoforum_section.decline_box.take().is_some()
            || self.scheduled_section.schedule_box.take().is_some()
            || self.scheduled_section.send_now.take().is_some()
    }

    /// Whether a box is over the field: the keys are for the box.
    pub(super) fn box_over_field(&self) -> bool {
        self.attach_box.is_some()
            || self.discard_box.is_some()
            || self.cancel_edit_box
            || self.schedule_box.is_some()
            || self.draft_options.is_some()
            || self.poll_box.is_some()
            || self.todo_box.is_some()
            || self.location_box.is_some()
            || self.contact_box.is_some()
            || self.compose_ai_box.is_some()
            || self.sticker_creator_box.is_some()
            || self.self_destruct_box.is_some()
            || self.monoforum_section.suggest_box.is_some()
            || self.monoforum_section.decline_box.is_some()
            || self.scheduled_section.schedule_box.is_some()
            || self.scheduled_section.send_now.is_some()
            || self.has_message_box()
    }

    /// `place` opens: its field takes the place of that of the chat, with its draft. The place is
    /// not in [`Self::open_place`] yet.
    pub(super) fn open_field(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend) {
        self.save_field_of(SendPlace::chat(self.active_peer), backend);
        self.put_field_away(SendPlace::chat(self.active_peer), backend);
        let mut field = Box::new(FieldState {
            compose: ComposeControls::for_place(place, &self.compose),
            ..FieldState::default()
        });
        field.compose.offers = self.monoforum_active.is_some();
        self.swap_field(&mut field);
        self.chat_field = Some(field);
        if place == SendPlace::chat(place.thread.peer_id()) {
            super::draft_sync::take_migrated_draft(place.thread.peer_id(), backend);
        }
        self.load_draft_into_field(backend.load_place_draft(place));
        self.edits.opened();
        if let Some((poll, list)) = self.left_boxes.remove(&place) {
            (self.poll_box, self.todo_box) = (poll, list);
        }
    }

    /// `place` is left: what is in its field is stored, and the field of the chat is back.
    pub(super) fn close_field(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend) {
        self.save_field_of(place, backend);
        self.put_field_away(place, backend);
        self.attach_box = None;
        self.discard_box = None;
        self.cancel_edit_box = false;
        self.desk.close();
        // A poll or a checklist half made waits with its place.
        let (poll, list) = (self.poll_box.take(), self.todo_box.take());
        if poll.is_some() || list.is_some() {
            self.left_boxes.insert(place, (poll, list));
        }
        if let Some(mut chat) = self.chat_field.take() {
            chat.compose.share_settings_of(&self.compose);
            self.swap_field(&mut chat);
            // It may have been chosen in the place.
            if let Some(chosen) = backend.default_send_as_peer(self.active_peer) {
                self.compose.send_as.selected = Some(chosen);
            }
        }
    }

    /// Whether something in the field on screen is lost when its place is left: files that are not
    /// sent yet, or an edit that is not kept.
    #[must_use]
    pub fn has_unkept_work(&self) -> bool {
        let edits = self.compose.edit_draft().is_some();
        self.attach_box.is_some() || edits && !self.keeps_edits(self.field_place())
    }

    /// Stores the draft and the unfinished edit in the field on screen, which is that of `place`.
    pub(super) fn save_field_of(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend) {
        self.finish_writing();
        if place.thread.peer_id().is_zero() {
            return;
        }
        if self.keeps_edits(place) {
            self.edits.save_now(place, &self.compose, backend);
        }
        let current = self.compose.current_rich_draft();
        if self.draft_sync.is_changed(&current) {
            backend.save_place_draft(place, current.clone());
            self.draft_sync.saved(current);
        }
    }

    /// Scheduled messages cannot be edited, and a separate window keeps its edit to itself: the
    /// main window can show the same chat.
    pub(super) const fn keeps_edits(&self, place: SendPlace) -> bool {
        !place.scheduled && !self.separate_window
    }

    /// Takes over what the settings say about every field, from the main view.
    pub fn share_field_settings_of(&mut self, main: &Self) {
        let settings = main
            .chat_field
            .as_ref()
            .map_or(&main.compose, |waiting| &waiting.compose);
        self.compose.send_shortcut = settings.send_shortcut;
        self.compose
            .spellchecker
            .share_settings_of(&settings.spellchecker);
        self.translate_chats = main.translate_chats;
    }

    /// This view is a window of its own.
    pub const fn set_separate_window(&mut self) {
        self.separate_window = true;
    }

    /// Whether the field on screen can be written in, for shortcuts.
    #[must_use]
    pub const fn is_field_shown(&self) -> bool {
        self.field_shown
    }

    /// Before the section of the open place is painted: its field takes over what changed in the
    /// store and what the server refused.
    pub(super) fn begin_field(&mut self, ui: &Ui, backend: &mut dyn HistoryBackend, now_secs: f64) {
        let ctx = ui.ctx();
        self.field_shown = false;
        let Some(open) = &self.open_place else {
            self.last_compose_rect = Rect::NOTHING;
            return;
        };
        let place = open.place;
        let messages_in = open.list.peer_id();
        self.give_back_to_field(place, backend, now_secs);
        if !place.scheduled {
            // Sent from here for later (the menu of the send button).
            let later = SendPlace {
                scheduled: true,
                ..place
            };
            self.give_back_to_field(later, backend, now_secs);
        }
        let now_ms = (now_secs * 1000.0).max(0.0) as u64;
        self.sync_draft(place, backend, now_ms);
        if self.keeps_edits(place) {
            self.sync_open_edit(place, backend, ctx, now_ms);
        }
        self.name_the_reply();
        let field = self.compose.input_id(messages_in);
        self.take_chat_keys(ui, field);
        self.follow_send_as(messages_in, backend);
    }

    /// The server may refuse whom one chose to write as: the messages go out as who is saved.
    pub(super) fn follow_send_as(&mut self, chat: PeerId, backend: &dyn HistoryBackend) {
        if chat.is_zero() {
            return;
        }
        let saved = backend.default_send_as_peer(chat);
        let send_as = &mut self.compose.send_as;
        if send_as.selected.is_none() || send_as.saved != saved {
            send_as.selected = saved;
        }
        send_as.saved = saved;
    }

    /// A reply that came with a draft knows its message by number only.
    fn name_the_reply(&mut self) {
        let ComposeMode::Reply { msg_id, author, .. } = &self.compose.mode else {
            return;
        };
        if author != compose::REPLY_WITHOUT_NAME {
            return;
        }
        let found = self
            .find_loaded_message(*msg_id)
            .map(|m| (m.sender_name.clone(), m.preview_snippet()));
        if let (
            Some((name, text)),
            ComposeMode::Reply {
                author, preview, ..
            },
        ) = (found, &mut self.compose.mode)
        {
            (*author, *preview) = (name, text);
        }
    }

    /// What takes the place of the field when nothing can be written in the open place.
    pub(super) fn why_read_only(&self, backend: &dyn HistoryBackend) -> Option<ReadOnly> {
        let open = self.open_place.as_ref()?;
        let outside = |peer_id| {
            let caps = backend.peer_menu_caps(peer_id);
            // A basic group one has left takes nobody back who asks (`updateSendAction` asks for
            // `asChannel()`).
            caps.is_some_and(|caps| {
                !caps.am_in
                    && !caps.monoforum
                    && caps.kind != tg_app_core::history::peer_menu::PeerMenuKind::BasicGroup
            })
        };
        let thread = match open.place.thread {
            ThreadKey::Main(peer_id) => {
                let info = open.info.as_ref()?;
                if info.summary.can_send || info.summary.id != peer_id {
                    return None;
                }
                let button = !open.place.scheduled
                    && (outside(peer_id) || info.summary.kind == PeerKind::Channel);
                return Some(if button {
                    ReadOnly::Button
                } else {
                    ReadOnly::Why(tg_lang::tr::lng_group_not_accessible())
                });
            }
            // Whom the server lets write to a channel, it says when a message is refused.
            ThreadKey::SavedSublist { .. } => return None,
            thread => thread,
        };
        // Not known before the discussion group is.
        // Of comments the discussion group, not the channel.
        let info = open.info.as_ref()?;
        let rights = backend.file_send_rights(thread.peer_id(), Some(thread));
        if !rights.read_only {
            return None;
        }
        // `BottomControls::isJoinGroup`.
        if !open.place.scheduled && outside(info.summary.id) {
            return Some(ReadOnly::Button);
        }
        let why = rights.nothing_allowed();
        Some(ReadOnly::Why(why.map_or_else(
            tg_lang::tr::lng_group_not_accessible,
            str::to_owned,
        )))
    }

    /// "JOIN GROUP", or "MUTE" of a channel, instead of the field (`BottomControls`).
    fn show_place_button(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let info = self.open_place.as_ref().and_then(|open| open.info.clone());
        let Some(info) = info else {
            return;
        };
        let (peer_id, muted) = (info.summary.id, info.summary.muted);
        let events = self.compose.show_extended_with_bots(
            ui,
            rect,
            peer_id,
            false,
            muted,
            "",
            look.colors,
            &*backend,
            0,
            &[],
            false,
            None,
        );
        for event in events {
            match event {
                ComposeEvent::JoinChat => {
                    if let Err(error) = backend.join_chat(peer_id) {
                        self.show_send_failure(&error, info.summary.kind, &*backend, now_secs);
                    }
                }
                ComposeEvent::ToggleMute => {
                    let _ = backend.toggle_mute(peer_id);
                }
                _ => {}
            }
        }
    }

    /// Height of the field of the open place at this width.
    pub(super) fn field_height(&self, width: f32) -> f32 {
        self.compose.desired_height(width, true)
    }

    /// Paints the field of the open place where its section left room for it, with its popups, and
    /// does what is asked for in it.
    pub(super) fn show_place_field(
        &mut self,
        ui: &mut Ui,
        read_only: Option<&ReadOnly>,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let open = self.open_place.as_ref()?;
        let (rect, place) = (open.field_rect, open.place);
        if !rect.is_positive() {
            return None;
        }
        let list_rect = open.list_rect;
        let hint = open.field_hint.clone();
        match read_only {
            Some(ReadOnly::Why(why)) => {
                paint_read_only(ui, rect, why, look.colors);
                return None;
            }
            Some(ReadOnly::Button) => {
                self.show_place_button(ui, rect, look, backend, now_secs);
                return None;
            }
            None => {}
        }
        let info = open
            .info
            .clone()
            .or_else(|| backend.peer_info(place.thread.peer_id()))?;
        self.field_shown = true;
        self.last_compose_rect = rect;
        let rights_peer = info.summary.id;
        let bot_peer_id = to_bot_peer(rights_peer);
        let bots = backend.as_bots_backend();
        let has_bots_backend = bots.is_some();
        let bot = bots.and_then(|b| b.load_bot_chat_for_peer(bot_peer_id));
        let bot_commands = bots
            .map(|b| b.commands_for_peer(bot_peer_id))
            .unwrap_or_default();
        let bot_peer_kind = to_bot_peer_kind(info.summary.kind, bot.is_some());
        let send_as = if place.scheduled || matches!(place.thread, ThreadKey::SavedSublist { .. }) {
            Vec::new()
        } else {
            backend.send_as_peers(rights_peer)
        };
        let wait = if place.scheduled {
            0
        } else {
            let now = section_now_unix(&*backend);
            backend
                .slow_mode_state(rights_peer)
                .remaining_secs(i64::from(now))
        };
        let when_online = place.is_chat()
            && info.summary.kind == PeerKind::User
            && !info.summary.is_saved_messages;
        let chrome = ComposeBotChrome {
            menu_button: None,
            has_bot_commands: !bot_commands.is_empty(),
            commands_popup_open: self.bot_commands_open,
            has_reply_keyboard: false,
            reply_keyboard_visible: false,
            use_bot_attach_menu: has_bots_backend,
            bot_attach_open: self.bot_attach_open,
            use_rich_inline_results: has_bots_backend,
            palette: look.palette,
        };
        let field = self.compose.input_id(rights_peer);
        self.settle_focus(ui, field, true);
        if self.take_attach_key() {
            let files_for = super::file_entry::FilePlace::of(place);
            self.attach_pressed(files_for, None, &*backend, ui.ctx(), now_secs);
        }
        self.compose.waits_for_place = self.not_ready(&*backend).is_some();
        let events = self.compose.show_extended_with_bots(
            ui,
            rect,
            rights_peer,
            true,
            info.summary.muted,
            &hint,
            look.colors,
            &*backend,
            wait,
            &send_as,
            when_online,
            Some(chrome),
        );
        let action = self.handle_compose_events(ui, events, &info, bot.as_ref(), backend, now_secs);
        let now_ms = (now_secs * 1000.0).max(0.0) as u64;
        let popups = self.show_bot_popups(
            ui,
            list_rect,
            rect,
            place.thread.peer_id(),
            &info,
            bot_peer_id,
            bot_peer_kind,
            bot.as_ref(),
            &bot_commands,
            backend,
            look.palette,
            now_secs,
            now_ms,
        );
        popups.or(action)
    }

    /// After the place was painted: keys that found no field do not wait for the next one.
    pub(super) fn end_field(&mut self) {
        if !self.field_shown {
            self.last_compose_rect = Rect::NOTHING;
        }
        if self.open_place.is_some() && !self.field_shown && self.compose.is_recording() {
            self.pause_recording();
        }
        self.compose.pending_shortcut = None;
        if self.open_place.is_some() || !self.field_shown {
            self.stash_requested = false;
        }
    }
}

/// The line in place of the field where nothing can be written.
fn paint_read_only(ui: &Ui, rect: Rect, why: &str, colors: &HistoryColors) {
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::ZERO, colors.bar_bg);
    let galley = ui.painter().layout(
        why.to_owned(),
        FontId::proportional(13.0),
        colors.sub_text_fg,
        (rect.width() - 24.0).max(60.0),
    );
    let at = rect.center() - galley.size() * 0.5;
    ui.painter()
        .with_clip_rect(rect)
        .galley(at, galley, colors.sub_text_fg);
}
