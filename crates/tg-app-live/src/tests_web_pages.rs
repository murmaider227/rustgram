//! A link preview comes later than its message: it is shown everywhere the message is, and one
//! that does not come is asked for.

use tg_data::{ChannelId, PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, GROUP_ID, PEER_ID, Reply, build_live, plain_messages, tl_message, tl_user_peer,
    wait_until,
};
use crate::LiveSession;
use crate::convert::now_unix_i32;
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{
    HistoryBackend, HistoryLiveUpdate, HistoryMessage, Loadable, SendPlace,
};
use tg_app_core::history::places::{HeldRange, PageAt};
use tg_app_core::history::sections_model::{DraftPage, LinkPreviewAnswer, ThreadKey};
use tg_app_core::stand_in::types::{MsgId, PeerId};

pub(super) const PAGE: i64 = 9_001;
pub(super) const LINK: &str = "https://example.org/post";
const TOP: i32 = 5;

fn user() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0)
}

fn group() -> PeerId {
    PeerId(DataPeerId::from_channel(ChannelId(GROUP_ID as u64)).0)
}

fn tl_group() -> tl_enums::Peer {
    tl_enums::Peer::Channel(tl_types::PeerChannel {
        channel_id: GROUP_ID,
    })
}

pub(super) fn pending(till: i32) -> tl_enums::WebPage {
    tl_enums::WebPage::Pending(tl_types::WebPagePending {
        id: PAGE,
        url: None,
        date: till,
    })
}

pub(super) fn ready() -> tl_enums::WebPage {
    let size = tl_types::PhotoSize {
        r#type: "m".to_owned(),
        w: 320,
        h: 240,
        size: 12_000,
    };
    tl_enums::WebPage::WebPage(tl_types::WebPage {
        has_large_media: true,
        video_cover_photo: false,
        id: PAGE,
        url: LINK.to_owned(),
        display_url: "example.org/post".to_owned(),
        hash: 1,
        r#type: Some("article".to_owned()),
        site_name: Some("Example".to_owned()),
        title: Some("Post".to_owned()),
        description: Some("What it is about".to_owned()),
        photo: Some(tl_enums::Photo::Photo(tl_types::Photo {
            has_stickers: false,
            id: 77,
            access_hash: 4242,
            file_reference: vec![1, 2, 3],
            date: 1_700_000_000,
            sizes: vec![tl_enums::PhotoSize::PhotoSize(size)],
            video_sizes: None,
            dc_id: 2,
        })),
        embed_url: None,
        embed_type: None,
        embed_width: None,
        embed_height: None,
        duration: None,
        author: None,
        document: None,
        cached_page: None,
        attributes: None,
    })
}

pub(super) fn media(page: tl_enums::WebPage) -> tl_enums::MessageMedia {
    tl_enums::MessageMedia::WebPage(tl_types::MessageMediaWebPage {
        force_large_media: false,
        force_small_media: false,
        manual: false,
        safe: false,
        webpage: page,
    })
}

fn linked(mut message: tl_enums::Message, page: tl_enums::WebPage) -> tl_enums::Message {
    if let tl_enums::Message::Message(message) = &mut message {
        message.media = Some(media(page));
    }
    message
}

fn answer(id: i32, to: i32) -> tl_enums::Message {
    let reply = Reply {
        to,
        peer: None,
        quote: None,
        from_name: None,
        top: None,
    };
    tl_message(id, tl_user_peer(PEER_ID), PEER_ID, "an answer", Some(reply))
}

pub(super) fn page_comes() -> tl_enums::Updates {
    tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::WebPage(tl_types::UpdateWebPage {
            webpage: ready(),
            pts: 0,
            pts_count: 0,
        }),
        date: 1_795_340_011,
    })
}

fn chat_with(till: i32) -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
    build_live(
        DataPeerId(user().0),
        vec![linked(message, pending(till)), answer(11, 10)],
    )
}

fn shown(live: &LiveSession, id: i32) -> HistoryMessage {
    let slice = crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 30, 30)
    });
    let message = slice.messages.into_iter().find(|m| m.id.0 == id);
    message.expect("message")
}

fn answer_has_picture(live: &LiveSession) -> bool {
    use tg_app_core::info::backend::SharedMediaThumb;
    let thumb = live.reply_preview_thumb(user(), MsgId(11));
    !matches!(thumb, SharedMediaThumb::Unavailable)
}

