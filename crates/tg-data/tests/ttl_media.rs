//! Self-destructing media: viewed on the first frame, expired on close, by the countdown or by
//! another device (`HistoryItem::applyMediaContentsRead`, `clearMediaAsExpired`).

use tg_data::*;

const NOW: i32 = 1_800_000_000;

fn peer() -> PeerId {
    PeerId::from_user(UserId(200))
}

fn id(msg: i64) -> FullMsgId {
    FullMsgId::new(peer(), MsgId(msg))
}

fn photo(msg: i64, ttl: Option<i32>, outgoing: bool) -> Message {
    let mut m = Message::new_text(
        peer(),
        MsgId(msg),
        Some(peer()),
        NOW - 60,
        Default::default(),
    );
    m.content = MessageContent::Regular {
        text: TextWithEntities::plain("caption".to_owned()),
        media: MessageMedia::Photo(Box::new(PhotoData {
            id: PhotoId(900 + msg as u64),
            ttl_seconds: ttl,
            stripped_thumb: Some(vec![1, 2, 3]),
            ..PhotoData::default()
        })),
    };
    m.flags.insert(MessageFlags::MEDIA_IS_UNREAD);
    m.flags.set(MessageFlags::OUTGOING, outgoing);
    m
}

fn session(messages: Vec<Message>) -> Session {
    let mut session = Session::new(UserId(1));
    session.upsert_user(User::new(UserId(200), false), PeerUpdateFlags::NAME);
    session.add_history_slice(
        peer(),
        messages,
        MsgRange::new(MsgId(1), SERVER_MAX_MSG_ID),
        Some(10),
    );
    session
}

fn expired(session: &Session, msg: i64, now: i32) -> bool {
    session.ttl_media_expired(session.message(id(msg)).expect("loaded"), now)
}

fn has_file(session: &Session, msg: i64) -> bool {
    matches!(
        session.message(id(msg)).and_then(Message::media),
        Some(MessageMedia::Photo(p)) if p.id != PhotoId(0) && p.stripped_thumb.is_some()
    )
}

#[test]
fn a_view_once_photo_keeps_its_file_until_it_is_closed() {
    let mut s = session(vec![photo(5, Some(i32::MAX), false)]);
    assert!(!expired(&s, 5, NOW));
    assert!(s.ttl_media_opened(id(5), NOW), "reported as viewed");
    assert!(!s.ttl_media_opened(id(5), NOW), "reported only once");
    assert!(has_file(&s, 5), "still on screen");
    assert!(expired(&s, 5, NOW), "cannot be opened a second time");

    let removed = s.expire_ttl_media(id(5)).expect("removed media");
    assert!(matches!(removed, MessageMedia::Photo(p) if p.id == PhotoId(905)));
    assert!(!has_file(&s, 5));
    let text = &s.message(id(5)).expect("the message stays").content;
    assert!(matches!(text, MessageContent::Regular { text, .. } if text.text.is_empty()));
}

#[test]
fn a_timed_photo_counts_down_from_the_first_frame() {
    let mut s = session(vec![photo(5, Some(10), false)]);
    assert!(s.ttl_media_opened(id(5), NOW));
    assert_eq!(s.ttl_media_destroy_at(id(5)), Some(NOW + 10));
    assert!(!expired(&s, 5, NOW + 9), "can be opened again meanwhile");
    assert!(s.expire_due_ttl_media(NOW + 9).is_empty());
    assert_eq!(s.expire_due_ttl_media(NOW + 10).len(), 1);
    assert!(!has_file(&s, 5));
}

