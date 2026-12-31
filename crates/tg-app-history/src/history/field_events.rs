//! What a person does in the field, the same for the field of the chat and of every place
//! (`ChatWidget::setupComposeControls`, `ScheduledWidget::setupComposeControls`): each request
//! carries the [`SendPlace`] the field belongs to.

use egui::Ui;
use tg_app_core::history::backend::SendPlace;
use tg_app_core::history::peer_menu::ChannelMove;
use tg_app_core::history::pending_sends::SendAction;
use tg_app_core::history::sections_model::{CreatePollRequest, PollMessageExtras};
use tg_app_core::info::backend::SavedMusicTrack;
use tg_app_core::webview::backend::MiniAppSource;

use super::compose::ComposeMode;
use super::compose_extras::RecordedVoice;
use super::place_list::{as_written, unix_now};
use super::*;

/// Shown before the discussion group of comments is known.
pub(super) const STILL_LOADING: &str = "The messages are still loading. Please try again.";
/// Shown when a result of a bot is chosen while there is an offer.
const INLINE_WITHOUT_OFFER: &str =
    "Results of bots can't be a suggested post. Remove the offer to send this.";
/// Shown where only a text and its attachments can be written.
pub(super) const ARTICLE_ONLY_IN_CHAT: &str = "Articles can only be written in the chat itself.";

/// Something that goes out from a field.
pub(super) enum Outgoing {
    /// The text of the field.
    Field,
    /// The voice message that waits, paused, in the field.
    Voice,
    /// Complete messages, but for what the field says about each: files, places, a voice message.
    Messages(Vec<SendMessageExtended>),
    Sticker(tg_chat::DocumentId),
    Gif(tg_chat::DocumentId, String),
    /// The request and the box it was made in.
    Poll(
        Box<(CreatePollRequest, Option<PollMessageExtras>)>,
        Option<Box<CreatePollBoxState>>,
    ),
    Checklist(
        todo::CreateTodoListRequest,
        Option<Box<todo::EditTodoListBoxState>>,
    ),
    Music(Vec<SavedMusicTrack>),
    Inline(
        tg_bots::stand_in::UserId,
        Box<tg_bots::inline::InlineResult>,
    ),
    /// A bot command chosen in a list.
    Command(String),
    /// What was chosen for the text of the field, which goes with it once it is sent.
    Typed(Box<Outgoing>),
}

/// A recorded voice message (`ApiWrap::sendVoiceMessage`).
pub(super) fn voice_message(voice: RecordedVoice) -> Outgoing {
    Outgoing::Messages(vec![SendMessageExtended {
        media: Some(HistoryMedia::Voice(voice.attachment)),
        voice_ogg: Some(voice.ogg),
        ..SendMessageExtended::default()
    }])
}

/// `request` for the messages of `place`.
fn in_place(place: SendPlace, request: SendMessageExtended) -> SendMessageExtended {
    SendMessageExtended {
        thread_key: place.thread_key(),
        ..request
    }
}

/// `messages` without those of the older part, which come first: the keys that edit and answer
/// stay in the chat itself (`HistoryWidget::replyToPreviousMessage`, `History::lastEditableMessage`).
pub(super) fn without_old_part(messages: &[HistoryMessage]) -> &[HistoryMessage] {
    &messages[messages.partition_point(|m| m.id.is_old_part())..]
}

impl HistoryWidget {
    /// The place the field on screen belongs to.
    #[must_use]
    pub fn field_place(&self) -> SendPlace {
        self.open_place
            .as_ref()
            .map_or(SendPlace::chat(self.active_peer), |open| open.place)
    }

    /// An app of the attachment menu opens for this chat, its topic and the answer the field is
    /// about to write (`WebViewContext::action`).
    pub(super) fn attach_app_origin(&self, chat: PeerId) -> MiniAppOrigin {
        let topic = match self.field_place().thread {
            ThreadKey::Topic { topic_root_id, .. } => Some(topic_root_id.0),
            _ => None,
        };
        MiniAppOrigin {
            topic_root: topic,
            reply_to: self.compose.reply_target().0.map(|id| id.0),
            ..MiniAppOrigin::in_chat(MiniAppSource::AttachMenu, chat)
        }
    }

    /// Everything the field says about a message that is not its text (`prepareSendAction`).
    pub(super) fn send_action(&self) -> SendAction {
        let (reply_to, reply_quote) = self.compose.reply_target();
        SendAction {
            reply_to,
            reply_quote,
            silent: self.compose.silent_mode,
            send_as: self.compose.send_as.selected,
            suggest: self.compose.suggest.clone(),
            ..SendAction::to(self.field_place())
        }
    }

