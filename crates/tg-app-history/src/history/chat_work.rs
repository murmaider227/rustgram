//! What is clicked in a chat and asks the server: the chat goes on, and the result is handled when
//! it is there ([`HistoryWidget::settle_chat_work`]), also when another chat is open by then.
//!
//! The answer comes with the chat and the message it is about. What it opens or changes on screen
//! belongs to that chat only; a failure is told wherever the person is.

use std::borrow::Cow;

use tg_app_core::core_types::dto::monoforum::SuggestApprovalDecision;
use tg_app_core::history::peer_menu::ChannelMove;
use tg_app_core::info::later::{Later, PageLoad, Progress, read_or_wait};
use tg_app_core::user_error;
use tg_lang::tr;

use super::*;

/// What a question is about: a second click on the same thing asks nothing while the first waits.
pub(super) type About = (Cow<'static, str>, PeerId, MsgId);

/// The question `what` about a message.
pub(super) fn about(what: impl Into<Cow<'static, str>>, peer_id: PeerId, msg_id: MsgId) -> About {
    (what.into(), peer_id, msg_id)
}

/// What the view does with an answer.
type End = Box<dyn FnOnce(&mut HistoryWidget, &mut dyn HistoryBackend, f64) + Send>;

/// Questions without an answer.
#[derive(Default)]
pub(super) struct ChatWork {
    running: Vec<(About, Later<End>)>,
}

impl std::fmt::Debug for ChatWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let about: Vec<_> = self.running.iter().map(|(about, _)| about).collect();
        f.debug_tuple("ChatWork").field(&about).finish()
    }
}

impl ChatWork {
    /// Whether `about` waits for its answer.
    pub(super) fn is_waiting(&self, about: &About) -> bool {
        self.running.iter().any(|(running, _)| running == about)
    }
}

/// What a list says whose page did not come.
fn list_failed(later: bool) -> String {
    let again = if later { "\nTrying again soon." } else { "" };
    format!("The list could not be loaded.{again}")
}

