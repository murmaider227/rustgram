//! Topics, comments and saved chats show their messages with the list of the chat, and what a
//! person does to a message reaches that message and no other.

use egui::{Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_text::TextWithEntities;

use super::backend::{
    DocumentAttachment, HistoryBackend, HistoryMedia, HistoryMessage, HistoryPeerInfo,
    PhotoAttachment, ReactionCounter, ReplyHeader,
};
use super::mock::MockHistoryStore;
use super::sections_ui::HistorySectionKind;
use super::{HistoryAction, HistoryInnerWidget, HistoryWidget};
use tg_app_core::core_types::dto::inline_media::{InlineMediaDescriptor, PhotoLoadState};
use tg_app_core::history::backend::SendPlace;
use tg_app_core::history::places::COMMENTS_DIVIDER_ID;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind, PeerSummary};

pub(super) const SIZE: Vec2 = Vec2::new(760.0, 900.0);
const WROTE: PeerId = PeerId(4242);
pub(super) const ROOT: MsgId = MsgId(20);
const PHOTO: MsgId = MsgId(1001);
const FILE: MsgId = MsgId(1002);
pub(super) const LINK: MsgId = MsgId(1003);
const ANSWER: MsgId = MsgId(1004);
pub(super) const OWN: MsgId = MsgId(1005);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Topic,
    Comments,
    Saved,
    Scheduled,
}

pub(super) const PLACES: [Place; 3] = [Place::Topic, Place::Comments, Place::Saved];

impl Place {
    pub(super) fn section(self, peer_id: PeerId) -> HistorySectionKind {
        match self {
            Self::Topic => HistorySectionKind::ForumTopicHistory {
                peer_id,
                topic_root_id: ROOT,
            },
            Self::Comments => HistorySectionKind::Replies {
                peer_id,
                root_msg_id: ROOT,
            },
            Self::Saved => HistorySectionKind::SavedSublistHistory {
                peer_id,
                sublist_peer_id: WROTE,
            },
            Self::Scheduled => HistorySectionKind::Scheduled {
                peer_id,
                topic_root_id: None,
            },
        }
    }
}

pub(super) struct Stage {
    pub widget: HistoryWidget,
    pub store: MockHistoryStore,
    pub peer: PeerId,
    actions: Vec<HistoryAction>,
    night: bool,
}

pub(super) fn chat() -> PeerId {
    PeerId(-1_000_000_009_001)
}

pub(super) fn message(id: i32, text: &str) -> HistoryMessage {
    HistoryMessage {
        id: MsgId(id),
        peer_id: chat(),
        from_id: WROTE,
        sender_name: "Robin Vale".to_owned(),
        date_unix: 1_795_300_000 + id * 60,
        text: TextWithEntities::simple(text),
        is_read: true,
        ..HistoryMessage::default()
    }
}

fn picture() -> image::RgbaImage {
    image::RgbaImage::from_fn(320, 200, |x, y| {
        let sky = y < 120;
        let sun = (x as i32 - 240).pow(2) + (y as i32 - 50).pow(2) < 26 * 26;
        image::Rgba(match (sky, sun) {
            (_, true) => [250, 214, 90, 255],
            (true, _) => [96, 160, 220, 255],
            _ => [72, 132, (y % 60) as u8 + 60, 255],
        })
    })
}

fn png(image: &image::RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encode");
    out.into_inner()
}

/// One of everything a person meets in a chat.
pub(super) fn contents() -> Vec<HistoryMessage> {
    let mut photo = message(PHOTO.0, "The view this morning");
    photo.media = Some(HistoryMedia::Photo(PhotoAttachment {
        width: 1280,
        height: 800,
        stripped_thumb: None,
        fallback_rgb: ([0x60, 0xA0, 0xDC], [0x48, 0x84, 0x50]),
        file_name: "view.png".to_owned(),
        size_bytes: 120_000,
    }));
    let mut file = message(FILE.0, "");
    file.media = Some(HistoryMedia::Document(DocumentAttachment {
        file_name: "plan.pdf".to_owned(),
        mime_type: "application/pdf".to_owned(),
        size_bytes: 48_200,
        thumb_rgb: None,
    }));
    let mut link = message(LINK.0, "");
    link.text = crate::history::text_bridge::parse_compose_markdown("https://example.org/notes");
    link.reactions = vec![ReactionCounter {
        emoji: "🔥".to_owned(),
        count: 3,
        chosen: false,
    }];
    let mut answer = message(ANSWER.0, "That one is my favourite");
    answer.reply = Some(ReplyHeader {
        reply_to_msg_id: PHOTO,
        author_name: "Robin Vale".to_owned(),
        author_color_id: 3,
        author_accent: None,
        preview_text: "The view this morning".to_owned(),
        preview_thumb_rgb: None,
        preview_thumb: None,
        preview_colored_len: 0,
        preview_spoilers: Vec::new(),
        preview_italic: false,
        quote_text: None,
    });
    let mut own = message(OWN.0, "Thanks, I read it");
    own.outgoing = true;
    own.from_id = PeerId(1);
    own.sender_name = "Me".to_owned();
    vec![photo, file, link, answer, own]
}

pub(super) fn put(store: &mut MockHistoryStore, place: Place, messages: Vec<HistoryMessage>) {
    let ext = &mut store.ext;
    match place {
        Place::Topic => ext.topic_messages.insert((chat(), ROOT), messages),
        Place::Comments => ext.replies.insert((chat(), ROOT), messages),
        Place::Saved => ext.saved_sublist_messages.insert((chat(), WROTE), messages),
        Place::Scheduled => ext.scheduled.insert(chat(), messages),
    };
}

fn stored(store: &MockHistoryStore, place: Place) -> &Vec<HistoryMessage> {
    match place {
        Place::Topic => &store.ext.topic_messages[&(chat(), ROOT)],
        Place::Comments => &store.ext.replies[&(chat(), ROOT)],
        Place::Saved => &store.ext.saved_sublist_messages[&(chat(), WROTE)],
        Place::Scheduled => &store.ext.scheduled[&chat()],
    }
}

pub(super) fn store_with(place: Place, messages: Vec<HistoryMessage>) -> MockHistoryStore {
    let mut store = MockHistoryStore::new();
    store.register_peer(HistoryPeerInfo {
        summary: PeerSummary {
            id: chat(),
            kind: PeerKind::Group,
            title: "Garden Club".to_owned(),
            initials: "GC".to_owned(),
            avatar_rgb: [0x6C, 0x9F, 0xE0],
            can_send: true,
            is_saved_messages: place == Place::Saved,
            status: String::new(),
            username: None,
            phone_or_link: None,
            about: String::new(),
            muted: false,
        },
        typing_text: None,
        contact_status: None,
        unread_count: 0,
        can_pin: true,
        can_delete: true,
        link_base: "https://t.me/c/9001".to_owned(),
    });
    // The chat itself: the post and one more message.
    store.push_message(chat(), message(ROOT.0, "The post everybody talks about"));
    store.push_message(chat(), message(2000, "Only in the chat"));
    put(&mut store, place, messages);
    store.set_media_descriptor(
        chat(),
        PHOTO,
        InlineMediaDescriptor {
            photo_load: Some(PhotoLoadState::Ready {
                bytes: png(&picture()).into(),
            }),
            ..InlineMediaDescriptor::default()
        },
    );
    store
}

pub(super) fn open_with(
    place: Place,
    store: MockHistoryStore,
    size: Vec2,
    night: bool,
    wgpu: bool,
) -> Harness<'static, Stage> {
    let mut widget = HistoryWidget::new();
    widget.open_section(place.section(chat()));
    let mut builder = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .with_max_steps(8)
        .allow_missing_glyphs()
        .with_accessibility_check(false);
    if wgpu {
        builder = builder.renderer(tg_test_support::serialized_wgpu_renderer());
    }
    let mut harness = builder
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, stage: &mut Stage| {
                let palette = Palette::for_mode(if stage.night {
                    ThemeMode::Night
                } else {
                    ThemeMode::Day
                });
                let action = stage.widget.show_with_backend(
                    ui,
                    stage.peer,
                    &mut stage.store,
                    false,
                    false,
                    false,
                    &palette,
                    &EnglishStrings,
                );
                stage.actions.extend(action);
                // As the window does.
                let _ = stage
                    .widget
                    .show_discard_box(ui, &palette, &mut stage.store);
            },
            Stage {
                widget,
                store,
                peer: chat(),
                actions: Vec::new(),
                night,
            },
        );
    settle(&mut harness);
    harness
}

fn open(place: Place) -> Harness<'static, Stage> {
    open_with(place, store_with(place, contents()), SIZE, false, false)
}

pub(super) fn settle(harness: &mut Harness<'static, Stage>) {
    for _ in 0..16 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub(super) fn shown(harness: &Harness<'static, Stage>) -> Vec<MsgId> {
    let list = harness.state().widget.list();
    list.messages().iter().map(|m| m.id).collect()
}

pub(super) fn click(harness: &mut Harness<'static, Stage>, pos: Pos2, button: PointerButton) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
        harness.step();
    }
    for _ in 0..3 {
        harness.step();
    }
}

pub(super) fn bubble(harness: &Harness<'static, Stage>, id: MsgId) -> egui::Rect {
    harness
        .state()
        .widget
        .list()
        .last_painted_bubble_rect(id)
        .unwrap_or_else(|| panic!("message {} is not on screen", id.0))
}

pub(super) fn menu(harness: &mut Harness<'static, Stage>, id: MsgId, item: &str) {
    let pos = bubble(harness, id).left_bottom() + Vec2::new(24.0, -10.0);
    click(harness, pos, PointerButton::Secondary);
    harness.get_by_label(item).click();
    for _ in 0..4 {
        harness.step();
    }
}

#[test]
fn every_place_shows_photos_files_links_replies_and_reactions() {
    for place in PLACES {
        let mut harness = open(place);
        let ids = shown(&harness);
        assert!(
            ids.ends_with(&[PHOTO, FILE, LINK, ANSWER, OWN]),
            "{place:?}: {ids:?}"
        );
        if place == Place::Comments {
            assert_eq!(ids[..2], [ROOT, COMMENTS_DIVIDER_ID]);
        }
        let runtime = harness.state().widget.media_runtime();
        assert!(
            runtime.decoded_photo_size(PHOTO).is_some(),
            "{place:?}: the picture itself is painted"
        );

        let photo = bubble(&harness, PHOTO);
        click(&mut harness, photo.center(), PointerButton::Primary);
        let file = bubble(&harness, FILE);
        click(&mut harness, file.center(), PointerButton::Primary);
        let link = bubble(&harness, LINK);
        let link_y = [0.3, 0.4, 0.5].map(|part| link.top() + link.height() * part);
        for y in link_y {
            click(
                &mut harness,
                Pos2::new(link.left() + 60.0, y),
                PointerButton::Primary,
            );
        }
        let actions = &harness.state().actions;
        assert!(
            actions.iter().any(|a| matches!(
                a,
                HistoryAction::OpenMedia { peer_id, msg_id: PHOTO, .. } if *peer_id == chat()
            )),
            "{place:?}: {actions:?}"
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                HistoryAction::OpenFile { peer_id, msg_id: FILE, .. } if *peer_id == chat()
            )),
            "{place:?}: {actions:?}"
        );
        assert!(
            actions.iter().any(
                |a| matches!(a, HistoryAction::OpenLink(url) if url.contains("example.org/notes"))
            ),
            "{place:?}: {actions:?}"
        );
    }
}