    /// The main window marks the chat as read when something was sent into it.
    pub(super) fn told_as_sent(&self, place: SendPlace, text: String) -> Option<HistoryAction> {
        self.open_place
            .is_none()
            .then(|| HistoryAction::SendMessage {
                peer_id: place.thread.peer_id(),
                text,
            })
    }

    /// Sends the text of the field, which is empty already; a refused one returns to it.
    fn send_field_text(
        &mut self,
        ui: &Ui,
        req: SendMessageExtended,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let place = self.field_place();
        let peer_id = place.thread.peer_id();
        let text = req.text.text.clone();
        let requested_effect_id = req.effect_id;
        let refused = req.clone();
        let waiting = self.not_ready(&*backend);
        let sent = match &waiting {
            Some(why) => Err(why.clone()),
            None => backend.send_message_extended(peer_id, in_place(place, req)),
        };
        let sent = match sent {
            Ok(sent) => sent,
            Err(err) => {
                self.compose.restore_request(&refused);
                self.compose.suggest = refused.suggest;
                match waiting {
                    Some(note) => self.show_toast(note, now_secs),
                    None => {
                        let to = Some(info.summary.id);
                        self.show_section_refusal(to, &err, &*backend, now_secs);
                    }
                }
                return false;
            }
        };
        self.forget_sent_draft(backend);
        backend.record_slow_mode_send(info.summary.id, unix_now(&*backend, now_secs));
        let sent_id = sent.id;
        let effect_to_play = sent.extra.effect_id.or(requested_effect_id);
        self.show_sent(sent, info.summary.kind);
        if let Some(eff_id) = effect_to_play {
            if self.open_place.is_none() {
                let mark = self.effect_watermark.entry(peer_id).or_default();
                *mark = (*mark).max(sent_id);
            }
            self.play_effects(vec![(sent_id, eff_id)], &*backend, now_secs);
        }
        if self.open_place.is_none() {
            self.start_send_flight(ui, peer_id, sent_id, &text, now_secs);
        } else {
            drop(self.compose.take_sent_field_text());
        }
        self.last_sent_text = text;
        if self.separate_window && sent_id.is_local() {
            self.sent_from_window.push(sent_id);
        }
        true
    }

    /// Why nothing can go out from this field yet.
    pub(super) fn not_ready(&self, backend: &dyn HistoryBackend) -> Option<String> {
        let place = self.field_place();
        // The discussion group is known with the first page: before, the comment would go to the
        // channel itself.
        (!place.is_chat() && backend.place_peer(place).is_none()).then(|| STILL_LOADING.to_owned())
    }

    /// Sends `out` from the field on screen, or asks for its time in the list of scheduled
    /// messages. Returns whether it went out.
    pub(super) fn send_out(
        &mut self,
        out: Outgoing,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        if self.field_place().scheduled {
            self.ask_time(out, info, &*backend);
            return false;
        }
        self.send_now(out, None, info, backend, now_secs)
    }

    /// Opens the box that asks when `out` is sent (`PrepareScheduleBox`).
    pub(super) fn ask_time(
        &mut self,
        out: Outgoing,
        info: &HistoryPeerInfo,
        backend: &dyn HistoryBackend,
    ) {
        // The text of an edit is that of a message which is there already.
        if matches!(out, Outgoing::Field) && matches!(self.compose.mode, ComposeMode::Edit { .. }) {
            return;
        }
        let peer = &info.summary;
        let mode = if peer.is_saved_messages {
            ScheduleBoxMode::SetReminder
        } else {
            ScheduleBoxMode::ScheduleMessage
        };
        self.waiting_for_time = Some(out);
        self.schedule_box = Some(ScheduleBoxState::new(
            mode,
            section_now_unix(backend),
            peer.kind == PeerKind::User && !peer.is_saved_messages,
            peer.title.clone(),
        ));
    }

    /// The box about the time was closed: `at` was chosen, or nothing.
    pub(super) fn time_chosen(
        &mut self,
        at: Option<i32>,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let out = self.waiting_for_time.take().unwrap_or(Outgoing::Field);
        let Some(at) = at else {
            self.no_time_for(out);
            return;
        };
        if self.send_now(out, Some(at), info, backend, now_secs) {
            self.show_toast(
                crate::history::sections_model::format_schedule_badge(at),
                now_secs,
            );
        }
    }