impl HistoryWidget {
    /// Asks the server with `ask` and gives the answer to `end`. Changes of a chat name it in
    /// `chat`: they run one after another. Questions name none and wait for nothing.
    ///
    /// Returns `false` when `about` is being asked already. A session without a server answers at
    /// once.
    pub(super) fn ask_later<T: Send + 'static>(
        &mut self,
        backend: &mut dyn HistoryBackend,
        about: About,
        chat: Option<PeerId>,
        now_secs: f64,
        ask: impl FnOnce(&mut dyn HistoryBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut Self, &mut dyn HistoryBackend, T, f64) + Send + 'static,
    ) -> bool {
        if self.chat_work.is_waiting(&about) {
            return false;
        }
        let later = Later::ask_in_chat(backend, chat, move |backend| -> End {
            let answer = ask(backend);
            Box::new(move |view, backend, now_secs| end(view, backend, answer, now_secs))
        });
        self.chat_work.running.push((about, later));
        self.settle_chat_work(backend, now_secs);
        true
    }

    /// Moves a channel between Chats and News; what is done is told by the server's answer
    /// (`MoveDone` in `history_view_channel_bar.cpp`).
    pub fn move_channel(
        &mut self,
        backend: &mut dyn HistoryBackend,
        peer_id: PeerId,
        to: ChannelMove,
        now_secs: f64,
    ) {
        self.ask_later(
            backend,
            about("move channel", peer_id, MsgId(0)),
            Some(peer_id),
            now_secs,
            move |backend| backend.move_channel(peer_id, to),
            move |view, _, answer, now_secs| {
                let text = match answer {
                    Ok(()) => match to {
                        ChannelMove::OutOfChats => tr::lng_channel_removed_from_chats_toast(),
                        ChannelMove::IntoChats => tr::lng_channel_added_to_chats_toast(),
                        ChannelMove::OutOfNews => tr::lng_channel_removed_from_news_toast(),
                    }
                    .replace("**", ""),
                    Err(raw) => user_error::toast_error("move channel", &raw),
                };
                view.show_toast(text, now_secs);
            },
        );
    }

    /// Handles the answers that came in.
    pub(super) fn settle_chat_work(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        for (about, later) in std::mem::take(&mut self.chat_work.running) {
            match later.poll_in_chat(&*backend) {
                Progress::Waiting => self.chat_work.running.push((about, later)),
                Progress::Done(end) => end(self, backend, now_secs),
                Progress::Lost => {
                    self.nothing_came(&about, now_secs);
                    self.show_toast(user_error::no_answer_text(), now_secs);
                }
            }
        }
    }

    /// The work about `about` ended without an answer: what waits for it does not wait for ever.
    fn nothing_came(&mut self, (what, peer_id, msg_id): &About, now_secs: f64) {
        let told = user_error::no_answer_text;
        let of = (*peer_id, *msg_id);
        let kind = |name: &str| what.starts_with(name);
        if let Some(modal) = self.poll_voters_modal.as_mut()
            && kind("voters ")
            && (modal.peer_id, modal.msg_id) == of
        {
            modal.error = Some(list_failed(true));
            modal.load.failed(true, now_secs);
        }
        if let Some(modal) = self.who_reacted_modal.as_mut()
            && kind("reactors ")
            && (modal.peer_id, modal.msg_id) == of
        {
            modal.error = Some(list_failed(true));
            modal.load.failed(true, now_secs);
        }
        let boxes = [
            (
                "translate box ",
                self.translate_box.as_mut().map(|b| (None, &mut b.error)),
            ),
            (
                "compose with AI ",
                self.compose_ai_box
                    .as_mut()
                    .map(|b| (Some(&mut b.is_busy), &mut b.error)),
            ),
            (
                "sticker creator ",
                self.sticker_creator_box
                    .as_mut()
                    .map(|b| (Some(&mut b.is_busy), &mut b.error)),
            ),
            (
                "suggested post",
                self.monoforum_section
                    .decline_box
                    .as_mut()
                    .map(|b| (Some(&mut b.is_busy), &mut b.error)),
            ),
        ];
        let waits = boxes.into_iter().find(|(name, _)| kind(name));
        if let Some((_, Some((busy, error)))) = waits {
            if let Some(busy) = busy {
                *busy = false;
            }
            *error = Some(told());
        }
    }

    /// Changes the message `msg_id` of `peer_id` where it is on screen, if it still is.
    pub(super) fn change_shown(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        change: impl Fn(&mut HistoryMessage),
    ) {
        let place = self.open_place.as_mut().map(|open| &mut open.list);
        let lists = [Some(&mut self.inner), place];
        for list in lists.into_iter().flatten() {
            if list.peer_id() != peer_id || list.is_scheduled() {
                continue;
            }
            let shown = list.messages().iter().find(|m| m.id == msg_id);
            if let Some(mut message) = shown.cloned() {
                change(&mut message);
                list.update_message_in_place(message);
            }
        }
    }

    /// Whether the chat with `peer_id` is on screen, as itself or as a place: a box about it has no
    /// place over another one.
    pub(super) fn shows_chat(&self, peer_id: PeerId) -> bool {
        self.active_peer == peer_id
            || self
                .open_place
                .as_ref()
                .is_some_and(|open| open.list.peer_id() == peer_id)
    }

    /// Asks for a page of the open list of voters: of one answer of the poll, from `offset` on.
    pub(super) fn ask_voters(
        &mut self,
        option: Option<usize>,
        offset: Option<String>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some(modal) = &mut self.poll_voters_modal else {
            return;
        };
        let (peer_id, msg_id) = (modal.peer_id, modal.msg_id);
        modal.load.asked();
        let from = offset.clone();
        let _ = self.ask_later(
            backend,
            about(format!("voters {option:?} {offset:?}"), peer_id, msg_id),
            None,
            now_secs,
            move |b| {
                b.poll_votes(
                    peer_id,
                    msg_id,
                    option,
                    from.as_deref(),
                    PEER_LIST_PAGE_LIMIT,
                )
            },
            move |view, _, answer, now_secs| {
                let Some(modal) = view.poll_voters_modal.as_mut().filter(|modal| {
                    (modal.peer_id, modal.msg_id, modal.active_option) == (peer_id, msg_id, option)
                }) else {
                    return;
                };
                match (answer, offset) {
                    (Ok(page), None) => modal.apply_option_page(option, page),
                    (Ok(page), Some(from)) => {
                        if modal.next_offset.as_ref() == Some(&from) {
                            modal.append_page(page);
                        }
                    }
                    (Err(error), _) => {
                        let _ = user_error::poll_votes(&error);
                        let later = user_error::may_come_later(&error);
                        modal.error = Some(list_failed(later));
                        modal.load.failed(later, now_secs);
                    }
                }
            },
        );
    }

    /// Asks for a page of the open list of who reacted: with one reaction, from `offset` on.
    pub(super) fn ask_reactors(
        &mut self,
        filter: Option<String>,
        offset: Option<String>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some(modal) = &mut self.who_reacted_modal else {
            return;
        };
        let (peer_id, msg_id) = (modal.peer_id, modal.msg_id);
        modal.load.asked();
        let (reaction, from) = (filter.clone(), offset.clone());
        let _ = self.ask_later(
            backend,
            about(format!("reactors {filter:?} {offset:?}"), peer_id, msg_id),
            None,
            now_secs,
            move |b| {
                let limit = PEER_LIST_PAGE_LIMIT;
                b.message_reactions_list(
                    peer_id,
                    msg_id,
                    reaction.as_deref(),
                    from.as_deref(),
                    limit,
                )
            },
            move |view, _, answer, now_secs| {
                let Some(modal) = view.who_reacted_modal.as_mut().filter(|modal| {
                    (modal.peer_id, modal.msg_id) == (peer_id, msg_id)
                        && modal.active_filter == filter
                }) else {
                    return;
                };
                match (answer, offset) {
                    (Ok(page), None) => modal.apply_filter_page(filter, page),
                    (Ok(page), Some(from)) => {
                        if modal.next_offset.as_ref() == Some(&from) {
                            modal.append_page(page);
                        }
                    }
                    (Err(error), _) => {
                        let _ = user_error::reactions_list(&error);
                        let later = user_error::may_come_later(&error);
                        modal.error = Some(list_failed(later));
                        modal.load.failed(later, now_secs);
                    }
                }
            },
        );
    }

    /// Asks again for the pages of open lists that did not come.
    pub(super) fn ask_pages_again(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let is_due = |load: &PageLoad| {
            load.is_due(now_secs).unwrap_or_else(|pause| {
                ctx.request_repaint_after(pause);
                false
            })
        };
        if let Some(modal) = &self.poll_voters_modal
            && is_due(&modal.load)
        {
            let offset = modal.next_offset.clone();
            self.ask_voters(modal.active_option, offset, backend, now_secs);
        }
        if let Some(modal) = &self.who_reacted_modal
            && is_due(&modal.load)
        {
            let (filter, offset) = (modal.active_filter.clone(), modal.next_offset.clone());
            self.ask_reactors(filter, offset, backend, now_secs);
        }
    }

    /// Does `act` with the only other person who reacted to `msg_id`. When there are more of them,
    /// or when nobody knows, the list opens: who it is about is chosen there.
    pub(super) fn with_only_reactor(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        act: fn(&mut Self, &mut dyn HistoryBackend, (PeerId, MsgId), PeerId, f64),
    ) {
        let _ = self.ask_later(
            backend,
            about("only reactor", peer_id, msg_id),
            None,
            now_secs,
            move |b| inner::only_other_reactor(&*b, peer_id, msg_id),
            move |view, backend, who, now_secs| match who {
                Some(who) => act(view, backend, (peer_id, msg_id), who, now_secs),
                None if view.shows_chat(peer_id) => {
                    if let Some(peer_info) = backend.peer_info(peer_id) {
                        view.open_who_reacted(msg_id, &peer_info, backend, now_secs);
                    }
                }
                None => {}
            },
        );
    }

    /// Reports the reaction of `who` (`Api::ReportReaction`).
    pub(super) fn report_reaction_of(
        &mut self,
        backend: &mut dyn HistoryBackend,
        (peer_id, msg_id): (PeerId, MsgId),
        who: PeerId,
        now_secs: f64,
    ) {
        let Some(helpers) = backend.as_chat_helpers_backend() else {
            return;
        };
        match helpers.report_reaction(peer_id, msg_id, who) {
            Ok(_) => self.show_toast(tg_lang::tr::lng_report_spam_done(), now_secs),
            Err(err) => self.show_user_error(user_error::report_reaction(&err), now_secs),
        }
    }

    /// Takes all reactions of `who` in the chat away.
    pub(super) fn delete_reactions_of(
        &mut self,
        backend: &mut dyn HistoryBackend,
        (peer_id, _): (PeerId, MsgId),
        who: PeerId,
        now_secs: f64,
    ) {
        let Some(helpers) = backend.as_chat_helpers_backend_mut() else {
            return;
        };
        match helpers.delete_participant_reactions(peer_id, who) {
            Ok(_) => self.show_toast("Removed participant reactions", now_secs),
            Err(err) => {
                self.show_user_error(user_error::delete_participant_reactions(&err), now_secs);
            }
        }
    }

    /// Copies the link of a message. The clipboard has it at once; the server is asked for it all
    /// the same, and what it knows better counts next time (`ApiWrap::exportDirectMessageLink`,
    /// `_unlikelyMessageLinks`).
    pub(super) fn copy_message_link(
        &mut self,
        ctx: &egui::Context,
        peer_info: &HistoryPeerInfo,
        msg_id: MsgId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let peer_id = peer_info.summary.id;
        let message = self.find_loaded_message(msg_id);
        let is_album = message.is_some_and(|m| matches!(m.media, Some(HistoryMedia::Album(_))));
        if matches!(peer_info.summary.kind, PeerKind::Channel | PeerKind::Group) {
            let _ = self.ask_later(
                backend,
                about("message link", peer_id, msg_id),
                None,
                now_secs,
                move |b| b.export_message_link(peer_id, msg_id, is_album, false),
                move |view, _, answer, _| {
                    if let Ok(info) = answer
                        && !info.link.is_empty()
                    {
                        view.message_links.insert((peer_id, msg_id), info.link);
                    }
                },
            );
        }
        let link = self.message_links.get(&(peer_id, msg_id)).cloned();
        let link = link.unwrap_or_else(|| format!("{}/{}", peer_info.link_base, msg_id.0));
        ctx.copy_text(link.clone());
        self.show_toast(format!("Copied link: {link}"), now_secs);
    }

    /// Translates one message, and shows the translation when it is still the text that was
    /// translated.
    pub(super) fn translate_message(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some(text) = self.find_loaded_message(msg_id).map(|m| m.text.clone()) else {
            return;
        };
        let lang = backend.target_translation_language();
        let to = lang.clone();
        let _ = self.ask_later(
            backend,
            about("translate", peer_id, msg_id),
            None,
            now_secs,
            move |b| b.translate_message(peer_id, msg_id, &to),
            move |view, _, answer, now_secs| match answer {
                Ok(translated) => view.change_shown(peer_id, msg_id, |message| {
                    if message.text == text {
                        message.extra.translated_text = Some((lang.clone(), translated.clone()));
                    }
                }),
                Err(err) => view.show_translate_failure(&err, now_secs),
            },
        );
    }

    /// Translates the messages of the chat that are here. "Show Original", another language or
    /// another chat meanwhile: the answer is thrown away.
    pub(super) fn translate_chat(
        &mut self,
        peer_id: PeerId,
        lang: String,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let has_text = |m: &&HistoryMessage| !m.is_service() && !m.text.text.trim().is_empty();
        let messages = self.inner.messages().iter().filter(has_text);
        let msg_ids: Vec<MsgId> = messages.map(|m| m.id).collect();
        self.chat_translations += 1;
        let number = self.chat_translations;
        let to = lang.clone();
        let _ = self.ask_later(
            backend,
            about(format!("translate chat {number}"), peer_id, MsgId(0)),
            None,
            now_secs,
            move |b| b.translate_messages_batch(peer_id, &msg_ids, &to),
            move |view, backend, answer, now_secs| {
                let bar = &view.translate_bar;
                let is_wanted =
                    view.chat_translations == number && bar.translated && bar.peer_id == peer_id;
                match answer {
                    Ok(pairs) => {
                        for (msg_id, text) in pairs {
                            if is_wanted {
                                view.change_shown(peer_id, msg_id, |message| {
                                    let translated = (lang.clone(), text.clone());
                                    message.extra.translated_text = Some(translated);
                                });
                            } else {
                                backend.clear_message_translation(peer_id, msg_id);
                            }
                        }
                    }
                    Err(err) if is_wanted => {
                        view.translate_bar.translated = false;
                        view.show_translate_failure(&err, now_secs);
                    }
                    Err(_) => {}
                }
            },
        );
    }

    /// `lng_translate_box_error`: without it nothing says that the text stays as it is.
    fn show_translate_failure(&mut self, error: &str, now_secs: f64) {
        let _ = user_error::chat_silent("messages.translateText", error);
        self.show_toast(tg_lang::tr::lng_translate_box_error(), now_secs);
    }

    /// Reads the results of a poll again.
    pub(super) fn reload_poll(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let _ = self.ask_later(
            backend,
            about("poll results", peer_id, msg_id),
            None,
            now_secs,
            move |b| b.reload_poll_results(peer_id, msg_id),
            move |view, _, answer, now_secs| {
                let modal = view.poll_voters_modal.as_mut();
                let modal = modal.filter(|m| (m.peer_id, m.msg_id) == (peer_id, msg_id));
                match answer {
                    Ok(Some(poll)) => {
                        if let Some(modal) = modal {
                            modal.apply_poll_results(poll.clone());
                            view.show_toast("Poll results refreshed", now_secs);
                        }
                        view.change_shown(peer_id, msg_id, |message| {
                            message.media = Some(HistoryMedia::Poll(poll.clone()));
                        });
                    }
                    Ok(None) => view.show_toast("Poll results up to date", now_secs),
                    Err(error) => {
                        let _ = user_error::reload_poll_results(&error);
                        let told = "The results could not be loaded.".to_owned();
                        match modal {
                            Some(modal) => modal.error = Some(told),
                            None => view.show_toast(told, now_secs),
                        }
                    }
                }
            },
        );
    }

    /// Shows or hides the text of a voice message, or asks for it. The bubble says how that goes.
    pub(super) fn toggle_transcribe(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        (seconds, is_round): (u32, bool),
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let entry = backend.transcribe_audio_state(peer_id, msg_id);
        if entry.is_some_and(|entry| !entry.failed) {
            // It is here or on its way: nothing is asked.
            let shown = backend.toggle_transcribe_audio(peer_id, msg_id, seconds, is_round);
            self.transcribed(shown, now_secs);
            return;
        }
        let _ = self.ask_later(
            backend,
            about("transcribe", peer_id, msg_id),
            None,
            now_secs,
            move |b| b.toggle_transcribe_audio(peer_id, msg_id, seconds, is_round),
            |view, _, answer, now_secs| view.transcribed(answer, now_secs),
        );
    }

    fn transcribed(&mut self, outcome: TranscribeToggleOutcome, now_secs: f64) {
        match outcome {
            TranscribeToggleOutcome::Ready {
                trial_toast: Some(note),
                ..
            } => self.show_toast(note, now_secs),
            TranscribeToggleOutcome::PremiumRequired { .. } => {
                let note = "Weekly free transcriptions used up. Subscribe to Telegram Premium for unlimited voice-to-text.";
                self.show_toast(note, now_secs);
            }
            // The trial length check before any request
            // (`history_view_transcribe_button.cpp:398-410`).
            TranscribeToggleOutcome::TooLong { .. } => {
                self.show_toast(tg_lang::tr::lng_audio_transcribe_long(), now_secs);
            }
            // A failed request shows its text in the bubble, not a toast.
            TranscribeToggleOutcome::Failed(error) => {
                self.show_user_error(user_error::transcribe_audio(&error), now_secs);
            }
            _ => {}
        }
    }

    /// Tells the server whether the text of a voice message was good.
    pub(super) fn rate_transcription(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        good: bool,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let _ = self.ask_later(
            backend,
            about("rate transcription", peer_id, msg_id),
            None,
            now_secs,
            move |b| b.rate_transcribed_audio(peer_id, msg_id, good),
            move |view, _, answer, now_secs| match answer {
                Ok(()) => {
                    let thanks = if good {
                        "Thanks for your positive transcription feedback!"
                    } else {
                        "Thanks for your transcription feedback!"
                    };
                    view.show_toast(thanks, now_secs);
                }
                Err(error) => {
                    let told = user_error::toast_error("messages.rateTranscribedAudio", &error);
                    view.show_toast(told, now_secs);
                }
            },
        );
    }

    /// Plays the effects of `new` messages of the open chat, each when its animation is here.
    pub(super) fn play_effects(
        &mut self,
        new: Vec<(MsgId, u64)>,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        let chat = self.active_peer;
        let new = new
            .into_iter()
            .map(|(msg_id, effect)| (chat, msg_id, effect));
        self.effects_to_play.extend(new);
        if self.effects_to_play.is_empty() {
            return;
        }
        if !self.effects_animations_enabled {
            self.effects_to_play.clear();
            return;
        }
        if !self.compose.effects.is_catalog_loaded() {
            let catalog = backend.available_effects();
            self.compose.effects.sync_catalog(catalog);
        }
        for (peer_id, msg_id, effect) in std::mem::take(&mut self.effects_to_play) {
            // An effect ends with its chat.
            if peer_id != chat {
                continue;
            }
            let (animation, waits) = read_or_wait(
                || backend.effect_lottie_json(effect),
                Option::is_none,
                || backend.is_effect_loading(effect),
            );
            if waits {
                self.effects_to_play.push((peer_id, msg_id, effect));
                continue;
            }
            let effects = &mut self.compose.effects;
            effects.trigger_effect(msg_id, effect, animation, now_secs);
        }
    }

    /// Sends what the panel of an inline bot asks. The person types on meanwhile: the panel takes
    /// only the answer to what it asked last.
    pub(super) fn ask_inline_bot(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        let Some(request) = self.inline_results.take_question() else {
            return;
        };
        let (bot, chat) = (request.bot_id.0, PeerId(request.peer_id.0));
        let what = format!("inline bot {bot} {:?} {:?}", request.query, request.offset);
        let asked = request.clone();
        let _ = self.ask_later(
            backend,
            about(what, chat, MsgId(0)),
            None,
            now_secs,
            move |b| match b.as_bots_backend_mut() {
                Some(bots) => bots.query_inline_results(&asked),
                None => Err("There are no bots here.".to_owned()),
            },
            move |view, _, answer, _| {
                // The field that asked may be behind a place that was opened meanwhile.
                let behind = view.chat_field.as_mut();
                let behind = behind.map(|field| field.inline_results_mut());
                for panel in [Some(&mut view.inline_results), behind]
                    .into_iter()
                    .flatten()
                {
                    panel.answered(&request, answer.clone());
                }
            },
        );
    }

    /// Accepts or declines a suggested post. One answer goes out for a post: Stars depend on it.
    pub(super) fn decide_on_post(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        decision: SuggestApprovalDecision,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let is_accepted = matches!(decision, SuggestApprovalDecision::Approve { .. });
        let _ = self.ask_later(
            backend,
            about("suggested post", peer_id, msg_id),
            Some(peer_id),
            now_secs,
            move |b| match b.as_layer233_extras_mut() {
                Some(extras) => extras.toggle_suggested_post_approval(peer_id, msg_id, decision),
                None => Ok(()),
            },
            move |view, _, answer, now_secs| {
                view.list_mut().look_again();
                let open = &mut view.monoforum_section.decline_box;
                let is_open = open
                    .as_ref()
                    .is_some_and(|b| b.msg_id == msg_id && b.is_busy);
                match answer {
                    Ok(()) => {
                        if is_open {
                            *open = None;
                        }
                        let done = if is_accepted {
                            "Suggested post approved."
                        } else {
                            "Suggested post declined."
                        };
                        view.show_toast(done, now_secs);
                    }
                    Err(error) => {
                        if let Some(decline) = open.as_mut().filter(|_| is_open) {
                            decline.is_busy = false;
                        }
                        if let Some(decline) = open.as_mut().filter(|_| is_open && !is_accepted) {
                            decline.error = Some(user_error::box_error("suggested post", &error));
                            return;
                        }
                        let told = user_error::toast_error("suggested post", &error);
                        view.show_toast(told, now_secs);
                    }
                }
            },
        );
    }
}
