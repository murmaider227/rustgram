//! A link preview comes later than its messages (`Session::webpageApplyFields`): every message
//! with it gets it, and one that never comes is asked for once and given up.

use tg_data::*;

const NOW: TimeId = 1_700_000_000;
const PAGE: WebPageId = WebPageId(555);

fn chat(id: u64) -> PeerId {
    PeerId::from_user(UserId(id))
}

fn pending(till: TimeId) -> WebPageData {
    WebPageData {
        id: PAGE,
        url: "https://example.org/post".to_owned(),
        kind: WebPageData::KIND_PENDING.to_owned(),
        pending_till: till,
        ..WebPageData::default()
    }
}

fn ready(title: &str) -> WebPageData {
    WebPageData {
        id: PAGE,
        url: "https://example.org/post".to_owned(),
        kind: "article".to_owned(),
        title: Some(title.to_owned()),
        flags: MediaWebPageFlags::HAS_LARGE_MEDIA,
        ..WebPageData::default()
    }
}

fn message(peer: PeerId, id: i64, page: WebPageData) -> Message {
    let text = TextWithEntities::plain("https://example.org/post");
    let mut message = Message::new_text(peer, MsgId(id), Some(peer), NOW, text);
    if let MessageContent::Regular { media, .. } = &mut message.content {
        *media = MessageMedia::WebPage(Box::new(page));
    }
    message
}

fn title(session: &Session, peer: PeerId, id: i64) -> Option<String> {
    let message = session.message(FullMsgId::new(peer, MsgId(id)));
    message?.web_page()?.title.clone()
}

#[test]
fn a_page_that_comes_later_is_in_every_message_with_it() {
    let mut session = Session::new(UserId(1));
    let small = WebPageData {
        flags: MediaWebPageFlags::FORCE_SMALL_MEDIA,
        ..pending(NOW + 60)
    };
    session.insert_message(message(chat(2), 10, small));
    session.insert_message(message(chat(3), 11, pending(NOW + 60)));
    session
        .scheduled_messages_mut()
        .upsert_server_message(chat(2), message(chat(2), 7, pending(NOW + 60)));
    let mut changes = session.subscribe();

    assert!(session.apply_web_page(&ready("Post")));
    assert_eq!(title(&session, chat(2), 10).as_deref(), Some("Post"));
    assert_eq!(title(&session, chat(3), 11).as_deref(), Some("Post"));
    let scheduled = &session.scheduled_messages().list(chat(2))[0];
    let scheduled = scheduled.web_page().expect("page");
    assert_eq!(scheduled.title.as_deref(), Some("Post"));
    // How the sender wants it shown is of the message, not of the page.
    let message = session.message(FullMsgId::new(chat(2), MsgId(10)));
    let flags = message.and_then(Message::web_page).expect("page").flags;
    assert_eq!(
        flags,
        MediaWebPageFlags::FORCE_SMALL_MEDIA | MediaWebPageFlags::HAS_LARGE_MEDIA
    );

    let (mut edited, mut pages) = (Vec::new(), 0);
    while let Ok(change) = changes.try_recv() {
        match change {
            ChangeEvent::MessageUpdated { id, flags } => {
                assert!(flags.contains(MessageUpdateFlags::EDITED));
                edited.push(id.msg.0);
            }
            ChangeEvent::WebPageUpdated { page_id } => {
                assert_eq!(page_id, PAGE);
                pages += 1;
            }
            _ => {}
        }
    }
    edited.sort_unstable();
    assert_eq!((edited, pages), (vec![10, 11], 1));
    assert!(!session.apply_web_page(&ready("Post")), "nothing new");
    assert!(changes.try_recv().is_err());
}

#[test]
fn a_page_that_overtakes_its_message_is_not_lost() {
    let mut session = Session::new(UserId(1));
    session.apply_web_page(&ready("Post"));
    session.insert_message(message(chat(2), 10, pending(NOW + 60)));
    assert_eq!(title(&session, chat(2), 10).as_deref(), Some("Post"));
    assert!(!session.apply_web_page(&pending(NOW + 90)), "it is here");
    assert_eq!(title(&session, chat(2), 10).as_deref(), Some("Post"));
}

#[test]
fn a_message_that_brings_the_page_gives_it_to_the_others() {
    let mut session = Session::new(UserId(1));
    session.insert_message(message(chat(2), 10, pending(NOW + 60)));
    session.insert_message(message(chat(3), 11, ready("Post")));
    assert_eq!(title(&session, chat(2), 10).as_deref(), Some("Post"));
    assert_eq!(session.next_due_web_page(), None, "nothing waits");

    // An edited message shows another page: the old one is not its page any more.
    let other = WebPageData {
        id: WebPageId(556),
        ..ready("Other")
    };
    session.edit_message(message(chat(2), 10, other));
    session.apply_web_page(&ready("Post, second part"));
    assert_eq!(title(&session, chat(2), 10).as_deref(), Some("Other"));
    assert_eq!(
        title(&session, chat(3), 11).as_deref(),
        Some("Post, second part")
    );
}

#[test]
fn a_page_that_does_not_come_is_asked_for_once_and_given_up() {
    let mut session = Session::new(UserId(1));
    // The page above the message field alone has no message to ask for.
    session.apply_web_page(&pending(NOW + 60));
    assert_eq!(session.next_due_web_page(), None);
    session.insert_message(message(chat(2), 10, pending(NOW + 60)));
    session.insert_message(message(chat(3), 11, pending(NOW + 60)));
    assert_eq!(session.next_due_web_page(), Some(NOW + 60));
    assert!(session.take_due_web_pages(NOW + 59).is_empty());
    let due = session.take_due_web_pages(NOW + 60);
    assert_eq!(due.len(), 1, "one message is enough");
    assert_eq!(due[0].0, PAGE);
    assert!(session.take_due_web_pages(NOW + 61).is_empty(), "once");

    // No connection: again later.
    session.web_pages_answered(&[PAGE], false, NOW + 61);
    assert_eq!(session.next_due_web_page(), Some(NOW + 121));
    assert_eq!(session.take_due_web_pages(NOW + 121).len(), 1);
    session.web_pages_answered(&[PAGE], true, NOW + 122);
    assert_eq!(session.next_due_web_page(), None);
    assert!(session.web_page(PAGE).is_some_and(WebPageData::is_failed));
    assert!(!session.apply_web_page(&pending(NOW + 300)), "no more");

    // The server was only slow.
    assert!(session.apply_web_page(&ready("Post")));
    assert_eq!(title(&session, chat(3), 11).as_deref(), Some("Post"));
}

#[test]
fn an_empty_page_ends_the_waiting() {
    let mut session = Session::new(UserId(1));
    session.insert_message(message(chat(2), 10, pending(NOW + 60)));
    assert!(session.give_up_web_page(PAGE));
    assert!(!session.give_up_web_page(PAGE));
    assert_eq!(session.next_due_web_page(), None);
}
