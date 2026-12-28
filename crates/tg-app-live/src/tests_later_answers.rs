//! Buttons of bots, links and searches: the window asks and goes on; the answer is there later.

use std::time::{Duration, Instant};

use tg_bots::callback::{CallbackQueryRequest, UrlAuthSource};
use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, build_live, tl_message, tl_user, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::window_waits::while_drawing;
use tg_app_core::bots::backend::{BotAnswer, BotAsk, BotRequest, BotsBackend};
use tg_app_core::chat_helpers::backend::{ChatHelpersBackend, SearchStickersRequest};
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::session_api::{AppSession, LinkQuestion};
use tg_app_core::stand_in::types::PeerId;

const SOON: Duration = Duration::from_secs(10);

fn session() -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    build_live(
        DataPeerId::from_user(DataUserId(PEER_ID as u64)),
        vec![message],
    )
}

fn button() -> CallbackQueryRequest {
    CallbackQueryRequest {
        peer_id: tg_bots::stand_in::PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0),
        msg_id: tg_bots::stand_in::MsgId(10),
        is_game: false,
        data: Some(b"go".to_vec()),
        requires_password: false,
        ephemeral_id: None,
    }
}

fn callback_answer(text: &str) -> Vec<u8> {
    tl_enums::messages::BotCallbackAnswer::BotCallbackAnswer(
        tl_types::messages::BotCallbackAnswer {
            alert: false,
            has_url: false,
            native_ui: false,
            message: Some(text.to_owned()),
            url: None,
            cache_time: 0,
        },
    )
    .to_bytes()
}

fn number(ask: BotAsk) -> u64 {
    match ask {
        BotAsk::Waiting(number) => number,
        answered @ BotAsk::Answered(_) => panic!("the window waited: {answered:?}"),
    }
}

fn answer(live: &mut LiveSession, number: u64) -> BotAnswer {
    let mut answer = None;
    assert!(wait_until(|| {
        answer = live.take_bot_answer(number);
        answer.is_some()
    }));
    answer.expect("answer")
}

/// Every request a button of a bot can make.
fn bot_requests() -> Vec<BotRequest> {
    let peer = tg_bots::stand_in::PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0);
    let message = tg_bots::stand_in::FullMsgId::new(peer, tg_bots::stand_in::MsgId(10));
    let login = UrlAuthSource::Url {
        url: "https://example.com/login".to_owned(),
    };
    let game = CallbackQueryRequest {
        is_game: true,
        data: None,
        ..button()
    };
    vec![
        BotRequest::Callback(button()),
        BotRequest::Callback(game),
        BotRequest::CallbackWithoutPassword(button()),
        BotRequest::CallbackWithPassword(button(), "secret".to_owned()),
        BotRequest::UrlAuth(login.clone()),
        BotRequest::AcceptUrlAuth(tg_bots::callback::AcceptUrlAuthParams {
            source: login,
            write_allowed: true,
            share_phone_number: false,
            match_code: None,
        }),
        BotRequest::SharePhone(peer, Some(tg_bots::stand_in::MsgId(10))),
        BotRequest::ShareScore(message, peer),
    ]
}

fn error_of(answer: &BotAnswer) -> Option<&String> {
    match answer {
        BotAnswer::Callback(answer) => answer.as_ref().err(),
        BotAnswer::UrlAuth(answer) => answer.as_ref().err(),
        BotAnswer::PhoneShared(answer) => answer.as_ref().err(),
        BotAnswer::ScoreShared(answer) => answer.as_ref().err(),
    }
}

#[test]
fn no_button_of_a_bot_waits_and_a_refusal_comes_as_the_answer() {
    for request in bot_requests() {
        let (rpc, mut live) = session();
        rpc.hold();
        rpc.refuse_with(Some("BOT_RESPONSE_TIMEOUT"));
        let asked = number(while_drawing(|| live.ask_bot(request.clone())));
        assert!(wait_until(|| rpc.constructors().len() == 1), "{request:?}");
        assert!(while_drawing(|| live.take_bot_answer(asked)).is_none());
        rpc.answer();
        let answer = answer(&mut live, asked);
        assert!(error_of(&answer).is_some(), "{request:?}: {answer:?}");
        assert_eq!(rpc.constructors().len(), 1, "asked once");
        assert!(live.take_bot_answer(asked).is_none(), "told once");
    }
}

