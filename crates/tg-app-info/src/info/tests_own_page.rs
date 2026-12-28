//! "My Profile" on the screen: what it says while it loads, the covered phone, and what the photo,
//! the buttons and the menu do.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::history::backend::ListState;
use tg_app_core::info::own_profile::OwnProfile;
use tg_app_core::stand_in::theme::ThemeMode;
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;

use crate::info::backend::InfoBackend;
use crate::info::colors::InfoColors;
use crate::info::mock::{MockBackend, mock_peers};
use crate::info::wrap_widget::{InfoSection, InfoWrapEvent, InfoWrapWidget};

const OWN: PeerId = mock_peers::SAVED_MESSAGES;

struct State {
    wrap: InfoWrapWidget,
    backend: MockBackend,
    events: Vec<InfoWrapEvent>,
}

/// The page with an own profile that `change` made.
fn page(change: impl FnOnce(&mut OwnProfile)) -> Harness<'static, State> {
    let colors = InfoColors::for_mode(ThemeMode::Day);
    let mut backend = MockBackend::new();
    let mut own = backend.own_profile().expect("the own account");
    change(&mut own);
    backend.own_page = Some(own);
    let mut wrap = InfoWrapWidget::for_peer(OWN);
    wrap.show_my_profile_root(OWN);
    let state = State {
        wrap,
        backend,
        events: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(420.0, 1400.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, st: &mut State| {
                let events = st.wrap.show(ui, &mut st.backend, false, &colors);
                st.events.extend(events);
            },
            state,
        );
    harness.run_steps(4);
    harness
}

fn has(page: &Harness<'static, State>, label: &str) -> bool {
    page.query_all_by_label_contains(label).next().is_some()
}

fn click(page: &mut Harness<'static, State>, label: &str) {
    page.get_by_label(label).click();
    page.run_steps(4);
}

fn told(page: &Harness<'static, State>, wanted: fn(&InfoWrapEvent) -> bool) -> bool {
    page.state().events.iter().any(wanted)
}

#[test]
fn it_opens_with_what_is_known_and_says_how_far_it_is() {
    let failed = "Your profile could not be loaded.";
    let at = |state| page(move |own| own.state = state);
    let loading = at(ListState::Loading);
    assert!(has(&loading, &tr::lng_contacts_loading()));
    assert!(has(&loading, &tr::lng_info_mobile_label()));
    let broken = at(ListState::Failed);
    assert!(has(&broken, failed) && !has(&broken, &tr::lng_contacts_loading()));
    let ready = at(ListState::Ready);
    assert!(!has(&ready, failed) && !has(&ready, &tr::lng_contacts_loading()));
}

#[test]
fn everything_about_oneself_is_there_and_nothing_empty() {
    let full = page(|own| {
        own.note = "Call the dentist".to_owned();
        own.profile.bio = "Climbs hills.".to_owned();
    });
    let labels = [
        tr::lng_info_mobile_label(),
        tr::lng_info_bio_label(),
        tr::lng_info_username_label(),
        tr::lng_info_hours_label(),
        tr::lng_info_location_label(),
        tr::lng_info_notes_label(),
        tr::lng_peer_gifts_title(),
        tr::lng_stories_profile_archive_button(),
        tr::lng_stories_profile_recent_button(),
        tr::lng_stories_album_add(),
        tr::lng_stories_profile_add_post(),
    ];
    for label in &labels {
        assert!(has(&full, label), "{label}");
    }
    let bare = page(|own| {
        own.hours = None;
        own.location = None;
        own.gifts_count = 0;
        own.active_stories.clear();
        own.look.story_ring.clear();
    });
    for label in [&labels[3], &labels[4], &labels[5], &labels[6]] {
        assert!(!has(&bare, label), "{label}");
    }
    assert!(bare.query_by_label(&labels[8]).is_none());
}