#[test]
fn a_reaction_and_a_deletion_reach_the_message_of_the_place() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, OWN, "Copy Text");
        let pos = bubble(&harness, OWN).left_bottom() + Vec2::new(24.0, -10.0);
        click(&mut harness, pos, PointerButton::Secondary);
        let emoji = harness.state().store.reaction_strip_emojis(None)[0].clone();
        harness.get_by_label(&emoji).click();
        settle(&mut harness);
        let own = |h: &Harness<'static, Stage>| {
            stored(&h.state().store, place)
                .iter()
                .find(|m| m.id == OWN)
                .cloned()
        };
        let reacted = own(&harness).expect("still there");
        assert_eq!(reacted.reactions.len(), 1, "{place:?}");
        let shown_now = harness.state().widget.list().messages().last().cloned();
        assert_eq!(shown_now.expect("shown").reactions, reacted.reactions);

        menu(&mut harness, OWN, "Delete");
        harness
            .get_all_by_label("Delete")
            .last()
            .expect("the button")
            .click();
        settle(&mut harness);
        assert!(own(&harness).is_none(), "{place:?}");
        assert!(!shown(&harness).contains(&OWN), "{place:?}");
        let chat_now = harness
            .state()
            .store
            .load_slice_around(chat(), MsgId::SHOW_AT_END, 9, 0);
        assert!(chat_now.messages.iter().any(|m| m.id == MsgId(2000)));
    }
}

#[test]
fn a_reply_and_an_edit_use_the_field_of_the_place() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, OWN, "Edit");
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        assert_eq!(field.value().as_deref(), Some("Thanks, I read it"));
        field.click();
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("I read it twice".to_owned()));
        harness.step();
        harness.get_by_label("Save edit").click();
        settle(&mut harness);
        let edited = stored(&harness.state().store, place)
            .iter()
            .find(|m| m.id == OWN)
            .expect("still there");
        assert_eq!(edited.text.text, "I read it twice", "{place:?}");
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        assert_eq!(
            field.value().unwrap_or_default(),
            "",
            "the field is free again"
        );

        let count = stored(&harness.state().store, place).len();
        menu(&mut harness, LINK, "Reply");
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        field.click();
        harness.step();
        harness.event(egui::Event::Text("Good notes".to_owned()));
        settle(&mut harness);
        harness.get_by_label("Send").click();
        settle(&mut harness);
        let all = stored(&harness.state().store, place);
        assert_eq!(all.len(), count + 1, "{place:?}");
        let sent = all.last().expect("sent");
        assert_eq!(sent.text.text, "Good notes");
        assert_eq!(sent.reply.as_ref().map(|r| r.reply_to_msg_id), Some(LINK));
        assert_eq!(shown(&harness).last(), Some(&sent.id), "{place:?}");
    }
}

pub(super) fn many(count: i32) -> Vec<HistoryMessage> {
    (1..=count)
        .map(|i| message(1000 + i, &format!("Message number {i}")))
        .collect()
}

#[test]
fn a_long_place_loads_older_messages_and_jumps_to_the_answered_one() {
    for place in PLACES {
        let mut messages = many(400);
        let answered = MsgId(1010);
        messages[399].reply = contents()[3].reply.clone();
        if let Some(reply) = &mut messages[399].reply {
            reply.reply_to_msg_id = answered;
        }
        let store = store_with(place, messages);
        let mut harness = open_with(place, store, SIZE, false, false);
        let first = shown(&harness).len();
        assert!(
            first < 200,
            "{place:?}: only the end is loaded, not {first}"
        );
        assert_eq!(shown(&harness).last(), Some(&MsgId(1400)));

        harness.state_mut().widget.list_mut().set_scroll_offset(0.0);
        settle(&mut harness);
        let more = shown(&harness).len();
        assert!(more > first, "{place:?}: {more} after {first}");

        harness
            .state_mut()
            .widget
            .list_mut()
            .request_scroll_to_bottom();
        settle(&mut harness);
        assert!(!shown(&harness).contains(&answered), "{place:?}");
        let last = bubble(&harness, MsgId(1400));
        let mut y = last.top() + 6.0;
        while y < last.bottom() && !shown(&harness).contains(&answered) {
            click(
                &mut harness,
                Pos2::new(last.left() + 40.0, y),
                PointerButton::Primary,
            );
            y += 7.0;
        }
        settle(&mut harness);
        assert!(shown(&harness).contains(&answered), "{place:?}");
        let list = harness.state().widget.list();
        assert!(list.painted_message_ids().contains(&answered), "{place:?}");
    }
}

/// `CornerButtons::downClick` in a topic and under a post: after a click on a reply the button goes
/// back to the message with it, and to the end only then.
#[test]
fn the_button_goes_back_to_the_reply_in_a_place_too() {
    for place in PLACES {
        let mut messages = many(120);
        let (answered, with_reply) = (MsgId(1010), MsgId(1060));
        messages[59].reply = contents()[3].reply.clone();
        if let Some(reply) = &mut messages[59].reply {
            reply.reply_to_msg_id = answered;
        }
        let mut harness = open_with(place, store_with(place, messages), SIZE, false, false);
        let kind = tg_app_core::stand_in::types::PeerKind::Group;
        let stage = harness.state_mut();
        let list = stage.widget.list_mut();
        list.jump_to_message(with_reply, &stage.store, kind, 0);
        settle(&mut harness);
        let at = bubble(&harness, with_reply);
        let mut y = at.top() + 6.0;
        while y < at.bottom() && harness.state().widget.list().reply_return().is_none() {
            let pos = Pos2::new(at.left() + 40.0, y);
            click(&mut harness, pos, PointerButton::Primary);
            y += 7.0;
        }
        settle(&mut harness);
        let painted = |harness: &Harness<'static, Stage>, id: MsgId| {
            let list = harness.state().widget.list();
            list.painted_message_ids().contains(&id)
        };
        assert!(
            painted(&harness, answered),
            "{place:?}: at the answered one"
        );

        harness.get_by_label("Scroll to bottom").click();
        settle(&mut harness);
        assert!(
            painted(&harness, with_reply),
            "{place:?}: back at the reply"
        );
        harness.get_by_label("Scroll to bottom").click();
        settle(&mut harness);
        assert!(painted(&harness, MsgId(1120)), "{place:?}: at the end");
    }
}

#[test]
fn messages_that_arrive_change_or_go_are_followed_and_the_view_stays() {
    for place in PLACES {
        let store = store_with(place, many(60));
        let mut harness = open_with(place, store, SIZE, false, false);
        let mut list = stored(&harness.state().store, place).clone();
        list.push(message(1061, "Just arrived"));
        put(&mut harness.state_mut().store, place, list.clone());
        settle(&mut harness);
        assert_eq!(shown(&harness).last(), Some(&MsgId(1061)), "{place:?}");
        assert!(!harness.state().widget.list().show_scroll_down_button());

        // Scrolled up, what is on screen stays where it is.
        let up = harness.state().widget.list().last_scroll_metrics().offset - 900.0;
        harness.state_mut().widget.list_mut().set_scroll_offset(up);
        settle(&mut harness);
        let seen = *harness
            .state()
            .widget
            .list()
            .painted_message_ids()
            .get(3)
            .expect("on screen");
        let at = bubble(&harness, seen).top();
        list.push(message(1062, "And another one"));
        list.retain(|m| m.id != MsgId(1005));
        list[8].text = TextWithEntities::simple("Edited, and now much longer. ".repeat(12));
        put(&mut harness.state_mut().store, place, list);
        settle(&mut harness);
        let ids = shown(&harness);
        assert_eq!(ids.last(), Some(&MsgId(1062)), "{place:?}");
        assert!(!ids.contains(&MsgId(1005)));
        let moved = (bubble(&harness, seen).top() - at).abs();
        assert!(moved < 1.5, "{place:?}: the view moved by {moved}");
    }
}

#[test]
fn leaving_a_place_closes_its_boxes_and_keeps_the_place_of_the_chat() {
    let mut store = store_with(Place::Topic, contents());
    for i in 0..80 {
        store.push_message(chat(), message(3000 + i, "In the chat"));
    }
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    harness
        .state_mut()
        .widget
        .list_mut()
        .set_scroll_offset(300.0);
    settle(&mut harness);
    let offset = harness.state().widget.list().last_scroll_metrics().offset;

    harness
        .state_mut()
        .widget
        .open_section(Place::Topic.section(chat()));
    settle(&mut harness);
    menu(&mut harness, OWN, "Delete");
    assert!(harness.state().widget.delete_box.is_some());
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    assert!(harness.state().widget.delete_box.is_none());
    assert!(
        stored(&harness.state().store, Place::Topic)
            .iter()
            .any(|m| m.id == OWN)
    );
    let back = harness.state().widget.list().last_scroll_metrics().offset;
    assert!((back - offset).abs() < 1.0, "the chat is where it was");
}

#[test]
fn two_lists_of_one_place_both_follow_it() {
    let mut store = store_with(Place::Topic, contents());
    let place = SendPlace::thread(ThreadKey::Topic {
        peer_id: chat(),
        topic_root_id: ROOT,
    });
    let mut lists = [
        HistoryInnerWidget::for_place(place),
        HistoryInnerWidget::for_place(place),
    ];
    for list in &mut lists {
        list.follow_place(chat(), &store, PeerKind::Group);
    }
    let mut all = stored(&store, Place::Topic).clone();
    all.push(message(1006, "For both"));
    put(&mut store, Place::Topic, all);
    for list in &mut lists {
        list.follow_place(chat(), &store, PeerKind::Group);
        assert_eq!(list.messages().last().map(|m| m.id), Some(MsgId(1006)));
    }
}

/// Scheduled messages with the numbers other messages of the chat have.
pub(super) fn scheduled_contents() -> Vec<HistoryMessage> {
    let mut messages = contents();
    messages.retain(|m| m.id != ANSWER);
    for (i, m) in messages.iter_mut().enumerate() {
        m.outgoing = true;
        m.from_id = PeerId(1);
        m.sender_name = "Me".to_owned();
        m.reactions.clear();
        m.extra.scheduled_date = Some(1_795_400_000 + i as i32 * 50_000);
    }
    messages
}

