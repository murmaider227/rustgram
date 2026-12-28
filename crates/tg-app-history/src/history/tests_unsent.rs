//! What the chat view does with the server's late answers to edits, Articles and messages of the
//! sections (TGB-3441).

use egui::{Event, Key, Modifiers};

use super::HistoryWidget;
use super::compose::ComposeMode;
use super::sections_ui::HistorySectionKind;
use super::tests_user_errors::{FailingBackend, backend, rpc};
use super::unsent::SubmittedArticle;
use tg_app_core::core_types::dto::monoforum::{SuggestOptions, SuggestedPrice};
use tg_app_core::history::backend::{
    BackgroundFailure, FinishedSubmit, ForwardDraft, HistoryBackend, HistoryLiveUpdate,
    RefusedSend, SendPlace, SubmitKind, ThreadDraft,
};
use tg_app_core::history::sections_model::{ForwardOptions, ThreadKey};
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};
use tg_app_media::webview::rich_editor::{RichEditorAction, RichEditorWindow};
use tg_text::TextWithEntities;

fn frame(
    widget: &mut HistoryWidget,
    backend: &mut FailingBackend,
    ctx: &egui::Context,
    peer: PeerId,
    events: Vec<Event>,
) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 700.0),
        )),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let _ = widget.show_with_backend(
            ui,
            peer,
            backend,
            false,
            false,
            true,
            &Palette::day(),
            &EnglishStrings,
        );
    });
    output.textures_delta.clear();
}

fn enter() -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        })
        .collect()
}

fn local(index: i32) -> MsgId {
    MsgId::local((1 << 29) + index).expect("local id")
}

/// A chat with an edit of message 7 the server was just asked to save.
fn saving_edit() -> (HistoryWidget, FailingBackend, egui::Context, PeerId) {
    let (mut backend, peer, _) = backend();
    backend.saves_in_background = true;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    widget.compose.text = "a new message".to_owned();
    widget.compose.start_edit(
        MsgId(7),
        "edited text".to_owned(),
        "the old text".to_owned(),
    );
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert_eq!(backend.edits, [(MsgId(7), "edited text".to_owned())]);
    (widget, backend, ctx, peer)
}

fn finished(peer_id: PeerId, msg_id: MsgId, error: Option<String>) -> FinishedSubmit {
    FinishedSubmit {
        peer_id,
        msg_id,
        // A new Article is known by its local id.
        kind: if msg_id.is_local() {
            SubmitKind::Article
        } else {
            SubmitKind::Edit
        },
        error,
        ..FinishedSubmit::default()
    }
}

/// `InputField::keyPressEventInner`: the key that sends never makes a line.
#[test]
fn enter_in_an_empty_field_makes_no_line() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    widget.compose.focus_requested = true;
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert_eq!(widget.compose.text, "");
    let letter = vec![Event::Text("a".to_owned())];
    frame(&mut widget, &mut backend, &ctx, peer, letter);
    assert_eq!(widget.compose.text, "a", "the field has the keyboard");
}

#[test]
fn an_edit_stays_in_the_field_until_the_server_has_it() {
    let (mut widget, mut backend, ctx, peer) = saving_edit();
    let editing = |w: &HistoryWidget| matches!(w.compose.mode, ComposeMode::Edit { msg_id, .. } if msg_id == MsgId(7));
    assert!(editing(&widget));
    assert_eq!(widget.compose.text, "edited text");
    // Enter again while it is being saved asks for nothing more.
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert_eq!(backend.edits.len(), 1);

    backend.finished.push(finished(peer, MsgId(7), None));
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert!(!editing(&widget));
    assert_eq!(widget.compose.text, "a new message");
}

#[test]
fn a_refused_edit_stays_in_the_field_and_can_be_sent_again() {
    let (mut widget, mut backend, ctx, peer) = saving_edit();
    let error = Some(rpc(400, "MESSAGE_EDIT_TIME_EXPIRED"));
    backend.finished.push(finished(peer, MsgId(7), error));
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert!(matches!(widget.compose.mode, ComposeMode::Edit { .. }));
    assert_eq!(widget.compose.text, "edited text");
    assert!(widget.active_toast().is_some(), "the refusal is shown");
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert_eq!(backend.edits.len(), 2);
}

