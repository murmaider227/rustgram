//! Advertisements, the menu of bots and results of inline bots: the window goes on, a click is sent once, and a server
//! that says no is not asked in every frame.

use std::time::Duration;

use tg_app_core::bots::backend::BotsBackend;
use tg_app_core::history::backend::{BackgroundFailure, HistoryBackend, Layer233ExtrasBackend};
use tg_app_core::history::pending_sends::{ChatAction, SendAction, SendPlace};
use tg_app_core::stand_in::types::PeerId;
use tg_bots::inline::{InlineResult, InlineResultKind, MediaDimensions};
use tg_bots::markup::PeerTypes;
use tg_bots::mini_app::{AttachMenuBot, AttachMenuStore, AttachMenuToggleState};
use tg_bots::stand_in::{PeerId as BotPeerId, UserId as BotUserId};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::LiveSession;
use crate::tests_money::{Server, session};
use crate::window_waits::while_drawing;

const SOON: Duration = Duration::from_secs(10);

type Ads = tl_fns::messages::GetSponsoredMessages;

fn channel() -> PeerId {
    PeerId::from_channel(600)
}

fn an_ad() -> tl_enums::messages::SponsoredMessages {
    let ad = tl_types::SponsoredMessage {
        recommended: false,
        can_report: true,
        random_id: vec![9],
        url: "https://example.test".to_owned(),
        title: "Tools".to_owned(),
        message: "Try them".to_owned(),
        entities: None,
        photo: None,
        media: None,
        color: None,
        button_text: "Open".to_owned(),
        sponsor_info: None,
        additional_info: None,
        min_display_duration: None,
        max_display_duration: None,
    };
    tl_enums::messages::SponsoredMessages::SponsoredMessages(
        tl_types::messages::SponsoredMessages {
            posts_between: None,
            first_after_posts: None,
            start_delay: None,
            between_delay: None,
            messages: vec![tl_enums::SponsoredMessage::SponsoredMessage(ad)],
            chats: Vec::new(),
            users: Vec::new(),
        },
    )
}

fn ads(live: &mut LiveSession) -> usize {
    while_drawing(|| {
        let ads = live.get_sponsored_messages(channel(), None).expect("known");
        for ad in &ads {
            // Painted now: the server hears of it, and nobody waits.
            live.view_sponsored_message(&ad.random_id).expect("told");
            live.click_sponsored_message(&ad.random_id, false, false)
                .expect("told");
        }
        ads.len()
    })
}

#[test]
fn a_chat_opens_before_its_advertisement_is_there() {
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<Ads>(&an_ad());
    server.is_slow(true);
    for _ in 0..3 {
        assert_eq!(ads(&mut live), 0);
    }
    server.is_slow(false);
    assert!(live.wait_box_work(SOON));
    assert_eq!(server.times::<Ads>(), 1);
    assert_eq!(ads(&mut live), 1);
}

#[test]
fn a_chat_without_advertisements_is_not_asked_about_in_every_frame() {
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<Ads>(400, "CHANNEL_PRIVATE");
    for _ in 0..4 {
        assert_eq!(ads(&mut live), 0);
        assert!(live.wait_box_work(SOON));
    }
    assert_eq!(server.times::<Ads>(), 1);
}

fn menu_bot() -> AttachMenuBot {
    AttachMenuBot {
        bot_id: BotUserId(5_001),
        bot_peer_id: BotPeerId(5_001),
        icon_document_id: None,
        short_name: "Shop".to_owned(),
        peer_types: PeerTypes::empty(),
        inactive: false,
        in_side_menu: true,
        in_attach_menu: true,
        disclaimer_required: false,
        request_write_access: false,
    }
}

fn put(live: &mut LiveSession, state: AttachMenuToggleState) -> bool {
    let menu = while_drawing(|| live.toggle_attach_menu_bot(BotUserId(5_001), state));
    is_in(&menu.expect("known"))
}

fn is_in(menu: &AttachMenuStore) -> bool {
    !menu.find(BotUserId(5_001)).expect("the bot").inactive
}