#[test]
fn the_card_comes_with_the_update_and_the_answers_get_the_picture() {
    let (rpc, mut live) = chat_with(now_unix_i32() + 60);
    assert!(shown(&live, 10).extra.link_preview.is_none());
    assert!(!answer_has_picture(&live));
    live.drain_history_updates(user());
    let before = live.chat_version(user());

    // The open list takes both messages again: the one with the card and the one that answers it.
    rpc.push_updates(page_comes());
    let mut changed = Vec::new();
    assert!(wait_until(|| {
        for update in live.drain_history_updates(user()) {
            if let HistoryLiveUpdate::MessageEdited(message) = update {
                changed.push(message.id.0);
            }
        }
        changed.contains(&10) && changed.contains(&11)
    }));
    assert!(wait_until(|| live.chat_version(user()) != before));
    let card = shown(&live, 10).extra.link_preview.expect("card");
    assert_eq!((&*card.site_name, &*card.title), ("Example", "Post"));
    assert!(card.photo.is_some());
    assert!(answer_has_picture(&live));
}

#[test]
fn topics_and_scheduled_messages_get_the_card() {
    let (rpc, live) = chat_with(now_unix_i32() + 60);
    let in_topic = |page| {
        let reply = Reply {
            to: TOP,
            peer: None,
            quote: None,
            from_name: None,
            top: Some(TOP),
        };
        linked(
            tl_message(101, tl_group(), PEER_ID, LINK, Some(reply)),
            page,
        )
    };
    let till = now_unix_i32() + 60;
    rpc.set_handler(move |ctor, _| {
        if ctor == tl_fns::messages::GetReplies::CONSTRUCTOR_ID {
            return Some(plain_messages(vec![in_topic(pending(till))], Vec::new()));
        }
        if ctor == tl_fns::messages::GetScheduledHistory::CONSTRUCTOR_ID {
            let message = tl_message(3, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
            let message = linked(message, pending(till));
            return Some(plain_messages(vec![message], Vec::new()));
        }
        None
    });
    let topic = SendPlace::thread(ThreadKey::Topic {
        peer_id: group(),
        topic_root_id: MsgId(TOP),
    });
    assert!(wait_until(|| matches!(
        live.place_page(topic, PageAt::Around(MsgId::SHOW_AT_END), 30, 30),
        Loadable::Ready(_)
    )));
    let scheduled = || live.scheduled_messages(user(), None);
    assert!(wait_until(|| scheduled().len() == 1));
    assert!(scheduled()[0].extra.link_preview.is_none());

    rpc.push_updates(page_comes());
    let held = HeldRange {
        count: 10,
        first: MsgId(101),
        last: None,
    };
    let in_topic = || live.place_now(topic, held).expect("known").messages;
    assert!(wait_until(|| in_topic()[0].extra.link_preview.is_some()));
    assert!(wait_until(|| scheduled()[0].extra.link_preview.is_some()));
}

#[test]
fn what_does_not_come_in_its_time_is_asked_for() {
    let (rpc, live) = chat_with(now_unix_i32() - 1);
    // The connection is lost at first. The page is asked for all the same, once.
    let asked = || rpc.calls::<tl_fns::messages::GetMessages>();
    assert!(wait_until(|| !asked().is_empty()));
    let id = tl_types::InputMessageID { id: 10 };
    assert_eq!(asked()[0].id, [tl_enums::InputMessage::ID(id)]);
    assert!(shown(&live, 10).extra.link_preview.is_none());

    // Another message with a page of its own; now the server has it.
    rpc.set_handler(|ctor, bytes| {
        if ctor != tl_fns::messages::GetMessages::CONSTRUCTOR_ID {
            return None;
        }
        tl_fns::messages::GetMessages::from_bytes(bytes).ok()?;
        let mut page = ready();
        if let tl_enums::WebPage::WebPage(page) = &mut page {
            page.id = PAGE + 1;
        }
        let message = tl_message(12, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
        Some(plain_messages(vec![linked(message, page)], Vec::new()))
    });
    let late = tl_enums::WebPage::Pending(tl_types::WebPagePending {
        id: PAGE + 1,
        url: None,
        date: now_unix_i32() - 1,
    });
    let message = tl_message(12, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
    let message = linked(message, late);
    live.write_session(|session| {
        tg_api::convert::apply_tl_message(session, &message);
    });
    assert!(wait_until(|| shown(&live, 12).extra.link_preview.is_some()));
    let calls = asked().len();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(asked().len(), calls, "nothing waits any more");
}

#[test]
fn a_page_looked_up_by_its_address_is_in_the_messages_too() {
    use tg_app_core::webview::backend::WebViewBackend;
    let (rpc, live) = chat_with(now_unix_i32() + 60);
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::messages::GetWebPage::CONSTRUCTOR_ID).then(|| {
            tl_enums::messages::WebPage::WebPage(tl_types::messages::WebPage {
                webpage: ready(),
                chats: Vec::new(),
                users: Vec::new(),
            })
            .to_bytes()
        })
    });
    let _ = live.fetch_iv_page(LINK, None);
    assert!(wait_until(|| shown(&live, 10).extra.link_preview.is_some()));
}

