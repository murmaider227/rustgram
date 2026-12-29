//! Request failures in the chat (TGB-2977, TGB-2978): a failed send shows what tdesktop's
//! `sendMessageFail` shows, and a failed transcription stays in the bubble.

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{
    BackgroundFailure, EditStart, FinishedSubmit, ForwardDraft, HistoryLiveUpdate, LocalField,
    RefusedSend, SendPlace, ThreadDraft, TranscribeToggleOutcome,
};
use tg_app_core::history::sections_model::{
    CreatePollRequest, ForwardOptions, ReplyQuote, ThreadKey,
};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};
use tg_app_core::user_error::{SendTarget, UserFacingError};
use tg_text::TextWithEntities;

use super::HistoryWidget;
use super::compose_stash::{ComposeStash, StashedFile, StashedForward};
use super::inner::InnerEvent;
use super::mock::MockHistoryStore;
use crate::history::backend::{
    DraftMessage, HistoryBackend, HistoryMessage, HistoryPeerInfo, HistorySlice,
    PinnedMessageSummary, ReactionCounter, SendMessageExtended, SendMessageRequest, TypingAction,
};
use tg_app_info::boxes::self_destruct::MediaTtlPreset;

pub(super) fn rpc(code: i32, name: &str) -> String {
    tg_api::ApiError::Invocation(tg_api::RpcError::new(code, name).into()).to_string()
}

/// [`MockHistoryStore`] plus one queued live update and one transcription outcome.
#[derive(Default)]
pub(super) struct FailingBackend {
    pub(super) inner: MockHistoryStore,
    /// Edits are answered later, through `finished`.
    pub(super) saves_in_background: bool,
    /// Articles are answered later, through `finished`.
    pub(super) articles_in_background: bool,
    /// Forwards and polls are answered later, through `finished`.
    pub(super) sends_in_background: bool,
    /// How many messages were forwarded in the background.
    forwarded: i32,
    pub(super) edits: Vec<(MsgId, String)>,
    pub(super) finished: Vec<FinishedSubmit>,
    pub(super) refused: Vec<RefusedSend>,
    pub(super) failures: Vec<BackgroundFailure>,
    /// Forward bars kept over a restart.
    pub(super) forward_bars: std::collections::HashMap<PeerId, ForwardDraft>,
    /// The thread whose draft may have been sent already.
    pub(super) doubtful: Option<ThreadKey>,
    /// An Article was sent while another one was the draft.
    pub(super) sent_beside_draft: bool,
    pub(super) updates: Vec<HistoryLiveUpdate>,
    transcribe: Option<TranscribeToggleOutcome>,
    /// Requests of `send_message_extended`, the refused ones too.
    pub(super) requests: Vec<SendMessageExtended>,
    /// Which of them is refused, counted from 1.
    pub(super) refuse_send: Option<usize>,
    refuse_forward: bool,
    pub(super) rights: tg_app_core::history::file_sending::FileSendRights,
    pub(super) slow: tg_app_core::history::sections_model::SlowModeState,
    stashes: super::compose_stash::ComposeStashStore,
    /// The photo every message has for "Draw to Reply".
    pub(super) photo: Option<Vec<u8>>,
}