#[test]
fn an_edit_changed_while_it_was_saved_is_not_closed() {
    let (mut widget, mut backend, ctx, peer) = saving_edit();
    widget.compose.text = "edited text, and more".to_owned();
    backend.finished.push(finished(peer, MsgId(7), None));
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert!(matches!(widget.compose.mode, ComposeMode::Edit { .. }));
    assert_eq!(widget.compose.text, "edited text, and more");
}

#[test]
fn an_article_refused_later_opens_in_the_editor_again() {
    let (mut backend, peer, _) = backend();
    backend.articles_in_background = true;
    let mut widget = HistoryWidget::new();
    widget.open_rich_editor_compose(peer);
    let editor = widget.rich_editor_mut().expect("editor");
    let _ = editor.state_mut().insert_text("two hours of work");
    let page = editor.state().rich_page().clone();
    let input = editor
        .state()
        .to_input_rich_message(
            tg_iv::rich_page::SerializeRichMessageMode::FinalSubmit,
            &tg_iv::rich_page::InMemoryMediaResolver::default(),
        )
        .value
        .expect("a document");
    let submit = tg_app_media::webview::rich_editor::RichEditorAction::Submit {
        peer_id: peer,
        edit_msg_id: None,
        input,
        page: page.clone(),
    };
    widget.finish_rich_editor(submit, peer, &mut backend, PeerKind::User, 1.0);
    assert!(widget.rich_editor().is_none(), "sent: the editor closes");

    let error = Some(rpc(400, "CHAT_WRITE_FORBIDDEN"));
    backend.finished.push(finished(peer, local(1), error));
    // Another Article is being written: the refused one waits for it.
    widget.open_rich_editor_compose(peer);
    widget.settle_submits(&mut backend, 2.0);
    assert_ne!(
        widget.rich_editor().expect("editor").state().rich_page(),
        &page
    );
    widget.rich_editor = None;
    widget.settle_submits(&mut backend, 3.0);
    let editor = widget.rich_editor().expect("open again");
    assert_eq!(editor.state().rich_page(), &page);
}

fn refused(text: &str) -> RefusedSend {
    RefusedSend {
        local_ids: vec![local(1)],
        text: TextWithEntities::simple(text),
        reply_to: None,
        reply_quote: None,
        no_webpage: false,
        suggest: None,
        change_of: None,
        error: Some(rpc(400, "TOPIC_CLOSED")),
    }
}

#[test]
fn a_refused_topic_message_waits_for_an_empty_field() {
    let (mut backend, _, _) = backend();
    let forum = super::mock_ext::DEMO_FORUM_PEER_ID;
    let root = backend.forum_topics(forum)[0].root_id;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let section = HistorySectionKind::ForumTopicHistory {
        peer_id: forum,
        topic_root_id: root,
    };
    widget.active_section = Some(section);
    frame(&mut widget, &mut backend, &ctx, forum, Vec::new());
    backend.refused.push(refused("sorry"));

    widget.compose.text = "the next thought".to_owned();
    widget.give_back_to_field(section.send_place().expect("a place"), &mut backend, 1.0);
    assert_eq!(widget.compose.text, "the next thought");
    assert_eq!(backend.refused.len(), 1);

    widget.compose.text.clear();
    widget.give_back_to_field(section.send_place().expect("a place"), &mut backend, 2.0);
    assert_eq!(widget.compose.text, "sorry");
    assert!(backend.refused.is_empty());
    let draft = backend.load_thread_draft(ThreadKey::Topic {
        peer_id: forum,
        topic_root_id: root,
    });
    assert_eq!(draft.map(|d| d.text).as_deref(), Some("sorry"));
}

#[test]
fn refused_new_terms_open_their_box_again() {
    let (mut backend, _, _) = backend();
    let mut widget = HistoryWidget::new();
    widget.monoforum_section.active_sublist = Some(PeerId::from_user(1001));
    let terms = SuggestOptions {
        price: Some(SuggestedPrice::stars(700)),
        schedule_date: None,
    };
    backend.refused.push(RefusedSend {
        suggest: Some(terms),
        change_of: Some(MsgId(55)),
        ..refused("")
    });
    let channel = PeerId::from_channel(3099);
    widget.monoforum_active = Some((channel, "Channel".to_owned(), true));
    let place = SendPlace::thread(ThreadKey::SavedSublist {
        peer_id: channel,
        sublist_peer_id: PeerId::from_user(1001),
    });
    widget.change_place(Some(place), &mut backend);
    widget.give_back_to_field(place, &mut backend, 1.0);
    let open = widget
        .monoforum_section
        .suggest_box
        .as_ref()
        .expect("the box with the terms");
    assert_eq!(open.change_of, Some(MsgId(55)));
    assert!(backend.refused.is_empty());
}

