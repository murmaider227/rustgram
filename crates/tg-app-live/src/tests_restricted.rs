//! A message the server marks as restricted shows the server's reason in the chat, the chat list,
//! reply headers, the viewer and the shared media (`HistoryItem::computeUnavailableReason`).

use tg_api::convert::message_from_tl;
use tg_app_core::info::backend::SharedMediaTab;
use tg_data::{
    Channel, ChannelId, FullMsgId, Message, MessageContent, MessageMedia, MsgId, PeerId,
    PeerUpdateFlags, PhotoData, PhotoId, ReplyInfo, Session, TextWithEntities, UnavailableReason,
    UserId,
};
use tg_tl::{enums as tl_enums, types as tl_types};

use crate::convert::{
    message_to_history_message, message_to_incoming_notification, message_to_info_media_item,
    message_to_viewer_media_item,
};
use crate::preview_text::{message_media_preview, message_preview_text};
use crate::tests_history_sections::synthetic_tl_message;

const REASON: &str = "This message couldn't be displayed.";
const SECRET: &str = "secret caption";

fn peer() -> PeerId {
    PeerId::from_channel(ChannelId(300))
}

fn id(msg: i64) -> FullMsgId {
    FullMsgId::new(peer(), MsgId(msg))
}

/// A text message as the server sends it, with a restriction for `platform`.
fn restricted_text(msg: i32, platform: &str) -> Message {
    let channel = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 300 });
    let mut tl = synthetic_tl_message(msg, channel, 5, false, 1_800_000_000, SECRET, None, None);
    if let tl_enums::Message::Message(message) = &mut tl {
        message.restriction_reason = Some(vec![tl_enums::RestrictionReason::RestrictionReason(
            tl_types::RestrictionReason {
                platform: platform.to_owned(),
                reason: "terms".to_owned(),
                text: REASON.to_owned(),
            },
        )]);
    }
    message_from_tl(&tl, UserId(1)).expect("message")
}

/// A photo with a caption and a restriction.
fn restricted_photo(msg: i64) -> Message {
    let mut message =
        Message::new_text(peer(), MsgId(msg), None, 1_800_000_000, Default::default());
    message.content = MessageContent::Regular {
        text: TextWithEntities::plain(SECRET),
        media: MessageMedia::Photo(Box::new(PhotoData {
            id: PhotoId(77),
            stripped_thumb: Some(vec![1, 2, 3]),
            ..PhotoData::default()
        })),
    };
    message.set_restrictions(vec![UnavailableReason {
        platform: "all".to_owned(),
        reason: "terms".to_owned(),
        text: REASON.to_owned(),
    }]);
    message
}

fn session() -> Session {
    let mut session = Session::new(UserId(1));
    let mut channel = Channel::new(ChannelId(300));
    channel.common.name = "Testname".to_owned();
    session.upsert_channel(channel, PeerUpdateFlags::NAME);
    session
}

#[test]
fn every_view_of_a_restricted_message_shows_the_reason() {
    let mut s = session();
    s.insert_message(restricted_photo(5));
    let mut reply = Message::new_text(peer(), MsgId(6), None, 1_800_000_000, Default::default());
    reply.reply_to = Some(ReplyInfo {
        reply_to_msg_id: Some(MsgId(5)),
        ..ReplyInfo::default()
    });
    s.insert_message(reply);

    let msg = s.message(id(5)).expect("loaded");
    let shown = message_to_history_message(&s, msg);
    assert_eq!(shown.text.text, REASON);
    assert!(shown.media.is_none() && shown.extra.restricted);
    assert_eq!(message_preview_text(&s, msg), REASON);
    assert!(message_media_preview(msg).is_none());
    assert!(message_to_viewer_media_item(&s, msg).is_none());
    assert!(message_to_info_media_item(&s, msg, SharedMediaTab::PhotosVideos).is_none());

    let reply = message_to_history_message(&s, s.message(id(6)).expect("loaded"));
    let header = reply.reply.expect("reply header");
    assert_eq!(header.preview_text, REASON);
    assert!(header.preview_italic, "tr::italic of toPreview");
    assert!(header.preview_thumb.is_none());

    let notification = message_to_incoming_notification(&s, msg, 1);
    assert!(!format!("{notification:?}").contains(SECRET));
}