#[test]
fn scheduled_messages_are_sent_moved_and_deleted_without_touching_the_chat() {
    let mut store = store_with(Place::Scheduled, scheduled_contents());
    for id in [PHOTO, FILE, LINK, OWN] {
        store.push_message(chat(), message(id.0, "Already in the chat"));
    }
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    assert_eq!(shown(&harness), [PHOTO, FILE, LINK, OWN]);
    let of_chat = |h: &Harness<'static, Stage>, id: MsgId| {
        let slice = h
            .state()
            .store
            .load_slice_around(chat(), MsgId::SHOW_AT_END, 50, 0);
        slice.messages.into_iter().filter(|m| m.id == id).count()
    };

    assert_eq!(of_chat(&harness, OWN), 1);

    // The picture of the same number in the chat is not this one: nothing opens.
    let photo = bubble(&harness, PHOTO);
    click(&mut harness, photo.center(), PointerButton::Primary);
    assert!(harness.state().actions.is_empty());
    assert!(harness.state().widget.active_toast().is_some());
    let pos = bubble(&harness, OWN).left_bottom() + Vec2::new(24.0, -10.0);
    click(&mut harness, pos, PointerButton::Secondary);
    for absent in ["Reply", "Forward", "Pin"] {
        assert!(harness.query_by_label(absent).is_none(), "{absent}");
    }
    harness.key_press(egui::Key::Escape);
    harness.step();

    menu(&mut harness, OWN, "Delete");
    harness
        .get_all_by_label("Delete")
        .last()
        .expect("the button")
        .click();
    settle(&mut harness);
    assert_eq!(shown(&harness), [PHOTO, FILE, LINK]);
    assert_eq!(of_chat(&harness, OWN), 1, "the message of the chat stays");

    menu(&mut harness, LINK, "Reschedule");
    let schedule = &harness.state().widget.scheduled_section.schedule_box;
    assert!(schedule.is_some());
    harness.state_mut().widget.scheduled_section.schedule_box = None;

    menu(&mut harness, FILE, "Send Now");
    settle(&mut harness);
    assert_eq!(shown(&harness), [PHOTO, FILE, LINK], "it asks first");
    answer(&mut harness, "Send message now?", "Send");
    assert_eq!(shown(&harness), [PHOTO, LINK]);
    assert_eq!(of_chat(&harness, FILE), 2, "it is in the chat now");
}

/// Clicks `button` of the box that asks `question`.
fn answer(harness: &mut Harness<'static, Stage>, question: &str, button: &str) {
    let asked = harness.get_by_label(question).rect();
    let buttons = harness.get_all_by_label(button);
    let of_box = buttons
        .map(|node| node.rect())
        .find(|rect| rect.top() > asked.top() && rect.top() < asked.bottom() + 60.0)
        .expect("the button of the box");
    click(harness, of_box.center(), PointerButton::Primary);
    settle(harness);
}

#[test]
fn selected_scheduled_messages_are_sent_at_once() {
    let store = store_with(Place::Scheduled, scheduled_contents());
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    let select = |harness: &mut Harness<'static, Stage>| {
        menu(harness, OWN, "Select");
        let link = bubble(harness, LINK).left_center() - Vec2::new(60.0, 0.0);
        click(harness, link, PointerButton::Primary);
        let mut selected = harness.state().widget.list().selected_msg_ids();
        selected.sort();
        assert_eq!(selected, [LINK, OWN]);
    };
    select(&mut harness);
    assert!(
        harness.query_by_label_contains("Forward").is_none(),
        "the server does not forward them"
    );
    // From the bar; "Cancel" leaves everything as it is.
    let bar = harness.get_by_label("Send now  2").rect().center();
    click(&mut harness, bar, PointerButton::Primary);
    answer(&mut harness, "Send 2 messages now?", "Cancel");
    assert_eq!(shown(&harness), [PHOTO, FILE, LINK, OWN]);
    assert_eq!(harness.state().widget.list().selected_count(), 2);

    // The question goes with the list it was asked in.
    click(&mut harness, bar, PointerButton::Primary);
    assert!(harness.state().widget.box_over_field());
    go_to(&mut harness, None);
    assert!(
        !harness.state().widget.box_over_field(),
        "the field takes no keys"
    );
    go_to(&mut harness, Some(Place::Scheduled));
    assert!(harness.query_by_label("Send 2 messages now?").is_none());
    select(&mut harness);

    // From the menu over the selection.
    menu(&mut harness, OWN, "Send selected now");
    answer(&mut harness, "Send 2 messages now?", "Send");
    assert_eq!(shown(&harness), [PHOTO, FILE]);
    assert_eq!(harness.state().widget.list().selected_count(), 0);
    let sent = harness
        .state()
        .store
        .load_slice_around(chat(), MsgId::SHOW_AT_END, 10, 0);
    let sent: Vec<MsgId> = sent.messages.iter().map(|m| m.id).collect();
    assert!(
        sent.ends_with(&[LINK, OWN]),
        "in the order of the list: {sent:?}"
    );
}

#[test]
fn selected_scheduled_messages_get_a_new_time_and_keep_their_order() {
    let mut contents = scheduled_contents();
    // An album is moved as one.
    for m in contents.iter_mut().filter(|m| [FILE, LINK].contains(&m.id)) {
        m.extra.grouped_id = Some(5);
        m.media = contents_photo();
    }
    let store = store_with(Place::Scheduled, contents);
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    {
        let list = harness.state_mut().widget.list_mut();
        for id in [OWN, LINK, FILE] {
            list.toggle_select_message(id);
        }
    }
    harness.step();
    menu(&mut harness, OWN, "Reschedule Selected");
    let opened = &mut harness.state_mut().widget.scheduled_section.schedule_box;
    let opened = opened.as_mut().expect("the box");
    opened.selected.minute = 59;
    let at = opened.confirm_timestamp().expect("a time").to_time_id();
    harness.step();
    harness.get_by_label("Reschedule").click();
    settle(&mut harness);
    let store = &harness.state().store;
    let time_of = |id: MsgId| {
        let all = stored(store, Place::Scheduled).iter();
        let mut found = all.filter(|m| m.id == id);
        found.next().and_then(|m| m.extra.scheduled_date)
    };
    assert_eq!(time_of(FILE), Some(at));
    assert_eq!(time_of(LINK), Some(at));
    assert_eq!(time_of(OWN), Some(at + 1), "after the album, as before");
    assert_eq!(harness.state().widget.list().selected_count(), 0);

    // More than 20 are too many (`kRescheduleLimit`).
    let mut many = many(21);
    for (i, m) in many.iter_mut().enumerate() {
        m.outgoing = true;
        m.extra.scheduled_date = Some(1_795_400_000 + i as i32);
    }
    let ids: Vec<MsgId> = many.iter().map(|m| m.id).collect();
    let store = store_with(Place::Scheduled, many);
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    for &id in &ids {
        harness
            .state_mut()
            .widget
            .list_mut()
            .toggle_select_message(id);
    }
    harness.step();
    let last = bubble(&harness, ids[20]).center();
    click(&mut harness, last, PointerButton::Secondary);
    assert!(harness.query_by_label("Send selected now").is_some());
    assert!(harness.query_by_label("Reschedule Selected").is_none());
}

/// The scheduled messages over their chat, as a person comes there.
fn open_scheduled_over_chat(store: MockHistoryStore) -> Harness<'static, Stage> {
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    let section = Place::Scheduled.section(chat());
    harness.state_mut().widget.open_section(section);
    settle(&mut harness);
    harness
}

fn contents_photo() -> Option<HistoryMedia> {
    let of_photo = contents().into_iter().find(|m| m.id == PHOTO);
    of_photo.and_then(|m| m.media)
}

#[test]
fn links_of_scheduled_messages_lead_somewhere() {
    use super::backend::ReplyLink;
    use tg_text::{EntityInText, EntityType};
    let linked = |m: &mut HistoryMessage, kind, text: &str| {
        let len = text.encode_utf16().count() as i32;
        let entity = EntityInText::new(kind, 0, len);
        m.text = TextWithEntities::with_entities(text, vec![entity]);
    };
    let opened = || {
        let mut contents = scheduled_contents();
        for m in &mut contents {
            m.reply = None;
            if m.id == LINK {
                m.extra.link_preview = None;
                linked(m, EntityType::BotCommand, "/water_the_garden");
            }
            if m.id == OWN {
                linked(m, EntityType::Hashtag, "#water_the_garden");
            }
            if m.id == PHOTO {
                m.media = None;
                m.text = TextWithEntities::simple("What a view over the garden");
                m.reply = contents_reply();
                m.extra.reply_link = Some(ReplyLink::Story {
                    peer_id: WROTE,
                    story_id: 7,
                });
            }
        }
        let mut store = store_with(Place::Scheduled, contents);
        store.push_message(chat(), message(ROOT.0, "The first bed"));
        open_scheduled_over_chat(store)
    };
    let start = |harness: &Harness<'static, Stage>, id| {
        bubble(harness, id).left_top() + Vec2::new(40.0, 18.0)
    };

    let mut harness = opened();
    let at = start(&harness, OWN);
    click(&mut harness, at, PointerButton::Primary);
    settle(&mut harness);
    let widget = &harness.state().widget;
    let section = widget.active_section();
    assert!(widget.is_chat_search_open(), "searched? {section:?}");
    assert_eq!(widget.chat_search().query, "#water_the_garden");

    let mut harness = opened();
    let at = start(&harness, LINK);
    click(&mut harness, at, PointerButton::Primary);
    settle(&mut harness);
    let widget = &harness.state().widget;
    assert!(widget.schedule_box().is_some(), "the command gets a time");

    let mut harness = opened();
    let at = start(&harness, PHOTO);
    click(&mut harness, at, PointerButton::Primary);
    settle(&mut harness);
    let actions = &harness.state().actions;
    assert!(
        actions.iter().any(|a| matches!(
            a,
            HistoryAction::OpenStory {
                peer_id: WROTE,
                story_id: 7
            }
        )),
        "{actions:?}"
    );
}

fn contents_reply() -> Option<ReplyHeader> {
    contents().into_iter().find_map(|m| m.reply)
}

#[test]
fn a_scheduled_answer_leads_to_the_message_in_the_chat() {
    let mut contents = scheduled_contents();
    for m in &mut contents {
        m.reply = None;
        if m.id == OWN {
            let mut reply = contents_reply().expect("one has it");
            // The number is also one of this list.
            reply.reply_to_msg_id = FILE;
            m.reply = Some(reply);
        }
    }
    let mut store = store_with(Place::Scheduled, contents);
    store.push_message(chat(), message(FILE.0, "It is about this"));
    let mut harness = open_scheduled_over_chat(store);
    let at = bubble(&harness, OWN).left_top() + Vec2::new(40.0, 18.0);
    click(&mut harness, at, PointerButton::Primary);
    settle(&mut harness);
    let widget = &harness.state().widget;
    assert!(widget.active_section().is_none(), "the chat is shown");
    let texts: Vec<&str> = widget
        .list()
        .messages()
        .iter()
        .map(|m| m.text.text.as_str())
        .collect();
    assert!(texts.contains(&"It is about this"), "{texts:?}");
}