fn topic_section(peer_id: PeerId, topic_root_id: MsgId) -> HistorySectionKind {
    HistorySectionKind::ForumTopicHistory {
        peer_id,
        topic_root_id,
    }
}

fn thread_text(backend: &FailingBackend, thread: ThreadKey) -> Option<String> {
    backend.load_thread_draft(thread).map(|d| d.text)
}

/// The server refuses a message of `thread` while something else is on screen.
fn refused_elsewhere(backend: &mut FailingBackend, thread: ThreadKey) {
    let draft = ThreadDraft {
        text: "refused text".to_owned(),
        ..ThreadDraft::default()
    };
    backend.save_thread_draft(thread, Some(draft));
}

#[test]
fn a_topic_left_before_the_refusal_shows_the_text_again() {
    let (mut backend, _, _) = backend();
    let forum = super::mock_ext::DEMO_FORUM_PEER_ID;
    let topics = backend.forum_topics(forum);
    let (one, two) = (topics[0].root_id, topics[1].root_id);
    let thread = ThreadKey::Topic {
        peer_id: forum,
        topic_root_id: one,
    };
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let show = |widget: &mut HistoryWidget, backend: &mut FailingBackend, section| {
        widget.active_section = Some(section);
        frame(widget, backend, &ctx, forum, Vec::new());
    };
    let list = HistorySectionKind::ForumTopics { peer_id: forum };
    show(&mut widget, &mut backend, topic_section(forum, one));
    show(&mut widget, &mut backend, list);
    refused_elsewhere(&mut backend, thread);

    // Another topic does not touch it.
    show(&mut widget, &mut backend, topic_section(forum, two));
    assert_eq!(widget.compose.text, "");
    assert_eq!(
        thread_text(&backend, thread).as_deref(),
        Some("refused text")
    );
    show(&mut widget, &mut backend, topic_section(forum, one));
    assert_eq!(widget.compose.text, "refused text");

    // Typed and not stored yet when the topic closes.
    widget.compose.text = "changed".to_owned();
    show(&mut widget, &mut backend, list);
    assert_eq!(thread_text(&backend, thread).as_deref(), Some("changed"));
}

#[test]
fn comments_left_before_the_refusal_show_the_text_again() {
    let (mut backend, _, _) = backend();
    let channel = super::mock_ext::DEMO_CHANNEL_PEER_ID;
    let root = MsgId(1);
    let section = HistorySectionKind::Replies {
        peer_id: channel,
        root_msg_id: root,
    };
    let thread = ThreadKey::Replies {
        peer_id: channel,
        root_msg_id: root,
    };
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    widget.active_section = Some(section);
    frame(&mut widget, &mut backend, &ctx, channel, Vec::new());
    widget.active_section = None;
    frame(&mut widget, &mut backend, &ctx, channel, Vec::new());
    refused_elsewhere(&mut backend, thread);
    widget.active_section = Some(HistorySectionKind::Replies {
        peer_id: channel,
        root_msg_id: MsgId(2),
    });
    frame(&mut widget, &mut backend, &ctx, channel, Vec::new());
    assert_eq!(
        thread_text(&backend, thread).as_deref(),
        Some("refused text")
    );
    widget.active_section = Some(section);
    frame(&mut widget, &mut backend, &ctx, channel, Vec::new());
    assert_eq!(widget.compose.text, "refused text");
}

/// Writes a new Article into the editor and closes it or sends it.
fn write_article(
    widget: &mut HistoryWidget,
    backend: &mut FailingBackend,
    peer: PeerId,
    text: &str,
    send: bool,
) {
    widget.open_article(peer, backend);
    let editor = widget.rich_editor.as_mut().expect("editor");
    let _ = editor.state_mut().insert_text(text);
    let action = if send {
        editor.submit(1.0).expect("an Article to send")
    } else {
        RichEditorAction::Cancel
    };
    widget.finish_rich_editor(action, peer, backend, PeerKind::User, 1.0);
    assert!(widget.rich_editor().is_none());
}

fn article_draft(backend: &FailingBackend, peer: PeerId) -> Option<String> {
    backend.load_article_draft(peer).map(|d| d.summary_text())
}