/// The server's answers about the preview of a typed link, one after another; the last one stays.
fn answers_with(rpc: &FakeRpcClient, pages: Vec<tl_enums::WebPage>) {
    let pages = std::sync::Mutex::new(pages);
    rpc.set_handler(move |ctor, _| {
        if ctor == tl_fns::messages::SaveDraft::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        if ctor != tl_fns::messages::GetWebPagePreview::CONSTRUCTOR_ID {
            return None;
        }
        let mut pages = pages.lock().expect("pages");
        let page = if pages.len() > 1 {
            pages.remove(0)
        } else {
            pages[0].clone()
        };
        let preview = tl_types::messages::WebPagePreview {
            media: media(page),
            chats: Vec::new(),
            users: Vec::new(),
        };
        Some(tl_enums::messages::WebPagePreview::WebPagePreview(preview).to_bytes())
    });
}

fn asked_for_links(rpc: &FakeRpcClient) -> Vec<String> {
    let calls = rpc.calls::<tl_fns::messages::GetWebPagePreview>();
    calls.into_iter().map(|call| call.message).collect()
}

fn empty() -> tl_enums::WebPage {
    tl_enums::WebPage::Empty(tl_types::WebPageEmpty { id: 5, url: None })
}

#[test]
fn a_typed_link_waits_for_its_page_and_shows_it_when_it_comes() {
    let (rpc, live) = chat_with(now_unix_i32() + 60);
    answers_with(&rpc, vec![pending(now_unix_i32() + 60)]);
    assert!(wait_until(|| matches!(
        live.link_page(LINK),
        LinkPreviewAnswer::BeingMade { ask_in: 1..=60 }
    )));
    assert!(live.resolve_link_preview(LINK).is_none());

    rpc.push_updates(page_comes());
    assert!(wait_until(|| matches!(
        live.link_page(LINK),
        LinkPreviewAnswer::Page(_)
    )));
    let LinkPreviewAnswer::Page(page) = live.link_page(LINK) else {
        panic!("the page is here");
    };
    assert_eq!((&*page.bar_title, &*page.bar_text), ("Example", "Post"));
    assert!(page.can_resize && !page.is_video);
    assert_eq!(page.shown.url, LINK);
    assert_eq!(asked_for_links(&rpc), [LINK], "asked for once");
}

