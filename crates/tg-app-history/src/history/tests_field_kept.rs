//! Text typed before an edit, and text of a refused message, stay with the user
//! (`HistoryWidget::cancelEdit`, `ApiWrap::sendMessageFail`).

use super::compose::{ComposeControls, ComposeMode};
use tg_app_core::stand_in::types::MsgId;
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
