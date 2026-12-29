//! The message list of a place inside the chat view: a topic, comments, one chat of Saved
//! Messages, the direct messages of a channel, scheduled messages. It is the list of the chat
//! ([`HistoryInnerWidget`]) with an owner of its own; this file has what surrounds it, and hands
//! what a person does to a message to the same handlers as the chat (`ChatWidget::list*`,
//! `ScheduledWidget::list*` in `history_view_chat_section.cpp` and
//! `history_view_scheduled_section.cpp`).
//!
//! While a place is open, [`HistoryWidget::list`] is its list, so an action finds the message of
//! this place. The peer is [`HistoryBackend::place_peer`]: the discussion group for comments.

use egui::{Rect, Ui, Vec2};
use tg_app_core::core_types::dto::monoforum::SuggestApprovalDecision;
use tg_app_core::history::backend::SendPlace;
use tg_app_core::stand_in::theme::Palette;

use super::bars::{TopBarEvent, paint_scroll_to_bottom_button, paint_selection_top_bar};
use super::compose::ComposeMode;
use super::file_entry::FilePlace;
use super::sections_ui::{HistorySectionKind, paint_empty_section_pill};
use super::*;
use tg_audio::FullMsgId;

/// What a list says while its first page is not there. A page that comes quickly brings no word
/// with it.
#[derive(Debug, Default)]
pub(super) struct FirstPage {
    /// Since when it is waited for.
    since: Option<f64>,
}

/// So long nothing is said.
const SAY_LOADING_AFTER: f64 = 0.4;

impl FirstPage {
    /// The page is there, or another list is shown.
    pub(super) fn is_here(&mut self) {
        self.since = None;
    }

    /// It says that the page could not be loaded, or did so the last time.
    #[cfg(test)]
    pub(super) fn failed(&self) -> bool {
        self.since == Some(f64::NEG_INFINITY)
    }

    pub(super) fn show(&mut self, ui: &Ui, rect: Rect, failed: bool, colors: &HistoryColors) {
        let now = ui.ctx().input(|i| i.time);
        if failed {
            // Asked for again, it says at once that it loads.
            self.since = Some(f64::NEG_INFINITY);
            paint_not_loaded(ui, rect, colors);
            return;
        }
        let waited = now - *self.since.get_or_insert(now);
        if waited >= SAY_LOADING_AFTER {
            let text = tg_lang::tr::lng_contacts_loading();
            paint_empty_section_pill(ui.painter(), rect, &text, colors);
        } else {
            let rest = std::time::Duration::from_secs_f64(SAY_LOADING_AFTER - waited);
            ui.ctx().request_repaint_after(rest);
        }
    }
}

/// How a place is painted this frame.
#[derive(Debug, Clone, Copy)]
pub struct PlaceLook<'a> {
    /// Colors of the list and the bars.
    pub colors: &'a HistoryColors,
    /// The palette behind them.
    pub palette: &'a Palette,
    /// Wide chat layout.
    pub wide: bool,
}

/// The list of a place, with what belongs to it alone.
#[derive(Debug)]
pub struct PlaceList {
    pub(super) place: SendPlace,
    pub(super) list: HistoryInnerWidget,
    /// The chat of the messages.
    pub(super) info: Option<HistoryPeerInfo>,
    info_version: Option<u64>,
    events: Vec<InnerEvent>,
    pub(super) list_rect: Rect,
    /// Where the section wants the field; nowhere when there is none.
    pub(super) field_rect: Rect,
    /// What an empty field says.
    pub(super) field_hint: String,
    /// The chat of the messages could not be asked for.
    failed: bool,
    /// What an empty list says while its first page is not there.
    first_page: FirstPage,
    /// The post above the comments was there.
    had_post: bool,
}

impl PlaceList {
    /// An empty list of `place`.
    #[must_use]
    pub fn new(place: SendPlace) -> Self {
        Self {
            place,
            list: HistoryInnerWidget::for_place(place),
            info: None,
            info_version: None,
            events: Vec::new(),
            list_rect: Rect::NOTHING,
            field_rect: Rect::NOTHING,
            field_hint: String::new(),
            failed: false,
            first_page: FirstPage::default(),
            had_post: false,
        }
    }

    /// The list itself.
    #[must_use]
    pub const fn inner(&self) -> &HistoryInnerWidget {
        &self.list
    }

    /// Mutable access to the list itself.
    pub const fn inner_mut(&mut self) -> &mut HistoryInnerWidget {
        &mut self.list
    }