fn told(live: &mut LiveSession) -> Vec<BackgroundFailure> {
    assert!(live.wait_box_work(SOON));
    live.take_background_failures()
}

#[test]
fn a_bot_leaves_the_menu_at_once_and_comes_back_when_the_server_refuses() {
    type Toggle = tl_fns::messages::ToggleBotInAttachMenu;
    let server = Server::default();
    let mut live = session(&server);
    crate::bots::upsert_attach_menu_bot(live.runtime().session(), menu_bot());
    let kept = |live: &LiveSession| {
        crate::bots::cached_attach_menu_bot(live.runtime().session(), BotUserId(5_001))
            .is_some_and(|bot| !bot.inactive)
    };
    server.is_slow(true);
    server.refuses::<Toggle>(400, "BOT_INVALID");
    assert!(!put(&mut live, AttachMenuToggleState::Removed));
    server.is_slow(false);
    let action = ChatAction::AttachMenu(false);
    assert!(matches!(
        &told(&mut live)[..],
        [BackgroundFailure::Action { action: a, .. }] if *a == action
    ));
    assert!(kept(&live));

    // Changed again before the refusal came: the last choice stays.
    server.is_slow(true);
    assert!(!put(&mut live, AttachMenuToggleState::Removed));
    assert!(put(&mut live, AttachMenuToggleState::Added));
    server.is_slow(false);
    assert!(!told(&mut live).is_empty());
    assert_eq!(server.times::<Toggle>(), 3);
}

#[test]
fn a_result_of_an_inline_bot_that_was_not_sent_is_told_in_its_chat() {
    type Send = tl_fns::messages::SendInlineBotResult;
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<Send>(400, "QUERY_ID_INVALID");
    let action = SendAction::to(SendPlace::chat(PeerId::from_user(5_001)));
    let result = InlineResult {
        query_id: 1,
        id: "r1".to_owned(),
        kind: InlineResultKind::Article,
        title: "Result".to_owned(),
        description: String::new(),
        url: String::new(),
        content_url: String::new(),
        photo_id: None,
        document_id: None,
        dimensions: MediaDimensions::default(),
        has_thumbnail: false,
        location: None,
        duration_secs: None,
        reply_markup: None,
    };
    let sent = while_drawing(|| live.send_inline_result_to(BotUserId(7), &result, &action));
    assert_eq!(sent, Ok(()));
    let asked = ChatAction::InlineResult;
    assert!(matches!(
        &told(&mut live)[..],
        [BackgroundFailure::Action { action, .. }] if *action == asked
    ));
    assert_eq!(server.times::<Send>(), 1);
}

#[test]
fn a_video_has_advertisements_of_its_own() {
    use tg_app_core::stand_in::types::MsgId;
    use tg_tl::Deserializable;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<Ads>(&an_ad());
    ads(&mut live);
    assert!(live.wait_box_work(SOON));
    let video = crate::window_waits::in_background(|| {
        live.ask_sponsored(channel(), Some(MsgId(5)))
            .expect("ads")
            .len()
    });
    assert_eq!(video, 1);
    let asked = server.requests::<Ads>();
    assert_eq!(asked.len(), 2, "asked about the video");
    assert_eq!(Ads::from_bytes(&asked[1]).expect("decode").msg_id, Some(5));
}

#[test]
fn a_view_the_server_did_not_hear_of_is_told_again() {
    type View = tl_fns::messages::ViewSponsoredMessage;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<Ads>(&an_ad());
    ads(&mut live);
    assert!(live.wait_box_work(SOON));
    server.refuses::<View>(500, "RPC_CALL_FAIL");
    let mut look = |times: usize| {
        let deadline = std::time::Instant::now() + SOON;
        while server.times::<View>() < times && std::time::Instant::now() < deadline {
            ads(&mut live);
            std::thread::sleep(Duration::from_millis(5));
        }
        server.times::<View>()
    };
    assert_eq!(look(2), 2);
}

type Notes = tl_fns::messages::GetFactCheck;