    /// No time was chosen for `out`: what was made in a box or recorded is not lost.
    pub(super) fn no_time_for(&mut self, out: Outgoing) {
        match out {
            Outgoing::Poll(_, poll) => self.poll_box = poll.map(|poll| *poll),
            Outgoing::Checklist(_, list) => self.todo_box = list.map(|list| *list),
            out if recording::is_recorded(&out) => self.ask_to_discard_finished(out),
            _ => {}
        }
    }

    /// Sends the forward bar and the text under it later (`ApiWrap::sendMessage` with
    /// `forwardDraft`).
    fn forward_later(
        &mut self,
        action: &SendAction,
        backend: &mut dyn HistoryBackend,
        kind: PeerKind,
        now_secs: f64,
    ) -> bool {
        let ComposeMode::Forward {
            from_peer,
            msg_ids,
            options,
            ..
        } = self.compose.mode.clone()
        else {
            return false;
        };
        let to = SendAction {
            reply_to: None,
            reply_quote: None,
            suggest: None,
            ..action.clone()
        };
        let mut comment = in_place(action.place, self.compose.build_pending_extended(None));
        comment.schedule_date = action.schedule_date;
        if let Err(err) = backend.forward_messages_to(from_peer, &msg_ids, options, &to) {
            self.show_send_failure(&err, kind, &*backend, now_secs);
            return false;
        }
        self.compose.cancel_mode();
        if !comment.text.text.is_empty()
            && let Err(err) = backend.send_message_extended(action.peer_id(), comment)
        {
            // The text is still in the field.
            self.show_send_failure(&err, kind, &*backend, now_secs);
            return false;
        }
        self.compose.clear_after_send();
        self.forget_sent_draft(backend);
        self.list_mut().look_again();
        true
    }