impl HistoryBackend for FailingBackend {
    fn photo_reader(
        &self,
        _: PeerId,
        _: MsgId,
    ) -> Option<tg_app_core::history::backend::PhotoReader> {
        let photo = self.photo.clone()?;
        let window = std::thread::current().id();
        Some(Box::new(move || {
            assert_ne!(
                window,
                std::thread::current().id(),
                "read on the window's thread"
            );
            Ok(photo)
        }))
    }
    fn self_peer(&self) -> (PeerId, String) {
        self.inner.self_peer()
    }
    fn peer_info(&self, peer_id: PeerId) -> Option<HistoryPeerInfo> {
        self.inner.peer_info(peer_id)
    }
    fn load_slice_around(
        &self,
        peer_id: PeerId,
        around_id: MsgId,
        limit_before: usize,
        limit_after: usize,
    ) -> HistorySlice {
        self.inner
            .load_slice_around(peer_id, around_id, limit_before, limit_after)
    }
    fn load_slice_before(&self, peer_id: PeerId, before_id: MsgId, limit: usize) -> HistorySlice {
        self.inner.load_slice_before(peer_id, before_id, limit)
    }
    fn load_slice_after(&self, peer_id: PeerId, after_id: MsgId, limit: usize) -> HistorySlice {
        self.inner.load_slice_after(peer_id, after_id, limit)
    }
    fn send_message(
        &mut self,
        peer_id: PeerId,
        request: SendMessageRequest,
    ) -> Result<HistoryMessage, String> {
        self.inner.send_message(peer_id, request)
    }
    fn file_send_rights(
        &self,
        _peer_id: PeerId,
        _thread: Option<ThreadKey>,
    ) -> tg_app_core::history::file_sending::FileSendRights {
        self.rights.clone()
    }
    fn slow_mode_state(
        &self,
        _peer_id: PeerId,
    ) -> tg_app_core::history::sections_model::SlowModeState {
        self.slow
    }
    fn compose_stash(
        &self,
        key: super::compose_stash::ComposeStashKey,
    ) -> Option<super::compose_stash::ComposeStash> {
        self.stashes.get(key).cloned()
    }
    fn set_compose_stash(
        &mut self,
        key: super::compose_stash::ComposeStashKey,
        stash: Option<super::compose_stash::ComposeStash>,
    ) {
        self.stashes.set(key, stash);
    }
    fn record_slow_mode_send(&mut self, _peer_id: PeerId, now_unix: i64) {
        self.slow.next_send_unix = now_unix + i64::from(self.slow.seconds);
    }
    fn scheduled_messages(
        &self,
        peer_id: PeerId,
        topic_root_id: Option<MsgId>,
    ) -> Vec<HistoryMessage> {
        self.inner.scheduled_messages(peer_id, topic_root_id)
    }
    fn replies_root_and_comments(
        &self,
        peer_id: PeerId,
        root_msg_id: MsgId,
    ) -> Option<(HistoryMessage, Vec<HistoryMessage>)> {
        self.inner.replies_root_and_comments(peer_id, root_msg_id)
    }
    fn saved_sublists(
        &self,
        peer_id: PeerId,
    ) -> Vec<tg_app_core::history::sections_model::SavedSublist> {
        self.inner.saved_sublists(peer_id)
    }
    fn send_message_extended(
        &mut self,
        peer_id: PeerId,
        request: SendMessageExtended,
    ) -> Result<HistoryMessage, String> {
        self.requests.push(request.clone());
        if self.refuse_send == Some(self.requests.len()) {
            return Err(rpc(400, "MEDIA_INVALID"));
        }
        self.inner.send_message_extended(peer_id, request)
    }
    fn forward_messages_with_options(
        &mut self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        to_peer: PeerId,
        options: ForwardOptions,
    ) -> Result<Vec<HistoryMessage>, String> {
        if self.refuse_forward {
            return Err(rpc(400, "MESSAGE_ID_INVALID"));
        }
        let mut sent = self
            .inner
            .forward_messages_with_options(from_peer, msg_ids, to_peer, options)?;
        if self.sends_in_background {
            for message in &mut sent {
                self.forwarded += 1;
                message.id = MsgId::local((1 << 29) + self.forwarded).expect("local id");
                message.is_sending = true;
            }
        }
        Ok(sent)
    }
    fn send_poll(
        &mut self,
        peer_id: PeerId,
        thread_key: Option<ThreadKey>,
        request: CreatePollRequest,
    ) -> Result<HistoryMessage, String> {
        let mut message = self.inner.send_poll(peer_id, thread_key, request)?;
        if self.sends_in_background {
            message.id = MsgId::local(1 << 29).expect("local id");
            message.is_sending = true;
        }
        Ok(message)
    }
    fn edit_message(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: TextWithEntities,
    ) -> Result<HistoryMessage, String> {
        self.inner.edit_message(peer_id, msg_id, text)
    }
    fn begin_edit_message(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: TextWithEntities,
    ) -> Result<EditStart, String> {
        self.edits.push((msg_id, text.text.clone()));
        if self.saves_in_background {
            return Ok(EditStart::Saving);
        }
        self.edit_message(peer_id, msg_id, text)
            .map(|message| EditStart::Saved(Box::new(message)))
    }
    fn take_finished_submits(&mut self) -> Vec<FinishedSubmit> {
        std::mem::take(&mut self.finished)
    }
    fn refused_sends(&mut self, open: Option<SendPlace>) -> Vec<RefusedSend> {
        if open.is_some() {
            self.refused.clone()
        } else {
            Vec::new()
        }
    }
    fn discard_refused_send(&mut self, local_ids: &[MsgId]) {
        self.refused.retain(|r| r.local_ids != local_ids);
    }
    fn send_rich_message(
        &mut self,
        peer_id: PeerId,
        input: tg_tl::types::InputRichMessage,
        page: tg_iv::rich_page::RichPage,
        reply_to: Option<MsgId>,
        silent: bool,
    ) -> Result<HistoryMessage, String> {
        if !self.articles_in_background {
            return Err("Rich messages are not supported by this backend.".to_owned());
        }
        let _ = (input, page, silent);
        let mut message = self.inner.send_message(
            peer_id,
            SendMessageRequest {
                text: TextWithEntities::simple("Article"),
                reply_to,
                silent: false,
            },
        )?;
        message.id = MsgId::local((1 << 29) + 1).expect("local id");
        message.is_sending = true;
        Ok(message)
    }
    fn forum_topics(
        &self,
        peer_id: PeerId,
    ) -> Vec<tg_app_core::history::sections_model::ForumTopic> {
        self.inner.forum_topics(peer_id)
    }
    fn send_rich_message_beside_draft(
        &mut self,
        peer_id: PeerId,
        input: tg_tl::types::InputRichMessage,
        page: tg_iv::rich_page::RichPage,
        reply_to: Option<MsgId>,
        silent: bool,
    ) -> Result<HistoryMessage, String> {
        self.sent_beside_draft = true;
        self.send_rich_message(peer_id, input, page, reply_to, silent)
    }
    fn save_article_draft(
        &mut self,
        peer_id: PeerId,
        article: Option<(tg_tl::types::InputRichMessage, tg_iv::rich_page::RichPage)>,
    ) {
        self.inner.save_article_draft(peer_id, article);
    }
    fn load_article_draft(
        &self,
        peer_id: PeerId,
    ) -> Option<tg_app_core::core_types::dto::rich_message::RichMessagePayload> {
        self.inner.load_article_draft(peer_id)
    }
    fn save_local_field(
        &mut self,
        field: LocalField,
        draft: Option<tg_app_core::core_types::dto::rich_compose::RichThreadDraft>,
    ) {
        self.inner.save_local_field(field, draft);
    }
    fn load_local_field(
        &self,
        field: LocalField,
    ) -> Option<tg_app_core::core_types::dto::rich_compose::RichThreadDraft> {
        self.inner.load_local_field(field)
    }
    fn draft_may_be_sent(&self, thread: ThreadKey) -> bool {
        self.doubtful == Some(thread)
    }
    fn save_forward_draft(&mut self, peer_id: PeerId, draft: Option<ForwardDraft>) {
        match draft {
            Some(draft) => self.forward_bars.insert(peer_id, draft),
            None => self.forward_bars.remove(&peer_id),
        };
    }
    fn take_forward_draft(&mut self, peer_id: PeerId) -> Option<ForwardDraft> {
        self.forward_bars.remove(&peer_id)
    }
    fn take_background_failures(&mut self) -> Vec<BackgroundFailure> {
        std::mem::take(&mut self.failures)
    }
    fn save_thread_draft(&mut self, thread: ThreadKey, draft: Option<ThreadDraft>) {
        self.inner.save_thread_draft(thread, draft);
    }
    fn load_thread_draft(&self, thread: ThreadKey) -> Option<ThreadDraft> {
        self.inner.load_thread_draft(thread)
    }
    fn delete_messages(
        &mut self,
        peer_id: PeerId,
        msg_ids: &[MsgId],
        revoke_for_all: bool,
    ) -> Result<(), String> {
        self.inner.delete_messages(peer_id, msg_ids, revoke_for_all)
    }
    fn forward_messages(
        &mut self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        to_peer: PeerId,
    ) -> Result<Vec<HistoryMessage>, String> {
        self.inner.forward_messages(from_peer, msg_ids, to_peer)
    }
    fn mark_history_read(&mut self, peer_id: PeerId, max_id: MsgId) {
        self.inner.mark_history_read(peer_id, max_id);
    }
    fn send_typing(&mut self, peer_id: PeerId, action: TypingAction) {
        self.inner.send_typing(peer_id, action);
    }
    fn toggle_reaction(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        emoji: &str,
    ) -> Result<Vec<ReactionCounter>, String> {
        self.inner.toggle_reaction(peer_id, msg_id, emoji)
    }
    fn pin_message(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        unpin: bool,
    ) -> Result<Vec<PinnedMessageSummary>, String> {
        self.inner.pin_message(peer_id, msg_id, unpin)
    }
    fn pinned_messages(&self, peer_id: PeerId) -> Vec<PinnedMessageSummary> {
        self.inner.pinned_messages(peer_id)
    }
    fn vote_poll(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        option_indices: &[usize],
    ) -> Result<(), String> {
        self.inner.vote_poll(peer_id, msg_id, option_indices)
    }
    fn save_draft(&mut self, peer_id: PeerId, draft: Option<DraftMessage>) {
        self.inner.save_draft(peer_id, draft);
    }
    fn load_draft(&self, peer_id: PeerId) -> Option<DraftMessage> {
        self.inner.load_draft(peer_id)
    }
    fn dismiss_contact_status(&mut self, peer_id: PeerId) {
        self.inner.dismiss_contact_status(peer_id);
    }
    fn add_contact(&mut self, peer_id: PeerId) {
        self.inner.add_contact(peer_id);
    }
    fn toggle_block_peer(&mut self, peer_id: PeerId) -> Result<bool, String> {
        self.inner.toggle_block_peer(peer_id)
    }
    fn toggle_mute(&mut self, peer_id: PeerId) -> bool {
        self.inner.toggle_mute(peer_id)
    }
    fn drain_history_updates(&mut self, _peer_id: PeerId) -> Vec<HistoryLiveUpdate> {
        std::mem::take(&mut self.updates)
    }
    fn toggle_transcribe_audio(
        &mut self,
        _peer_id: PeerId,
        _msg_id: MsgId,
        _duration_secs: u32,
        _is_round_video: bool,
    ) -> TranscribeToggleOutcome {
        self.transcribe
            .take()
            .unwrap_or(TranscribeToggleOutcome::Pending)
    }
}