/// Article one was refused while Article two is the draft of the chat; one is open again.
fn refused_article_and_a_newer_draft() -> (HistoryWidget, FailingBackend, PeerId) {
    let (mut backend, peer, _) = backend();
    backend.articles_in_background = true;
    let mut widget = HistoryWidget::new();
    write_article(&mut widget, &mut backend, peer, "article one", true);
    write_article(&mut widget, &mut backend, peer, "article two", false);
    let error = Some(rpc(400, "CHAT_WRITE_FORBIDDEN"));
    backend.finished.push(finished(peer, local(1), error));
    widget.settle_submits(&mut backend, 3.0);
    let editor = widget.rich_editor().expect("open again");
    assert_eq!(editor.state().to_markdown().trim(), "article one");
    assert_eq!(
        article_draft(&backend, peer).as_deref(),
        Some("article two")
    );
    (widget, backend, peer)
}

#[test]
fn a_refused_article_does_not_replace_a_newer_draft() {
    let (mut widget, mut backend, peer) = refused_article_and_a_newer_draft();
    let ctx = egui::Context::default();
    let editor = widget.rich_editor.as_mut().expect("editor");
    let _ = editor.state_mut().insert_text(" again");
    widget.autosave_article(&mut backend, &ctx, 100.0);
    widget.autosave_article(&mut backend, &ctx, 200.0);
    widget.save_open_draft(&mut backend);
    assert_eq!(
        article_draft(&backend, peer).as_deref(),
        Some("article two")
    );

    // Closing the editor keeps both.
    widget.finish_rich_editor(
        RichEditorAction::Cancel,
        peer,
        &mut backend,
        PeerKind::User,
        201.0,
    );
    assert_eq!(
        article_draft(&backend, peer).as_deref(),
        Some("article one again\narticle two")
    );
}

#[test]
fn a_refused_article_sent_again_leaves_the_newer_draft() {
    let (mut widget, mut backend, peer) = refused_article_and_a_newer_draft();
    let editor = widget.rich_editor.as_mut().expect("editor");
    let submit = editor.submit(4.0).expect("an Article to send");
    widget.finish_rich_editor(submit, peer, &mut backend, PeerKind::User, 4.0);
    assert!(backend.sent_beside_draft);
    assert_eq!(
        article_draft(&backend, peer).as_deref(),
        Some("article two")
    );
}

#[test]
fn quitting_with_a_refused_article_keeps_the_newer_draft_too() {
    let (mut widget, mut backend, peer) = refused_article_and_a_newer_draft();
    widget.save_unsent(&mut backend);
    assert_eq!(
        article_draft(&backend, peer).as_deref(),
        Some("article one\narticle two")
    );
}

/// An edit of message 7 of the chat on its way to the server, as `finish_rich_editor` notes it.
fn submitted_edit(peer: PeerId, text: &str) -> SubmittedArticle {
    let mut editor = RichEditorWindow::new_compose(peer);
    let _ = editor.state_mut().insert_text(text);
    SubmittedArticle {
        peer_id: peer,
        msg_id: MsgId(7),
        is_edit: true,
        reply_to: None,
        editor,
        refused: None,
    }
}

fn edit_answer(peer: PeerId, error: Option<&str>) -> FinishedSubmit {
    FinishedSubmit {
        kind: SubmitKind::Article,
        ..finished(peer, MsgId(7), error.map(|name| rpc(400, name)))
    }
}

#[test]
fn the_answer_to_an_article_edit_belongs_to_the_oldest_one() {
    let (mut backend, peer, _) = backend();
    let mut widget = HistoryWidget::new();
    widget.submitted_articles = vec![
        submitted_edit(peer, "version two"),
        submitted_edit(peer, "version three"),
    ];
    backend.finished.push(edit_answer(peer, None));
    widget.settle_submits(&mut backend, 1.0);
    backend
        .finished
        .push(edit_answer(peer, Some("CHAT_WRITE_FORBIDDEN")));
    widget.settle_submits(&mut backend, 2.0);
    let editor = widget.rich_editor().expect("the refused version");
    assert_eq!(editor.state().to_markdown().trim(), "version three");
}