    fn send_now(
        &mut self,
        out: Outgoing,
        at: Option<i32>,
        info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let kind = info.summary.kind;
        let rights_peer = info.summary.id;
        if let Some(why) = self.not_ready(&*backend) {
            self.show_toast(why, now_secs); // local error: known before any request
            return false;
        }
        let action = SendAction {
            schedule_date: at,
            ..self.send_action()
        };
        let out = match out {
            Outgoing::Typed(out) => {
                let sent = self.send_now(*out, at, info, backend, now_secs);
                if sent {
                    self.compose.clear_after_send();
                    self.drop_used_draft(backend);
                }
                return sent;
            }
            out => out,
        };
        if matches!(out, Outgoing::Inline(..)) && action.suggest.is_some() {
            // `messages.sendInlineBotResult` has no price: it would go out for nothing.
            self.show_toast(INLINE_WITHOUT_OFFER, now_secs); // local error: known before any request
            return false;
        }
        // `Data::RestrictionError` for what is chosen in the panel.
        let rights = backend.file_send_rights(action.peer_id(), action.thread_key());
        let forbidden = match &out {
            Outgoing::Sticker(_) => rights.stickers,
            Outgoing::Gif(..) => rights.gifs,
            Outgoing::Music(_) => rights.music,
            _ => None,
        };
        if let Some(why) = forbidden {
            self.show_toast(why, now_secs); // local error: known before any request
            return false;
        }
        // `showSlowmodeError`; a scheduled message does not wait.
        let now_unix = unix_now(&*backend, now_secs);
        let wait = backend
            .slow_mode_state(rights_peer)
            .remaining_secs(now_unix);
        // What was recorded is not thrown away: the server says whether it may go.
        let recorded = recording::is_recorded(&out);
        if at.is_none() && wait > 0 && !recorded {
            self.show_slow_mode_note(wait, now_secs);
            return false;
        }
        let peer_id = action.peer_id();
        let mut messages = Vec::new();
        let mut refusal = None;
        let mut content = None;
        match out {
            Outgoing::Field if matches!(self.compose.mode, ComposeMode::Edit { .. }) => {
                return false;
            }
            Outgoing::Field if matches!(self.compose.mode, ComposeMode::Forward { .. }) => {
                return self.forward_later(&action, backend, kind, now_secs);
            }
            Outgoing::Field => {
                let mut req = in_place(action.place, self.compose.build_pending_extended(None));
                req.schedule_date = at;
                if req.text.text.is_empty() {
                    return false;
                }
                match backend.send_message_extended(peer_id, req) {
                    Ok(_) => {
                        self.compose.clear_after_send();
                        self.forget_sent_draft(backend);
                        self.list_mut().look_again();
                        return true;
                    }
                    // The text is still in the field.
                    Err(err) => {
                        self.show_send_failure(&err, kind, &*backend, now_secs);
                        return false;
                    }
                }
            }
            Outgoing::Voice => {
                let Some(voice) = self.compose.voice_recorder.finish(now_secs) else {
                    return false;
                };
                self.compose.recording_voice = false;
                return self.send_now(voice_message(voice), at, info, backend, now_secs);
            }
            Outgoing::Messages(requests) => {
                for request in requests {
                    match backend.send_message_extended(peer_id, action.fill(request)) {
                        Ok(sent) => messages.push(sent),
                        Err(err) => refusal = Some(err),
                    }
                }
            }
            Outgoing::Sticker(id) => match backend.send_sticker_to(id, &action) {
                Ok(sent) => messages.push(sent),
                Err(err) => refusal = Some(err),
            },
            Outgoing::Gif(id, title) => match backend.send_gif_to(id, &title, &action) {
                Ok(sent) => messages.push(sent),
                Err(err) => refusal = Some(err),
            },
            Outgoing::Command(command) => {
                match backend.send_message_extended(peer_id, action.text_request(command)) {
                    Ok(sent) => messages.push(sent),
                    Err(err) => refusal = Some(err),
                }
            }
            Outgoing::Poll(request, poll) => {
                let (request, extras) = *request;
                match backend.send_poll_to(request, extras, &action) {
                    Ok(sent) => messages.push(sent),
                    Err(err) => refusal = Some(err),
                }
                content = Some((poll.map(submitted::SubmittedContent::Poll), "Poll created"));
            }
            Outgoing::Checklist(request, list) => {
                match backend
                    .as_layer233_extras_mut()
                    .map(|extras| extras.create_todo_list_to(request, &action))
                {
                    Some(Ok(sent)) => messages.push(sent),
                    Some(Err(err)) => refusal = Some(err),
                    None => {}
                }
                let list = list.map(submitted::SubmittedContent::Checklist);
                content = Some((list, "Checklist created"));
            }
            // Taken apart above.
            Outgoing::Typed(_) => return false,
            Outgoing::Music(tracks) => match backend.send_saved_music_to(&tracks, &action) {
                Ok(sent) => messages = sent,
                Err(err) => refusal = Some(err),
            },
            Outgoing::Inline(bot_id, result) => {
                let sent = backend
                    .as_bots_backend_mut()
                    .map(|bots| bots.send_inline_result_to(bot_id, &result, &action));
                match sent {
                    Some(Ok(())) => {
                        self.compose.clear_after_send();
                        self.drop_used_draft(backend);
                        self.sent_without_text(rights_peer, at, now_unix, backend);
                        if self.open_place.is_none() {
                            self.reload_active_peer(backend);
                        }
                        return true;
                    }
                    Some(Err(err)) => refusal = Some(err),
                    None => return false,
                }
            }
        }
        let sent = !messages.is_empty();
        if sent {
            self.sent_without_text(rights_peer, at, now_unix, backend);
            if let Some((made_of, told)) = content {
                let sending = made_of.is_some_and(|content| {
                    self.remember_submitted(action.place, &messages, content)
                });
                if !sending && at.is_none() {
                    self.show_toast(told, now_secs);
                }
            }
            for message in messages {
                if at.is_none() {
                    self.show_sent(message, kind);
                }
            }
        } else if let Some((Some(made_of), _)) = content {
            // Nothing went out: the box is open again.
            match made_of {
                submitted::SubmittedContent::Poll(poll) => self.poll_box = Some(*poll),
                submitted::SubmittedContent::Checklist(list) => self.todo_box = Some(*list),
                submitted::SubmittedContent::Forward(_) => {}
            }
        }
        if let Some(err) = refusal {
            self.show_send_failure(&err, kind, &*backend, now_secs);
        }
        sent
    }

    /// Something other than the text went out from the field: with it the reply and the offer.
    fn sent_without_text(
        &mut self,
        rights_peer: PeerId,
        at: Option<i32>,
        now_unix: i64,
        backend: &mut dyn HistoryBackend,
    ) {
        if matches!(self.compose.mode, ComposeMode::Reply { .. }) {
            self.compose.cancel_mode();
        }
        self.compose.suggest = None;
        if at.is_none() {
            backend.record_slow_mode_send(rights_peer, now_unix);
        }
        self.list_mut().look_again();
    }

    pub(super) fn show_slow_mode_note(&mut self, remaining: u32, now_secs: f64) {
        self.show_toast(
            format!(
                "Slow mode is enabled. Wait {} before sending another message.",
                crate::history::sections_model::SlowModeState::format_countdown(remaining)
            ),
            now_secs,
        );
    }