pub(super) fn backend() -> (FailingBackend, PeerId, HistoryPeerInfo) {
    let inner = MockHistoryStore::new();
    // The mock's first one-to-one chat (`MockHistoryStore::new`).
    let peer = PeerId::from_user(1001);
    let info = inner.peer_info(peer).expect("mock peer info");
    (
        FailingBackend {
            inner,
            ..FailingBackend::default()
        },
        peer,
        info,
    )
}

fn failed_send(error: &str) -> HistoryLiveUpdate {
    HistoryLiveUpdate::LocalMessageFailed {
        local_id: MsgId::local((1 << 29) + 1).expect("local id"),
        error: Some(rpc(400, error)),
    }
}

#[test]
fn peer_flood_on_send_opens_the_spambot_box_not_a_toast() {
    let (mut backend, peer, info) = backend();
    backend.updates.push(failed_send("PEER_FLOOD"));
    let mut widget = HistoryWidget::new();
    let ctx = egui::Context::default();
    widget.sync_live_history_updates(peer, &info, &mut backend, &ctx);
    assert_eq!(widget.active_toast(), None, "the old code toasted the type");
    let errors = widget.take_user_errors();
    assert!(
        matches!(errors.as_slice(), [UserFacingError::InformRich { .. }]),
        "{errors:?}"
    );
    assert!(widget.take_user_errors().is_empty(), "drained once");
}