#[test]
fn a_refused_article_edit_does_not_open_while_a_later_one_is_under_way() {
    let (mut backend, peer, _) = backend();
    let mut widget = HistoryWidget::new();
    widget.submitted_articles = vec![
        submitted_edit(peer, "version two"),
        submitted_edit(peer, "version three"),
    ];
    backend
        .finished
        .push(edit_answer(peer, Some("CHAT_WRITE_FORBIDDEN")));
    widget.settle_submits(&mut backend, 1.0);
    assert!(widget.rich_editor().is_none());
    backend.finished.push(edit_answer(peer, None));
    widget.settle_submits(&mut backend, 2.0);
    assert!(widget.rich_editor().is_none());
    assert!(widget.submitted_articles.is_empty());
}

#[test]
fn a_refused_scheduled_text_stays_with_its_chat() {
    let (mut backend, one, _) = backend();
    let two = PeerId::from_user(1002);
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let show = |widget: &mut HistoryWidget, backend: &mut FailingBackend, peer_id| {
        widget.active_section = Some(HistorySectionKind::Scheduled {
            peer_id,
            topic_root_id: None,
        });
        frame(widget, backend, &ctx, peer_id, Vec::new());
    };
    backend.refused.push(refused("only for one"));
    show(&mut widget, &mut backend, one);
    assert_eq!(widget.compose.text, "only for one");
    assert!(backend.refused.is_empty());
    show(&mut widget, &mut backend, two);
    assert_eq!(widget.compose.text, "");
    widget.compose.text = "for two".to_owned();
    show(&mut widget, &mut backend, one);
    assert_eq!(widget.compose.text, "only for one");
    show(&mut widget, &mut backend, two);
    assert_eq!(widget.compose.text, "for two");
}

#[test]
fn notes_in_saved_messages_stay_with_their_chat() {
    let (mut backend, _, _) = backend();
    let (own, _) = backend.self_peer();
    let sublist = PeerId::from_user;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let show = |widget: &mut HistoryWidget, backend: &mut FailingBackend, sublist_peer_id| {
        widget.active_section = Some(HistorySectionKind::SavedSublistHistory {
            peer_id: own,
            sublist_peer_id,
        });
        frame(widget, backend, &ctx, own, Vec::new());
    };
    backend.refused.push(refused("a note about one"));
    show(&mut widget, &mut backend, sublist(1001));
    assert_eq!(widget.compose.text, "a note about one");
    show(&mut widget, &mut backend, sublist(1002));
    assert_eq!(widget.compose.text, "");
    show(&mut widget, &mut backend, sublist(1001));
    assert_eq!(widget.compose.text, "a note about one");
}

#[test]
fn failures_and_doubts_are_told_in_plain_words() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    backend.doubtful = Some(ThreadKey::Main(peer));
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert_eq!(
        widget.active_toast(),
        Some(tg_app_core::user_error::DRAFT_MAY_BE_SENT)
    );
    backend.failures.push(BackgroundFailure::Delete {
        scheduled: false,
        count: 1,
        error: "the connection was closed".to_owned(),
    });
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert_eq!(
        widget.active_toast(),
        Some("The message was not deleted. It is back in the chat."),
        "the doubt is told once"
    );
}

/// What the server says later about something other than an edit.
fn answered(peer_id: PeerId, msg_id: MsgId, kind: SubmitKind, error: bool) -> FinishedSubmit {
    FinishedSubmit {
        kind,
        ..finished(
            peer_id,
            msg_id,
            error.then(|| rpc(400, "CHAT_WRITE_FORBIDDEN")),
        )
    }
}

/// The first messages of the open chat that can be forwarded.
fn originals(widget: &HistoryWidget) -> Vec<MsgId> {
    let messages = widget.inner.messages().iter();
    let usual = messages.filter(|m| !m.is_service() && !m.id.is_local());
    usual.map(|m| m.id).take(2).collect()
}

/// A chat where the user pressed Enter on messages in the forward bar.
fn forwarding() -> (HistoryWidget, FailingBackend, egui::Context, PeerId) {
    let (mut backend, peer, _) = backend();
    backend.sends_in_background = true;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let ids = originals(&widget);
    assert!(!ids.is_empty());
    widget
        .compose
        .start_forward(peer, ids, "2 messages".to_owned());
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert!(matches!(widget.compose.mode, ComposeMode::Normal));
    assert!(
        widget
            .find_loaded_message(local(1))
            .is_some_and(|m| m.is_sending)
    );
    assert_eq!(widget.active_toast(), None, "nothing is forwarded yet");
    (widget, backend, ctx, peer)
}