#[test]
fn escape_ends_what_was_begun_in_a_place_before_the_place_closes() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, LINK, "Reply");
        menu(&mut harness, FILE, "Select");
        assert_eq!(harness.state().widget.list().selected_count(), 1);
        let widget = &mut harness.state_mut().widget;
        assert!(widget.escape_in_place(), "{place:?}: the selection");
        assert_eq!(widget.list().selected_count(), 0);
        assert!(widget.escape_in_place(), "{place:?}: the reply");
        assert!(!widget.escape_in_place(), "{place:?}: the place itself");
    }
}

#[test]
fn messages_of_a_place_can_be_selected_copied_and_forwarded() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, FILE, "Select");
        let link = bubble(&harness, LINK).right_center() + Vec2::new(60.0, 0.0);
        click(&mut harness, link, PointerButton::Primary);
        assert_eq!(
            harness.state().widget.list().selected_msg_ids(),
            [FILE, LINK]
        );
        harness.get_by_label("Forward  2").click();
        settle(&mut harness);
        let actions = &harness.state().actions;
        assert!(
            actions.iter().any(|a| matches!(
                a,
                HistoryAction::ForwardMessages { from_peer, msg_ids, .. }
                    if *from_peer == chat() && *msg_ids == [FILE, LINK]
            )),
            "{place:?}: {actions:?}"
        );
        assert_eq!(harness.state().widget.list().selected_count(), 0);
    }
}

#[test]
fn a_refusal_in_the_scheduled_list_is_told_and_nothing_goes() {
    let mut store = store_with(Place::Scheduled, scheduled_contents());
    store.ext.refuse_scheduled = Some("RPC error 400: SCHEDULE_DATE_TOO_LATE".to_owned());
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    menu(&mut harness, OWN, "Delete");
    harness
        .get_all_by_label("Delete")
        .last()
        .expect("the button")
        .click();
    settle(&mut harness);
    assert_eq!(shown(&harness), [PHOTO, FILE, LINK, OWN]);
    let told = |h: &Harness<'static, Stage>| {
        let toast = h.state().widget.active_toast().unwrap_or_default();
        toast.to_owned()
    };
    assert!(
        told(&harness).starts_with("The message was not deleted."),
        "{}",
        told(&harness)
    );

    menu(&mut harness, OWN, "Reschedule");
    let opened = &mut harness.state_mut().widget.scheduled_section.schedule_box;
    opened.as_mut().expect("the box").selected.minute = 59;
    harness.step();
    harness.get_by_label("Reschedule").click();
    settle(&mut harness);
    let toast = told(&harness);
    assert!(!toast.is_empty() && !toast.contains("RPC"), "{toast}");
    assert!(!toast.starts_with("The message was not deleted."));
}

#[test]
fn translate_is_offered_where_it_works() {
    let translate = tg_lang::tr::lng_context_translate();
    for place in [
        Place::Topic,
        Place::Comments,
        Place::Saved,
        Place::Scheduled,
    ] {
        let contents = if place == Place::Scheduled {
            scheduled_contents()
        } else {
            contents()
        };
        let mut harness = open_with(place, store_with(place, contents), SIZE, false, false);
        harness
            .state_mut()
            .widget
            .apply_core_settings(&tg_core::CoreSettings {
                translate_button_enabled: true,
                ..tg_core::CoreSettings::default()
            });
        settle(&mut harness);
        let pos = bubble(&harness, OWN).left_bottom() + Vec2::new(24.0, -10.0);
        click(&mut harness, pos, PointerButton::Secondary);
        let offered = harness.query_by_label(&translate).is_some();
        assert_eq!(offered, place != Place::Scheduled, "{place:?}");
    }
}

fn type_into(harness: &mut Harness<'static, Stage>, text: &str) {
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text(text.to_owned()));
    // The button changes with the frame after the text.
    harness.step();
    harness.step();
}

fn field(harness: &Harness<'static, Stage>) -> String {
    let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
    field.value().unwrap_or_default()
}

#[test]
fn a_place_whose_first_page_failed_is_not_empty_and_opens_once_it_comes() {
    for place in PLACES {
        let mut store = store_with(place, many(60));
        store.ext.refuse_pages = true;
        // Nothing else happens in the account.
        store.ext.quiet = true;
        let mut harness = open_with(place, store, SIZE, false, false);
        let list = harness.state().widget.list();
        assert!(list.first_page_missing(), "{place:?}: not an empty place");
        harness.state_mut().store.ext.refuse_pages = false;
        settle(&mut harness);
        assert_eq!(shown(&harness).last(), Some(&MsgId(1060)), "{place:?}");
        let list = harness.state().widget.list();
        assert!(!list.show_scroll_down_button(), "{place:?}: at its end");
    }
}

#[test]
fn the_answer_of_a_bot_is_shown_in_the_place_and_closes_with_it() {
    let mut harness = open(Place::Topic);
    let alert = || crate::bots::boxes::BotModalBox::CallbackAlert {
        bot_name: "Garden Bot".to_owned(),
        message: "Watered today".to_owned(),
    };
    harness.state_mut().widget.bot_modal = Some(alert());
    harness.step();
    harness.step();
    assert!(harness.query_by_label_contains("Watered today").is_some());
    let widget = &mut harness.state_mut().widget;
    assert!(widget.escape_in_place(), "the box, not the place");
    assert!(widget.active_bot_modal().is_none());

    widget.bot_modal = Some(alert());
    widget.close_section();
    settle(&mut harness);
    assert!(harness.state().widget.active_bot_modal().is_none());
}

#[test]
fn a_view_once_message_does_not_stay_open_over_another_place() {
    let mut voice = message(1006, "");
    voice.media = Some(HistoryMedia::Voice(super::backend::VoiceAttachment {
        duration_secs: 2,
        waveform_5bit: Vec::new(),
        size_bytes: 16_300,
        is_unread: true,
        transcription: None,
    }));
    voice.extra.ttl_seconds = Some(i32::MAX);
    let mut harness = open(Place::Topic);
    let loading = InlineMediaDescriptor {
        voice_load: Some(tg_app_core::core_types::dto::inline_media::VoiceLoadState::Loading),
        ..InlineMediaDescriptor::default()
    };
    let store = &mut harness.state_mut().store;
    store.set_media_descriptor(chat(), voice.id, loading);
    let layer = super::view_once::ViewOnceLayer::for_message(&voice, "Garden Club");
    assert!(layer.is_some());
    harness.state_mut().widget.view_once = layer;
    harness.step();
    assert!(harness.state().widget.is_view_once_open());
    let other = HistorySectionKind::ForumTopicHistory {
        peer_id: chat(),
        topic_root_id: MsgId(21),
    };
    harness.state_mut().widget.open_section(other);
    harness.step();
    assert!(!harness.state().widget.is_view_once_open());
}

#[test]
fn a_menu_left_open_in_the_chat_is_gone_after_a_place_was_open() {
    let mut harness = open(Place::Topic);
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    let pos = bubble(&harness, MsgId(2000)).left_bottom() + Vec2::new(24.0, -10.0);
    click(&mut harness, pos, PointerButton::Secondary);
    assert!(harness.query_by_label("Reply").is_some());
    let section = Place::Topic.section(chat());
    harness.state_mut().widget.open_section(section);
    settle(&mut harness);
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    assert!(harness.query_by_label("Reply").is_none());
}

#[test]
fn an_unfinished_edit_waits_in_its_place() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, OWN, "Edit");
        type_into(&mut harness, "I read it tw");
        harness.state_mut().widget.close_section();
        settle(&mut harness);
        let widget = &mut harness.state_mut().widget;
        widget.open_section(place.section(chat()));
        settle(&mut harness);
        assert_eq!(field(&harness), "I read it tw", "{place:?}");

        // Saved, and left before the server answered.
        let widget = &mut harness.state_mut().widget;
        let field_of = widget.field_place();
        widget
            .saving_edits
            .saving(field_of, chat(), &widget.compose);
        widget.close_section();
        settle(&mut harness);
        let stage = harness.state_mut();
        let answer = tg_app_core::history::backend::FinishedSubmit {
            peer_id: chat(),
            msg_id: OWN,
            ..Default::default()
        };
        stage
            .widget
            .saving_edits
            .answered(answer.peer_id, answer.msg_id, true, &mut stage.store);
        let widget = &mut harness.state_mut().widget;
        widget.open_section(place.section(chat()));
        settle(&mut harness);
        assert_eq!(field(&harness), "", "{place:?}: the field is free");
    }
}

#[test]
fn an_edit_keeps_what_the_field_cannot_show() {
    use tg_text::{EntityInText, EntityType};
    let mut messages = contents();
    messages[4].text = TextWithEntities {
        text: "Hi 🙂 Ann, see you at tne lake 🙂".to_owned(),
        entities: vec![
            EntityInText::with_data(EntityType::CustomEmoji, 3, 2, "77"),
            EntityInText::with_data(EntityType::MentionName, 6, 3, "4242"),
            EntityInText::new(EntityType::Underline, 11, 19),
            EntityInText::with_data(EntityType::CustomEmoji, 31, 2, "78"),
        ],
    };
    let was = messages[4].text.clone();
    let store = store_with(Place::Topic, messages);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    menu(&mut harness, OWN, "Edit");
    type_into(&mut harness, "Hi 🙂 Ann, see you at the old lake 🙂");
    harness.get_by_label("Save edit").click();
    settle(&mut harness);
    let now = &stored(&harness.state().store, Place::Topic)[4].text;
    let kept: Vec<_> = now
        .entities
        .iter()
        .map(|e| (e.entity_type(), e.offset(), e.length(), e.data()))
        .collect();
    assert_eq!(
        kept,
        [
            (EntityType::CustomEmoji, 3, 2, "77"),
            (EntityType::MentionName, 6, 3, "4242"),
            (EntityType::Underline, 11, 23, ""),
            (EntityType::CustomEmoji, 35, 2, "78"),
        ],
        "{was:?}"
    );
}

#[test]
fn what_is_sent_from_old_messages_is_shown() {
    for place in PLACES {
        let store = store_with(place, many(400));
        let mut harness = open_with(place, store, SIZE, false, false);
        let stage = harness.state_mut();
        let list = stage.widget.list_mut();
        list.jump_to_message(MsgId(1010), &stage.store, PeerKind::Group, 0);
        settle(&mut harness);
        assert!(!shown(&harness).contains(&MsgId(1400)), "{place:?}");
        type_into(&mut harness, "Back again");
        let send = "Send";
        harness.get_by_label(send).click();
        settle(&mut harness);
        let sent = stored(&harness.state().store, place)
            .last()
            .expect("sent")
            .id;
        assert_eq!(shown(&harness).last(), Some(&sent), "{place:?}");
        let _ = bubble(&harness, sent);
    }
}

#[test]
fn a_refused_forward_keeps_the_selection() {
    let mut messages = contents();
    messages[1].extra.ttl_seconds = Some(30);
    let store = store_with(Place::Topic, messages);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    menu(&mut harness, LINK, "Select");
    let file = bubble(&harness, FILE).right_center() + Vec2::new(60.0, 0.0);
    click(&mut harness, file, PointerButton::Primary);
    harness.get_by_label("Forward  2").click();
    settle(&mut harness);
    assert!(harness.state().actions.is_empty());
    assert_eq!(harness.state().widget.list().selected_count(), 2);
}