/// The clock of the computer is an hour wrong: the server says until when a page is made, and its
/// clock counts.
#[test]
fn a_wrong_clock_of_the_computer_changes_nothing() {
    for shift in [-3600, 3600] {
        let (rpc, live) = chat_with(now_unix_i32() + 7200);
        rpc.set_time_shift(shift.into());
        let server_now = now_unix_i32() + shift;
        answers_with(&rpc, vec![pending(server_now + 60)]);
        assert!(wait_until(|| matches!(
            live.link_page(LINK),
            LinkPreviewAnswer::BeingMade { ask_in: 50..=60 }
        )));
        rpc.push_updates(page_comes());
        assert!(wait_until(|| matches!(
            live.link_page(LINK),
            LinkPreviewAnswer::Page(_)
        )));
        assert_eq!(asked_for_links(&rpc), [LINK], "asked for once");
    }
    // A page in a message whose time is over there is asked for, though not by the clock here.
    let (rpc, live) = chat_with(now_unix_i32() + 7200);
    rpc.set_time_shift(3600);
    let late = tl_enums::WebPage::Pending(tl_types::WebPagePending {
        id: PAGE + 1,
        url: None,
        date: now_unix_i32() + 1800,
    });
    let message = tl_message(12, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
    let message = linked(message, late);
    live.write_session(|session| {
        tg_api::convert::apply_tl_message(session, &message);
    });
    let asked = || rpc.calls::<tl_fns::messages::GetMessages>();
    assert!(wait_until(|| !asked().is_empty()));
}

#[test]
fn a_page_that_is_late_is_asked_for_again_and_nothing_is_not_for_ever() {
    let (rpc, live) = chat_with(now_unix_i32() + 60);
    // It takes a second; then it is there without an update.
    answers_with(&rpc, vec![pending(now_unix_i32() + 1), ready()]);
    assert!(wait_until(|| matches!(
        live.link_page(LINK),
        LinkPreviewAnswer::Page(_)
    )));
    assert_eq!(asked_for_links(&rpc).len(), 2);

    // Still "being made" after its time: there is none.
    let other = "https://example.org/other";
    let late = |till| {
        tl_enums::WebPage::Pending(tl_types::WebPagePending {
            id: PAGE + 7,
            url: None,
            date: till,
        })
    };
    answers_with(&rpc, vec![late(now_unix_i32() - 1), empty(), ready()]);
    assert!(wait_until(
        || live.link_page(other) == LinkPreviewAnswer::None
    ));
    let asked = asked_for_links(&rpc).len();
    assert_eq!(live.link_page(other), LinkPreviewAnswer::None);
    assert_eq!(asked_for_links(&rpc).len(), asked, "known for a while");

    // Pasted again later.
    live.age_links_without_page();
    // The answer can come within the call: the requests are counted.
    let _ = live.link_page(other);
    assert!(wait_until(|| asked_for_links(&rpc).len() == asked + 1));
    assert!(wait_until(|| {
        live.link_page(other) == LinkPreviewAnswer::None
    }));
    live.age_links_without_page();
    assert!(wait_until(|| matches!(
        live.link_page(other),
        LinkPreviewAnswer::Page(_)
    )));
}

#[test]
fn the_page_of_a_sent_message_is_the_one_above_the_field_too() {
    // The link was sent; its card is there. The server says "being made" all the same.
    let (rpc, live) = chat_with(now_unix_i32() + 60);
    rpc.push_updates(page_comes());
    assert!(wait_until(|| shown(&live, 10).extra.link_preview.is_some()));
    answers_with(&rpc, vec![pending(now_unix_i32() + 60)]);
    assert!(wait_until(|| matches!(
        live.link_page(LINK),
        LinkPreviewAnswer::Page(_)
    )));
}

#[test]
fn a_draft_takes_its_page_to_the_other_devices_and_brings_it_from_them() {
    let (rpc, mut live) = chat_with(now_unix_i32() + 60);
    answers_with(&rpc, vec![pending(now_unix_i32() + 60)]);
    let page = DraftPage {
        url: LINK.to_owned(),
        large: Some(false),
        above: true,
        manual: true,
    };
    let draft = |page: Option<DraftPage>, no_webpage| RichThreadDraft {
        text: tg_text::TextWithEntities::simple(LINK),
        no_webpage,
        page,
        ..RichThreadDraft::default()
    };
    let chat = ThreadKey::Main(user());
    let saved = || rpc.calls::<tl_fns::messages::SaveDraft>();
    live.save_rich_draft(chat, Some(draft(Some(page.clone()), false)));
    assert!(wait_until(|| saved().len() == 1));
    let sent = saved().remove(0);
    assert!(sent.invert_media && !sent.no_webpage);
    let Some(tl_enums::InputMedia::WebPage(media)) = sent.media.clone() else {
        panic!("the page goes with the draft: {:?}", sent.media);
    };
    assert_eq!(media.url, LINK);
    assert!(media.force_small_media && !media.force_large_media && !media.optional);

    live.save_rich_draft(chat, Some(draft(None, true)));
    assert!(wait_until(|| saved().len() == 2));
    let removed = saved().remove(1);
    assert!(removed.no_webpage && removed.media.is_none() && !removed.invert_media);

    // Another device chose the page.
    rpc.push_updates(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::DraftMessage(tl_types::UpdateDraftMessage {
            peer: tl_user_peer(PEER_ID),
            top_msg_id: None,
            saved_peer_id: None,
            draft: tl_enums::DraftMessage::DraftMessage(tl_types::DraftMessage {
                no_webpage: false,
                invert_media: true,
                reply_to: None,
                message: LINK.to_owned(),
                entities: None,
                media: Some(tl_enums::InputMedia::WebPage(media)),
                date: now_unix_i32() + 5,
                effect: None,
                suggested_post: None,
                rich_message: None,
                ai_style: Default::default(),
            }),
        }),
        date: now_unix_i32(),
    }));
    let now = || live.load_rich_draft(chat);
    assert!(wait_until(|| now().is_some_and(|draft| !draft.no_webpage)));
    assert_eq!(now().and_then(|draft| draft.page), Some(page));
}