#[test]
fn each_button_gets_its_own_answer() {
    let (rpc, mut live) = session();
    rpc.set_handler(|_, bytes| {
        let which = if bytes.windows(3).any(|w| w == b"two") {
            "second"
        } else {
            "first"
        };
        Some(callback_answer(which))
    });
    rpc.hold();
    let second = CallbackQueryRequest {
        data: Some(b"two".to_vec()),
        ..button()
    };
    let first = number(live.ask_bot(BotRequest::Callback(button())));
    let second = number(live.ask_bot(BotRequest::Callback(second)));
    rpc.answer();
    for (asked, wanted) in [(second, "second"), (first, "first")] {
        let BotAnswer::Callback(Ok(answer)) = answer(&mut live, asked) else {
            panic!("no answer to the {wanted} button");
        };
        assert_eq!(answer.message.as_deref(), Some(wanted));
    }
}

#[test]
fn another_account_does_not_get_the_answer_of_a_bot() {
    let (rpc, mut first) = session();
    let (_, mut second) = session();
    rpc.set_handler(|_, _| Some(callback_answer("for the first")));
    let asked = number(first.ask_bot(BotRequest::Callback(button())));
    let other = number(second.ask_bot(BotRequest::Callback(button())));
    assert_ne!(asked, other);
    assert!(wait_until(|| second.take_bot_answer(other).is_some()));
    assert!(second.take_bot_answer(asked).is_none());
    assert!(error_of(&answer(&mut first, asked)).is_none());
}

fn resolved() -> Vec<u8> {
    tl_enums::contacts::ResolvedPeer::ResolvedPeer(tl_types::contacts::ResolvedPeer {
        peer: tl_user_peer(900),
        chats: Vec::new(),
        users: vec![tl_user(900, "Found")],
    })
    .to_bytes()
}

/// Every question a link can ask.
fn questions() -> Vec<LinkQuestion> {
    vec![
        LinkQuestion::Username("somebody".to_owned(), None),
        LinkQuestion::Phone("12345".to_owned()),
        LinkQuestion::Invite("hash".to_owned()),
        LinkQuestion::Join("hash".to_owned()),
        LinkQuestion::BusinessChat("slug".to_owned()),
        LinkQuestion::Login("tg://oauth?token=1".to_owned()),
        LinkQuestion::StickerSet("cats".to_owned(), false),
        LinkQuestion::Theme("night".to_owned()),
        LinkQuestion::WallPaper("sky".to_owned()),
        LinkQuestion::Folder("work".to_owned()),
        LinkQuestion::ContactToken("token".to_owned(), None),
        LinkQuestion::FreeMessages(PeerId(PEER_ID), "free".to_owned()),
        LinkQuestion::PhoneCode("hash".to_owned()),
        LinkQuestion::ConfirmPhone("hash".to_owned(), "12345".to_owned()),
    ]
}

/// What opening the link does with the answer.
fn open(live: &mut LiveSession, question: &LinkQuestion) -> Result<(), String> {
    match question {
        LinkQuestion::Username(name, _) => live.resolve_username_remote(name, None).map(drop),
        LinkQuestion::Phone(phone) => live.resolve_phone_remote(phone).map(drop),
        LinkQuestion::Invite(hash) => live.check_chat_invite(hash).map(drop),
        LinkQuestion::Join(hash) => live.import_chat_invite(hash).map(drop),
        LinkQuestion::BusinessChat(slug) => live.resolve_business_chat_link(slug).map(drop),
        LinkQuestion::Login(url) => {
            let source = UrlAuthSource::Url { url: url.clone() };
            live.request_url_auth(&source).map(drop)
        }
        LinkQuestion::StickerSet(name, emoji) => live.resolve_sticker_set(name, *emoji).map(drop),
        LinkQuestion::Theme(slug) => live.resolve_cloud_theme(slug).map(drop),
        LinkQuestion::WallPaper(slug) => live.resolve_wallpaper(slug).map(drop),
        LinkQuestion::Folder(slug) => live.check_chatlist_invite(slug).map(drop),
        LinkQuestion::PhoneCode(hash) => live.send_confirm_phone_code(hash).map(drop),
        LinkQuestion::ConfirmPhone(hash, code) => live.confirm_phone_code(hash, code).map(drop),
        LinkQuestion::ContactToken(token, _) => live.import_contact_token(token).map(drop),
        LinkQuestion::FreeMessages(peer, token) => {
            live.import_no_paid_messages_token(*peer, token).map(drop)
        }
    }
}