    /// The first page is not there yet.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.info.is_none() || self.list.peer_id().is_zero() || self.list.is_loading_peer()
    }

    /// Whether [`Self::count`] is known: the first page is there.
    #[must_use]
    pub fn is_counted(&self) -> bool {
        !self.is_loading() && !self.list.first_page_missing()
    }

    /// Messages of the place, without the post and the line above comments.
    #[must_use]
    pub fn count(&self) -> usize {
        let above = match self.place.thread {
            ThreadKey::Replies { .. } if !self.place.scheduled => 2,
            _ => 0,
        };
        self.list.total_count().saturating_sub(above)
    }

    /// The post of these comments was deleted while they are open.
    fn lost_its_post(&mut self) -> bool {
        let divider =
            |m: &HistoryMessage| m.id == tg_app_core::history::places::COMMENTS_DIVIDER_ID;
        let has_post = self.list.messages().iter().any(divider);
        self.had_post |= has_post;
        self.had_post && !has_post && self.list.list().loaded_at_top && !self.is_loading()
    }

    /// Follows the place; call before the section is painted.
    fn refresh(&mut self, backend: &dyn HistoryBackend) {
        // The chat of comments is known once their first page was asked for.
        let Some(peer_id) = backend.place_peer(self.place) else {
            let first = backend.place_page(
                self.place,
                tg_app_core::history::places::PageAt::Around(MsgId::SHOW_AT_UNREAD),
                1,
                1,
            );
            self.failed = first == super::backend::Loadable::Failed;
            return;
        };
        let version = backend.chat_version(peer_id);
        if self.info_version != Some(version) || self.info.is_none() {
            self.info_version = Some(version);
            self.info = backend.peer_info(peer_id).or_else(|| self.info.take());
        }
        let Some(info) = &self.info else {
            return;
        };
        self.list.follow_place(peer_id, backend, info.summary.kind);
    }

    /// Paints the list and its scroll-down button in `rect`; what was clicked is handled after the
    /// section is painted.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        empty: &str,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) {
        self.list_rect = rect;
        let Some(info) = &self.info else {
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::ZERO, look.colors.canvas_bg);
            self.first_page.show(ui, rect, self.failed, look.colors);
            return;
        };
        self.events = self.list.show_with_bots(
            ui,
            rect,
            info,
            look.wide,
            "",
            look.colors,
            look.palette,
            None,
            false,
            backend,
        );
        if self.list.first_page_missing() {
            let failed = !self.is_loading();
            self.first_page.show(ui, rect, failed, look.colors);
        } else {
            self.first_page.is_here();
            if self.list.messages().is_empty() {
                paint_empty_section_pill(ui.painter(), rect, empty, look.colors);
            }
        }
        if self.list.show_scroll_down_button()
            && paint_scroll_to_bottom_button(ui, rect, self.list.unread_count(), look.colors)
        {
            // Takes back a jump whose page is still on its way.
            let kind = info.summary.kind;
            // `CornerButtons::downClick`, as in the chat.
            let goes_to_end = ui.input(|i| i.modifiers.command);
            let back_to = self.list.reply_return().filter(|_| !goes_to_end);
            let to = back_to.unwrap_or(MsgId::SHOW_AT_END);
            self.list.jump_to_message(to, &*backend, kind, 0);
        }
    }

    /// Follows the place and paints it where nothing can be done to a message (the chat preview).
    pub fn show_only(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        empty: &str,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) {
        self.refresh(&*backend);
        self.show(ui, rect, empty, look, backend);
        self.events.clear();
    }

    /// The section wants the field in `rect`, and `hint` in it while it is empty.
    pub(crate) fn place_field(&mut self, rect: Rect, hint: impl Into<String>) {
        self.field_rect = rect;
        self.field_hint = hint.into();
    }
}

impl HistoryWidget {
    /// The list on screen: that of the open place, or of the chat.
    #[must_use]
    pub fn list(&self) -> &HistoryInnerWidget {
        self.open_place
            .as_ref()
            .map_or(&self.inner, |open| &open.list)
    }

    /// Mutable access to the list on screen, see [`Self::list`].
    pub fn list_mut(&mut self) -> &mut HistoryInnerWidget {
        match &mut self.open_place {
            Some(open) => &mut open.list,
            None => &mut self.inner,
        }
    }

