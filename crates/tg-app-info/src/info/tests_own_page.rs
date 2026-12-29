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
    page_drawn_by(Harness::builder(), change)
}

fn page_drawn_by(
    builder: egui_kittest::HarnessBuilder<State>,
    change: impl FnOnce(&mut OwnProfile),
) -> Harness<'static, State> {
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
    let mut harness = builder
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

type Page = Harness<'static, State>;

fn pointer(page: &mut Page, pos: egui::Pos2, button: egui::PointerButton, pressed: bool) {
    let events = &mut page.input_mut().events;
    events.push(egui::Event::PointerMoved(pos));
    events.push(egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    page.run_steps(2);
}

/// A click of the pointer on what has `label`; what lies above it gets the click.
fn point(page: &mut Page, label: &str, button: egui::PointerButton) {
    let at = page.get_by_label_contains(label).rect().center();
    pointer(page, at, button, true);
    pointer(page, at, button, false);
    page.run_steps(4);
}

fn left(page: &mut Page, label: &str) {
    point(page, label, egui::PointerButton::Primary);
}

/// Opens the menu of `label` and takes `line`.
fn choose(page: &mut Page, label: &str, line: &str) {
    point(page, label, egui::PointerButton::Secondary);
    let line = page.get_by_label(line).rect().center();
    pointer(page, line, egui::PointerButton::Primary, true);
    pointer(page, line, egui::PointerButton::Primary, false);
    page.run_steps(4);
}

/// Drags the middle of `from` to the middle of `to`.
fn drag(page: &mut Page, from: &str, to: &str) {
    let from = page.get_by_label_contains(from).rect().center();
    let to = page.get_by_label_contains(to).rect().center() + egui::Vec2::new(4.0, 0.0);
    pointer(page, from, egui::PointerButton::Primary, true);
    for step in 1..=8 {
        let at = from + (to - from) * step as f32 / 8.0;
        page.input_mut().events.push(egui::Event::PointerMoved(at));
        page.run_steps(1);
    }
    pointer(page, to, egui::PointerButton::Primary, false);
    page.run_steps(4);
}

/// What the server was asked about stories; the answers are taken.
fn asked(page: &mut Page) -> Vec<String> {
    let State {
        wrap,
        backend,
        events,
    } = page.state_mut();
    events.extend(wrap.settle(backend));
    let log = std::mem::take(&mut backend.profile_extras.story_log);
    page.run_steps(4);
    log
}

fn toasts(page: &Page) -> Vec<&str> {
    let toast = |event: &'_ InfoWrapEvent| matches!(event, InfoWrapEvent::Toast(_));
    let events = page.state().events.iter().filter(|event| toast(event));
    events
        .filter_map(|event| match event {
            InfoWrapEvent::Toast(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_post_is_pinned_hidden_and_deleted_from_its_menu() {
    let mut page = page(|_| {});
    choose(&mut page, "Story #502", &tr::lng_context_unpin_from_top());
    assert_eq!(asked(&mut page), ["pin false [502]"]);
    assert!(toasts(&page).contains(&tr::lng_mediaview_unpin_story_done().as_str()));
    choose(&mut page, "Story #502", &tr::lng_context_pin_to_top());
    assert_eq!(asked(&mut page), ["pin true [502]"]);

    // Hiding and deleting ask first, and "Cancel" is no answer.
    choose(&mut page, "Story #502", &tr::lng_mediaview_archive_story());
    assert!(has(&page, &tr::lng_stories_archive_sure()));
    left(&mut page, &tr::lng_cancel());
    assert!(asked(&mut page).is_empty());
    choose(&mut page, "Story #502", &tr::lng_selected_delete());
    assert!(asked(&mut page).is_empty(), "nobody has agreed yet");
    assert!(has(&page, &tr::lng_stories_delete_one_sure()));
    left(&mut page, &tr::lng_box_delete());
    assert_eq!(asked(&mut page), ["delete [502]"]);
    assert!(!has(&page, "Story #502"));
}

#[test]
fn several_posts_are_chosen_and_hidden_together() {
    let mut page = page(|_| {});
    choose(&mut page, "Story #501", &tr::lng_context_select_msg());
    left(&mut page, "Story #503");
    assert!(!told(&page, |e| matches!(
        e,
        InfoWrapEvent::OpenProfileStory { .. }
    )));
    assert!(has(&page, &tr::lng_media_selected_media(2)));
    left(&mut page, &tr::lng_mediaview_archive_story());
    assert!(has(&page, &tr::lng_stories_archive_sure_many(2)));
    left(&mut page, &tr::lng_box_ok());
    assert_eq!(asked(&mut page), ["in profile false [501, 503]"]);
    assert!(toasts(&page).contains(&tr::lng_stories_archive_done_many(2).as_str()));
    assert!(!has(&page, &tr::lng_media_selected_media(2)));
    // A click opens a post again.
    left(&mut page, "Story #502");
    assert!(told(&page, |e| matches!(
        e,
        InfoWrapEvent::OpenProfileStory { story_id: 502, .. }
    )));
}

/// A refused deletion says so, and the question stays for another try.
#[test]
fn a_deletion_that_was_refused_is_told() {
    let mut page = page(|_| {});
    page.state_mut().backend.profile_extras.story_refusal = Some("STORY_ID_INVALID".to_owned());
    choose(&mut page, "Story #502", &tr::lng_selected_delete());
    left(&mut page, &tr::lng_box_delete());
    assert_eq!(asked(&mut page), ["delete [502]"]);
    assert!(page.state().wrap.own.card_error.is_some());
    assert!(has(&page, "Story #502"));
    assert!(has(&page, &tr::lng_stories_delete_one_sure()));
}

#[test]
fn one_pin_too_many_is_not_sent() {
    let mut page = page(|_| {});
    {
        let extras = &mut page.state_mut().backend.profile_extras;
        extras.add_post(OWN, 504);
        extras.story_log.clear();
    }
    page.run_steps(4);
    choose(&mut page, "Story #504", &tr::lng_context_pin_to_top());
    assert!(asked(&mut page).is_empty());
    assert!(toasts(&page).contains(&tr::lng_mediaview_pin_limit(3).as_str()));
}

#[test]
fn the_posts_of_an_album_are_dragged() {
    let mut page = page(|_| {});
    // In the list of all posts nothing can be dragged.
    drag(&mut page, "Story #501", "Story #503");
    assert!(asked(&mut page).is_empty());
    page.state_mut().wrap.own.album = Some(1);
    page.run_steps(4);
    drag(&mut page, "Story #501", "Story #503");
    assert_eq!(asked(&mut page), ["order stories of 1 [503, 501]"]);
    let x = |page: &Page, story: &str| page.get_by_label_contains(story).rect().left();
    assert!(x(&page, "Story #503") < x(&page, "Story #501"));
    // The server says no: they are where they were.
    page.state_mut().backend.profile_extras.story_refusal = Some("FLOOD".to_owned());
    drag(&mut page, "Story #503", "Story #501");
    assert_eq!(asked(&mut page).len(), 1);
    assert!(x(&page, "Story #503") < x(&page, "Story #501"));
}

#[test]
fn the_albums_are_dragged_after_the_menu_allowed_it() {
    let mut page = page(|_| {});
    drag(&mut page, "Travel", "Work");
    assert!(asked(&mut page).is_empty());
    choose(&mut page, "Travel", &tr::lng_gift_collection_reorder());
    drag(&mut page, "Travel", "Work");
    assert_eq!(asked(&mut page), ["order albums [2, 1]"]);
    choose(&mut page, "Travel", &tr::lng_gift_collection_reorder_exit());
    drag(&mut page, "Work", "Travel");
    assert!(asked(&mut page).is_empty());
}

#[test]
fn an_album_is_shared_with_its_link() {
    let mut page = page(|_| {});
    let own = page.state().backend.own_profile().expect("the own account");
    let name = own.profile.primary_username().expect("a name").to_owned();
    choose(&mut page, "Work", &tr::lng_stories_album_share());
    let wanted = format!("https://t.me/{name}/a/2");
    let shared = page.state().events.iter().any(|event| {
        matches!(event, InfoWrapEvent::OpenShare { share_link: Some(link), .. } if *link == wanted)
    });
    assert!(shared);
}

#[test]
fn a_click_on_the_rating_tells_what_it_is() {
    use tg_app_core::info::own_profile::Rating;
    let mut page = page(|own| {
        let rating = own.look.rating.as_mut().expect("a rating");
        let later = Rating {
            level: 13,
            stars: rating.now.stars + 500,
            this_level_stars: 2_600,
            next_level_stars: 3_600,
        };
        rating.pending = Some((later, i32::MAX));
    });
    left(&mut page, &tr::lng_boost_level(12));
    assert!(has(&page, &tr::lng_stars_rating_about_your()));
    assert!(has(&page, &tr::lng_stars_title_refunds()));
    assert!(has(&page, "2,150/2,600"));
    // What is coming is shown on demand.
    left(&mut page, &tr::lng_stars_rating_pending_preview("\u{203A}"));
    assert!(has(&page, "2,650/3,600"));
    assert!(has(&page, &tr::lng_stars_rating_future()));
    left(&mut page, &tr::lng_stars_rating_understood());
    assert!(!has(&page, &tr::lng_stars_rating_about_your()));
}

#[test]
fn the_menu_of_the_own_phone_covers_it() {
    const PHONE: &str = "+999 661 0000";
    let mut page = page(|own| own.profile.phone = Some(PHONE.to_owned()));
    choose(&mut page, PHONE, &tr::lng_context_spoiler_effect());
    assert_eq!(page.state().backend.phone_covered, Some(true));
    assert!(!has(&page, PHONE), "the number is still readable");
    let label = tr::lng_info_mobile_label();
    choose(&mut page, &label, &tr::lng_profile_copy_phone());
    assert!(told(&page, |e| matches!(e, InfoWrapEvent::Toast(_))));
    choose(&mut page, &label, &tr::lng_context_spoiler_effect());
    assert_eq!(page.state().backend.phone_covered, Some(false));
    assert!(has(&page, PHONE));
}

/// The gifts pinned on top are around the photo, without the one that is worn.
#[test]
fn a_pinned_gift_is_beside_the_photo_and_opens() {
    let mut page = page(|_| {});
    page.run_steps(4);
    let gifts = page.state().backend.profile_extras.gifts_of(OWN);
    let pinned: Vec<_> = gifts
        .iter()
        .filter(|item| item.saved.pinned)
        .filter_map(crate::info::peer_gifts::unique_of)
        .cloned()
        .collect();
    let gift = pinned.first().expect("the sample has a pinned gift");
    let name = format!("{} #{}", gift.title, gift.number);
    left(&mut page, &name);
    let link = format!("https://t.me/nft/{}", gift.slug);
    assert!(
        page.state()
            .events
            .iter()
            .any(|event| matches!(event, InfoWrapEvent::OpenLink(at) if *at == link))
    );
}

/// A picture of the page after `act`, by day.
fn picture(name: &str, change: fn(&mut OwnProfile), act: impl FnOnce(&mut Page)) {
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR")
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let builder = Harness::builder()
        .with_pixels_per_point(2.0)
        .with_theme(egui::Theme::Light)
        .renderer(tg_test_support::serialized_wgpu_renderer());
    let mut page = page_drawn_by(builder, change);
    page.run_steps(10);
    act(&mut page);
    page.run_steps(30);
    let image = page.render().expect("a picture");
    image.save(dir.join(format!("{name}.png"))).expect("saved");
}

#[test]
#[ignore = "saves pictures of the own profile under RUSTGRAM_SNAPSHOT_DIR (or the temp folder)"]
fn capture_what_can_be_done_with_the_own_profile() {
    use std::sync::Arc;
    use tg_app_core::info::own_profile::WornColors;
    tg_app_core::payments::gift_stickers::install_gift_sticker_source(Arc::new(
        crate::payments::tests_tgb2892::CakeStickers,
    ));
    let worn = |own: &mut OwnProfile| {
        own.look.worn = Some(WornColors {
            center: 0xC4_6B_9E,
            edge: 0x7A_2F_5C,
            pattern: 0x5A_1C_40,
            text: 0xFF_D9_EE,
        });
    };
    picture("own-1-cover", |_| {}, |_| {});
    picture("own-2-worn", worn, |_| {});
    picture(
        "own-3-rating",
        |_| {},
        |page| {
            left(page, &tr::lng_boost_level(12));
        },
    );
    picture(
        "own-4-phone",
        |_| {},
        |page| {
            let label = tr::lng_info_mobile_label();
            point(page, &label, egui::PointerButton::Secondary);
        },
    );
    picture(
        "own-5-post",
        |_| {},
        |page| {
            point(page, "Story #502", egui::PointerButton::Secondary);
        },
    );
    picture(
        "own-6-chosen",
        |_| {},
        |page| {
            choose(page, "Story #501", &tr::lng_context_select_msg());
            left(page, "Story #503");
        },
    );
}

/// The server says whose client is insecure, and their profile warns of it (TGB-3433).
#[test]
fn the_profile_of_a_person_with_an_insecure_client_warns() {
    const MIRA: PeerId = mock_peers::USER_MIRA;
    let warning = tr::lng_profile_unofficial_warning("", "Mira");
    let mut page = page(|_| {});
    page.state_mut().wrap = InfoWrapWidget::for_peer(MIRA);
    page.step();
    assert!(!has(&page, warning.trim()));
    // It comes with the full profile, while the page is open.
    page.state_mut().backend.unofficial_client = Some(MIRA);
    page.step();
    assert!(has(&page, warning.trim()));
}