#[test]
fn no_link_waits_and_a_refusal_is_told_when_it_opens() {
    for question in questions() {
        let (rpc, mut live) = session();
        rpc.hold();
        rpc.refuse_with(Some("FLOOD_WAIT_9"));
        for _ in 0..3 {
            assert!(while_drawing(|| live.link_needs_time(&question)));
        }
        rpc.answer();
        assert!(wait_until(|| !live.link_needs_time(&question)));
        let opened = while_drawing(|| open(&mut live, &question));
        assert!(opened.is_err_and(|e| e.contains("FLOOD_WAIT_9")));
        assert_eq!(rpc.constructors().len(), 1, "{question:?} is asked once");
    }
}

#[test]
fn a_name_is_asked_for_once_and_known_afterwards() {
    let (rpc, mut live) = session();
    rpc.set_handler(|_, _| Some(resolved()));
    let question = LinkQuestion::Username("somebody".to_owned(), None);
    assert!(while_drawing(|| live.link_needs_time(&question)));
    assert!(wait_until(|| !live.link_needs_time(&question)));
    let found = while_drawing(|| live.resolve_username_remote("somebody", None));
    assert_eq!(found, Ok(PeerId(DataPeerId::from_user(DataUserId(900)).0)));
    // The next click asks again when the name is still not known here.
    assert!(live.link_needs_time(&question));
}

#[test]
fn the_link_of_one_account_is_not_opened_in_another() {
    let (rpc, mut first) = session();
    let (_, mut second) = session();
    rpc.set_handler(|_, _| Some(resolved()));
    let question = LinkQuestion::Phone("12345".to_owned());
    assert!(first.link_needs_time(&question));
    assert!(wait_until(|| !first.link_needs_time(&question)));
    assert!(second.link_needs_time(&question), "it has to ask itself");
}

fn remote(query: &str) -> SearchStickersRequest {
    SearchStickersRequest {
        query: query.to_owned(),
        limit: 20,
        ..SearchStickersRequest::default()
    }
}

#[test]
fn searches_do_not_wait_and_end_after_a_refusal() {
    let (rpc, live) = session();
    rpc.hold();
    let ask = || {
        while_drawing(|| {
            assert!(live.search_stickers("cat").is_empty());
            assert!(live.search_gifs("cat").is_empty());
            assert!(live.stickers_for_emoji("🔥").is_empty());
            live.search_stickers_remote(&remote("cat")).map(drop)
        })
    };
    // The panel asks in every frame.
    for _ in 0..5 {
        assert_eq!(ask(), Ok(()));
        assert!(live.is_searching("cat"));
    }
    rpc.answer();
    assert!(live.wait_panel_background_idle(SOON));
    assert!(!live.is_searching("cat"));
    let count = |ctor| rpc.constructors().iter().filter(|&&c| c == ctor).count();
    for (ctor, times) in [
        (tl_fns::messages::SearchStickerSets::CONSTRUCTOR_ID, 1),
        // For the emoji that "cat" stands for, and for the fire.
        (tl_fns::messages::GetStickers::CONSTRUCTOR_ID, 2),
        (tl_fns::messages::SearchStickers::CONSTRUCTOR_ID, 1),
        // The bot that finds GIFs.
        (tl_fns::contacts::ResolveUsername::CONSTRUCTOR_ID, 1),
    ] {
        assert_eq!(count(ctor), times, "{ctor:#x}: {:x?}", rpc.constructors());
    }
    // The failure is told once, and the panel does not ask again in the next frame.
    assert!(ask().is_err());
    assert_eq!(
        count(tl_fns::messages::SearchStickerSets::CONSTRUCTOR_ID),
        1
    );
}