    /// The chat whose rights and slow mode the field on screen has.
    pub(super) fn field_info(&self, backend: &dyn HistoryBackend) -> Option<HistoryPeerInfo> {
        match &self.open_place {
            Some(open) => open
                .info
                .clone()
                .or_else(|| backend.peer_info(open.place.thread.peer_id())),
            None => backend.peer_info(self.active_peer),
        }
    }

    /// Something was chosen in the panel or in a list over the field; it goes out from the field on
    /// screen. Returns whether it is on its way (or waits for its time).
    fn chosen(&mut self, out: Outgoing, backend: &mut dyn HistoryBackend, now_secs: f64) -> bool {
        let Some(info) = self.field_info(&*backend) else {
            return false;
        };
        // The panel can be open beside a place that is closed or has no field.
        if self.open_place.is_some() && !self.field_shown {
            return false;
        }
        let asks = self.field_place().scheduled;
        self.send_out(out, &info, backend, now_secs) || asks
    }

    /// A sticker was chosen (`ComposeControls::fileChosen`).
    pub fn send_sticker(
        &mut self,
        document_id: tg_chat::DocumentId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        self.chosen(Outgoing::Sticker(document_id), backend, now_secs)
    }

    /// A GIF was chosen.
    pub fn send_gif(
        &mut self,
        document_id: tg_chat::DocumentId,
        title: &str,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let out = Outgoing::Gif(document_id, title.to_owned());
        self.chosen(out, backend, now_secs)
    }

    /// A sticker was chosen in the list over the field, for the emoji typed in it.
    pub fn send_suggested_sticker(
        &mut self,
        document_id: tg_chat::DocumentId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let out = Outgoing::Typed(Box::new(Outgoing::Sticker(document_id)));
        self.chosen(out, backend, now_secs)
    }

    /// A bot command was chosen in the list over the field, for what is typed in it.
    pub fn send_suggested_command(
        &mut self,
        command: String,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        if self.put_command_into_edit(&command) {
            return false;
        }
        let out = Outgoing::Typed(Box::new(Outgoing::Command(command)));
        self.chosen(out, backend, now_secs)
    }

    /// A command chosen while a message is edited is a part of its text, not a new message.
    pub(super) fn put_command_into_edit(&mut self, command: &str) -> bool {
        let editing = matches!(self.compose.mode, ComposeMode::Edit { .. });
        if editing {
            self.compose.text = format!("{command} ");
            self.compose.focus_requested = true;
        }
        editing
    }

    /// A bot command was chosen.
    pub fn send_command(
        &mut self,
        command: String,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        self.chosen(Outgoing::Command(command), backend, now_secs)
    }

    /// Music was chosen in the box that was opened from a field; `false` when it was not opened
    /// from this view.
    pub fn send_music(
        &mut self,
        tracks: Vec<SavedMusicTrack>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let Some(asked_from) = self.music_for.take() else {
            return false;
        };
        if asked_from == self.field_place() {
            self.chosen(Outgoing::Music(tracks), backend, now_secs);
        } else {
            self.show_toast(
                "Music goes to the place it was chosen for. Open it again.",
                now_secs,
            );
        }
        true
    }

    /// The box with the music was opened from this view.
    #[must_use]
    pub const fn wants_music(&self) -> bool {
        self.music_for.is_some()
    }

    /// Another window asked for music since.
    pub const fn forget_music(&mut self) {
        self.music_for = None;
    }

