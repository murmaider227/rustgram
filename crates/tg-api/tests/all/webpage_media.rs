//! `messageMediaWebPage` -> domain media, as `CreateMedia` in tdesktop's
//! `history/history_item.cpp` maps it: an empty or not-modified page is no media at all, a
//! pending page is kept (so `updateWebPage` can fill it) but marked as pending.

use tg_api::convert::media::message_media_from_tl;
use tg_data::MessageMedia;
use tg_tl::{enums as tl_enums, types as tl_types};

fn web_page_media(webpage: tl_enums::WebPage) -> tl_enums::MessageMedia {
    tl_enums::MessageMedia::WebPage(tl_types::MessageMediaWebPage {
        force_large_media: false,
        force_small_media: false,
        manual: false,
        safe: false,
        webpage,
    })
}

#[test]
fn empty_web_page_creates_no_media() {
    let media = web_page_media(tl_enums::WebPage::Empty(tl_types::WebPageEmpty {
        id: 0,
        url: Some("https://t.me/c/1234567890/42".into()),
    }));
    assert_eq!(message_media_from_tl(&media), MessageMedia::Empty);
}

#[test]
fn not_modified_web_page_creates_no_media() {
    let media = web_page_media(tl_enums::WebPage::NotModified(
        tl_types::WebPageNotModified {
            cached_page_views: None,
        },
    ));
    assert_eq!(message_media_from_tl(&media), MessageMedia::Empty);
}

#[test]
fn pending_web_page_is_kept_and_marked_pending() {
    let media = web_page_media(tl_enums::WebPage::Pending(tl_types::WebPagePending {
        id: 555,
        url: Some("https://example.org".into()),
        date: 1_700_000_000,
    }));
    let MessageMedia::WebPage(page) = message_media_from_tl(&media) else {
        panic!("a pending page stays a web page media");
    };
    assert!(page.is_pending());
    assert_eq!(page.id.0, 555);
}

mod later {
    //! `updateWebPage` and `updateChannelWebPage` bring the page after its message.

    use tg_api::convert::apply_tl_message;
    use tg_api::updates::UpdatesHandler;
    use tg_data::{Channel, ChannelId, FullMsgId, MsgId, PeerId, PeerUpdateFlags, Session, UserId};
    use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

    use super::web_page_media;
    use crate::common::FakeRpcClient;

    const PAGE: i64 = 555;

    fn pending() -> tl_enums::WebPage {
        tl_enums::WebPage::Pending(tl_types::WebPagePending {
            id: PAGE,
            url: None,
            date: 1_700_000_060,
        })
    }

    fn ready(title: &str) -> tl_enums::WebPage {
        tl_enums::WebPage::WebPage(tl_types::WebPage {
            has_large_media: false,
            video_cover_photo: false,
            id: PAGE,
            url: "https://example.org/post".to_owned(),
            display_url: "example.org/post".to_owned(),
            hash: 1,
            r#type: Some("article".to_owned()),
            site_name: Some("Example".to_owned()),
            title: Some(title.to_owned()),
            description: None,
            photo: None,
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

    fn message(peer: tl_enums::Peer, page: tl_enums::WebPage) -> tl_enums::Message {
        let mut message = crate::entity_bounds::tl_message("example.org/post", Vec::new());
        if let tl_enums::Message::Message(message) = &mut message {
            message.peer_id = peer;
            message.media = Some(web_page_media(page));
        }
        message
    }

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
        let state = handler.initialize(client, session, 0).await;
        state.expect("state");
        handler
    }

    fn short(update: tl_enums::Update) -> tl_enums::Updates {
        tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
            update,
            date: 1_700_000_001,
        })
    }

    fn title(session: &Session, peer: PeerId) -> Option<String> {
        let message = session.message(FullMsgId::new(peer, MsgId(10)));
        message?.web_page()?.title.clone()
    }

    #[tokio::test]
    async fn the_update_with_the_page_fills_the_messages() {
        let user = tl_enums::Peer::User(tl_types::PeerUser { user_id: 10 });
        let channel = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 20 });
        let mut session = Session::new(UserId(1));
        session.upsert_channel(Channel::new(ChannelId(20)), PeerUpdateFlags::empty());
        apply_tl_message(&mut session, &message(user, pending()));
        apply_tl_message(&mut session, &message(channel, pending()));
        let client = FakeRpcClient::new(2);
        let mut handler = started(&client, &mut session).await;

        // 40 updates are missing before this one. The page is shown all the same, and the order
        // of the others is not forgotten.
        let update = tl_enums::Update::WebPage(tl_types::UpdateWebPage {
            webpage: ready("Post"),
            pts: 42,
            pts_count: 1,
        });
        let applied = handler.handle_updates(&client, &mut session, short(update), None, 0);
        applied.await.expect("update");
        let (user, channel) = (
            PeerId::from_user(UserId(10)),
            PeerId::from_channel(ChannelId(20)),
        );
        assert_eq!(title(&session, user).as_deref(), Some("Post"));
        assert_eq!(title(&session, channel).as_deref(), Some("Post"));
        assert_eq!(handler.state_machine().pts(), 1);

        let update = tl_enums::Update::ChannelWebPage(tl_types::UpdateChannelWebPage {
            channel_id: 20,
            webpage: ready("Post, changed"),
            pts: 5,
            pts_count: 1,
        });
        let applied = handler.handle_updates(&client, &mut session, short(update), None, 0);
        applied.await.expect("update");
        assert_eq!(title(&session, user).as_deref(), Some("Post, changed"));
        assert_eq!(title(&session, channel).as_deref(), Some("Post, changed"));
    }
}