#[test]
fn a_shortcut_pressed_in_a_place_does_nothing_in_the_chat_later() {
    use super::compose::ComposeShortcut;
    let mut harness = open(Place::Topic);
    let compose = harness.state_mut().widget.compose_mut();
    compose.pending_shortcut = Some(ComposeShortcut::RecordVoice);
    harness.step();
    let compose = harness.state_mut().widget.compose_mut();
    assert_eq!(compose.pending_shortcut, None);
}

#[test]
fn comments_close_when_their_post_is_deleted() {
    let mut store = store_with(Place::Comments, contents());
    store.ext.quiet = true;
    let mut harness = open_with(Place::Comments, store, SIZE, false, false);
    assert!(harness.state().widget.active_section().is_some());
    // The backend gives the comments without the post and without the line under it.
    let list = harness.state_mut().widget.list_mut();
    list.remove_messages(&[ROOT, COMMENTS_DIVIDER_ID], PeerKind::Group);
    harness.step();
    assert_eq!(harness.state().widget.active_section(), None);
}

/// Everything in the plain chat.
fn in_chat(harness: &Harness<'static, Stage>) -> usize {
    let store = &harness.state().store;
    let page = store.load_slice_around(chat(), MsgId::SHOW_AT_END, 50, 0);
    page.messages.len()
}

fn begin(harness: &mut Harness<'static, Stage>, text: &str) {
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    harness.step();
    harness.event(egui::Event::Text(text.to_owned()));
    // The button changes with the frame after the text.
    harness.step();
    harness.step();
}

fn go_to(harness: &mut Harness<'static, Stage>, place: Option<Place>) {
    let widget = &mut harness.state_mut().widget;
    match place {
        Some(place) => widget.open_section(place.section(chat())),
        None => widget.close_section(),
    }
    settle(harness);
}

fn choose_time(harness: &mut Harness<'static, Stage>) {
    harness
        .get_all_by_label("Schedule")
        .last()
        .expect("the button of the box")
        .click();
    settle(harness);
}

fn outgoing() -> Vec<(&'static str, super::field_events::Outgoing)> {
    use super::field_events::Outgoing;
    use super::sections_model::{ContactAttachment, CreatePollRequest, LocationAttachment};
    let media = |media| {
        Outgoing::Messages(vec![super::backend::SendMessageExtended {
            media: Some(media),
            ..Default::default()
        }])
    };
    let poll = CreatePollRequest {
        question: "Tea or coffee?".to_owned(),
        options: vec!["Tea".to_owned(), "Coffee".to_owned()],
        is_anonymous: true,
        multiple_choice: false,
        is_quiz: false,
        correct_option: None,
        explanation: None,
        silent: false,
        schedule_date: None,
    };
    vec![
        ("sticker", Outgoing::Sticker(tg_chat::DocumentId(1))),
        (
            "gif",
            Outgoing::Gif(tg_chat::DocumentId(2), "cat".to_owned()),
        ),
        ("poll", Outgoing::Poll(Box::new((poll, None)), None)),
        ("command", Outgoing::Command("/start".to_owned())),
        (
            "location",
            media(HistoryMedia::Location(LocationAttachment {
                lat: 1.0,
                lon: 2.0,
                venue_title: None,
                venue_address: None,
                live_period_secs: None,
            })),
        ),
        (
            "contact",
            media(HistoryMedia::Contact(ContactAttachment {
                user_id: None,
                first_name: "Mira".to_owned(),
                last_name: String::new(),
                phone_number: "+1".to_owned(),
            })),
        ),
    ]
}

#[test]
fn everything_chosen_over_the_field_goes_to_the_place_as_an_answer_there() {
    for place in PLACES {
        for (what, out) in outgoing() {
            let mut harness = open(place);
            menu(&mut harness, LINK, "Reply");
            let (before, chat_before) = (
                stored(&harness.state().store, place).len(),
                in_chat(&harness),
            );
            let Stage { widget, store, .. } = harness.state_mut();
            let info = store.peer_info(chat()).expect("the chat");
            if what == "poll" {
                // The demo has no polls in its places; the live tests have.
                continue;
            }
            assert!(widget.send_out(out, &info, store, 1.0), "{what}, {place:?}");
            settle(&mut harness);
            let all = stored(&harness.state().store, place);
            assert_eq!(all.len(), before + 1, "{what}, {place:?}");
            let answered = all.last().and_then(|m| m.reply.as_ref());
            assert_eq!(answered.map(|r| r.reply_to_msg_id), Some(LINK), "{what}");
            assert_eq!(in_chat(&harness), chat_before, "{what}, {place:?}");
            let left = harness.state_mut().widget.compose_mut().reply_target();
            assert_eq!(left.0, None, "{what}: the answer went out");
        }
    }
}

#[test]
fn several_lines_and_formatting_are_sent_from_a_place() {
    use tg_text::EntityType;
    for place in PLACES {
        let mut harness = open(place);
        begin(&mut harness, "first");
        harness.key_press_modifiers(Modifiers::SHIFT, egui::Key::Enter);
        harness.event(egui::Event::Text("second".to_owned()));
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::B);
        harness.step();
        harness.key_press(egui::Key::Enter);
        settle(&mut harness);
        let sent = stored(&harness.state().store, place).last().expect("sent");
        assert_eq!(sent.text.text, "first\nsecond", "{place:?}");
        let kinds: Vec<_> = sent.text.entities.iter().map(|e| e.entity_type()).collect();
        assert_eq!(kinds, [EntityType::Bold], "{place:?}");
        assert_eq!(field(&harness), "", "{place:?}");
    }
}

#[test]
fn what_is_typed_stays_with_its_place_and_the_chat() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    begin(&mut harness, "for the chat");
    let stage = harness.state_mut();
    stage
        .widget
        .compose_mut()
        .start_reply(MsgId(2000), "Lead".to_owned(), "Only".to_owned());
    for (place, text) in [
        (Place::Topic, "in the topic"),
        (Place::Comments, "a comment"),
    ] {
        go_to(&mut harness, Some(place));
        assert_eq!(field(&harness), "", "{place:?}");
        begin(&mut harness, text);
    }
    go_to(&mut harness, Some(Place::Scheduled));
    begin(&mut harness, "for tomorrow");
    let expected = [
        (Some(Place::Topic), "in the topic"),
        (Some(Place::Comments), "a comment"),
        (Some(Place::Scheduled), "for tomorrow"),
        (None, "for the chat"),
    ];
    for (place, text) in expected {
        go_to(&mut harness, place);
        assert_eq!(field(&harness), text, "{place:?}");
    }
    let answers = harness.state_mut().widget.compose_mut().reply_target().0;
    assert_eq!(answers, Some(MsgId(2000)), "the reply of the chat");

    // The program ends while a place is open.
    go_to(&mut harness, Some(Place::Topic));
    begin(&mut harness, ", more");
    let Stage { widget, store, .. } = harness.state_mut();
    widget.save_unsent(store);
    let kept = |thread| store.load_rich_draft(thread).map(|d| d.text.text);
    let topic = ThreadKey::Topic {
        peer_id: chat(),
        topic_root_id: ROOT,
    };
    assert!(kept(topic).is_some_and(|text| text.contains(", more")));
    let of_chat = kept(ThreadKey::Main(chat()));
    assert_eq!(of_chat.as_deref(), Some("for the chat"));
}

#[test]
fn a_recording_ends_with_its_place_and_goes_nowhere_else() {
    // From a place to the chat, from the chat to a place, and from one place to another.
    let ways = [
        (Some(Place::Topic), None),
        (None, Some(Place::Topic)),
        (Some(Place::Topic), Some(Place::Comments)),
    ];
    for (from, to) in ways {
        for round in [false, true] {
            let mut harness = open(Place::Comments);
            go_to(&mut harness, from);
            if round {
                let now = harness.ctx.input(|i| i.time);
                let compose = harness.state_mut().widget.compose_mut();
                compose.round_video_recorder.start(now, true);
            } else {
                harness.get_by_label("Record voice message").click();
            }
            harness.step();
            harness.step();
            assert!(harness.state_mut().widget.compose_mut().is_recording());
            let before = in_chat(&harness);
            go_to(&mut harness, to);
            for place in [to, from] {
                go_to(&mut harness, place);
                let compose = harness.state_mut().widget.compose_mut();
                assert!(!compose.is_recording(), "{from:?} to {to:?}, in {place:?}");
            }
            assert_eq!(in_chat(&harness), before, "{from:?} to {to:?}");
        }
    }
}

#[test]
fn a_voice_message_is_sent_from_the_place_it_was_recorded_in() {
    for place in PLACES {
        let mut harness = open(place);
        harness.get_by_label("Record voice message").click();
        for _ in 0..30 {
            harness.step();
        }
        let (before, chat_before) = (
            stored(&harness.state().store, place).len(),
            in_chat(&harness),
        );
        harness.get_by_label("Send voice message").click();
        settle(&mut harness);
        let all = stored(&harness.state().store, place);
        assert_eq!(all.len(), before + 1, "{place:?}");
        let sent = all.last().and_then(|m| m.media.as_ref());
        assert!(matches!(sent, Some(HistoryMedia::Voice(_))), "{sent:?}");
        assert_eq!(in_chat(&harness), chat_before);
    }
}

#[test]
fn a_box_opened_from_a_field_belongs_to_its_place() {
    let mut harness = open(Place::Topic);
    harness.state_mut().widget.poll_box = Some(super::compose_boxes::CreatePollBoxState::new());
    go_to(&mut harness, None);
    assert!(harness.state().widget.poll_box.is_none(), "not in the chat");
    harness.state_mut().widget.contact_box =
        Some(super::compose_boxes::ShareContactBoxState::new(Vec::new()));
    go_to(&mut harness, Some(Place::Topic));
    assert!(
        harness.state().widget.contact_box.is_none(),
        "not in the topic"
    );
    go_to(&mut harness, None);
    assert!(
        harness.state().widget.contact_box.is_some(),
        "the chat has it"
    );
}

#[test]
fn a_poll_half_made_waits_with_its_place() {
    let mut harness = open(Place::Topic);
    let mut poll = super::compose_boxes::CreatePollBoxState::new();
    poll.question = "Tea or coffee?".to_owned();
    harness.state_mut().widget.open_create_poll_box(poll);
    settle(&mut harness);
    go_to(&mut harness, None);
    assert!(harness.state().widget.poll_box.is_none(), "not in the chat");
    go_to(&mut harness, Some(Place::Topic));
    let back = harness.state().widget.poll_box.as_ref();
    assert_eq!(back.map(|b| b.question.as_str()), Some("Tea or coffee?"));
}

