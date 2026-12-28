//! Clicks on tags: `#tag@channel` is searched in that channel, a tag outside a chat in all chats
//! (`SearchByHashtag`, `MainWidget::searchMessages`).

use super::*;
use crate::mock_session::{MockSession, session_peers};

fn window() -> WindowController {
    let mut ctrl = WindowController::with_session(
        MockSession::new(true),
        ShellSettings::default(),
        std::env::temp_dir().join("rustgram_tags_test.json"),
    );
    ctrl.session_mut().expect("signed in").update_layout(1280);
    let me = session_peers::USER_MIRA;
    let session = ctrl.session_mut().expect("signed in");
    session.show_peer_history(me, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    ctrl
}

fn searched_in_all(ctrl: &mut WindowController) -> Option<String> {
    let dialogs = ctrl.main_widget.dialogs_mut();
    dialogs
        .search_active
        .then(|| dialogs.search_query.trim().to_owned())
}

#[test]
fn a_tag_with_a_channel_opens_that_channel() {
    let ctx = egui::Context::default();
    let mut ctrl = window();
    let tag = "#build@rustgram_log".to_owned();
    ctrl.handle_main_widget_action(MainWidgetAction::SearchTag(tag), &ctx);
    assert!(ctrl.wait_link_answers(Duration::from_secs(5)));
    assert_eq!(ctrl.chat_on_screen(), session_peers::CHANNEL_DEV_LOG);
    assert_eq!(searched_in_all(&mut ctrl), None);

    // Nobody has that name: the chat stays.
    let mut ctrl = window();
    let tag = "#build@nobody_has_this".to_owned();
    ctrl.handle_main_widget_action(MainWidgetAction::SearchTag(tag), &ctx);
    assert!(ctrl.wait_link_answers(Duration::from_secs(5)));
    assert_eq!(ctrl.chat_on_screen(), session_peers::USER_MIRA);
}

#[test]
fn a_tag_outside_a_chat_is_searched_in_all_chats() {
    let mut ctrl = window();
    ctrl.open_link(&EntityLink::Hashtag("#build".to_owned()).target());
    assert_eq!(searched_in_all(&mut ctrl).as_deref(), Some("#build"));
    assert_eq!(ctrl.chat_on_screen(), session_peers::USER_MIRA);

    // The address of a text link is never one of our own.
    let mut ctrl = window();
    ctrl.open_hidden_link("tg-entity:hashtag/#build");
    assert_eq!(searched_in_all(&mut ctrl), None);
}

#[test]
fn a_tag_under_a_picture_is_searched_in_its_group() {
    let mut ctrl = window();
    ctrl.search_tag("#build".to_owned(), Some(session_peers::GROUP_CORE));
    assert_eq!(ctrl.chat_on_screen(), session_peers::GROUP_CORE);
    let mut ctrl = window();
    ctrl.search_tag("#build".to_owned(), Some(session_peers::USER_THEO));
    assert_eq!(ctrl.chat_on_screen(), session_peers::USER_MIRA);
    assert_eq!(searched_in_all(&mut ctrl).as_deref(), Some("#build"));
}