fn note(text: Option<&str>, hash: i64) -> tl_enums::FactCheck {
    tl_enums::FactCheck::FactCheck(tl_types::FactCheck {
        need_check: text.is_none(),
        country: Some("DE".to_owned()),
        text: text.map(|text| {
            tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
                text: text.to_owned(),
                entities: Vec::new(),
            })
        }),
        hash,
    })
}

/// A post with this fact check comes from the server.
fn post(live: &LiveSession, id: i32, note: Option<tl_enums::FactCheck>) {
    let peer = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 600 });
    let mut post = crate::tests_reply_targets::tl_message(id, peer, 5_001, "News", None);
    if let tl_enums::Message::Message(post) = &mut post {
        post.factcheck = note;
    }
    live.write_session(|s| {
        let own = s.self_user_id();
        let post = tg_api::convert::message_from_tl(&post, own).expect("a post");
        s.insert_message(post);
    });
}

fn shown_note(live: &LiveSession, id: i32) -> Option<String> {
    use tg_app_core::stand_in::types::MsgId;
    while_drawing(|| {
        // What every frame does for a post on screen.
        live.want_factcheck(channel(), MsgId(id));
        let note = live.cached_factcheck(channel(), MsgId(id));
        note.and_then(|note| note.body_text().map(str::to_owned))
    })
}

#[test]
fn fact_checks_of_posts_on_screen_are_loaded_together_and_once() {
    use tg_tl::Deserializable;
    let server = Server::default();
    let live = session(&server);
    post(&live, 5, Some(note(None, 1)));
    post(&live, 6, Some(note(None, 2)));
    post(&live, 7, Some(note(Some("Here already"), 3)));
    post(&live, 8, None);
    server.answers::<Notes>(&vec![
        note(Some("Not true"), 1),
        note(Some("Old picture"), 2),
    ]);
    let wait_for = |id: i32, text: &str| {
        let deadline = std::time::Instant::now() + SOON;
        while shown_note(&live, id).as_deref() != Some(text) {
            assert!(std::time::Instant::now() < deadline, "{text} never came");
            for id in [5, 6, 7, 8] {
                shown_note(&live, id);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert_eq!(shown_note(&live, 5), None);
    assert_eq!(shown_note(&live, 7).as_deref(), Some("Here already"));
    wait_for(5, "Not true");
    wait_for(6, "Old picture");
    let asked = server.requests::<Notes>();
    assert_eq!(asked.len(), 1);
    let posts = Notes::from_bytes(&asked[0]).expect("decode").msg_id;
    assert_eq!(posts, [5, 6]);

    // The note was changed: another number, and it is asked for again.
    server.answers::<Notes>(&vec![note(Some("Corrected"), 9)]);
    post(&live, 5, Some(note(None, 9)));
    assert_eq!(shown_note(&live, 5), None, "not the old one");
    wait_for(5, "Corrected");
    assert_eq!(server.times::<Notes>(), 2);

    // It was deleted.
    post(&live, 5, None);
    assert_eq!(shown_note(&live, 5), None);
}

#[test]
fn a_bot_that_is_not_in_the_menu_does_not_read_the_clipboard() {
    use tg_app_core::webview::backend::WebViewBackend;
    let live = session(&Server::default());
    live.write_session(|s| {
        let friend = tg_data::PeerId::from_user(tg_data::UserId(crate::tests_money::FRIEND));
        if let Some(tg_data::Peer::User(user)) = s.peer_mut(friend) {
            user.bot_info = Some(tg_data::BotInfo {
                supports_attach_menu: true,
                ..Default::default()
            });
        }
    });
    let bot = live.known_bot(crate::tests_money::FRIEND).expect("known");
    assert!(!bot.in_attach_menu && !bot.allow_clipboard_read);
}

#[test]
fn a_channel_that_asks_something_before_the_join_is_not_joined() {
    use tg_app_core::webview::backend::WebViewBackend;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::channels::JoinChannel>(
        &tl_enums::messages::ChatInviteJoinResult::WebView(
            tl_types::messages::ChatInviteJoinResultWebView {
                bot_id: 5,
                query_id: 3,
                users: Vec::new(),
            },
        ),
    );
    let told = crate::window_waits::in_background(|| live.join_channel(600));
    assert!(told.is_err());
}