#[test]
fn a_forward_bar_of_the_chat_is_not_in_its_topic() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_forward(PeerId(7), vec![MsgId(3)], "1 message".to_owned());
    go_to(&mut harness, Some(Place::Topic));
    begin(&mut harness, "only this");
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    let sent = stored(&harness.state().store, Place::Topic).last();
    assert_eq!(sent.map(|m| m.text.text.as_str()), Some("only this"));
    go_to(&mut harness, None);
    let mode = &harness.state_mut().widget.compose_mut().mode;
    assert!(
        matches!(mode, super::compose::ComposeMode::Forward { .. }),
        "{mode:?}"
    );
}

#[test]
fn everything_in_the_scheduled_list_asks_for_its_time_first() {
    let scheduled = |h: &Harness<'static, Stage>| stored(&h.state().store, Place::Scheduled).len();
    let store = || store_with(Place::Scheduled, scheduled_contents());
    let list = || open_with(Place::Scheduled, store(), SIZE, false, false);

    // The text stays in the field until then, also when no time is chosen.
    let mut harness = list();
    let before = scheduled(&harness);
    begin(&mut harness, "tomorrow");
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    assert_eq!(scheduled(&harness), before);
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    assert_eq!(field(&harness), "tomorrow");
    harness.get_by_label("Schedule").click();
    settle(&mut harness);
    choose_time(&mut harness);
    assert_eq!(scheduled(&harness), before + 1);
    assert_eq!(field(&harness), "");
    let sent = stored(&harness.state().store, Place::Scheduled).last();
    assert!(sent.is_some_and(|m| m.extra.scheduled_date.is_some()));

    for (what, out) in outgoing() {
        let mut harness = list();
        let chat_before = in_chat(&harness);
        let Stage { widget, store, .. } = harness.state_mut();
        let info = store.peer_info(chat()).expect("the chat");
        assert!(!widget.send_out(out, &info, store, 1.0), "{what}: not yet");
        settle(&mut harness);
        assert_eq!(scheduled(&harness), before, "{what}");
        choose_time(&mut harness);
        assert_eq!(scheduled(&harness), before + 1, "{what}");
        assert_eq!(in_chat(&harness), chat_before, "{what}");
    }

    // A voice message waits, paused, and is still there when the box is cancelled.
    let mut harness = list();
    harness.get_by_label("Record voice message").click();
    for _ in 0..30 {
        harness.step();
    }
    harness.get_by_label("Send voice message").click();
    settle(&mut harness);
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    assert!(compose.voice_recorder.is_paused());
    harness.get_by_label("Send voice message").click();
    settle(&mut harness);
    choose_time(&mut harness);
    assert_eq!(scheduled(&harness), before + 1);
    let all = stored(&harness.state().store, Place::Scheduled);
    assert!(matches!(
        all.last().and_then(|m| m.media.as_ref()),
        Some(HistoryMedia::Voice(_))
    ));
}

#[test]
fn a_closed_topic_has_no_field_and_takes_nothing() {
    let mut store = store_with(Place::Topic, contents());
    let mut topic = store.forum_topics(super::mock_ext::DEMO_FORUM_PEER_ID)[0].clone();
    (topic.root_id, topic.is_closed) = (ROOT, true);
    store.ext.forum_topics.insert(chat(), vec![topic]);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    assert!(
        harness
            .query_by_role(egui::accesskit::Role::MultilineTextInput)
            .is_none()
    );
    // "via @bot" writes nothing into the field that is not there.
    {
        let Stage { widget, store, .. } = harness.state_mut();
        widget.compose_mut().append_text("kept");
        let info = tg_app_core::history::backend::HistoryBackend::peer_info(store, chat());
        let link = tg_ui::entity_link::EntityLink::InlineBot("gif".to_owned());
        let info = info.expect("the group");
        let action = widget.handle_entity_link(MsgId(1), link, chat(), &info, store, 1.0);
        assert_eq!(action, None);
        assert_eq!(widget.compose_mut().text, "kept");
        widget.compose_mut().text.clear();
    }
    let before = stored(&harness.state().store, Place::Topic).len();
    let Stage { widget, store, .. } = harness.state_mut();
    assert!(!widget.is_field_shown());
    assert!(!widget.send_sticker(tg_chat::DocumentId(1), store, 1.0));
    settle(&mut harness);
    assert_eq!(stored(&harness.state().store, Place::Topic).len(), before);
}

#[test]
fn a_tag_that_is_searched_in_the_chat_closes_the_topic_over_it() {
    // `MainWidget::searchMessages`, `closeFirstSection`.
    let store = store_with(Place::Topic, contents());
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let widget = &mut harness.state_mut().widget;
    widget.search_on_open(chat(), "#build".to_owned());
    settle(&mut harness);
    let widget = &harness.state().widget;
    assert!(widget.is_chat_search_open());
    assert_eq!(widget.chat_search().query, "#build");
}

#[test]
fn slow_mode_of_the_chat_counts_in_its_topics() {
    let mut store = store_with(Place::Topic, contents());
    let wait = super::sections_model::SlowModeState {
        seconds: 60,
        next_send_unix: i64::MAX,
    };
    store.ext.slow_mode.insert(chat(), wait);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let before = stored(&harness.state().store, Place::Topic).len();
    begin(&mut harness, "too soon");
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    let Stage { widget, store, .. } = harness.state_mut();
    assert!(!widget.send_sticker(tg_chat::DocumentId(1), store, 1.0));
    settle(&mut harness);
    assert_eq!(stored(&harness.state().store, Place::Topic).len(), before);
    assert_eq!(field(&harness), "too soon", "nothing typed is lost");
    let told = harness.state().widget.active_toast().unwrap_or_default();
    assert!(told.starts_with("Slow mode"), "{told}");
}

#[test]
fn a_refused_message_is_back_in_the_field_of_its_place() {
    for place in PLACES {
        let mut harness = open(place);
        menu(&mut harness, LINK, "Reply");
        begin(&mut harness, "not allowed");
        harness
            .state_mut()
            .store
            .refuse_sends("RPC error 400: CHAT_WRITE_FORBIDDEN");
        harness.key_press(egui::Key::Enter);
        settle(&mut harness);
        assert_eq!(field(&harness), "not allowed", "{place:?}");
        let compose = harness.state_mut().widget.compose_mut();
        assert_eq!(compose.reply_target().0, Some(LINK), "{place:?}");
        go_to(&mut harness, None);
        assert_eq!(field(&harness), "", "{place:?}: not in the chat");
    }
}

/// Another chat than [`chat`], in the same store.
fn next_chat(harness: &mut Harness<'static, Stage>) -> PeerId {
    let next = PeerId(-1_000_000_009_002);
    let store = &mut harness.state_mut().store;
    let mut info = store.peer_info(chat()).expect("the chat");
    info.summary.id = next;
    info.summary.title = "Book Club".to_owned();
    store.register_peer(info);
    store.push_message(next, message(2000, "Only in the next chat"));
    next
}

#[test]
fn a_box_of_one_chat_does_nothing_in_the_next() {
    use super::compose_boxes::{CreatePollBoxState, ScheduleBoxMode, ScheduleBoxState};
    use super::field_events::Outgoing;
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    let next = next_chat(&mut harness);
    let Stage { widget, store, .. } = harness.state_mut();
    let info = store.peer_info(chat()).expect("the chat");
    let (_, poll) = outgoing().remove(2);
    let Outgoing::Poll(poll, _) = poll else {
        panic!("a poll");
    };
    let made_in = Some(Box::new(CreatePollBoxState::new()));
    widget.ask_time(Outgoing::Poll(poll, made_in), &info, store);
    widget.open_create_todo_box();
    let mine = store.load_slice_around(chat(), MsgId(2000), 1, 0).messages;
    let chosen = vec![MsgId(2000)];
    widget.delete_box = Some(widget.delete_box_for(chosen, &info, false, 1_795_300_000, store));
    assert!(!mine.is_empty());

    harness.state_mut().peer = next;
    settle(&mut harness);
    let widget = &mut harness.state_mut().widget;
    assert!(
        widget.schedule_box.is_none(),
        "the time is asked for a poll"
    );
    assert!(widget.todo_box.is_none(), "the checklist");
    assert!(
        widget.delete_box.is_none(),
        "deletes a message of that number"
    );
    assert!(widget.poll_box.is_none());
    // A time that is asked for later is not for what was begun in the other chat.
    let mode = ScheduleBoxMode::ScheduleMessage;
    widget.open_schedule_box(ScheduleBoxState::new(
        mode,
        1_795_300_000,
        false,
        "Book Club",
    ));
    settle(&mut harness);
    choose_time(&mut harness);
    let store = &harness.state().store;
    assert!(store.ext.scheduled.get(&next).is_none_or(Vec::is_empty));
}

#[test]
fn a_key_for_a_box_does_not_reach_the_field_under_it() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    begin(&mut harness, "for tomorrow");
    let compose = harness.state_mut().widget.compose_mut();
    compose.pending_shortcut = Some(super::compose::ComposeShortcut::Schedule);
    settle(&mut harness);
    assert!(harness.state().widget.schedule_box().is_some());
    let before = in_chat(&harness);
    let later = |h: &Harness<'static, Stage>| {
        h.state()
            .store
            .ext
            .scheduled
            .get(&chat())
            .map_or(0, Vec::len)
    };
    let waiting = later(&harness);
    harness.event(egui::Event::Text("?".to_owned()));
    harness.step();
    assert_eq!(field(&harness), "for tomorrow");
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    assert_eq!(in_chat(&harness), before, "not sent at once");
    assert_eq!(
        later(&harness),
        waiting + 1,
        "Enter is the button of the box"
    );
    assert_eq!(field(&harness), "");
    // The field has the keys again.
    harness.event(egui::Event::Text("next".to_owned()));
    harness.step();
    assert_eq!(field(&harness), "next");

    // A recording does not begin under a box.
    let widget = &mut harness.state_mut().widget;
    widget.compose_mut().text.clear();
    widget.open_create_poll_box(super::compose_boxes::CreatePollBoxState::new());
    settle(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    compose.pending_shortcut = Some(super::compose::ComposeShortcut::RecordVoice);
    settle(&mut harness);
    assert!(!harness.state_mut().widget.compose_mut().is_recording());
}

#[test]
fn an_edit_is_saved_and_never_sent_as_a_new_message() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    let compose = harness.state_mut().widget.compose_mut();
    compose.text = "typed before".to_owned();
    harness.step();
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_edit(MsgId(2000), "an edit".to_owned(), "old".to_owned());
    settle(&mut harness);
    let before = in_chat(&harness);
    harness.get_by_label("Save edit").click_secondary();
    settle(&mut harness);
    assert!(
        harness
            .query_by_label(&tg_lang::tr::lng_schedule_message())
            .is_none()
    );
    let Stage { widget, store, .. } = harness.state_mut();
    let info = store.peer_info(chat()).expect("the chat");
    widget.ask_time(super::field_events::Outgoing::Field, &info, store);
    assert!(widget.schedule_box.is_none());
    assert_eq!(field(&harness), "an edit");
    assert_eq!(in_chat(&harness), before);
}

