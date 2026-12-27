//! Service messages from the server's answer to the window. A picture goes to `PLACES_SNAP_DIR`.

use egui::Vec2;
use egui_kittest::Harness;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_live::session::LiveSession;
use tg_tl::enums::MessageAction as A;
use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use super::HistoryWidget;
use super::tests_tgb3161_corner_buttons::group_message;
use super::tests_wp79_live_history::start_live_fixture;

fn service(id: i32, action: A) -> tl_enums::Message {
    let group = tl_types::PeerChannel { channel_id: 601 };
    let anna = tl_types::PeerUser { user_id: 301 };
    // A change of a topic names it: without the header it would be about "General".
    let about = matches!(action, A::TopicEdit(_)).then(|| {
        let answer = tl_types::MessageReplyHeader {
            reply_to_scheduled: false,
            forum_topic: true,
            quote: false,
            reply_to_ephemeral: false,
            reply_to_msg_id: Some(2),
            reply_to_peer_id: None,
            reply_from: None,
            reply_media: None,
            reply_to_top_id: None,
            quote_text: None,
            quote_entities: None,
            quote_offset: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        };
        tl_enums::MessageReplyHeader::MessageReplyHeader(answer)
    });
    tl_enums::Message::Service(tl_types::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id,
        from_id: Some(tl_enums::Peer::User(anna)),
        peer_id: tl_enums::Peer::Channel(group),
        saved_peer_id: None,
        reply_to: about,
        date: 1_795_341_000 + id,
        action,
        reactions: None,
        ttl_period: None,
    })
}

fn topic_edit() -> tl_types::MessageActionTopicEdit {
    tl_types::MessageActionTopicEdit {
        title: None,
        icon_emoji_id: None,
        closed: None,
        hidden: None,
    }
}

fn messages() -> Vec<tl_enums::Message> {
    let actions = [
        A::ChatJoinedByRequest,
        A::TopicCreate(tl_types::MessageActionTopicCreate {
            title_missing: false,
            title: "Routes".to_owned(),
            icon_color: 0x6F_B9F0,
            icon_emoji_id: None,
        }),
        A::TopicEdit(tl_types::MessageActionTopicEdit {
            title: Some("Routes and maps".to_owned()),
            ..topic_edit()
        }),
        A::TopicEdit(tl_types::MessageActionTopicEdit {
            closed: Some(true),
            ..topic_edit()
        }),
        A::BoostApply(tl_types::MessageActionBoostApply { boosts: 3 }),
        A::NoForwardsToggle(tl_types::MessageActionNoForwardsToggle {
            prev_value: false,
            new_value: true,
        }),
        A::PaidMessagesPrice(tl_types::MessageActionPaidMessagesPrice {
            broadcast_messages_allowed: false,
            stars: 10,
        }),
    ];
    let mut all: Vec<_> = (1..).zip(actions).map(|(id, a)| service(id, a)).collect();
    all.push(group_message(20, "Where do we meet on Sunday?", false));
    all.reverse();
    all
}

struct Stage {
    widget: HistoryWidget,
    live: LiveSession,
    group: PeerId,
}

#[test]
fn service_messages_from_the_server_have_their_text_in_the_chat() {
    let (_runtime, rpc, live, _, group) = start_live_fixture(100);
    rpc.enqueue_ok(
        tl_fns::messages::GetHistory::CONSTRUCTOR_ID,
        &tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
            inexact: false,
            pts: 100,
            offset_id_offset: None,
            count: 8,
            messages: messages(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    let dir = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from);
    let mut builder = Harness::builder()
        .with_size(Vec2::new(720.0, 520.0))
        .with_step_dt(0.05)
        .with_max_steps(8)
        .allow_missing_glyphs()
        .with_accessibility_check(false);
    if dir.is_some() {
        builder = builder
            .with_pixels_per_point(2.0)
            .renderer(tg_test_support::serialized_wgpu_renderer());
    }
    let mut harness = builder
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, stage: &mut Stage| {
                let _ = stage.widget.show_with_backend(
                    ui,
                    stage.group,
                    &mut stage.live,
                    false,
                    false,
                    false,
                    &Palette::day(),
                    &EnglishStrings,
                );
            },
            Stage {
                widget: HistoryWidget::new(),
                live,
                group,
            },
        );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while harness.state().widget.inner().messages().len() < 8 {
        assert!(std::time::Instant::now() < deadline, "the page never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
        harness.step();
    }
    for _ in 0..8 {
        harness.step();
    }
    let shown: Vec<String> = harness.state().widget.inner().messages()[..7]
        .iter()
        .map(|m| {
            m.service
                .as_ref()
                .expect("a service message")
                .display_text(&m.sender_name)
        })
        .collect();
    assert_eq!(
        shown,
        [
            "Account A was accepted to the group",
            "The topic \"Routes\" was created",
            "Account A renamed the topic to \"Routes and maps\"",
            "Account A closed the topic",
            "Account A boosted the group 3 times",
            "Account A disabled sharing in this chat",
            "Messages now cost 10 Stars each in this group.",
        ]
    );
    if let Some(dir) = dir {
        std::fs::create_dir_all(&dir).expect("create snap dir");
        let picture = harness.render().expect("render");
        picture
            .save(dir.join("service_texts.png"))
            .expect("save snapshot");
    }
}
