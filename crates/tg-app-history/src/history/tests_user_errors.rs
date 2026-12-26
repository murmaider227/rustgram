//! Request failures in the chat (TGB-2977, TGB-2978): a failed send shows what tdesktop's
//! `sendMessageFail` shows, and a failed transcription stays in the bubble.

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{HistoryLiveUpdate, TranscribeToggleOutcome};
use tg_app_core::history::sections_model::{ForwardOptions, ReplyQuote};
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

fn rpc(code: i32, name: &str) -> String {
    tg_api::ApiError::Invocation(tg_api::RpcError::new(code, name).into()).to_string()
}

/// [`MockHistoryStore`] plus one queued live update and one transcription outcome.
struct FailingBackend {
    inner: MockHistoryStore,
    updates: Vec<HistoryLiveUpdate>,
    transcribe: Option<TranscribeToggleOutcome>,
    /// Requests of `send_message_extended`, the refused ones too.
    requests: Vec<SendMessageExtended>,
    /// Which of them is refused, counted from 1.
    refuse_send: Option<usize>,
    refuse_forward: bool,
}

impl HistoryBackend for FailingBackend {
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
        self.inner
            .forward_messages_with_options(from_peer, msg_ids, to_peer, options)
    }
    fn edit_message(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: TextWithEntities,
    ) -> Result<HistoryMessage, String> {
        self.inner.edit_message(peer_id, msg_id, text)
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
    fn toggle_block_peer(&mut self, peer_id: PeerId) {
        self.inner.toggle_block_peer(peer_id);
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

fn backend() -> (FailingBackend, PeerId, HistoryPeerInfo) {
    let inner = MockHistoryStore::new();
    // The mock's first one-to-one chat (`MockHistoryStore::new`).
    let peer = PeerId::from_user(1001);
    let info = inner.peer_info(peer).expect("mock peer info");
    (
        FailingBackend {
            inner,
            updates: Vec::new(),
            transcribe: None,
            requests: Vec::new(),
            refuse_send: None,
            refuse_forward: false,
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