#[test]
fn schedule_limit_on_send_is_a_chat_toast_and_premium_required_opens_premium() {
    let (mut backend, peer, info) = backend();
    backend.updates.push(failed_send("SCHEDULE_TOO_MUCH"));
    backend
        .updates
        .push(failed_send("PREMIUM_ACCOUNT_REQUIRED"));
    let mut widget = HistoryWidget::new();
    let ctx = egui::Context::default();
    widget.sync_live_history_updates(peer, &info, &mut backend, &ctx);
    assert_eq!(
        widget.active_toast(),
        Some(tg_lang::tr::lng_error_schedule_limit().as_str())
    );
    assert_eq!(
        widget.take_user_errors(),
        vec![UserFacingError::PremiumScreen {
            referral: "premium_stickers".to_owned()
        }]
    );
}

#[test]
fn send_target_follows_the_chat_kind() {
    assert_eq!(
        super::user_errors::send_target(PeerKind::User),
        SendTarget::User
    );
    assert_eq!(
        super::user_errors::send_target(PeerKind::Channel),
        SendTarget::Channel
    );
}

#[test]
fn failed_transcription_shows_no_toast() {
    let (mut backend, peer, info) = backend();
    backend.transcribe = Some(TranscribeToggleOutcome::Failed(rpc(
        400,
        "MSG_VOICE_TOO_LONG",
    )));
    let mut widget = HistoryWidget::new();
    let ctx = egui::Context::default();
    let _ = widget.handle_inner_events(
        &ctx,
        vec![InnerEvent::ToggleTranscribe {
            msg_id: MsgId(7),
            duration_secs: 30,
            is_round_video: false,
        }],
        peer,
        &info,
        None,
        &mut backend,
        0.0,
        0,
    );
    assert_eq!(widget.active_toast(), None, "the bubble shows the failure");
}

