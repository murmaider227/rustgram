//! The share box opens the topics of a forum and the chats of a community.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::share_inside::ShareInside;
use tg_app_core::stand_in::types::PeerId;
use tg_app_info::boxes::share::ShareBoxState;
use tg_app_info::boxes::{BoxEvent, BoxHost, BoxKind};
use tg_lang::tr;
use tg_ui::theme::DayPalette;

use crate::mock_session::MockSession;

const LINK: &str = "https://t.me/rustgram";

struct Page {
    host: BoxHost,
    session: MockSession,
    events: Vec<BoxEvent>,
}

fn open(share: ShareBoxState) -> Harness<'static, Page> {
    let mut first = Some(BoxKind::Share(share));
    let state = Page {
        host: BoxHost::new(),
        session: MockSession::new(true),
        events: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
            tg_ui::over::install(ctx);
        })
        .with_size(egui::Vec2::new(900.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, page: &mut Page| {
                let ctx = ui.ctx().clone();
                let colors = DayPalette::new();
                if let Some(kind) = first.take() {
                    page.host.push(&ctx, kind, &colors);
                }
                let bounds = ui.max_rect();
                let events = page.host.show(&ctx, bounds, &mut page.session, &colors);
                page.events.extend(events);
            },
            state,
        );
    harness.run_steps(6);
    harness
}

fn click(harness: &mut Harness<'static, Page>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(4);
}

fn share(page: &Page) -> &ShareBoxState {
    match page.host.top_kind() {
        Some(BoxKind::Share(share)) => share,
        other => panic!("{other:?}"),
    }
}

/// A forum with topics: its number, its name, and one of the topics.
fn forum(
    session: &MockSession,
) -> (
    PeerId,
    String,
    tg_app_core::history::sections_model::ForumTopic,
) {
    let peers = InfoBackend::all_peers(session);
    let mut forums = peers.into_iter().filter(|peer| peer.is_forum);
    let found = forums.find_map(|peer| {
        let topics = HistoryBackend::forum_topics(session, peer.id);
        let topic = topics.into_iter().find(|topic| !topic.is_general);
        topic.map(|topic| (peer.id, peer.title, topic))
    });
    found.expect("a forum")
}

#[test]
fn a_link_goes_into_the_chosen_topic() {
    let mut harness = open(ShareBoxState::new(Vec::new(), Some(LINK.to_owned())));
    let (peer, name, topic) = forum(&harness.state().session);
    let there = |page: &Page| {
        let messages = page.session.load_topic_messages(peer, topic.root_id);
        let with_link = messages.iter().filter(|m| m.text.text.contains(LINK));
        with_link.count()
    };
    let before = there(harness.state());
    click(&mut harness, &name);
    assert!(
        share(harness.state()).selected.is_empty(),
        "not the forum itself"
    );
    // Escape leaves the topics, not the box.
    harness.key_press(egui::Key::Escape);
    harness.run_steps(4);
    assert!(harness.query_by_label(&topic.title).is_none());
    click(&mut harness, &name);
    click(&mut harness, &topic.title);
    let chosen = share(harness.state()).targets();
    assert_eq!(chosen, (Vec::new(), vec![(peer, topic.root_id)]));
    // The forum is called by the topic now, in the list and in the field.
    assert!(harness.query_all_by_label(&topic.title).count() >= 2);
    click(&mut harness, &tr::lng_share_confirm());
    assert!(harness.state().host.is_empty());
    assert_eq!(there(harness.state()), before + 1);
}

#[test]
fn a_community_opens_its_chats() {
    let mut harness = open(ShareBoxState::new(Vec::new(), Some(LINK.to_owned())));
    let session = &harness.state().session;
    let peers = InfoBackend::all_peers(session);
    let community = peers.iter().find(|peer| session.is_community(peer.id));
    let Some(community) = community.cloned() else {
        return;
    };
    let Some(ShareInside::Community(chats, _)) = session.share_inside(community.id) else {
        panic!("the chats of the community");
    };
    let plain = peers
        .iter()
        .find(|peer| chats.contains(&peer.id) && !peer.is_forum);
    let plain = plain.expect("a chat").clone();
    click(&mut harness, &community.title);
    click(&mut harness, &plain.title);
    assert_eq!(share(harness.state()).selected, [plain.id]);
    click(&mut harness, &tr::lng_create_group_back());
    assert!(harness.query_by_label(&tr::lng_cancel()).is_some());
}