#[test]
fn a_restriction_from_the_server_applies() {
    let mut s = session();
    s.insert_message(restricted_text(5, "all"));
    let shown = message_to_history_message(&s, s.message(id(5)).expect("loaded"));
    assert_eq!(shown.text.text, REASON);
}

#[test]
fn a_restriction_for_another_platform_does_not_apply() {
    let mut s = session();
    s.insert_message(restricted_text(5, "ios"));
    let msg = s.message(id(5)).expect("loaded");
    let shown = message_to_history_message(&s, msg);
    assert_eq!(shown.text.text, SECRET);
    assert!(!shown.extra.restricted);
}

#[test]
fn an_ignored_reason_does_not_apply() {
    let mut s = session();
    s.set_ignored_restriction_reasons(vec!["terms".to_owned()]);
    s.insert_message(restricted_text(5, "all"));
    let shown = message_to_history_message(&s, s.message(id(5)).expect("loaded"));
    assert_eq!(shown.text.text, SECRET);
}

#[test]
fn a_quote_of_a_restricted_message_is_not_shown() {
    let quote = |target: Message| {
        let mut s = session();
        s.insert_message(target);
        let mut reply =
            Message::new_text(peer(), MsgId(6), None, 1_800_000_000, Default::default());
        reply.reply_to = Some(ReplyInfo {
            reply_to_msg_id: Some(MsgId(5)),
            quote_text: Some(TextWithEntities::plain(SECRET)),
            quote: true,
            ..ReplyInfo::default()
        });
        s.insert_message(reply);
        let shown = message_to_history_message(&s, s.message(id(6)).expect("loaded"));
        shown.reply.expect("reply header")
    };
    let other = quote(restricted_text(5, "ios"));
    assert_eq!(other.quote_text.as_deref(), Some(SECRET));
    assert!(!other.preview_italic);
    let hidden = quote(restricted_text(5, "all"));
    assert_eq!(hidden.quote_text, None);
    assert_eq!(hidden.preview_text, REASON);
}

#[test]
fn an_edit_of_an_own_restricted_message_starts_with_what_was_written() {
    use crate::tests_reply_targets::{PEER_ID, build_live};
    use tg_app_core::history::backend::HistoryBackend;
    use tg_app_core::stand_in::types::MsgId as UiMsgId;
    let chat = PeerId::from_user(UserId(PEER_ID as u64));
    let user = tl_enums::Peer::User(tl_types::PeerUser { user_id: PEER_ID });
    let first = synthetic_tl_message(1, user, 1, false, 1_700_000_000, "first", None, None);
    let (_rpc, live) = build_live(chat, vec![first]);
    let mut own = Message::new_text(chat, MsgId(5), None, 1_800_000_000, Default::default());
    own.flags.insert(tg_data::MessageFlags::OUTGOING);
    own.content = MessageContent::Regular {
        text: TextWithEntities::plain(SECRET),
        media: MessageMedia::Empty,
    };
    let plain = own.clone();
    own.set_restrictions(vec![UnavailableReason {
        platform: "all".to_owned(),
        reason: "terms".to_owned(),
        text: REASON.to_owned(),
    }]);
    let mut other = plain;
    other.id = MsgId(6);
    live.write_session(|s| {
        s.insert_message(own);
        s.insert_message(other);
    });
    let ui_chat = crate::convert::from_data_peer(chat);
    let sent = live.message_to_edit(ui_chat, UiMsgId(5)).expect("hidden");
    assert_eq!(sent.text.text, SECRET);
    assert!(live.message_to_edit(ui_chat, UiMsgId(6)).is_none());

    // What the server took is kept, and the reason still covers it.
    let updates = tl_enums::Updates::TooLong;
    let new_text = tg_text::TextWithEntities::simple("new words");
    let shown = live
        .show_edited_text(ui_chat, UiMsgId(5), &new_text, Some(&updates))
        .expect("shown");
    assert_eq!(shown.text.text, REASON);
    let sent = live.message_to_edit(ui_chat, UiMsgId(5)).expect("hidden");
    assert_eq!(sent.text.text, "new words");
}