#[test]
fn a_forward_is_called_done_when_the_server_took_it() {
    let (mut widget, mut backend, ctx, peer) = forwarding();
    let done = answered(peer, local(1), SubmitKind::Forward, false);
    backend.finished.push(done);
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert_eq!(widget.active_toast(), Some("Messages forwarded"));
    assert!(widget.submitted_messages.is_empty());
}

#[test]
fn a_refused_forward_goes_back_into_the_bar_when_the_field_is_free() {
    let (mut widget, mut backend, ctx, peer) = forwarding();
    let originals: Vec<MsgId> = originals(&widget);
    widget.compose.text = "the next thought".to_owned();
    let refused = answered(peer, local(1), SubmitKind::Forward, true);
    backend.finished.push(refused);
    for index in [1, 2] {
        let update = HistoryLiveUpdate::LocalMessageNotSent(local(index));
        backend.updates.push(update);
    }
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    assert!(widget.active_toast().is_some() || !widget.take_user_errors().is_empty());
    assert_eq!(widget.compose.text, "the next thought");
    let failed = widget.find_loaded_message(local(1)).expect("kept");
    assert!(failed.extra.send_failed, "marked as not sent");

    widget.compose.text.clear();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let ComposeMode::Forward { msg_ids, .. } = &widget.compose.mode else {
        panic!("no forward bar: {:?}", widget.compose.mode);
    };
    assert_eq!(*msg_ids, originals);
    assert!(widget.compose.text.is_empty(), "it is no text of the user");
    assert!(widget.find_loaded_message(local(1)).is_none());
}

#[test]
fn a_refused_poll_opens_its_box_again() {
    let (mut backend, peer, info) = backend();
    backend.sends_in_background = true;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let mut poll = super::compose_boxes::CreatePollBoxState::new();
    poll.question = "Tea or coffee?".to_owned();
    poll.options = vec!["Tea".to_owned(), "Coffee".to_owned()];
    let request = poll.build_request().expect("a poll");
    let sent = backend.send_poll(peer, None, request).expect("pending");
    let content = super::submitted::SubmittedContent::Poll(Box::new(poll));
    assert!(widget.remember_submitted(SendPlace::chat(peer), std::slice::from_ref(&sent), content));
    widget.inner.append_message(sent, info.summary.kind);

    let refused = answered(peer, local(0), SubmitKind::Poll, true);
    backend.finished.push(refused);
    widget.settle_submits(&mut backend, 1.0);
    let open = widget.poll_box.as_ref().expect("the box with the poll");
    assert_eq!(open.question, "Tea or coffee?");
    assert_eq!(open.options, ["Tea", "Coffee"]);
    assert!(widget.find_loaded_message(local(0)).is_none());
}

#[test]
fn the_caption_box_stays_open_until_the_server_has_the_caption() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let message = widget.inner.messages()[0].clone();
    widget.open_edit_caption_box(peer, &message);
    let open = widget.edit_caption_box.as_mut().expect("box");
    open.caption = "a long caption".to_owned();
    open.saving = true;
    let refused = answered(peer, message.id, SubmitKind::Caption, true);
    backend.finished.push(refused);
    widget.settle_submits(&mut backend, 1.0);
    let open = widget.edit_caption_box.as_mut().expect("still open");
    assert_eq!(
        (open.caption.as_str(), open.saving),
        ("a long caption", false)
    );

    open.saving = true;
    let saved = answered(peer, message.id, SubmitKind::Caption, false);
    backend.finished.push(saved);
    widget.settle_submits(&mut backend, 2.0);
    assert!(widget.edit_caption_box.is_none());
    assert_eq!(widget.active_toast(), Some("Caption updated"));
}

#[test]
fn send_now_and_a_new_time_report_the_servers_answer() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let cases = [
        (SubmitKind::SendNow, "Scheduled message sent immediately"),
        (SubmitKind::Reschedule, "Message rescheduled"),
    ];
    for (kind, done) in cases {
        backend.finished.push(answered(peer, MsgId(9), kind, false));
        widget.settle_submits(&mut backend, 1.0);
        assert_eq!(widget.active_toast(), Some(done));
        let error = FinishedSubmit {
            error: Some(rpc(400, "SCHEDULE_TOO_MUCH")),
            ..answered(peer, MsgId(9), kind, true)
        };
        backend.finished.push(error);
        widget.settle_submits(&mut backend, 2.0);
        let toast = widget.active_toast().unwrap_or_default().to_owned();
        assert_ne!(toast, done);
        assert!(!toast.contains("RPC error"), "{toast}");
    }
}