#[test]
fn reading_it_on_another_device_expires_it_here() {
    let mut s = session(vec![
        photo(5, Some(i32::MAX), false),
        photo(6, Some(30), false),
        photo(7, Some(30), false),
        photo(8, None, false),
        photo(9, Some(i32::MAX), true),
    ]);
    let ids = [MsgId(5), MsgId(6), MsgId(8), MsgId(9), MsgId(77)];
    let unknown = s.apply_contents_read_elsewhere(None, &ids, Some(NOW - 10), NOW);
    assert_eq!(unknown, vec![MsgId(77)]);
    assert!(!has_file(&s, 5));
    assert_eq!(s.ttl_media_destroy_at(id(6)), Some(NOW + 20));
    assert!(has_file(&s, 6));
    assert!(has_file(&s, 8), "ordinary photos stay");
    assert!(!has_file(&s, 9), "the other side viewed what was sent");

    s.apply_contents_read_elsewhere(None, &[MsgId(7)], Some(NOW - 40), NOW);
    assert!(!has_file(&s, 7), "its time is over already");
}

#[test]
fn sent_and_viewed_media() {
    let mut viewed = photo(6, Some(30), false);
    viewed.flags.remove(MessageFlags::MEDIA_IS_UNREAD);
    let mut s = session(vec![photo(5, Some(i32::MAX), true), viewed]);
    assert!(
        !s.ttl_media_opened(id(5), NOW),
        "the sender does not use it up"
    );
    assert!(!expired(&s, 5, NOW));
    assert!(expired(&s, 6, NOW), "viewed before this session");
}

/// An answer of the server that is older than the viewing (`getDifference` of a slow server) has
/// the message as it was: unread and with its file.
#[test]
fn an_older_copy_of_the_message_does_not_bring_viewed_media_back() {
    let old = |msg, ttl| photo(msg, Some(ttl), false);
    let mut s = session(vec![old(5, i32::MAX), old(6, i32::MAX), old(7, 30)]);
    assert!(s.ttl_media_opened(id(5), NOW));
    assert!(s.expire_ttl_media(id(5)).is_some());
    assert!(s.ttl_media_opened(id(7), NOW));

    for (msg, ttl) in [(5, i32::MAX), (6, i32::MAX), (7, 30)] {
        s.insert_new_unread_message(old(msg, ttl));
    }
    assert!(expired(&s, 5, NOW) && !has_file(&s, 5), "viewed and closed");
    assert!(!s.ttl_media_opened(id(5), NOW), "not reported again");
    assert!(!expired(&s, 6, NOW) && has_file(&s, 6), "never opened");
    assert!(!expired(&s, 7, NOW + 29), "its countdown goes on");
    assert!(expired(&s, 7, NOW + 30));
}

/// An answer from before the payment does not lock a paid post again: the person would be asked
/// to pay twice (`UpdateExtendedMedia` leaves what is unlocked).
#[test]
fn a_paid_post_stays_open_when_an_old_preview_comes() {
    let peer = PeerId::from_channel(ChannelId(300));
    let id = FullMsgId::new(peer, MsgId(44));
    let locked = || ExtendedMedia::Preview {
        width: Some(640),
        height: Some(480),
        thumb: None,
        duration: None,
    };
    let open = |id| {
        let photo = PhotoData {
            id: PhotoId(id),
            ..PhotoData::default()
        };
        ExtendedMedia::Media(Box::new(MessageMedia::Photo(Box::new(photo))))
    };
    let mut post = Message::new_text(peer, id.msg, None, 1_800_000_000, Default::default());
    post.content = MessageContent::Regular {
        text: TextWithEntities::plain(""),
        media: MessageMedia::PaidMedia(Box::new(PaidMediaData {
            stars_amount: 50,
            extended_media: vec![locked(), locked()],
        })),
    };
    let mut s = Session::new(UserId(1));
    s.insert_message(post);
    assert!(s.set_extended_media(id, vec![open(81), open(82)]));
    let shown = |s: &Session| {
        s.message(id)
            .expect("post")
            .media()
            .expect("media")
            .shown()
            .len()
    };
    assert_eq!(shown(&s), 2);
    assert!(s.set_extended_media(id, vec![locked(), locked()]));
    assert_eq!(shown(&s), 2, "the paid post is locked again");
    // What the server changed in it still comes in.
    assert!(s.set_extended_media(id, vec![open(83), locked()]));
    assert_eq!(s.messages_with_media(83), [id]);
    assert_eq!(s.messages_with_media(82), [id]);
}