    /// Does what was asked for in the field on screen. `peer_info`: the chat whose rights and slow
    /// mode count (the discussion group for comments).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_compose_events(
        &mut self,
        ui: &mut Ui,
        compose_events: Vec<ComposeEvent>,
        peer_info: &HistoryPeerInfo,
        bot_snapshot: Option<&BotChatSnapshot>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let place = self.field_place();
        let peer_id = place.thread.peer_id();
        let rights_peer = peer_info.summary.id;
        let now_unix_i64 = unix_now(&*backend, now_secs);
        let mut action = None;
        for cev in compose_events {
            match cev {
                ComposeEvent::SendMessage { text, reply_to } => {
                    let req = SendMessageExtended {
                        text,
                        reply_to,
                        clear_draft: true,
                        ..SendMessageExtended::default()
                    };
                    if self.send_field_text(ui, req, peer_info, backend, now_secs) {
                        action = self.told_as_sent(place, self.last_sent_text.clone());
                    }
                }
                ComposeEvent::SendMessageExtended(req) => {
                    if self.send_field_text(ui, req, peer_info, backend, now_secs) {
                        action = self.told_as_sent(place, self.last_sent_text.clone());
                    }
                }
                ComposeEvent::SubmitEdit { msg_id, text } => {
                    let is_media_caption = self
                        .find_loaded_message(msg_id)
                        .is_some_and(|m| m.media.is_some());
                    // The text stays in the field, in edit mode, until it is saved
                    // (`HistoryWidget::saveEditMessage`).
                    if !is_media_caption || self.check_caption_length_limit(&text.text) {
                        match backend.begin_edit_message(rights_peer, msg_id, text) {
                            Ok(EditStart::Saved(edited)) => {
                                self.compose.edit_answered(msg_id, true);
                                self.list_mut().update_message_in_place(*edited);
                                self.show_toast("Message updated", now_secs);
                            }
                            Ok(EditStart::Saving) => {
                                self.saving_edits.saving(place, rights_peer, &self.compose);
                            }
                            Err(err) => {
                                self.compose.edit_answered(msg_id, false);
                                self.show_user_error(
                                    tg_app_core::user_error::edit_message(&err),
                                    now_secs,
                                );
                            }
                        }
                    } else {
                        self.compose.edit_answered(msg_id, false);
                    }
                }
                ComposeEvent::SubmitForward {
                    from_peer,
                    msg_ids,
                    comment,
                } => self.submit_forward(
                    peer_info,
                    (from_peer, msg_ids, ForwardOptions::default()),
                    (
                        comment.map(|text| {
                            Box::new(SendMessageExtended {
                                text,
                                ..SendMessageExtended::default()
                            })
                        }),
                        self.compose.silent_mode,
                    ),
                    backend,
                    now_secs,
                ),
                ComposeEvent::SubmitForwardWithOptions {
                    from_peer,
                    msg_ids,
                    options,
                    comment,
                    silent,
                } => self.submit_forward(
                    peer_info,
                    (from_peer, msg_ids, options),
                    (comment, silent),
                    backend,
                    now_secs,
                ),
                ComposeEvent::AttachClicked => {
                    self.attach_pressed(FilePlace::of(place), None, &*backend, ui.ctx(), now_secs);
                }
                ComposeEvent::AttachPhotoOrVideo | ComposeEvent::AttachFile => {
                    let as_photos = matches!(cev, ComposeEvent::AttachPhotoOrVideo);
                    self.attach_pressed(
                        FilePlace::of(place),
                        Some(as_photos),
                        &*backend,
                        ui.ctx(),
                        now_secs,
                    );
                }
                ComposeEvent::OpenRichEditor => {
                    if place.is_chat() && self.open_place.is_none() {
                        self.close_article(backend);
                        self.open_article(peer_id, &*backend);
                    } else {
                        self.show_toast(ARTICLE_ONLY_IN_CHAT, now_secs);
                    }
                }
                ComposeEvent::OpenCreatePollBox => {
                    self.poll_box = Some(CreatePollBoxState::new());
                }
                ComposeEvent::OpenComposeAi => {
                    let text = if self.compose.text.trim().is_empty() {
                        tg_text::TextWithEntities::simple(
                            "Draft message to polish with Telegram AI",
                        )
                    } else {
                        self.compose.rich_edit.to_text_with_entities()
                    };
                    self.compose_ai_box = Some(ComposeAiBoxState::new(text));
                }
                ComposeEvent::OpenStickerCreator => {
                    self.sticker_creator_box =
                        Some(StickerCreatorBoxState::new(StickerSetKind::Regular));
                }
                ComposeEvent::OpenSelfDestructBox => {
                    self.self_destruct_box = Some(SelfDestructionBoxState::new(
                        SelfDestructionBoxType::Account,
                        180,
                    ));
                }
                ComposeEvent::OpenCreateTodoBox => {
                    self.open_create_todo_box();
                }
                ComposeEvent::OpenMusicAttach => {
                    self.music_for = Some(place);
                    action = Some(HistoryAction::OpenMusicAttach(peer_id));
                }
                ComposeEvent::OpenLocationPicker => {
                    self.open_location_box(&*backend);
                }
                ComposeEvent::OpenShareContact => {
                    self.contact_box = Some(ShareContactBoxState::new(backend.contacts()));
                }
                ComposeEvent::OpenDraftOptions => self.open_draft_options(peer_id, &*backend),
                ComposeEvent::ShowInChat(msg_id) => {
                    self.show_message_in_list(msg_id, &*backend, (now_secs * 1000.0) as i64);
                }
                ComposeEvent::OpenScheduleBox => {
                    self.ask_time(Outgoing::Field, peer_info, &*backend);
                }
                ComposeEvent::AskTimeForVoice => {
                    self.ask_time(Outgoing::Voice, peer_info, &*backend);
                }
                ComposeEvent::SuggestPost => {
                    let now_unix = unix_now(&*backend, now_secs) as i32;
                    let is_admin = self.is_direct_admin();
                    let offer = self.compose.suggest.clone().unwrap_or_default();
                    self.monoforum_section
                        .open_suggest_box(&offer, is_admin, now_unix);
                }
                ComposeEvent::SendWhenOnline(req) => {
                    let refused = req.clone();
                    match backend.send_message_extended(peer_id, in_place(place, req)) {
                        Ok(_) => {
                            self.forget_sent_draft(backend);
                            self.show_toast("Scheduled to send when online", now_secs);
                        }
                        Err(err) => {
                            self.compose.restore_request(&refused);
                            self.compose.suggest = refused.suggest;
                            self.show_send_failure(
                                &err,
                                peer_info.summary.kind,
                                &*backend,
                                now_secs,
                            );
                        }
                    }
                }
                ComposeEvent::SendInlineResult(res) => {
                    let req = SendMessageExtended {
                        text: tg_text::TextWithEntities::simple(res.send_text),
                        via_bot: Some(res.bot_username),
                        ..SendMessageExtended::default()
                    };
                    self.send_out(Outgoing::Messages(vec![req]), peer_info, backend, now_secs);
                }
                ComposeEvent::ToggleEmojiPanel => {
                    self.emoji_panel_open = !self.emoji_panel_open;
                    if let Some(ref mut cb) = self.on_emoji_panel_toggle {
                        cb(peer_id);
                    }
                    action = Some(HistoryAction::ToggleEmojiPanel(peer_id));
                }
                ComposeEvent::SendTyping(act) => {
                    backend.send_typing_in(place, act);
                }
                ComposeEvent::SaveDraft(_)
                | ComposeEvent::SaveThreadDraft(_)
                | ComposeEvent::SaveRichDraft(_) => {
                    let draft = self.compose.current_rich_draft();
                    backend.save_place_draft(place, draft.clone());
                    self.draft_sync.saved(draft);
                }
                // Scheduled messages cannot be edited or answered.
                ComposeEvent::EditLastOutgoing | ComposeEvent::ReplyNavigate(_)
                    if place.scheduled => {}
                ComposeEvent::EditLastOutgoing => {
                    if let Some(target) =
                        find_last_editable_outgoing(without_old_part(self.list().messages()))
                            .cloned()
                    {
                        let target = as_written(target, &*backend);
                        self.compose.start_edit_rich(
                            target.id,
                            target.text.clone(),
                            target.preview_snippet(),
                        );
                    } else {
                        self.scroll_up_by_key();
                    }
                }
                ComposeEvent::ReplyNavigate(delta) => {
                    let current_reply = match self.compose.mode {
                        crate::history::compose::ComposeMode::Reply { msg_id, .. } => Some(msg_id),
                        _ => None,
                    };
                    if let Some(next_target) = step_reply_target(
                        without_old_part(self.list().messages()),
                        current_reply,
                        delta,
                    ) {
                        match next_target.cloned() {
                            Some(target) => {
                                self.compose.start_reply(
                                    target.id,
                                    target.sender_name.clone(),
                                    target.preview_snippet(),
                                );
                            }
                            None => {
                                self.compose.cancel_mode();
                            }
                        }
                    }
                }
                ComposeEvent::VoiceRecorded { duration_secs } => {
                    let req = SendMessageExtended {
                        text: tg_text::TextWithEntities::simple(format!(
                            "Voice note recorded ({duration_secs}s)"
                        )),
                        ..SendMessageExtended::default()
                    };
                    self.send_out(Outgoing::Messages(vec![req]), peer_info, backend, now_secs);
                }
                ComposeEvent::VoiceCaptured(voice) => {
                    self.send_out(voice_message(voice), peer_info, backend, now_secs);
                }
                ComposeEvent::RoundVideoCaptured(rv) => {
                    let round_video_path =
                        self.compose.round_video_recorder.last_captured_mp4.take();
                    let req = SendMessageExtended {
                        media: Some(HistoryMedia::RoundVideo(rv)),
                        round_video_path,
                        ..SendMessageExtended::default()
                    };
                    self.send_out(Outgoing::Messages(vec![req]), peer_info, backend, now_secs);
                }
                ComposeEvent::ToggleMute => {
                    let _ = backend.toggle_mute(peer_id);
                }
                ComposeEvent::GiftToChannel => {
                    action = Some(HistoryAction::PeerMenu {
                        peer_id,
                        command: peer_menu::PeerMenuCommand::SendGift,
                    });
                }
                ComposeEvent::ToggleArchive => {
                    action = Some(HistoryAction::ToggleArchive(peer_id));
                }
                ComposeEvent::MoveChannel(ChannelMove::OutOfNews) => {
                    action = Some(HistoryAction::LeaveNews(peer_id));
                }
                ComposeEvent::MoveChannel(to) => {
                    self.move_channel(backend, peer_id, to, now_secs);
                }
                ComposeEvent::JoinChat => match backend.join_chat(peer_id) {
                    // On its way (`ApiWrap::joinChannel`): the reader stays where they are.
                    Ok(()) => {}
                    Err(err) => {
                        self.show_send_failure(&err, peer_info.summary.kind, &*backend, now_secs)
                    }
                },
                ComposeEvent::SendQuickReply(shortcut) => {
                    if let Some(sent) = backend.send_own_quick_reply(peer_id, &shortcut) {
                        match sent {
                            Ok(()) => {
                                backend.record_slow_mode_send(rights_peer, now_unix_i64);
                                self.reload_active_peer(backend);
                            }
                            Err(err) => {
                                self.show_send_failure(
                                    &err,
                                    peer_info.summary.kind,
                                    &*backend,
                                    now_secs,
                                );
                            }
                        }
                        continue;
                    }
                    let count = self.send_quick_reply_shortcut(
                        peer_id,
                        peer_info.summary.kind,
                        &shortcut,
                        backend,
                    );
                    if count > 0 {
                        backend.record_slow_mode_send(rights_peer, now_unix_i64);
                        action = Some(HistoryAction::SendMessage {
                            peer_id,
                            text: format!("/{}", shortcut.name),
                        });
                    }
                }
                ComposeEvent::BotMenuButton(menu_act) => match menu_act {
                    BotMenuButtonAction::ToggleCommandsPopup => {
                        self.bot_commands_open = !self.bot_commands_open;
                        self.bot_commands_opened_by_slash = false;
                        self.bot_commands_dismissed_for = None;
                        self.bot_attach_open = false;
                        self.inline_results.visible = false;
                    }
                    BotMenuButtonAction::OpenWebApp { text, url } => {
                        self.bot_commands_open = false;
                        self.bot_attach_open = false;
                        let bot_id = bot_snapshot
                            .map(|s| PeerId::from_user(s.bot_id.0))
                            .unwrap_or(peer_id);
                        self.show_toast(format!("Opening {text}..."), now_secs);
                        action = Some(HistoryAction::OpenMiniApp {
                            bot_id,
                            url: Some(url),
                            start_param: None,
                            confirm_open: true,
                            origin: MiniAppOrigin::in_chat(MiniAppSource::BotMenu, peer_id)
                                .with_text(text),
                        });
                    }
                },
                ComposeEvent::OpenScheduled => {
                    self.open_section(HistorySectionKind::Scheduled {
                        peer_id,
                        topic_root_id: match place.thread {
                            ThreadKey::Topic { topic_root_id, .. } => Some(topic_root_id),
                            _ => None,
                        },
                    });
                }
                ComposeEvent::ToggleReplyKeyboard => {
                    self.reply_keyboard.toggle_visible();
                }
                ComposeEvent::ToggleBotAttachMenu => {
                    self.bot_attach_open = !self.bot_attach_open;
                    self.bot_commands_open = false;
                    self.inline_results.visible = false;
                }
                ComposeEvent::SaveDefaultSendAs(chosen_sa) => {
                    if let Err(err) = backend.save_default_send_as(rights_peer, chosen_sa) {
                        self.show_user_error(
                            tg_app_core::user_error::chat_silent(
                                "messages.saveDefaultSendAs",
                                &err,
                            ),
                            now_secs,
                        );
                    }
                }
                ComposeEvent::SlowModeBlocked(remaining) => {
                    self.show_slow_mode_note(remaining, now_secs);
                }
                ComposeEvent::PlaceNotReady => self.show_toast(STILL_LOADING, now_secs),
                ComposeEvent::RecordingForbidden(note) => self.show_toast(note, now_secs),
                ComposeEvent::VoiceCaptureUnavailable => {
                    self.show_toast(tg_lang::tr::lng_record_audio_problem(), now_secs);
                }
            }
        }
        action
    }
}