    /// Shows `place` in `rect` of the window `whole`: the list, what can be done to its messages,
    /// the field, and their boxes, without the bars of a chat (`SeparateType::Chat`).
    pub fn show_place(
        &mut self,
        ui: &mut Ui,
        whole: Rect,
        rect: Rect,
        place: SendPlace,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) -> Option<HistoryAction> {
        let now_secs = ui.ctx().input(|i| i.time);
        self.change_place(Some(place), backend);
        self.begin_place(ui.ctx());
        self.begin_field(ui, backend, now_secs);
        self.take_back_from_window(place, backend);
        self.give_back_submitted(backend);
        self.tell_of_doubt(place.thread.peer_id(), &*backend, now_secs);
        let files_for = Some(FilePlace::of(place));
        self.begin_files(ui, whole, files_for, backend, now_secs);
        let read_only = self.why_read_only(&*backend);
        let field_height = self
            .compose
            .desired_height(rect.width(), read_only.is_none());
        let top = (rect.bottom() - field_height).max(rect.top());
        let (list_rect, field_rect) = rect.split_top_bottom_at_y(top);
        if let Some(open) = &mut self.open_place {
            open.place_field(field_rect, tg_lang::tr::lng_message_ph());
            open.show(
                ui,
                list_rect,
                &tg_lang::tr::lng_chat_intro_default_title(),
                look,
                backend,
            );
        }
        let field = self.show_place_field(ui, read_only.as_ref(), look, backend, now_secs);
        let action = self
            .finish_place(ui, whole, look, backend, now_secs)
            .or(field);
        self.end_files(ui, files_for, look.colors, backend, now_secs);
        self.paint_status_toast(ui, list_rect, now_secs);
        // This window has one place: comments and the scheduled messages open in the main one.
        let section = self.active_section.take();
        section.map(HistoryAction::OpenSection).or(action)
    }

    /// A text sent from this window that the server refused returns to its field, not to that of
    /// the main window.
    fn take_back_from_window(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend) {
        if self.sent_from_window.is_empty() || !place.is_chat() {
            return;
        }
        let list = self.list().messages();
        let first = self.sent_from_window[0];
        let refused: Vec<MsgId> = list
            .iter()
            .skip_while(|m| m.id != first)
            .filter(|m| m.extra.send_failed && m.outgoing && m.media.is_none())
            .map(|m| m.id)
            .collect();
        let known: Vec<MsgId> = list
            .iter()
            .filter(|m| m.is_sending || m.extra.send_failed)
            .map(|m| m.id)
            .collect();
        self.sent_from_window.retain(|id| known.contains(id));
        let kind = self
            .open_place
            .as_ref()
            .and_then(|open| open.info.as_ref())
            .map(|info| info.summary.kind);
        if let Some(kind) = kind
            && !refused.is_empty()
        {
            self.take_back_refused(place.thread.peer_id(), &refused, backend, kind);
        }
    }

    /// The place shown with [`Self::show_place`] goes off screen for good.
    pub fn leave_place(&mut self, backend: &mut dyn HistoryBackend) {
        self.finish_view_once(backend);
        self.enter_place(None, backend);
    }

    /// The server's answer to something another view has taken from the backend.
    pub fn submit_answered_elsewhere(
        &mut self,
        finished: &tg_app_core::history::backend::FinishedSubmit,
    ) {
        if finished.kind == tg_app_core::history::backend::SubmitKind::Caption {
            let message = (finished.peer_id, finished.msg_id);
            self.caption_box_answered(message, finished.error.is_some());
        }
        if let Some(index) = self
            .submitted_messages
            .iter()
            .position(|s| s.peer_id == finished.peer_id && s.local_ids.contains(&finished.msg_id))
        {
            if finished.error.is_some() {
                self.submitted_messages[index].refused = true;
            } else {
                self.submitted_messages.remove(index);
            }
        }
        if finished.kind == tg_app_core::history::backend::SubmitKind::Edit {
            self.edit_in_field_answered(
                finished.peer_id,
                finished.msg_id,
                finished.error.is_none(),
            );
        }
        self.look_at_answered(finished.peer_id);
    }

    /// The server's answers this view has taken, for the views in other windows.
    pub fn take_heard_submits(&mut self) -> Vec<tg_app_core::history::backend::FinishedSubmit> {
        std::mem::take(&mut self.heard_submits)
    }