#[test]
fn a_caption_box_opened_again_waits_for_its_own_answer() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let message = widget.inner.messages()[0].clone();
    // Saved, closed, opened again and saved once more before the first answer.
    widget.open_edit_caption_box(peer, &message);
    widget.edit_caption_box.as_mut().expect("box").saving = true;
    widget.submitted_captions = vec![(peer, message.id); 2];

    let saved = answered(peer, message.id, SubmitKind::Caption, false);
    backend.finished.push(saved.clone());
    widget.settle_submits(&mut backend, 1.0);
    let open = widget.edit_caption_box.as_ref().expect("still open");
    assert!(open.saving, "its caption has no answer yet");
    assert_eq!(widget.active_toast(), None);

    backend.finished.push(saved);
    widget.settle_submits(&mut backend, 2.0);
    assert!(widget.edit_caption_box.is_none());
    assert_eq!(widget.active_toast(), Some("Caption updated"));
}

#[test]
fn a_forward_kept_over_a_restart_is_in_the_bar_of_its_chat() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let kept = ForwardDraft {
        from_peer: peer,
        msg_ids: vec![MsgId(1), MsgId(2)],
        options: ForwardOptions {
            drop_author: true,
            drop_media_captions: false,
        },
    };
    backend.forward_bars.insert(peer, kept.clone());
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let ComposeMode::Forward {
        msg_ids, options, ..
    } = &widget.compose.mode
    else {
        panic!("no forward bar: {:?}", widget.compose.mode);
    };
    assert_eq!((msg_ids, options), (&kept.msg_ids, &kept.options));
    assert!(backend.forward_bars.is_empty());

    // Not sent before the next exit either: it is kept again.
    widget.save_unsent(&mut backend);
    assert_eq!(backend.forward_bars.get(&peer), Some(&kept));
}

/// Messages of a supergroup and of the basic group it was go out in two requests. The server took
/// one and refused the other: only the refused ones are offered again, or the others would be
/// there twice.
#[test]
fn of_a_forward_from_both_parts_only_the_refused_one_comes_back() {
    let (mut backend, peer, _) = backend();
    backend.sends_in_background = true;
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let own = originals(&widget)[0];
    let old = MsgId(own.0).to_old_part().expect("a server id");
    let mut before = widget.find_loaded_message(own).expect("loaded").clone();
    before.id = old;
    backend.inner.push_message(peer, before);
    widget
        .compose
        .start_forward(peer, vec![old, own], "2 messages".to_owned());
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    frame(&mut widget, &mut backend, &ctx, peer, enter());

    let refused = answered(peer, local(1), SubmitKind::Forward, true);
    let taken = answered(peer, local(2), SubmitKind::Forward, false);
    backend.finished.extend([refused, taken]);
    let not_sent = HistoryLiveUpdate::LocalMessageNotSent(local(1));
    backend.updates.push(not_sent);
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let ComposeMode::Forward { msg_ids, .. } = &widget.compose.mode else {
        panic!("no forward bar: {:?}", widget.compose.mode);
    };
    assert_eq!(*msg_ids, [old]);
    assert!(widget.submitted_messages.is_empty());
}

/// "Do Not Preview" counts for the text under a forward, too (`HistoryWidget::sendTextWithTags`).
#[test]
fn a_text_under_a_forward_goes_without_the_preview_that_was_removed() {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    let ids = originals(&widget);
    widget
        .compose
        .start_forward(peer, ids, "2 messages".to_owned());
    widget.compose.text = "https://example.org/hut".to_owned();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    widget.compose.link_preview.remove();
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    let sent = backend.requests.last().expect("the text");
    assert_eq!(sent.text.text, "https://example.org/hut");
    assert!(sent.no_webpage);
}

/// A message the server refused returns to the field without the preview that was removed.
#[test]
fn a_refused_message_comes_back_without_its_removed_preview() {
    let (mut backend, peer, _) = backend();
    backend.refuse_send = Some(1);
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    widget.compose.text = "https://example.org/hut".to_owned();
    frame(&mut widget, &mut backend, &ctx, peer, Vec::new());
    widget.compose.link_preview.remove();
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert!(backend.requests[0].no_webpage);
    assert_eq!(widget.compose.text, "https://example.org/hut", "it is back");
    frame(&mut widget, &mut backend, &ctx, peer, enter());
    assert!(backend.requests[1].no_webpage, "and so is the next try");
}
