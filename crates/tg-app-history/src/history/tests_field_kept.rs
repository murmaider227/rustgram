//! Text typed before an edit, and text of a refused message, stay with the user
//! (`HistoryWidget::cancelEdit`, `ApiWrap::sendMessageFail`).

use super::HistoryWidget;
use super::compose::{ComposeControls, ComposeMode};
use super::mock::MockHistoryStore;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_text::TextWithEntities;

fn typed(text: &str) -> ComposeControls {
    let mut compose = ComposeControls::new();
    compose.text = text.to_owned();
    compose
}

#[test]
fn text_typed_before_an_edit_comes_back_when_the_edit_is_cancelled() {
    let mut compose = typed("half a thought");
    compose.start_edit(MsgId(5), "old message".to_owned(), "old message".to_owned());
    assert_eq!(compose.text, "old message");
    compose.cancel_mode();
    assert_eq!(compose.text, "half a thought");
    assert!(matches!(compose.mode, ComposeMode::Normal));
}

#[test]
fn the_draft_during_an_edit_is_the_text_under_it() {
    let mut compose = typed("half a thought");
    compose.start_edit(MsgId(5), "old message".to_owned(), "old message".to_owned());
    let draft = compose.current_rich_draft().expect("the waiting draft");
    assert_eq!(draft.text.text, "half a thought");

    let mut empty = typed("");
    empty.start_edit(MsgId(5), "old message".to_owned(), "old message".to_owned());
    assert_eq!(empty.current_rich_draft(), None);
}

#[test]
fn moving_from_one_edit_to_another_keeps_the_first_text() {
    let mut compose = typed("half a thought");
    compose.start_edit(MsgId(5), "one".to_owned(), "one".to_owned());
    compose.start_edit(MsgId(6), "two".to_owned(), "two".to_owned());
    compose.cancel_mode();
    assert_eq!(compose.text, "half a thought");
}

#[test]
fn a_draft_of_another_chat_drops_the_text_under_the_edit() {
    let mut compose = typed("for the first chat");
    compose.start_edit(MsgId(5), "one".to_owned(), "one".to_owned());
    compose.apply_rich_draft(None);
    compose.cancel_mode();
    assert_eq!(compose.text, "");
}

#[test]
fn a_refused_message_returns_with_its_reply_but_never_over_new_text() {
    let mut compose = typed("");
    compose.restore_refused(TextWithEntities::simple("sorry"), Some(MsgId(9)), None);
    assert_eq!(compose.text, "sorry");
    assert_eq!(compose.reply_target().0, Some(MsgId(9)));

    let mut busy = typed("new text");
    busy.restore_refused(TextWithEntities::simple("sorry"), None, None);
    assert_eq!(busy.text, "new text");
}

#[test]
fn a_comment_typed_under_a_forward_is_a_draft() {
    let mut compose = typed("look at this");
    compose.start_forward(PeerId(5), vec![MsgId(1)], "1 message".to_owned());
    let draft = compose.current_rich_draft().expect("the comment");
    assert_eq!(draft.text.text, "look at this");
}

#[test]
fn closing_the_window_saves_the_text_of_the_open_chat_once() {
    let peer = PeerId(4242);
    let stored = |backend: &MockHistoryStore| {
        backend
            .load_rich_draft(ThreadKey::Main(peer))
            .map(|d| d.text.text)
    };
    let mut backend = MockHistoryStore::new();
    let mut widget = HistoryWidget::new();
    widget.compose.text = "nothing open".to_owned();
    widget.save_open_draft(&mut backend);
    assert_eq!(stored(&backend), None);

    widget.active_peer = peer;
    widget.compose.text = "typed a moment ago".to_owned();
    widget.save_open_draft(&mut backend);
    assert_eq!(stored(&backend).as_deref(), Some("typed a moment ago"));

    backend.save_rich_draft(ThreadKey::Main(peer), None);
    widget.save_open_draft(&mut backend);
    assert_eq!(
        stored(&backend),
        None,
        "an untouched field is not saved again"
    );
}