#[test]
fn trial_length_check_toasts_tdesktop_text() {
    let (mut backend, peer, info) = backend();
    backend.transcribe = Some(TranscribeToggleOutcome::TooLong { max_secs: 120 });
    let mut widget = HistoryWidget::new();
    let ctx = egui::Context::default();
    let _ = widget.handle_inner_events(
        &ctx,
        vec![InnerEvent::ToggleTranscribe {
            msg_id: MsgId(7),
            duration_secs: 300,
            is_round_video: false,
        }],
        peer,
        &info,
        None,
        &mut backend,
        0.0,
        0,
    );
    assert_eq!(
        widget.active_toast(),
        Some(tg_lang::tr::lng_audio_transcribe_long().as_str())
    );
}

#[test]
fn a_refused_article_stays_in_the_editor() {
    let (mut backend, peer, _) = backend();
    let mut widget = HistoryWidget::new();
    widget.open_rich_editor_compose(peer);
    let editor = widget.rich_editor_mut().expect("editor");
    let _ = editor.state_mut().insert_text("two hours of work");
    let input = editor
        .state()
        .to_input_rich_message(
            tg_iv::rich_page::SerializeRichMessageMode::FinalSubmit,
            &tg_iv::rich_page::InMemoryMediaResolver::default(),
        )
        .value
        .expect("a document");
    let page = editor.state().rich_page().clone();
    let submit = tg_app_media::webview::rich_editor::RichEditorAction::Submit {
        peer_id: peer,
        edit_msg_id: None,
        input,
        page: page.clone(),
    };
    widget.finish_rich_editor(submit, peer, &mut backend, PeerKind::User, 1.0);
    let editor = widget.rich_editor().expect("still open");
    assert_eq!(editor.state().rich_page(), &page);
    assert!(editor.active_toast().is_some(), "the refusal is shown");
}

fn stash(files: &[&str], forward: Option<(PeerId, MsgId)>) -> ComposeStash {
    ComposeStash {
        draft: RichThreadDraft {
            text: TextWithEntities::simple("with a caption"),
            reply_to: Some(MsgId(3)),
            reply_quote: Some(ReplyQuote {
                text: "quoted".to_owned(),
                entities: Vec::new(),
                offset_utf16: 0,
            }),
            ..RichThreadDraft::default()
        },
        files: files
            .iter()
            .map(|name| StashedFile {
                name: (*name).to_owned(),
                path: Some(format!("some folder/{name}")),
                size_bytes: 10,
                mime_type: "application/pdf".to_owned(),
            })
            .collect(),
        forward: forward.map(|(from_peer, id)| StashedForward {
            from_peer,
            msg_ids: vec![id],
            options: ForwardOptions::default(),
            summary: "1 message".to_owned(),
        }),
        ..ComposeStash::default()
    }
}

#[test]
fn files_that_did_not_go_out_stay_stashed() {
    let (mut backend, peer, info) = backend();
    backend.refuse_send = Some(2);
    let mut widget = HistoryWidget::new();
    let left = widget
        .send_compose_stash(
            peer,
            &info,
            stash(&["a.pdf", "b.pdf", "c.pdf"], None),
            false,
            &mut backend,
            1.0,
        )
        .expect("two files are left");
    let names: Vec<&str> = left.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["b.pdf", "c.pdf"]);
    assert!(!left.has_text(), "the caption went out with the first file");
    let Some(super::backend::HistoryMedia::Document(first)) = &backend.requests[0].media else {
        panic!("a document");
    };
    assert_eq!(first.file_name, "some folder/a.pdf", "read from its path");

    backend.refuse_send = None;
    let left = widget.send_compose_stash(peer, &info, left, false, &mut backend, 2.0);
    assert_eq!(left, None);
}