#[test]
fn forwards_are_sent_later_with_their_text() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    begin(&mut harness, "look at this");
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_forward(chat(), vec![MsgId(2000)], "1 message".to_owned());
    compose.pending_shortcut = Some(super::compose::ComposeShortcut::Schedule);
    settle(&mut harness);
    choose_time(&mut harness);
    let later: Vec<String> = stored(&harness.state().store, Place::Scheduled)
        .iter()
        .map(|m| m.text.text.clone())
        .collect();
    assert_eq!(later, ["Only in the chat", "look at this"]);
    let compose = harness.state_mut().widget.compose_mut();
    assert_eq!(compose.mode, super::compose::ComposeMode::Normal);
    assert_eq!(field(&harness), "");
}

#[test]
fn a_recorded_video_is_not_lost_when_no_time_is_chosen() {
    let store = || store_with(Place::Scheduled, scheduled_contents());
    let mut harness = open_with(Place::Scheduled, store(), SIZE, false, false);
    let now = harness.ctx.input(|i| i.time);
    let compose = harness.state_mut().widget.compose_mut();
    compose.round_video_recorder.start(now, true);
    settle(&mut harness);
    let send = harness
        .ctx
        .read_response(egui::Id::unique("tg_rv_send"))
        .expect("the button of the camera")
        .rect;
    click(&mut harness, send.center(), PointerButton::Primary);
    settle(&mut harness);
    let before = stored(&harness.state().store, Place::Scheduled).len();
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    // As for a voice message: thrown away only when that is wanted.
    let asked = tg_lang::tr::lng_record_listen_cancel_sure_round();
    assert!(harness.query_by_label(&asked).is_some());
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    choose_time(&mut harness);
    let all = stored(&harness.state().store, Place::Scheduled);
    assert_eq!(all.len(), before + 1);
    let sent = all.last().and_then(|m| m.media.as_ref());
    assert!(
        matches!(sent, Some(HistoryMedia::RoundVideo(_))),
        "{sent:?}"
    );
}

#[test]
fn a_command_typed_for_later_stays_when_no_time_is_chosen() {
    use super::field_events::Outgoing;
    let store = || store_with(Place::Scheduled, scheduled_contents());
    let mut harness = open_with(Place::Scheduled, store(), SIZE, false, false);
    begin(&mut harness, "/start now");
    let Stage { widget, store, .. } = harness.state_mut();
    let info = store.peer_info(chat()).expect("the chat");
    let chosen = Outgoing::Typed(Box::new(Outgoing::Command("/start".to_owned())));
    widget.send_out(chosen, &info, store, 1.0);
    settle(&mut harness);
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    assert_eq!(field(&harness), "/start now");
    // It goes with the command once that has its time.
    let Stage { widget, store, .. } = harness.state_mut();
    let before = stored(store, Place::Scheduled).len();
    let chosen = Outgoing::Typed(Box::new(Outgoing::Command("/start".to_owned())));
    widget.send_out(chosen, &info, store, 1.0);
    settle(&mut harness);
    choose_time(&mut harness);
    assert_eq!(field(&harness), "");
    let store = &harness.state().store;
    assert_eq!(stored(store, Place::Scheduled).len(), before + 1);
}

#[test]
fn escape_closes_the_box_with_the_new_time_before_the_list() {
    let store = store_with(Place::Scheduled, scheduled_contents());
    let mut harness = open_with(Place::Scheduled, store, SIZE, false, false);
    let of = stored(&harness.state().store, Place::Scheduled)[0].id;
    menu(&mut harness, of, "Reschedule");
    let widget = &mut harness.state_mut().widget;
    assert!(widget.scheduled_section.schedule_box.is_some());
    assert!(widget.escape_in_place(), "the box, not the list");
    assert!(widget.scheduled_section.schedule_box.is_none());
}

#[test]
fn slow_mode_of_the_discussion_group_counts_for_files_in_comments() {
    use super::attach_desk::refusal;
    use super::file_entry::FilePlace;
    let group = PeerId(-1_000_000_009_003);
    let mut store = store_with(Place::Comments, contents());
    store.ext.discussion_groups.insert(chat(), group);
    let wait = super::sections_model::SlowModeState {
        seconds: 60,
        next_send_unix: i64::MAX,
    };
    store.ext.slow_mode.insert(group, wait);
    let thread = ThreadKey::Replies {
        peer_id: chat(),
        root_msg_id: ROOT,
    };
    let place = FilePlace::of(SendPlace::thread(thread));
    let files = tg_chat::media_prepare::PreparedList::default();
    assert!(refusal(place, &files, None, &store, 1_795_300_000).is_some());
}

#[test]
fn who_runs_the_topics_writes_into_a_closed_one() {
    let mut store = store_with(Place::Topic, contents());
    let mut topic = store.forum_topics(super::mock_ext::DEMO_FORUM_PEER_ID)[0].clone();
    (topic.root_id, topic.is_closed) = (ROOT, true);
    store.ext.forum_topics.insert(chat(), vec![topic]);
    store.ext.manages_topics = true;
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let before = stored(&harness.state().store, Place::Topic).len();
    begin(&mut harness, "closed, but not for me");
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    let all = stored(&harness.state().store, Place::Topic);
    assert_eq!(all.len(), before + 1);
}