    /// Escape in the chat or a place: ends what was begun there, one thing at a time. `false` when
    /// there is nothing left and the chat or the place itself can close (`ListWidget::keyPressEvent`,
    /// `ChatWidget::listCancelRequest`).
    pub fn escape_in_place(&mut self) -> bool {
        if self.escape_question() {
            return true;
        }
        if self.has_message_box() {
            self.close_message_boxes();
            return true;
        }
        let list = self.list_mut();
        if list.close_menu() {
            return true;
        }
        if list.selected_count() > 0 {
            list.clear_selection();
            return true;
        }
        if self.close_over_field() || self.ask_to_discard() {
            return true;
        }
        match self.compose.mode {
            ComposeMode::Edit { .. } => {
                self.cancel_edit_or_ask();
                return true;
            }
            ComposeMode::Forward { .. } => {
                self.compose.cancel_mode();
                return true;
            }
            // The answer goes with the text that is written for it.
            ComposeMode::Reply { .. } if self.compose.text.trim().is_empty() => {
                self.compose.cancel_mode();
                return true;
            }
            ComposeMode::Reply { .. } | ComposeMode::Normal => {}
        }
        // Direct messages with one person: back to the list of people.
        self.monoforum_active.is_some() && self.monoforum_section.active_sublist.take().is_some()
    }

    /// The open place, if a place other than the chat is on screen.
    #[must_use]
    pub const fn open_place(&self) -> Option<&PlaceList> {
        self.open_place.as_ref()
    }

    /// Shows a message that was just sent from the list on screen.
    pub(super) fn show_sent(&mut self, message: HistoryMessage, kind: PeerKind) {
        match &mut self.open_place {
            // The place has it already, in its order.
            Some(open) => open.list.show_what_was_sent(),
            None => self.inner.append_message(message, kind),
        }
    }

    /// Reads one message of the list on screen again after something was done to it.
    pub(super) fn reread(&mut self, peer_id: PeerId, msg_id: MsgId, backend: &dyn HistoryBackend) {
        if let Some(open) = &mut self.open_place {
            open.list.look_again();
            return;
        }
        // It is loaded: nothing is asked for here. What is not comes with the next update.
        let super::backend::Loadable::Ready(page) =
            backend.try_load_slice_around(peer_id, msg_id, 0, 0)
        else {
            return;
        };
        if let Some(updated) = page.messages.into_iter().find(|m| m.id == msg_id) {
            self.inner.update_message_in_place(updated);
        }
    }

    /// Makes `place` the place on screen (`None`: the chat). Boxes and menus of the messages that
    /// leave the screen close with them: they would reach a message of the same number elsewhere.
    pub(super) fn enter_place(
        &mut self,
        place: Option<SendPlace>,
        backend: &mut dyn HistoryBackend,
    ) {
        let now = self.open_place.as_ref().map(|open| open.place);
        if now == place {
            if let Some(open) = &mut self.open_place {
                open.list.share_settings_of(&self.inner);
                open.refresh(&*backend);
            }
            return;
        }
        self.field_opened();
        self.close_message_boxes();
        self.scheduled_section.close_boxes();
        self.stop_flights();
        self.inner.close_menu();
        if let Some(mut open) = self.open_place.take() {
            self.close_field(open.place, backend);
            if backend.place_peer(open.place) != Some(open.place.thread.peer_id()) {
                // Comments are in another chat (`ChatWidget::activeChat`).
                self.inner.count_posts_again();
            }
            open.list
                .media_runtime_mut()
                .hand_audio_to(self.inner.media_runtime_mut());
            self.inner.show_what_plays();
            backend.set_place_open(open.place, false);
            // The buttons of this list are gone; those of the chat still wait for their answers.
            self.pending_callbacks = std::mem::take(&mut self.chat_callbacks);
        }
        if let Some(place) = place {
            backend.set_place_open(place, true);
            self.chat_callbacks = std::mem::take(&mut self.pending_callbacks);
            let mut open = PlaceList::new(place);
            self.open_field(place, backend);
            self.inner
                .media_runtime_mut()
                .hand_audio_to(open.list.media_runtime_mut());
            open.list.share_settings_of(&self.inner);
            open.refresh(&*backend);
            self.open_place = Some(open);
        }
    }

    /// Whether something plays or is paused in the player of this view.
    #[must_use]
    pub fn has_track(&self) -> bool {
        self.list().media_runtime().has_track()
    }

    /// The player follows what happened to it elsewhere, see [`AudioPlayerBar::settle`].
    ///
    /// [`AudioPlayerBar::settle`]: tg_app_media::media::player_bar::AudioPlayerBar::settle
    pub fn settle_player(&mut self) {
        self.list_mut()
            .media_runtime_mut()
            .audio_player_bar_mut()
            .settle();
    }

    /// Stops what plays here.
    pub fn stop_player(&mut self) {
        let runtime = self.list_mut().media_runtime_mut();
        runtime.audio_player_bar_mut().player_mut().stop_and_close();
        runtime.audio_player_bar_mut().stop_and_close();
        runtime.clear_unmuted_round_video();
    }