#[test]
fn a_stash_goes_out_whole_with_its_quote_and_forward() {
    let (mut backend, peer, info) = backend();
    let message = backend
        .load_slice_around(peer, MsgId::SHOW_AT_END, 1, 0)
        .messages
        .last()
        .expect("a message to forward")
        .id;
    let count = |b: &FailingBackend| {
        b.load_slice_around(peer, MsgId::SHOW_AT_END, 1000, 0)
            .messages
            .len()
    };
    let before = count(&backend);
    let mut widget = HistoryWidget::new();

    backend.refuse_forward = true;
    let left = widget
        .send_compose_stash(
            peer,
            &info,
            stash(&[], Some((peer, message))),
            false,
            &mut backend,
            1.0,
        )
        .expect("the forward is left");
    assert!(left.forward.is_some());
    assert!(!left.has_text() && left.draft.reply_to.is_none());
    let quote = backend.requests[0].reply_quote.as_ref().expect("the quote");
    assert_eq!(quote.text, "quoted");
    assert_eq!(count(&backend), before + 1);

    backend.refuse_forward = false;
    let left = widget.send_compose_stash(peer, &info, left, false, &mut backend, 2.0);
    assert_eq!(left, None);
    assert_eq!(count(&backend), before + 2);
}

/// A chat with one message of ours that the server just refused.
fn refused_message(text: &str) -> (FailingBackend, HistoryWidget, PeerId, HistoryPeerInfo) {
    let (mut backend, peer, info) = backend();
    let mut message = backend
        .inner
        .send_message(
            peer,
            SendMessageRequest {
                text: TextWithEntities::simple(text),
                reply_to: None,
                silent: false,
            },
        )
        .expect("a message of ours");
    message.id = MsgId::local((1 << 29) + 1).expect("local id");
    message.is_sending = true;
    let mut widget = HistoryWidget::new();
    widget.active_peer = peer;
    widget
        .inner
        .load_peer(peer, MsgId::SHOW_AT_END, &backend, info.summary.kind);
    widget.inner.append_message(message, info.summary.kind);
    backend.updates.push(failed_send("CHAT_WRITE_FORBIDDEN"));
    (backend, widget, peer, info)
}

#[test]
fn refused_text_returns_to_an_empty_field() {
    let (mut backend, mut widget, peer, info) = refused_message("two hours of work");
    let before = widget.inner.messages().len();
    let ctx = egui::Context::default();
    widget.sync_live_history_updates(peer, &info, &mut backend, &ctx);
    assert_eq!(widget.compose.text, "two hours of work");
    assert_eq!(widget.inner.messages().len(), before - 1);
}

#[test]
fn refused_text_stays_in_the_chat_when_something_new_is_typed() {
    let (mut backend, mut widget, peer, info) = refused_message("two hours of work");
    widget.compose.text = "the next thought".to_owned();
    let ctx = egui::Context::default();
    widget.sync_live_history_updates(peer, &info, &mut backend, &ctx);
    assert_eq!(widget.compose.text, "the next thought");
    let last = widget.inner.messages().last().expect("the message");
    assert_eq!(last.text.text, "two hours of work");
    assert!(last.extra.send_failed);
}

/// Presses "Send" in the box for `files`.
fn send_attach_box(
    files: super::compose_boxes::AttachFilesBoxState,
) -> (HistoryWidget, FailingBackend) {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let mut frame = |widget: &mut HistoryWidget, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 900.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let _ = widget.show_with_backend(
                ui,
                peer,
                &mut backend,
                false,
                false,
                true,
                &tg_app_core::stand_in::theme::Palette::day(),
                &tg_app_core::stand_in::strings::EnglishStrings,
            );
        });
        out.textures_delta.clear();
        let mut send = None;
        for clipped in &out.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Send"
            {
                send = Some(text.pos + text.galley.size() / 2.0);
            }
        }
        send
    };
    frame(&mut widget, Vec::new());
    widget.attach_box = Some(files);
    for _ in 0..3 {
        frame(&mut widget, Vec::new());
    }
    let pos = frame(&mut widget, Vec::new()).expect("the Send button");
    frame(&mut widget, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let click = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut widget, vec![click]);
    }
    frame(&mut widget, Vec::new());
    drop(frame);
    (widget, backend)
}