#[test]
fn nothing_is_recorded_out_of_sight() {
    // The topic is closed by somebody while a voice message is recorded in it.
    let mut store = store_with(Place::Topic, contents());
    let mut topic = store.forum_topics(super::mock_ext::DEMO_FORUM_PEER_ID)[0].clone();
    topic.root_id = ROOT;
    store.ext.forum_topics.insert(chat(), vec![topic.clone()]);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    harness.get_by_label("Record voice message").click();
    settle(&mut harness);
    topic.is_closed = true;
    let topics = &mut harness.state_mut().store.ext.forum_topics;
    topics.insert(chat(), vec![topic.clone()]);
    settle(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    assert!(!compose.is_recording() || compose.voice_recorder.is_paused());
    // What was said until then is there when the topic opens again.
    topic.is_closed = false;
    let topics = &mut harness.state_mut().store.ext.forum_topics;
    topics.insert(chat(), vec![topic]);
    settle(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    assert!(compose.voice_recorder.is_paused());

    // The search takes the place of the field.
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    harness.get_by_label("Record voice message").click();
    settle(&mut harness);
    harness.state_mut().widget.open_chat_search();
    settle(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    assert!(!compose.is_recording() || compose.voice_recorder.is_paused());
}

#[test]
fn whom_to_send_as_is_the_same_in_a_topic_and_its_chat() {
    let mut harness = open(Place::Topic);
    let me = PeerId(77);
    // The chat was open before, with another choice.
    go_to(&mut harness, None);
    harness.state_mut().widget.compose_mut().send_as.selected = Some(PeerId(5));
    go_to(&mut harness, Some(Place::Topic));
    let Stage { widget, store, .. } = harness.state_mut();
    store.save_default_send_as(chat(), me).expect("saved");
    widget.compose_mut().send_as.selected = Some(me);
    go_to(&mut harness, None);
    let compose = harness.state_mut().widget.compose_mut();
    assert_eq!(compose.send_as.selected, Some(me));
}

/// The server refused the choice and the session went back: the field does not send on as the one
/// who was refused.
#[test]
fn a_sender_who_was_refused_is_not_chosen_in_the_field() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    let (me, club) = (PeerId(5), PeerId(77));
    for before in [Some(me), None] {
        let Stage { widget, store, .. } = harness.state_mut();
        store.ext.default_send_as.insert(chat(), club);
        widget.compose_mut().send_as.selected = Some(club);
        harness.step();
        let store = &mut harness.state_mut().store;
        match before {
            Some(before) => store.ext.default_send_as.insert(chat(), before),
            None => store.ext.default_send_as.remove(&chat()),
        };
        harness.step();
        let compose = harness.state_mut().widget.compose_mut();
        assert_eq!(compose.send_as.selected, before);
    }
}

#[test]
fn the_text_under_forwards_is_sent_as_who_was_chosen() {
    let mut harness = open(Place::Topic);
    go_to(&mut harness, None);
    let club = PeerId(77);
    let Stage { widget, store, .. } = harness.state_mut();
    let who = super::sections_model::SendAsPeer {
        peer_id: club,
        title: "The Club".to_owned(),
        subtitle: String::new(),
        avatar_rgb: [1, 2, 3],
        is_channel: true,
    };
    store.ext.send_as_peers.insert(chat(), vec![who]);
    widget.compose_mut().send_as.selected = Some(club);
    begin(&mut harness, "from all of us");
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_forward(chat(), vec![MsgId(2000)], "1 message".to_owned());
    harness.step();
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    let page = harness
        .state()
        .store
        .load_slice_around(chat(), MsgId::SHOW_AT_END, 5, 0);
    let sent = page.messages.last().expect("sent");
    assert_eq!(sent.text.text, "from all of us");
    let name = sent.extra.send_as_name.as_deref();
    assert_eq!(name, Some("The Club"));
}

#[test]
fn refused_forwards_and_their_text_are_back() {
    let mut harness = open(Place::Topic);
    begin(&mut harness, "look at this");
    let Stage { widget, store, .. } = harness.state_mut();
    let bar = vec![MsgId(2000)];
    widget
        .compose_mut()
        .start_forward(chat(), bar.clone(), "1 message".to_owned());
    store.refuse_sends("RPC error 400: CHAT_WRITE_FORBIDDEN");
    harness.step();
    harness.key_press(egui::Key::Enter);
    settle(&mut harness);
    assert_eq!(field(&harness), "look at this");
    let mode = &harness.state_mut().widget.compose_mut().mode;
    assert!(
        matches!(mode, super::compose::ComposeMode::Forward { msg_ids, .. } if *msg_ids == bar),
        "{mode:?}"
    );
}

#[test]
fn escape_asks_before_a_changed_edit_goes() {
    for place in [None, Some(Place::Topic)] {
        let mut harness = open(Place::Topic);
        go_to(&mut harness, place);
        let (id, text) = match place {
            Some(_) => (OWN, "Thanks, I read it"),
            None => (MsgId(2000), "Only in the chat"),
        };
        let edit = |harness: &mut Harness<'static, Stage>| {
            let compose = harness.state_mut().widget.compose_mut();
            compose.start_edit(id, text.to_owned(), text.to_owned());
            settle(harness);
        };
        edit(&mut harness);
        assert!(harness.state_mut().widget.escape_in_place(), "{place:?}");
        let mode =
            |h: &mut Harness<'static, Stage>| h.state_mut().widget.compose_mut().edit_draft();
        assert_eq!(mode(&mut harness), None, "{place:?}: nothing was changed");

        edit(&mut harness);
        begin(&mut harness, " and more");
        assert!(harness.state_mut().widget.escape_in_place());
        settle(&mut harness);
        assert!(mode(&mut harness).is_some(), "{place:?}: asks first");
        harness.get_by_label("No").click();
        settle(&mut harness);
        assert!(mode(&mut harness).is_some_and(|e| e.text.text.contains(" and more")));
        assert!(harness.state_mut().widget.escape_in_place());
        settle(&mut harness);
        harness.get_by_label("Yes").click();
        settle(&mut harness);
        assert_eq!(mode(&mut harness), None, "{place:?}");
    }
}

#[test]
fn a_new_link_does_not_go_with_the_preview_of_the_old_one() {
    let store = MockHistoryStore::new();
    let mut preview = super::compose_extras::LinkPreviewEditorState::default();
    let (old, new) = ("https://github.com/one", "https://example.org/two");
    preview.sync_from_text_debounced(old, 0, &store);
    preview.sync_from_text_debounced(old, 10_000, &store);
    assert!(preview.preview.is_some(), "the demo knows it");
    // Sent before the new one is asked for.
    preview.sync_from_text_debounced(new, 10_010, &store);
    let of = preview.preview.as_ref().map(|p| p.url.as_str());
    assert_ne!(of, Some(old));
}

#[test]
fn nothing_is_recorded_for_comments_that_are_not_there_yet() {
    let mut store = store_with(Place::Comments, contents());
    store.ext.groups_unknown = true;
    let mut harness = open_with(Place::Comments, store, SIZE, false, false);
    harness.get_by_label("Record voice message").click();
    settle(&mut harness);
    let told = harness.state().widget.active_toast().unwrap_or_default();
    assert!(told.contains("still loading"), "{told}");
    let compose = harness.state_mut().widget.compose_mut();
    assert!(!compose.is_recording(), "it could not be sent");
    compose.pending_shortcut = Some(super::compose::ComposeShortcut::RecordVoice);
    settle(&mut harness);
    assert!(!harness.state_mut().widget.compose_mut().is_recording());
    harness.state_mut().store.ext.groups_unknown = false;
    settle(&mut harness);
    harness.get_by_label("Record voice message").click();
    settle(&mut harness);
    assert!(harness.state_mut().widget.compose_mut().is_recording());
}

#[test]
fn a_file_does_not_come_in_under_a_checklist_that_is_written() {
    let mut harness = open(Place::Topic);
    let widget = &mut harness.state_mut().widget;
    assert!(!widget.box_over_field());
    widget.open_create_todo_box();
    assert!(widget.files_are_covered());
}

#[test]
fn silence_chosen_for_forwards_is_for_them_and_their_text() {
    let mut harness = open(Place::Topic);
    begin(&mut harness, "look at this");
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_forward(chat(), vec![MsgId(2000)], "1 message".to_owned());
    compose.pending_shortcut = Some(super::compose::ComposeShortcut::SendSilent);
    settle(&mut harness);
    let all = stored(&harness.state().store, Place::Topic);
    let silent: Vec<bool> = all.iter().rev().take(2).map(|m| m.extra.silent).collect();
    assert_eq!(silent, [true, true]);
}

#[test]
fn a_result_of_a_bot_does_not_go_without_the_offer() {
    use super::field_events::Outgoing;
    let result = tg_bots::inline::InlineResult {
        query_id: 1,
        id: "r1".to_owned(),
        kind: tg_bots::inline::InlineResultKind::Article,
        title: "Result".to_owned(),
        description: String::new(),
        url: String::new(),
        content_url: String::new(),
        photo_id: None,
        document_id: None,
        dimensions: Default::default(),
        has_thumbnail: false,
        location: None,
        duration_secs: None,
        reply_markup: None,
    };
    let mut harness = open(Place::Saved);
    let offer = tg_app_core::core_types::dto::monoforum::SuggestOptions::default();
    let Stage { widget, store, .. } = harness.state_mut();
    widget.compose_mut().suggest = Some(offer.clone());
    let info = store.peer_info(chat()).expect("the chat");
    let bot = tg_bots::stand_in::UserId(7);
    let out = Outgoing::Inline(bot, Box::new(result));
    assert!(!widget.send_out(out, &info, store, 1.0));
    assert_eq!(widget.compose_mut().suggest, Some(offer), "still offered");
    let told = widget.active_toast().unwrap_or_default();
    assert!(told.contains("Remove the offer"), "{told}");
}

#[test]
fn files_in_comments_and_notes_offer_no_later_time() {
    use super::file_entry::FilePlace;
    for place in [Place::Topic, Place::Comments, Place::Saved] {
        let mut harness = open(place);
        let of = harness.state().widget.field_place();
        let widget = &mut harness.state_mut().widget;
        widget.open_attach_box(false);
        widget.desk.restored(FilePlace::of(of));
        settle(&mut harness);
        let files = harness.state().widget.attach_box.as_ref();
        let never = files.expect("the box").never_later;
        assert_eq!(never, place != Place::Topic, "{place:?}");
    }
}

/// `SessionNavigation::searchInChat(topic)`: with a list of chats the topic stays open, and the
/// search there is about it.
#[test]
fn a_tag_in_a_topic_is_searched_in_the_list_of_chats() {
    use tg_app_core::dialogs::backend::SearchPlace;
    let store = store_with(Place::Topic, contents());
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let widget = &mut harness.state_mut().widget;
    let topic = widget.active_section();
    let place = widget.search_place();
    let (peer, SearchPlace::Thread(root)) = place.expect("a topic is open") else {
        panic!("{place:?}");
    };
    widget.set_searches_in_column(true);
    widget.start_search("#build");
    assert!(!widget.is_chat_search_open());
    assert!(topic.is_some() && widget.active_section() == topic);
    let asked = widget.take_column_search().expect("asked");
    assert_eq!((asked.peer_id, asked.query.as_str()), (peer, "#build"));
    assert_eq!(asked.place, Some(SearchPlace::Thread(root)));
    // In one column it is a part of the chat.
    widget.set_searches_in_column(false);
    widget.start_search("#build");
    assert!(widget.is_chat_search_open() && widget.active_section().is_none());
}

/// Comments of a post whose discussion group the server restricts.
fn restricted_comments() -> (MockHistoryStore, PeerId, String) {
    let group = PeerId(-1_000_000_009_003);
    let mut store = store_with(Place::Comments, contents());
    store.ext.discussion_groups.insert(chat(), group);
    (store, group, "This group can't be displayed.".to_owned())
}

#[test]
fn comments_in_a_restricted_group_are_refused_with_the_reason() {
    let (mut store, group, reason) = restricted_comments();
    store.ext.unavailable.insert(group, reason.clone());
    // The group is known only when the server has answered.
    store.ext.groups_unknown = true;
    let mut harness = open_with(Place::Comments, store, SIZE, false, false);
    assert!(harness.state().actions.is_empty(), "still asked for");
    harness.state_mut().store.ext.groups_unknown = false;
    settle(&mut harness);
    let refused = HistoryAction::CommentsUnavailable {
        reason,
        was_open: false,
    };
    assert_eq!(harness.state().actions, [refused], "told once");
    assert_eq!(harness.state().widget.active_section(), None);
    let ids = shown(&harness);
    assert!(ids.contains(&MsgId(2000)), "the chat is there: {ids:?}");
    assert!(!ids.contains(&PHOTO), "no comment is: {ids:?}");
}

#[test]
fn open_comments_close_when_their_group_is_restricted() {
    let (mut store, group, reason) = restricted_comments();
    let mut info = store.peer_info(chat()).expect("the channel");
    info.summary.id = group;
    store.register_peer(info);
    let mut harness = open_with(Place::Comments, store, SIZE, false, false);
    assert!(shown(&harness).contains(&PHOTO), "{:?}", shown(&harness));
    let unavailable = &mut harness.state_mut().store.ext.unavailable;
    unavailable.insert(group, reason.clone());
    settle(&mut harness);
    let closed = HistoryAction::CommentsUnavailable {
        reason,
        was_open: true,
    };
    assert_eq!(harness.state().actions, [closed]);
    assert_eq!(harness.state().widget.active_section(), None);
    assert!(!shown(&harness).contains(&PHOTO));
}

#[test]
fn an_own_restricted_message_is_edited_as_it_was_written() {
    let mut all = contents();
    let own = all.last_mut().expect("the own one");
    let written = own.clone();
    own.text = TextWithEntities::simple("This message can't be displayed.");
    own.extra.restricted = true;
    let mut store = store_with(Place::Topic, all);
    store.ext.originals.insert(OWN, written);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    menu(&mut harness, OWN, "Edit");
    let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
    assert_eq!(field.value().as_deref(), Some("Thanks, I read it"));

    // The arrow key does the same.
    let compose = harness.state_mut().widget.compose_mut();
    compose.cancel_mode();
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    harness.step();
    harness.key_press(egui::Key::ArrowUp);
    settle(&mut harness);
    let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
    assert_eq!(field.value().as_deref(), Some("Thanks, I read it"));
}

#[test]
fn a_reply_to_a_restricted_message_has_its_reason_in_italics() {
    let reason = "This message can't be displayed.";
    let mut all = contents();
    let answer = all.iter_mut().find(|m| m.id == ANSWER).expect("the answer");
    let header = answer.reply.as_mut().expect("a header");
    header.preview_text = reason.to_owned();
    header.preview_italic = true;
    let harness = open_with(
        Place::Topic,
        store_with(Place::Topic, all),
        SIZE,
        false,
        false,
    );
    let shapes = &harness.output().shapes;
    let font = shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == reason => {
            Some(text.galley.job.sections[0].format.font_id.family.clone())
        }
        _ => None,
    });
    assert_eq!(font, Some(tg_ui::fonts::family_italic()));
}

/// `removeIncremented` when the active chat changes (`MainWidget::showHistory`).
#[test]
fn posts_count_again_when_their_chat_is_opened_anew() {
    let group = PeerId(-1_000_000_009_003);
    let mut store = store_with(Place::Comments, contents());
    store.ext.discussion_groups.insert(chat(), group);
    let mut other = store.peer_info(chat()).expect("the chat");
    other.summary.id = PeerId(-1_000_000_009_005);
    let without_posts = other.summary.id;
    store.register_peer(other);
    let mut post = message(2001, "A post");
    post.views = Some(5);
    store.push_message(chat(), post);
    let mut harness = open_with(Place::Comments, store, SIZE, false, false);
    let opened = |harness: &Harness<'static, Stage>| {
        let counted = &harness.state().store.ext.counted_views;
        let anew = counted
            .iter()
            .filter(|(of, ids)| *of == chat() && ids.is_empty());
        anew.count()
    };
    assert_eq!(opened(&harness), 0);
    go_to(&mut harness, None);
    assert_eq!(opened(&harness), 1);
    // The topic is a part of the chat.
    go_to(&mut harness, Some(Place::Topic));
    go_to(&mut harness, None);
    assert_eq!(opened(&harness), 1);
    // The comments are another chat.
    go_to(&mut harness, Some(Place::Comments));
    go_to(&mut harness, None);
    assert_eq!(opened(&harness), 2);
    // So is one without posts.
    harness.state_mut().peer = without_posts;
    settle(&mut harness);
    harness.state_mut().peer = chat();
    settle(&mut harness);
    assert_eq!(opened(&harness), 3);
    harness.state_mut().widget.chat_closed();
    settle(&mut harness);
    assert_eq!(opened(&harness), 4);
}
