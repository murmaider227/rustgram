//! "My Profile", the own account opened as a person, and the page of Saved Messages are three
//! pages: what opens which one, and what is on them.

use std::path::PathBuf;

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app::stand_in::mock_session::session_peers;
use tg_app::stand_in::types::{MsgId, PeerId};
use tg_app::window::section::{SectionMemento, SectionShow, SettingsPage};
use tg_app_info::info::InfoSection;
use tg_lang::tr;

use crate::common::{
    AppTestState, build_harness, build_wgpu_harness, click_at, settle_layout, step_frames,
};

const WIDE: Vec2 = Vec2::new(1440.0, 900.0);
const NARROW: Vec2 = Vec2::new(390.0, 844.0);
const OWN: PeerId = session_peers::SELF;

type Window = Harness<'static, AppTestState>;

fn window(size: Vec2) -> Window {
    let mut h = build_harness(AppTestState::main_workspace(), size);
    settle_layout(&mut h);
    h
}

fn click(h: &mut Window, label: &str) {
    let at = h
        .query_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("nothing named {label:?}"))
        .rect()
        .center();
    click_at(h, at);
    step_frames(h, 20);
}

fn has(h: &Window, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn open_link(h: &mut Window, link: &str) {
    h.state_mut().controller.open_link(link);
    step_frames(h, 20);
}

fn open_chat(h: &mut Window, peer: PeerId) {
    let session = h.state_mut().controller.session_mut().expect("session");
    session.show_peer_history(peer, SectionShow::default(), MsgId::SHOW_AT_END);
    step_frames(h, 20);
}

/// The page that lies over the chat, or the one in the third column.
fn page(h: &mut Window) -> InfoSection {
    let controller = &mut h.state_mut().controller;
    let is_layer = controller
        .session()
        .is_some_and(|session| session.main_section().is_some());
    let main = controller.main_widget_mut();
    if is_layer {
        main.main_info_mut().current_section()
    } else {
        main.third_info().current_section()
    }
}

fn open_my_profile(h: &mut Window) {
    h.state_mut().controller.open_main_menu();
    step_frames(h, 20);
    click(h, "My Profile");
    assert_eq!(page(h), InfoSection::MyProfile { peer_id: OWN });
}

fn open_saved_page(h: &mut Window) {
    open_chat(h, OWN);
    let session = h.state_mut().controller.session_mut().expect("session");
    session.show_peer_info_layer(OWN);
    step_frames(h, 20);
    assert_eq!(page(h), InfoSection::SavedMessages { peer_id: OWN });
}

#[test]
fn the_menu_opens_my_profile_and_not_saved_messages() {
    let mut h = window(WIDE);
    open_my_profile(&mut h);
    for button in [
        tr::lng_profile_set_photo_button(),
        tr::lng_story_add_button(),
        tr::lng_profile_action_short_edit_info(),
    ] {
        assert!(has(&h, &button), "{button}");
    }
    assert!(!has(&h, &tr::lng_media_type_photos()));
    // The posts are at the end, with the button that makes one.
    let mut h = window(WIDE);
    open_link(&mut h, "tg://settings/my-profile/posts");
    assert!(has(&h, &tr::lng_stories_album_all()));
    assert!(has(&h, &tr::lng_stories_profile_add_post()));
}

#[test]
fn the_title_of_saved_messages_opens_its_media_and_chats() {
    let mut h = window(WIDE);
    open_saved_page(&mut h);
    assert!(!has(&h, &tr::lng_profile_action_short_edit_info()));
    assert!(!has(&h, &tr::lng_stories_profile_add_post()));
    // A saved chat opens what was saved from it.
    let chats = h.state().controller.mock_session();
    let chats = tg_app_info::info::InfoBackend::saved_chats(chats, OWN);
    let other = chats.rows.iter().find(|row| !row.is_my_notes);
    let title = other.expect("a saved chat").title.clone();
    click(&mut h, &title);
    let session = h.state().controller.session().expect("session");
    assert_eq!(session.active_peer(), OWN);
    assert!(session.main_section().is_none(), "the page is closed");
}

#[test]
fn oneself_as_a_person_is_the_profile_that_others_have() {
    let mut h = window(WIDE);
    open_chat(&mut h, session_peers::GROUP_CORE);
    let session = h.state_mut().controller.session_mut().expect("session");
    session.show_person(OWN, Some(OWN), SectionShow::forward());
    step_frames(&mut h, 20);
    let shown = page(&mut h);
    assert!(matches!(shown, InfoSection::Profile { peer_id: OWN, .. }));
    assert!(has(&h, &tr::lng_profile_action_short_message()));
    assert!(!has(&h, &tr::lng_profile_action_short_edit_info()));
}

#[test]
fn links_open_my_profile_and_its_parts() {
    let archive = InfoSection::Stories {
        peer_id: OWN,
        archive: true,
    };
    let mine = InfoSection::MyProfile { peer_id: OWN };
    for (link, wanted) in [
        ("tg://settings/my-profile", mine),
        ("tg://settings/my-profile/posts", mine),
        ("tg://settings/my-profile/archived-posts", archive),
        (
            "tg://settings/my-profile/gifts",
            InfoSection::PeerGifts { peer_id: OWN },
        ),
    ] {
        let mut h = window(WIDE);
        open_link(&mut h, link);
        assert_eq!(page(&mut h), wanted, "{link}");
    }
    let mut h = window(WIDE);
    open_link(&mut h, "tg://settings/my-profile/posts/add-album");
    assert!(has(&h, &tr::lng_stories_album_new_title()));
}

#[test]
fn an_album_is_made_and_shown() {
    let mut h = window(WIDE);
    open_link(&mut h, "tg://settings/my-profile/posts/add-album");
    let session = h.state().controller.mock_session();
    let albums = tg_app_info::info::InfoBackend::peer_story_albums(session, OWN);
    let before = albums.expect("albums").len();
    let fields = h.query_all_by_role(egui::accesskit::Role::TextInput);
    let field = fields.last().expect("the name").rect().center();
    click_at(&mut h, field);
    crate::common::type_text(&mut h, "Trips");
    click(&mut h, &tr::lng_stories_album_new_create());
    step_frames(&mut h, 20);
    let session = h.state().controller.mock_session();
    let albums = tg_app_info::info::InfoBackend::peer_story_albums(session, OWN);
    let albums = albums.expect("albums");
    assert_eq!(albums.len(), before + 1);
    assert!(albums.iter().any(|album| album.title == "Trips"));
    // The new one is chosen and is empty yet.
    assert!(has(&h, &tr::lng_stories_album_empty_title()));
}

#[test]
fn edit_info_goes_to_the_settings() {
    let mut h = window(WIDE);
    open_my_profile(&mut h);
    click(&mut h, &tr::lng_profile_action_short_edit_info());
    let session = h.state().controller.session().expect("session");
    let shown = session.main_section();
    assert!(matches!(shown, Some(SectionMemento::Settings { .. })));
}

#[test]
fn my_account_in_the_settings_is_my_profile() {
    let mut h = window(WIDE);
    let session = h.state_mut().controller.session_mut().expect("session");
    session.show_settings(SettingsPage::Main);
    step_frames(&mut h, 20);
    click(&mut h, &tr::lng_settings_my_account());
    assert_eq!(page(&mut h), InfoSection::MyProfile { peer_id: OWN });
}

/// `Info::LayerWidget` lies over the chat, and the chat under it stays.
#[test]
fn the_chat_under_a_page_about_oneself_stays() {
    use tg_app::window::section::InfoTab;
    for tab in [InfoTab::MyProfile, InfoTab::Person, InfoTab::Downloads] {
        for chat in [PeerId::ZERO, session_peers::USER_MIRA] {
            let mut h = window(WIDE);
            open_chat(&mut h, session_peers::USER_MIRA);
            let session = h.state_mut().controller.session_mut().expect("session");
            if chat.is_zero() {
                session.clear_section_stack(SectionShow::clear_stack());
            }
            let side = session.third_section().cloned();
            match tab {
                InfoTab::MyProfile => session.show_my_profile(OWN),
                InfoTab::Downloads => session.show_downloads(OWN),
                _ => session.show_section(
                    SectionMemento::PeerInfo { peer_id: OWN, tab },
                    SectionShow::forward(),
                ),
            }
            step_frames(&mut h, 20);
            let session = h.state().controller.session().expect("session");
            assert!(session.main_section().is_some(), "{tab:?}");
            assert_eq!(session.active_peer(), chat, "{tab:?}: under the page");
            assert_eq!(session.third_section().cloned(), side, "{tab:?}");
            h.key_press(egui::Key::Escape);
            step_frames(&mut h, 20);
            let session = h.state().controller.session().expect("session");
            assert!(session.main_section().is_none(), "{tab:?}: closed");
            assert_eq!(session.active_peer(), chat, "{tab:?}: afterwards");
        }
    }
}

/// The page begins anew, however it was closed: a covered phone is covered again.
#[test]
fn a_page_closed_by_a_click_beside_begins_anew() {
    let mut h = window(WIDE);
    open_my_profile(&mut h);
    let info = h.state_mut().controller.main_widget_mut().main_info_mut();
    let archive = InfoSection::Stories {
        peer_id: OWN,
        archive: true,
    };
    info.push_section(archive);
    step_frames(&mut h, 4);
    click_at(&mut h, egui::Pos2::new(8.0, 500.0));
    step_frames(&mut h, 20);
    let session = h.state().controller.session().expect("session");
    assert!(session.main_section().is_none());
    open_my_profile(&mut h);
}

/// Both pages, by day and night, in a wide and a narrow window.
#[test]
#[ignore = "captures PNGs under RUSTGRAM_SNAPSHOT_DIR (or temp dir)"]
fn capture_own_profile() {
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR").map_or_else(
        || std::env::temp_dir().join("rustgram-snap/own"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("create snap dir");
    for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
        for night in [false, true] {
            let theme = if night { "night" } else { "day" };
            for name in ["my_profile", "my_profile_posts", "person", "saved"] {
                let mut app = AppTestState::main_workspace();
                if night {
                    app.controller.toggle_night_mode();
                }
                let mut h = build_wgpu_harness(app, size * 2.0);
                h.set_pixels_per_point(2.0);
                settle_layout(&mut h);
                match name {
                    "my_profile" => open_my_profile(&mut h),
                    "my_profile_posts" => open_link(&mut h, "tg://settings/my-profile/posts"),
                    "person" => {
                        open_chat(&mut h, session_peers::GROUP_CORE);
                        let session = h.state_mut().controller.session_mut();
                        let session = session.expect("session");
                        session.show_person(OWN, Some(OWN), SectionShow::forward());
                    }
                    _ => open_saved_page(&mut h),
                }
                step_frames(&mut h, 60);
                let image = h.render().expect("wgpu render");
                let file = dir.join(format!("{name}_{theme}_{width}.png"));
                image.save(file).expect("save png");
            }
        }
    }
}