fn photos(count: usize) -> super::compose_boxes::AttachFilesBoxState {
    let mut files = super::compose_boxes::AttachFilesBoxState::new(false, false);
    while files.candidates.len() > count {
        files.remove_item(0);
    }
    assert_eq!(files.prepared.files.len(), count);
    files
}

#[test]
fn an_album_sent_as_view_once_keeps_the_timer() {
    let mut files = photos(2);
    files.ttl_preset = MediaTtlPreset::ViewOnce;
    let (_, backend) = send_attach_box(files);
    assert_eq!(backend.requests.len(), 2, "one message for each file");
    for request in &backend.requests {
        assert_eq!(request.ttl_seconds, Some(i32::MAX), "{:?}", request.media);
    }
}

#[test]
fn an_album_without_a_timer_stays_one_message_and_takes_the_spoiler() {
    for count in [1, 2] {
        for spoiler in [false, true] {
            let mut files = photos(count);
            files.spoiler = spoiler;
            let (_, backend) = send_attach_box(files);
            assert_eq!(backend.requests.len(), 1);
            assert_eq!(backend.requests[0].spoiler, spoiler);
            assert_eq!(backend.requests[0].ttl_seconds, None);
        }
    }
}

#[test]
fn files_that_cannot_have_a_timer_stay_in_the_box() {
    let mut files = photos(1);
    files.ttl_preset = MediaTtlPreset::ViewOnce;
    files.way.set_send_images_as_photos(false);
    let (widget, backend) = send_attach_box(files);
    assert!(backend.requests.is_empty(), "{:?}", backend.requests);
    assert!(widget.is_attach_box_open());
    assert!(widget.active_toast().is_some());
}

#[test]
fn stashed_files_keep_their_timer() {
    let (mut backend, peer, info) = backend();
    let mut files = photos(2);
    files.ttl_preset = MediaTtlPreset::Seconds(10);
    let stash = super::compose_stash::take_stash_from_box(&mut files).expect("stash");
    let mut widget = HistoryWidget::new();
    widget.apply_compose_stash(peer, stash.clone());
    let restored = widget.attach_box().expect("the box is back");
    assert_eq!(restored.ttl_preset, MediaTtlPreset::Seconds(10));

    let left = widget.send_compose_stash(peer, &info, stash, false, &mut backend, 1.0);
    assert!(left.is_none());
    assert_eq!(backend.requests.len(), 2);
    assert!(backend.requests.iter().all(|r| r.ttl_seconds == Some(10)));
}

/// `History::itemRemoved`: the buttons of a bot go with the message they came with (27280aa5).
#[test]
fn a_bot_keyboard_goes_with_its_message() {
    use crate::bots::mock::build_demo_reply_keyboard;
    let (mut backend, peer, info) = backend();
    let mut message = backend
        .inner
        .send_message(
            peer,
            SendMessageRequest {
                text: TextWithEntities::simple("Choose"),
                reply_to: None,
                silent: false,
            },
        )
        .expect("a message");
    message.extra.reply_markup = Some(build_demo_reply_keyboard(true, false, false, false));
    let (id, other) = (message.id, MsgId(message.id.0 - 1));
    let mut widget = HistoryWidget::new();
    widget.active_peer = peer;
    widget
        .inner
        .load_peer(peer, MsgId::SHOW_AT_END, &backend, info.summary.kind);
    let ctx = egui::Context::default();
    for (update, shown) in [
        (HistoryLiveUpdate::MessageEdited(Box::new(message)), true),
        (HistoryLiveUpdate::MessagesDeleted(vec![other]), true),
        (HistoryLiveUpdate::MessagesDeleted(vec![id]), false),
    ] {
        backend.updates.push(update);
        widget.sync_live_history_updates(peer, &info, &mut backend, &ctx);
        assert_eq!(widget.reply_keyboard().has_markup(), shown);
    }
}