#[test]
fn while_someone_types_only_the_last_query_is_searched_for() {
    let (rpc, live) = session();
    let empty = tl_enums::messages::FoundStickerSets::FoundStickerSets(
        tl_types::messages::FoundStickerSets {
            hash: 1,
            sets: Vec::new(),
        },
    )
    .to_bytes();
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::messages::SearchStickerSets::CONSTRUCTOR_ID).then(|| empty.clone())
    });
    let started = Instant::now();
    for query in ["c", "ca", "cat", "cats"] {
        while_drawing(|| live.search_stickers(query));
    }
    let typed_in = started.elapsed();
    assert!(live.wait_panel_background_idle(SOON));
    let asked = rpc.calls::<tl_fns::messages::SearchStickerSets>();
    let asked: Vec<_> = asked.iter().map(|call| call.q.as_str()).collect();
    if typed_in < Duration::from_millis(300) {
        assert_eq!(asked, ["c", "cats"]);
    }
    assert_eq!(asked.last(), Some(&"cats"));
}

/// The window was not drawn for a while (it was minimized): the answer to a join must still be
/// there, or the chat is joined a second time and the person reads that it failed.
#[test]
fn a_chat_is_joined_once_although_the_window_looks_late() {
    let (rpc, mut live) = session();
    rpc.set_handler(|_, _| Some(joined()));
    let question = LinkQuestion::Join("hash".to_owned());
    assert!(live.link_needs_time(&question));
    assert!(wait_until(|| live.link_answers.is_answered(&question)));
    live.link_answers.make_older(Duration::from_secs(60));
    assert!(!live.link_needs_time(&question), "the answer is there");
    assert!(live.import_chat_invite("hash").is_ok());
    let joins = rpc.calls::<tl_fns::messages::ImportChatInvite>();
    assert_eq!(joins.len(), 1);
}

fn joined() -> Vec<u8> {
    use tl_enums::messages::ChatInviteJoinResult;
    let updates = tl_enums::Updates::Updates(tl_types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: vec![tl_enums::Chat::Empty(tl_types::ChatEmpty { id: 901 })],
        date: 1,
        seq: 0,
    });
    ChatInviteJoinResult::Ok(tl_types::messages::ChatInviteJoinResultOk { updates }).to_bytes()
}

/// What was found stays: the panel, which asks in every frame, does not search again.
#[test]
fn a_search_that_found_nothing_is_not_made_again() {
    let (rpc, live) = session();
    rpc.set_handler(|ctor, _| {
        use tl_enums::messages as m;
        if ctor == tl_fns::messages::GetStickers::CONSTRUCTOR_ID {
            let stickers = tl_types::messages::Stickers {
                hash: 1,
                stickers: Vec::new(),
            };
            return Some(m::Stickers::Stickers(stickers).to_bytes());
        }
        let found = tl_types::messages::FoundStickerSets {
            hash: 1,
            sets: Vec::new(),
        };
        [
            tl_fns::messages::SearchStickerSets::CONSTRUCTOR_ID,
            tl_fns::messages::SearchEmojiStickerSets::CONSTRUCTOR_ID,
        ]
        .contains(&ctor)
        .then(|| m::FoundStickerSets::FoundStickerSets(found).to_bytes())
    });
    let ask = || {
        live.search_stickers(" Cat ");
        live.stickers_for_emoji("🔥");
        let _ = live.search_emoji_sticker_sets(" Cat ", true);
    };
    ask();
    assert!(live.wait_panel_background_idle(SOON));
    let count = |ctor| rpc.constructors().iter().filter(|&&c| c == ctor).count();
    let searches = || {
        [
            count(tl_fns::messages::SearchStickerSets::CONSTRUCTOR_ID),
            count(tl_fns::messages::GetStickers::CONSTRUCTOR_ID),
            count(tl_fns::messages::SearchEmojiStickerSets::CONSTRUCTOR_ID),
        ]
    };
    let before = searches();
    for _ in 0..3 {
        ask();
        assert!(live.wait_panel_background_idle(SOON));
    }
    assert_eq!(searches(), before);
}