    /// The bar of the player over a separate window while something plays in it; what is left of
    /// `rect` is for the messages.
    pub fn show_player_bar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        palette: &Palette,
        backend: &dyn HistoryBackend,
    ) -> Rect {
        let now_ms = (ui.input(|i| i.time) * 1000.0) as i64;
        let runtime = self.list_mut().media_runtime_mut();
        if !runtime.audio_player_bar().is_visible() {
            return rect;
        }
        let (bar, rest) = rect.split_top_bottom_at_y(rect.top() + MEDIA_PLAYER_HEIGHT);
        let mut event = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            event = runtime.show_top_audio_bar(ui, palette, now_ms);
        });
        if let Some(AudioPlayerBarEvent::ShowItem(id)) = event {
            let of_another = runtime.account_of_message(id).is_some();
            let place = self.open_place.as_ref().map(|open| open.place.thread);
            let peer_id = place.map(|thread| thread.peer_id());
            if !of_another
                && peer_id == Some(PeerId(id.peer.0))
                && let Ok(msg_id) = i32::try_from(id.msg.0)
                && let Some(info) = peer_id.and_then(|peer_id| backend.peer_info(peer_id))
            {
                let kind = info.summary.kind;
                self.list_mut()
                    .jump_to_message(MsgId(msg_id), backend, kind, now_ms);
            } else {
                self.player_click = Some(id);
            }
        }
        rest
    }

    /// The message of the track whose name was clicked in the bar of this window: it is of a chat
    /// that is not here.
    pub fn take_player_click(&mut self) -> Option<FullMsgId> {
        self.player_click.take()
    }

    /// Gives the player to another view, that of the window the person looks at.
    pub fn hand_player_to(&mut self, next: &mut Self) {
        let list = next.list_mut();
        self.list_mut()
            .media_runtime_mut()
            .hand_audio_to(list.media_runtime_mut());
        list.show_what_plays();
        self.list_mut().show_what_plays();
    }

    /// Gives the player to the view of another account; `backend` is that of this one, `account`
    /// and `next_account` are their numbers.
    pub fn carry_player_to(
        &mut self,
        next: &mut Self,
        (account, next_account): (i32, i32),
        backend: &dyn HistoryBackend,
    ) {
        if !self.has_track() {
            return;
        }
        self.list_mut()
            .media_runtime_mut()
            .pack_tracks(account, &mut |id| {
                let msg = i32::try_from(id.context_id.msg.0).ok()?;
                backend.open_media_stream(PeerId(id.context_id.peer.0), MsgId(msg))
            });
        self.list_mut()
            .media_runtime_mut()
            .hand_audio_to(next.list_mut().media_runtime_mut());
        next.list_mut()
            .media_runtime_mut()
            .unpack_tracks(next_account);
        next.list_mut().show_what_plays();
        self.list_mut().show_what_plays();
    }

    /// What flies or bursts over the list belongs to its messages: it ends with them.
    pub(super) fn stop_flights(&mut self) {
        self.reaction_flight = None;
        self.fly_effects.clear();
        self.reactions_picker.active_bursts.clear();
    }

    /// Closes every box that is about messages of the list on screen.
    pub(super) fn close_message_boxes(&mut self) {
        self.pending_dissolve = None;
        self.delete_box = None;
        self.report_box = None;
        self.block_from_replies_box = None;
        self.paid_stars.close_box();
        self.reactions_picker.close();
        self.who_reacted_modal = None;
        self.seen_by_modal = None;
        self.poll_voters_modal = None;
        self.translate_box = None;
        self.add_poll_option_box = None;
        self.add_todo_tasks_box = None;
        self.todo_box = self
            .todo_box
            .take()
            .filter(|list| list.editing_msg_id.is_none());
        self.edit_factcheck_box = None;
        self.edit_caption_box = self.edit_caption_box.take().filter(|b| b.saving);
        self.drawing = None;
        self.bot_modal = None;
    }

    /// Whether a box about a message of the list on screen is open.
    pub(super) fn has_message_box(&self) -> bool {
        self.delete_box.is_some()
            || self.report_box.is_some()
            || self.block_from_replies_box.is_some()
            || self.reactions_picker.target_msg_id.is_some()
            || self.who_reacted_modal.is_some()
            || self.seen_by_modal.is_some()
            || self.poll_voters_modal.is_some()
            || self.translate_box.is_some()
            || self.add_poll_option_box.is_some()
            || self.add_todo_tasks_box.is_some()
            || self
                .todo_box
                .as_ref()
                .is_some_and(|list| list.editing_msg_id.is_some())
            || self.edit_factcheck_box.is_some()
            || self.edit_caption_box.is_some()
            || self.drawing.is_some()
            || self.bot_modal.is_some()
    }

    /// [`Self::enter_place`], and a view-once message that is open in the list that leaves the
    /// screen ends: it would go on over another place.
    pub(super) fn change_place(
        &mut self,
        place: Option<SendPlace>,
        backend: &mut dyn HistoryBackend,
    ) {
        if self.open_place.as_ref().map(|open| open.place) != place {
            self.finish_view_once(backend);
        }
        self.enter_place(place, backend);
    }

    /// What the open place needs after its section was painted: the selection bar, the clicks in
    /// the list, its boxes.
    pub(super) fn finish_place(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        self.end_field();
        let open = self.open_place.as_mut()?;
        if open.lost_its_post() {
            // `ChatWidget::_repliesRoot` is destroyed: `showBackFromStack`. There is nothing left
            // to ask about.
            self.compose.stop_recording();
            self.active_section = None;
            ui.ctx().request_repaint();
            return None;
        }
        let events = std::mem::take(&mut open.events);
        let place = open.place;
        let list_rect = open.list_rect;
        let info = open.info.clone()?;
        let peer_id = open.list.peer_id();
        if peer_id.is_zero() {
            return None;
        }
        let now_ms = (now_secs * 1000.0).max(0.0) as u64;
        self.last_list_rect = list_rect;
        self.request_dissolve_snapshot(ui.ctx());
        let mut action = self.selection_bar(ui, rect, place, &info, look, backend, now_secs);
        let mut rest = Vec::new();
        for event in events {
            match self.place_event(event, place, &info, backend, now_secs) {
                PlaceEvent::Done(done) => action = done.or(action),
                PlaceEvent::Other(event) => rest.push(event),
            }
        }
        let handled = self.handle_inner_events(
            ui.ctx(),
            rest,
            peer_id,
            &info,
            None,
            backend,
            now_secs,
            now_ms,
        );
        action = handled.or(action);
        if let Some(done) = self.tick_pending_bot_callbacks(backend, now_secs, now_ms) {
            action = Some(done);
        }
        if !self.pending_callbacks.is_empty() {
            ui.ctx().request_repaint();
        }
        self.show_effects_and_picker(ui, list_rect, peer_id, look.colors, backend, now_secs);
        let boxes = self.show_active_modals(
            ui,
            peer_id,
            &info,
            backend,
            now_secs,
            look.palette,
            look.colors,
        );
        let asked = self.show_bot_boxes(ui, rect, peer_id, backend, look.palette, now_secs);
        asked.or(boxes).or(action)
    }

    /// Before the section is painted: deleted messages turn to dust.
    pub(super) fn begin_place(&mut self, ctx: &egui::Context) {
        if let Some(open) = &self.open_place
            && let Some(kind) = open.info.as_ref().map(|info| info.summary.kind)
        {
            let (peer_id, list_rect) = (open.list.peer_id(), open.list_rect);
            self.finish_pending_dissolve(ctx, peer_id, kind, list_rect);
        }
    }

    /// The bar over the section's own while messages are selected (`TopBarWidget::showSelected`).
    #[allow(clippy::too_many_arguments)]
    fn selection_bar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        place: SendPlace,
        info: &HistoryPeerInfo,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let selected = self.list().selected_count();
        if selected == 0 {
            return None;
        }
        let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), HISTORY_TOP_BAR_HEIGHT));
        let can_send_now = place
            .scheduled
            .then(|| self.list().selected_can_be_sent_now());
        let event = paint_selection_top_bar(ui, bar, selected, can_send_now, look.colors).or_else(
            || {
                self.deletes_selected(ui.ctx())
                    .then_some(TopBarEvent::DeleteSelected)
            },
        )?;
        let ids = self.list().selected_msg_ids();
        match event {
            TopBarEvent::ForwardSelected => {
                let action = self.forward_from_place(place, info, ids, now_secs);
                if action.is_some() {
                    self.list_mut().clear_selection();
                }
                return action;
            }
            TopBarEvent::CopySelected => {
                let peer_id = info.summary.id;
                let refused = self.list().selection_copy_restriction(
                    backend.peer_allows_forwarding(peer_id),
                    info.summary.kind,
                );
                if let Some(toast) = refused {
                    self.show_toast(toast, now_secs);
                } else {
                    let copied = self.list().extract_selected_text();
                    if !copied.is_empty() {
                        ui.ctx().copy_text(copied);
                        self.show_toast("Copied selected messages", now_secs);
                    }
                    self.list_mut().clear_selection();
                }
            }
            TopBarEvent::DeleteSelected => {
                self.delete_box = Some(self.delete_box_for(
                    ids,
                    info,
                    false,
                    unix_now(backend, now_secs),
                    backend,
                ));
            }
            TopBarEvent::SendSelectedNow => self.scheduled_section.ask_to_send_now(ids),
            TopBarEvent::CancelSelection => self.list_mut().clear_selection(),
            _ => {}
        }
        None
    }

    fn forward_from_place(
        &mut self,
        place: SendPlace,
        info: &HistoryPeerInfo,
        msg_ids: Vec<MsgId>,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        if place.scheduled {
            self.show_toast("Scheduled messages can't be forwarded.", now_secs);
            return None;
        }
        if msg_ids.is_empty() {
            return None;
        }
        if self.has_timed_media(&msg_ids) {
            self.show_toast(FORWARD_TIMED_MEDIA, now_secs);
            return None;
        }
        Some(HistoryAction::ForwardMessages {
            from_peer: info.summary.id,
            msg_ids,
            options: Default::default(),
        })
    }

    /// Handles what goes to the field of the place, or is different there. The rest is the same as
    /// in a chat.
    fn place_event(
        &mut self,
        event: InnerEvent,
        place: SendPlace,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> PlaceEvent {
        let peer_id = info.summary.id;
        if place.scheduled {
            return self.scheduled_event(event, place, info, backend, now_secs);
        }
        match event {
            InnerEvent::Forward(msg_ids) => {
                return PlaceEvent::Done(self.forward_from_place(place, info, msg_ids, now_secs));
            }
            InnerEvent::EntityLink {
                msg_id,
                link: tg_ui::entity_link::EntityLink::BotCommand(command),
            } => {
                let text = self.command_in_chat(msg_id, &command, peer_id, info, &*backend);
                self.send_command(text, backend, now_secs);
            }
            InnerEvent::EntityLink {
                link:
                    tg_ui::entity_link::EntityLink::Hashtag(tag)
                    | tg_ui::entity_link::EntityLink::Cashtag(tag),
                ..
            } if tg_ui::entity_link::EntityLink::split_tag(&tag).is_none() => {
                self.start_search(&tag);
            }
            InnerEvent::Offer(pressed) => {
                let is_admin = self
                    .monoforum_active
                    .as_ref()
                    .is_some_and(|(.., admin)| *admin);
                let now_unix = unix_now(&*backend, now_secs) as i32;
                let accepted = backend.as_layer233_extras_mut().and_then(|extras| {
                    self.monoforum_section
                        .offer_pressed(pressed, peer_id, is_admin, now_unix, extras)
                });
                if let Some(msg_id) = accepted {
                    let decision = SuggestApprovalDecision::Approve {
                        schedule_date: None,
                    };
                    self.decide_on_post((peer_id, msg_id), decision, backend, now_secs);
                }
                self.list_mut().look_again();
            }
            event => return PlaceEvent::Other(event),
        }
        PlaceEvent::Done(None)
    }

    /// Scheduled messages have numbers of their own: a request that names a message of the chat
    /// would reach another one. Only what is listed here goes on.
    fn scheduled_event(
        &mut self,
        event: InnerEvent,
        place: SendPlace,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> PlaceEvent {
        let peer_id = place.thread.peer_id();
        match event {
            InnerEvent::SendScheduledNow(msg_ids) => {
                self.scheduled_section.ask_to_send_now(msg_ids);
            }
            InnerEvent::Reschedule(msg_ids) => {
                let first = msg_ids.first().copied();
                if let Some(message) = first.and_then(|id| self.find_loaded_message(id)).cloned() {
                    self.scheduled_section
                        .reschedule(&message, msg_ids, &info.summary, &*backend);
                }
            }
            InnerEvent::ShowInChat(msg_id) => {
                self.active_section = None;
                self.active_peer = peer_id;
                let now_ms = (now_secs * 1000.0) as i64;
                let kind = info.summary.kind;
                self.inner.jump_to_message(msg_id, backend, kind, now_ms);
            }
            InnerEvent::EntityLink {
                msg_id,
                link: tg_ui::entity_link::EntityLink::BotCommand(command),
            } => {
                // Like everything that is sent from here, it gets a time first.
                let text = self.command_in_chat(msg_id, &command, peer_id, info, &*backend);
                self.send_command(text, backend, now_secs);
            }
            InnerEvent::EntityLink {
                msg_id,
                link: tg_ui::entity_link::EntityLink::MediaTimestamp { msg_id: media, .. },
            } if media == i64::from(msg_id.0) => {
                self.show_toast(NOT_SENT_YET, now_secs);
            }
            InnerEvent::OpenMedia { .. }
            | InnerEvent::OpenFile { .. }
            | InnerEvent::OpenViewOnceMedia { .. } => {
                self.show_toast(NOT_SENT_YET, now_secs);
            }
            InnerEvent::Delete(_)
            | InnerEvent::StopUpload(_)
            | InnerEvent::Copied(_)
            | InnerEvent::CopiedRich { .. }
            | InnerEvent::CopyRestricted(_)
            | InnerEvent::OpenLink(_)
            | InnerEvent::OpenHiddenLink(_)
            | InnerEvent::OpenPeer(_)
            | InnerEvent::OpenStickerSet(_)
            | InnerEvent::OpenStory { .. }
            | InnerEvent::EntityLink { .. } => return PlaceEvent::Other(event),
            _ => {}
        }
        PlaceEvent::Done(None)
    }

    /// The server answered something about a message: the list on screen looks at it again.
    pub(super) fn look_at_answered(&mut self, peer_id: PeerId) {
        if let Some(open) = &mut self.open_place
            && open.list.peer_id() == peer_id
        {
            open.list.look_again();
        }
    }

    /// The server answered an edit: a field that still has it leaves the edit.
    pub(super) fn edit_in_field_answered(&mut self, peer_id: PeerId, msg_id: MsgId, saved: bool) {
        if let Some(open) = &self.open_place
            && open.list.peer_id() == peer_id
        {
            self.compose.edit_answered(msg_id, saved);
        }
        if self.active_peer == peer_id {
            self.chat_compose_mut().edit_answered(msg_id, saved);
        }
    }

    /// Comments in a restricted group are not shown (`refuseUnavailable` in
    /// `SessionNavigation::showRepliesForMessage`), and those on the screen close
    /// (`ChatWidget` on `PeerUpdateFlag::UnavailableReason`). The channel of the post is looked at
    /// where chats are opened.
    pub(super) fn refuse_restricted_comments(
        &mut self,
        backend: &dyn HistoryBackend,
    ) -> Option<HistoryAction> {
        let section = self.active_section?;
        let HistorySectionKind::Replies { peer_id, .. } = section else {
            return None;
        };
        let place = section.send_place()?;
        let group = backend
            .place_peer(place)
            .filter(|group| *group != peer_id)?;
        let reason = backend.peer_unavailable_reason(group)?;
        let open = self.open_place.as_ref().filter(|open| open.place == place);
        let was_open = open.is_some_and(PlaceList::is_counted);
        if open.is_some() {
            // Nothing can be sent there any more.
            self.compose.stop_recording();
        }
        self.active_section = None;
        Some(HistoryAction::CommentsUnavailable { reason, was_open })
    }

    /// The list of `section`, if it shows messages of a place.
    pub(super) fn place_of_section(section: HistorySectionKind) -> Option<SendPlace> {
        match section {
            HistorySectionKind::Scheduled { .. }
            | HistorySectionKind::Replies { .. }
            | HistorySectionKind::ForumTopicHistory { .. }
            | HistorySectionKind::SavedSublistHistory { .. } => section.send_place(),
            _ => None,
        }
    }
}

/// `shown` as its author wrote it, for the edit (`HistoryItem::originalText`).
pub(super) fn as_written(shown: HistoryMessage, backend: &dyn HistoryBackend) -> HistoryMessage {
    if !shown.extra.restricted {
        return shown;
    }
    backend
        .message_to_edit(shown.peer_id, shown.id)
        .unwrap_or(shown)
}

pub(super) fn unix_now(backend: &dyn HistoryBackend, now_secs: f64) -> i64 {
    backend
        .current_unix_time()
        .unwrap_or_else(|| i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64)
}

const NOT_SENT_YET: &str = "This can be opened once the message is sent.";

enum PlaceEvent {
    Done(Option<HistoryAction>),
    Other(InnerEvent),
}

/// The first page was refused, or did not come.
fn paint_not_loaded(ui: &Ui, rect: Rect, colors: &HistoryColors) {
    let text = "These messages could not be loaded.\nTrying again soon.";
    paint_empty_section_pill(ui.painter(), rect, text, colors);
    // The backend waits a moment before it asks again.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(2));
}
