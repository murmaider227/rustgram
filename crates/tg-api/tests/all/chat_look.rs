//! The theme and the wallpaper of a chat follow the server: the full info, the update another
//! device causes, and the service message about a new theme.

use tg_api::convert::chat_wallpaper_from_tl;
use tg_api::updates::UpdatesHandler;
use tg_data::{Message, MsgId, PeerId, PeerUpdateFlags, ServiceAction, Session, User, UserId};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::common::FakeRpcClient;

fn paper() -> tl_enums::WallPaper {
    tl_enums::WallPaper::NoFile(tl_types::WallPaperNoFile {
        id: 9001,
        default: false,
        dark: true,
        settings: Some(tl_enums::WallPaperSettings::WallPaperSettings(
            tl_types::WallPaperSettings {
                blur: true,
                motion: true,
                background_color: Some(0x0011_2233),
                second_background_color: Some(0x0044_5566),
                third_background_color: None,
                fourth_background_color: None,
                intensity: Some(-38),
                rotation: Some(90),
                emoticon: None,
            },
        )),
    })
}

/// A handler that knows where the updates are.
async fn started(client: &FakeRpcClient, session: &mut Session) -> UpdatesHandler {
    client.enqueue_ok::<tl_fns::updates::GetState>(&tl_enums::updates::State::State(
        tl_types::updates::State {
            pts: 1,
            qts: 0,
            date: 1_700_000_000,
            seq: 1,
            unread_count: 0,
        },
    ));
    let mut handler = UpdatesHandler::new();
    handler.initialize(client, session, 0).await.expect("state");
    handler
}

#[tokio::test]
async fn an_update_sets_and_removes_the_wallpaper_of_a_chat() {
    let peer = PeerId::from_user(UserId(10));
    let mut session = Session::new(UserId(1));
    session.upsert_user(User::new(UserId(10), false), PeerUpdateFlags::empty());
    let client = FakeRpcClient::new(2);
    let mut handler = started(&client, &mut session).await;
    for (wallpaper, expected) in [
        (Some(paper()), Some(chat_wallpaper_from_tl(&paper()))),
        (None, None),
    ] {
        let update = tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
            update: tl_enums::Update::PeerWallpaper(tl_types::UpdatePeerWallpaper {
                wallpaper_overridden: false,
                peer: tl_enums::Peer::User(tl_types::PeerUser { user_id: 10 }),
                wallpaper,
            }),
            date: 1_700_000_001,
        });
        handler
            .handle_updates(&client, &mut session, update, None, 0)
            .await
            .expect("update");
        let common = session.peer(peer).expect("peer").common();
        assert_eq!(common.wallpaper.as_deref(), expected.as_ref());
    }
}

#[tokio::test]
async fn an_update_brings_and_removes_the_bot_of_a_business() {
    let peer = PeerId::from_user(UserId(10));
    let mut session = Session::new(UserId(1));
    session.upsert_user(User::new(UserId(10), false), PeerUpdateFlags::empty());
    let client = FakeRpcClient::new(2);
    let mut handler = started(&client, &mut session).await;
    for bot in [Some(77), None] {
        let settings = tl_types::PeerSettings {
            spam: false,
            bot_inviter_id: None,
            bot_owner_id: None,
            report_spam: false,
            add_contact: false,
            block_contact: false,
            share_contact: false,
            need_contacts_exception: false,
            report_geo: false,
            autoarchived: false,
            invite_members: false,
            request_chat_broadcast: false,
            business_bot_paused: bot.is_some(),
            business_bot_can_reply: false,
            geo_distance: None,
            request_chat_title: None,
            request_chat_date: None,
            business_bot_id: bot,
            business_bot_manage_url: None,
            charge_paid_message_stars: None,
            registration_month: None,
            phone_country: None,
            name_change_date: None,
            photo_change_date: None,
        };
        let update = tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
            update: tl_enums::Update::PeerSettings(tl_types::UpdatePeerSettings {
                peer: tl_enums::Peer::User(tl_types::PeerUser { user_id: 10 }),
                settings: tl_enums::PeerSettings::PeerSettings(settings),
            }),
            date: 1_700_000_001,
        });
        handler
            .handle_updates(&client, &mut session, update, None, 0)
            .await
            .expect("update");
        let common = session.peer(peer).expect("peer").common();
        let shown = common.business_bot.as_ref();
        assert_eq!(
            shown.map(|bot| (bot.bot_id, bot.paused)),
            bot.map(|_| (UserId(77), true))
        );
    }
}

#[test]
fn the_colors_and_settings_of_a_wallpaper_are_kept() {
    let paper = chat_wallpaper_from_tl(&paper());
    assert_eq!(paper.colors, [0x0011_2233, 0x0044_5566]);
    assert_eq!((paper.intensity, paper.rotation), (Some(-38), Some(90)));
    assert!(paper.blur && paper.motion && paper.dark && !paper.pattern);
    assert_eq!(paper.file, None);
}

#[test]
fn a_new_message_about_a_theme_changes_the_theme_of_the_chat() {
    let peer = PeerId::from_user(UserId(10));
    let mut session = Session::new(UserId(1));
    session.upsert_user(User::new(UserId(10), false), PeerUpdateFlags::empty());
    let message = |id: i32, theme: &str| {
        let action = ServiceAction::SetChatTheme {
            theme: theme.to_owned(),
            gift: None,
        };
        Message::new_service(peer, MsgId::from(id), Some(peer), 1_700_000_000, action)
    };
    let token = |session: &Session| {
        let peer = session.peer(peer).expect("peer");
        peer.common().theme_token.clone()
    };
    session.insert_new_unread_message(message(5, "🌊"));
    assert_eq!(token(&session), "🌊");
    // An older one that is loaded with the history changes nothing.
    session.insert_existing_message(message(3, "🎄"));
    assert_eq!(token(&session), "🌊");
    session.insert_new_unread_message(message(6, ""));
    assert_eq!(token(&session), "");
}