/// `CreateHiddenPhone`: a phone that others do not see is covered until it is clicked.
#[test]
fn a_hidden_phone_is_covered_until_a_click() {
    const PHONE: &str = "+999 661 0000";
    let mut page = page(|own| {
        own.phone_hidden = true;
        own.profile.phone = Some(PHONE.to_owned());
    });
    assert!(!has(&page, PHONE));
    let at = page
        .get_by_label_contains(&tr::lng_info_mobile_label())
        .rect();
    for pressed in [true, false] {
        let pos = at.left_top() + egui::Vec2::new(40.0, 18.0);
        let events = &mut page.input_mut().events;
        events.push(egui::Event::PointerMoved(pos));
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        page.run_steps(2);
    }
    page.run_steps(4);
    assert!(has(&page, PHONE));
}

#[test]
fn a_click_on_the_photo_opens_stories_photos_or_a_new_photo() {
    let photo = tr::lng_mediaview_profile_photo();
    let mut with_stories = page(|_| {});
    click(&mut with_stories, &photo);
    assert!(told(&with_stories, |e| matches!(
        e,
        InfoWrapEvent::OpenPeerStories(OWN)
    )));
    let mut with_photo = page(|own| own.look.story_ring.clear());
    click(&mut with_photo, &photo);
    assert!(told(&with_photo, |e| matches!(
        e,
        InfoWrapEvent::OpenProfilePhoto(OWN)
    )));
    let mut empty = page(|own| {
        own.look.story_ring.clear();
        own.has_photo = false;
    });
    click(&mut empty, &photo);
    assert!(told(&empty, |e| matches!(
        e,
        InfoWrapEvent::OpenPhotoCrop(OWN)
    )));
}

#[test]
fn the_buttons_do_what_they_say() {
    let mut page = page(|_| {});
    click(&mut page, &tr::lng_profile_set_photo_button());
    assert!(told(&page, |e| matches!(
        e,
        InfoWrapEvent::OpenPhotoCrop(OWN)
    )));
    click(&mut page, &tr::lng_profile_action_short_edit_info());
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::EditMyInfo)));
    click(&mut page, &tr::lng_story_add_button());
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::ComposeStory)));
}

#[test]
fn the_menu_changes_what_others_see() {
    let mut page = page(|_| {});
    let choose = |page: &mut Harness<'static, State>, id: &str| {
        let State {
            wrap,
            backend,
            events,
        } = page.state_mut();
        let own = backend.own_profile().expect("the own account").profile;
        wrap.handle_menu_command(id, Some(&own), backend, events);
    };
    for id in ["own:edit", "own:photo", "own:color", "own:status"] {
        choose(&mut page, id);
    }
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::EditMyInfo)));
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::OpenMyColor)));
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::OpenEmojiStatus)));
    choose(&mut page, "own:archive");
    let archive = InfoSection::Stories {
        peer_id: OWN,
        archive: true,
    };
    assert_eq!(page.state().wrap.current_section(), archive);
}

/// The albums of the server, without the one that was shown.
#[test]
fn the_posts_come_back_when_the_only_album_is_deleted() {
    let mut page = page(|_| {});
    page.state_mut().wrap.own.album = Some(1);
    page.run_steps(2);
    assert_eq!(page.state().wrap.own.album, Some(1));
    for album in [1, 2] {
        let backend = &mut page.state_mut().backend;
        backend.delete_story_album(OWN, album).expect("deleted");
    }
    page.run_steps(2);
    assert_eq!(page.state().wrap.own.album, None);
}

/// The list on the screen is read again only after a while.
#[test]
fn a_new_album_stays_open_while_the_list_is_the_old_one() {
    let mut page = page(|_| {});
    let State { wrap, backend, .. } = page.state_mut();
    wrap.ask_new_album(backend, OWN, "Trips".to_owned());
    let _ = wrap.settle(backend);
    let album = wrap.own.album.expect("the new one");
    backend
        .delete_story_album(OWN, album)
        .expect("the old list");
    page.run_steps(4);
    assert_eq!(page.state().wrap.own.album, Some(album));
    // It was deleted on another device later.
    let State { backend, .. } = page.state_mut();
    let again = backend.create_story_album(OWN, "Trips").expect("listed");
    assert_eq!(again, album);
    page.run_steps(2);
    let State { backend, .. } = page.state_mut();
    backend.delete_story_album(OWN, album).expect("deleted");
    page.run_steps(2);
    assert_eq!(page.state().wrap.own.album, None);
}
