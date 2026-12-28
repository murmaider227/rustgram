//! Restricted messages and peers show the server's reason (`computeUnavailableReason`).

use tg_data::*;

const REASON: &str = "This message couldn't be displayed.";

fn peer() -> PeerId {
    PeerId::from_channel(ChannelId(300))
}

fn id(msg: i64) -> FullMsgId {
    FullMsgId::new(peer(), MsgId(msg))
}

fn reason(code: &str, text: &str) -> UnavailableReason {
    UnavailableReason {
        platform: "all".to_owned(),
        reason: code.to_owned(),
        text: text.to_owned(),
    }
}

fn photo(msg: i64, reasons: Vec<UnavailableReason>) -> Message {
    let mut m = Message::new_text(peer(), MsgId(msg), None, 1_800_000_000, Default::default());
    m.content = MessageContent::Regular {
        text: TextWithEntities::plain("secret caption"),
        media: MessageMedia::Photo(Box::new(PhotoData {
            id: PhotoId(900 + msg as u64),
            ..PhotoData::default()
        })),
    };
    m.flags.insert(MessageFlags::CAN_BE_SUMMARIZED);
    m.set_restrictions(reasons);
    m
}

fn text(session: &Session, msg: i64) -> String {
    let message = session.message(id(msg)).expect("loaded");
    message.text().expect("text").text.clone()
}

fn session(messages: Vec<Message>) -> Session {
    let mut session = Session::new(UserId(1));
    session.upsert_channel(Channel::new(ChannelId(300)), PeerUpdateFlags::NAME);
    for message in messages {
        session.insert_message(message);
    }
    session
}

#[test]
fn the_reason_replaces_text_and_media_everywhere() {
    let s = session(vec![
        photo(5, vec![reason("terms", REASON)]),
        photo(6, vec![]),
    ]);
    let hidden = s.message(id(5)).expect("loaded");
    assert!(hidden.is_restricted());
    assert_eq!(text(&s, 5), REASON);
    assert!(matches!(hidden.media(), Some(MessageMedia::Empty)));
    assert!(!hidden.flags.contains(MessageFlags::CAN_BE_SUMMARIZED));
    let italic = &hidden.text().expect("text").entities;
    assert!(matches!(
        italic[..],
        [TextEntity {
            offset: 0,
            kind: EntityKind::Italic,
            ..
        }]
    ));
    assert!(
        s.messages_with_media(905).is_empty(),
        "the viewer cannot find the photo by its id"
    );

    assert!(!s.message(id(6)).expect("loaded").is_restricted());
    assert_eq!(text(&s, 6), "secret caption");
}

#[test]
fn ignored_reasons_show_the_message_again() {
    let mut s = session(vec![photo(5, vec![reason("terms", REASON)])]);
    assert!(s.set_ignored_restriction_reasons(vec!["terms".to_owned()]));
    assert_eq!(text(&s, 5), "secret caption");
    assert_eq!(s.messages_with_media(905), vec![id(5)]);
    let shown = s.message(id(5)).expect("loaded");
    assert!(shown.flags.contains(MessageFlags::CAN_BE_SUMMARIZED));

    // One that arrives later is shown at once, and the content hides again without the entry.
    s.insert_message(photo(7, vec![reason("terms", REASON)]));
    assert_eq!(text(&s, 7), "secret caption");
    assert!(!s.set_ignored_restriction_reasons(vec!["terms".to_owned()]));
    assert!(s.set_ignored_restriction_reasons(Vec::new()));
    assert_eq!(text(&s, 5), REASON);
    assert_eq!(text(&s, 7), REASON);
}

#[test]
fn the_first_reason_that_is_not_ignored_applies() {
    let reasons = vec![reason("terms", "First"), reason("porn", "Second")];
    let mut s = session(vec![photo(5, reasons)]);
    assert_eq!(text(&s, 5), "First");
    s.set_ignored_restriction_reasons(vec!["terms".to_owned()]);
    assert_eq!(text(&s, 5), "Second");
}

#[test]
fn a_sensitive_mark_alone_hides_nothing() {
    let s = session(vec![photo(5, vec![reason("sensitive", "")])]);
    let message = s.message(id(5)).expect("loaded");
    assert!(!message.is_restricted());
    assert!(message.flags.contains(MessageFlags::SENSITIVE_CONTENT));
    assert_eq!(text(&s, 5), "secret caption");
}

#[test]
fn an_edit_that_lifts_the_restriction_shows_the_message() {
    let mut s = session(vec![photo(5, vec![reason("terms", REASON)])]);
    assert!(s.edit_message(photo(5, vec![])));
    assert_eq!(text(&s, 5), "secret caption");
}

#[test]
fn a_restricted_channel_gives_its_reason() {
    let mut s = session(vec![]);
    assert_eq!(s.peer_unavailable_reason(peer()), None);
    let mut channel = Channel::new(ChannelId(300));
    channel
        .common
        .set_unavailable_reasons(vec![reason("sensitive", ""), reason("terms", "Not here.")]);
    s.upsert_channel(channel, PeerUpdateFlags::NAME);
    assert_eq!(s.peer_unavailable_reason(peer()), Some("Not here."));
    s.set_ignored_restriction_reasons(vec!["terms".to_owned()]);
    assert_eq!(s.peer_unavailable_reason(peer()), None);
}

#[test]
fn the_messages_of_a_restricted_chat_say_why_wherever_they_are_listed() {
    let mut s = session(vec![photo(5, vec![])]);
    assert_eq!(text(&s, 5), "secret caption");
    let channel = |reasons| {
        let mut channel = Channel::new(ChannelId(300));
        channel.common.set_unavailable_reasons(reasons);
        channel
    };
    s.upsert_channel(
        channel(vec![reason("terms", "Not here.")]),
        PeerUpdateFlags::NAME,
    );
    assert_eq!(text(&s, 5), "Not here.");
    assert!(
        s.message(id(5))
            .expect("loaded")
            .media()
            .is_some_and(|m| { matches!(m, tg_data::MessageMedia::Empty) })
    );
    // One that comes later, too.
    s.insert_message(photo(6, vec![]));
    assert_eq!(text(&s, 6), "Not here.");
    // The store allows it again.
    s.upsert_channel(channel(vec![]), PeerUpdateFlags::NAME);
    assert_eq!(text(&s, 5), "secret caption");
    assert_eq!(text(&s, 6), "secret caption");
}

#[test]
fn media_for_adults_is_asked_about_until_the_account_wants_to_see_it() {
    let mut s = session(vec![
        photo(5, vec![reason("sensitive", "")]),
        photo(6, vec![]),
    ]);
    let asks = |s: &Session, n| s.is_media_sensitive(s.message(id(n)).expect("loaded"));
    assert!(asks(&s, 5) && !asks(&s, 6));
    // The mark of the channel is on all of its media.
    let mut channel = Channel::new(ChannelId(300));
    let marks = vec![reason("sensitive", "")];
    channel.common.set_unavailable_reasons(marks);
    s.upsert_channel(channel, PeerUpdateFlags::NAME);
    assert!(asks(&s, 6));
    s.set_ignored_restriction_reasons(vec!["sensitive".to_owned()]);
    assert!(!asks(&s, 5) && !asks(&s, 6));
}