/// The preview was removed when the message was sent, or put above the text: a corrected word does
/// not bring it back or move it (`WebPageDraft::FromItem`).
#[test]
fn an_edit_leaves_the_preview_as_its_sender_chose_it() {
    let own = |id| tl_message(id, tl_user_peer(PEER_ID), PEER_ID, LINK, None);
    let mut above = linked(own(11), ready());
    if let tl_enums::Message::Message(message) = &mut above {
        message.invert_media = true;
        if let Some(tl_enums::MessageMedia::WebPage(media)) = &mut message.media {
            media.force_small_media = true;
        }
    }
    let plain = tl_message(12, tl_user_peer(PEER_ID), PEER_ID, "no link", None);
    let (_rpc, live) = build_live(DataPeerId(user().0), vec![own(10), above, plain]);
    let edit = |id, text: &str| {
        let text = tg_text::TextWithEntities::simple(text);
        let request = live.edit_text_request(user(), MsgId(id), &text);
        request.expect("request")
    };
    let words = format!("Look: {LINK}");
    let removed = edit(10, &words);
    assert!(removed.no_webpage && removed.media.is_none());
    let moved = edit(11, &words);
    assert!(moved.invert_media && !moved.no_webpage);
    let Some(tl_enums::InputMedia::WebPage(media)) = moved.media else {
        panic!("the size is kept: {:?}", moved.media);
    };
    assert!(media.force_small_media && media.url == LINK);
    // Another link has a page of its own, and one in a text without a link gets a preview.
    assert_eq!(edit(11, "https://example.org/other").media, None);
    assert!(!edit(12, LINK).no_webpage);
}

/// The phone removed the preview from the draft, and the news came with the list of chats.
#[test]
fn a_preview_removed_from_a_draft_elsewhere_stays_away_here() {
    let (_rpc, mut live) = chat_with(now_unix_i32() + 60);
    let chat = ThreadKey::Main(user());
    let text = tg_text::TextWithEntities::simple(LINK);
    let draft = RichThreadDraft {
        text,
        ..RichThreadDraft::default()
    };
    live.save_rich_draft(chat, Some(draft));
    live.write_session(|s| {
        let key = tg_data::DraftKey::cloud(tg_data::MsgId::ZERO, DataPeerId::ZERO);
        let peer = DataPeerId(user().0);
        let history = s.history(peer).expect("history");
        let local = tg_data::DraftKey::local(tg_data::MsgId::ZERO, DataPeerId::ZERO);
        let mut newer = history.draft(local).expect("draft").clone();
        newer.date += 5;
        newer.webpage.removed = true;
        s.set_draft(peer, key, newer);
    });
    let now = live.load_rich_draft(chat).expect("draft");
    assert!(now.no_webpage);
}

/// A message the server refused later goes back into the field without its removed preview.
#[test]
fn an_unsent_message_knows_that_its_preview_was_removed() {
    let (_rpc, mut live) = chat_with(now_unix_i32() + 60);
    let request = |no_webpage| tg_app_core::history::backend::SendMessageExtended {
        text: tg_text::TextWithEntities::simple(LINK),
        no_webpage,
        ..Default::default()
    };
    for no_webpage in [true, false] {
        let sent = live.send_message_extended(user(), request(no_webpage));
        let id = sent.expect("sent").id;
        assert_eq!(live.unsent_without_preview(user(), id), no_webpage);
    }
}

/// "Hide Sender Name", then another recipient: the names stay hidden in the chat that is chosen.
#[test]
fn hidden_names_stay_hidden_in_forward_to() {
    use tg_app_core::history::sections_model::ForwardOptions;
    use tg_app_core::info::backend::InfoBackend;
    let (rpc, mut live) = chat_with(now_unix_i32() + 60);
    let hidden = ForwardOptions {
        drop_author: true,
        drop_media_captions: true,
    };
    let done =
        InfoBackend::forward_messages_with(&mut live, Some(user()), &[user()], &[10], "", hidden);
    done.expect("forward");
    let sent = || rpc.calls::<tl_fns::messages::ForwardMessages>();
    assert!(wait_until(|| !sent().is_empty()));
    assert!(sent()[0].drop_author && sent()[0].drop_media_captions);
}
