//! "My Profile" and the page of Saved Messages with a slow server: they open with what is known,
//! say that the rest is on its way, tell and try again what did not come, and read again what was
//! changed on another device.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_profile_extras::sample_tl_story_item;
use super::tests_reply_targets::{
    FakeRpcClient, GROUP_ID, PEER_ID, SELF_ID, build_live, tl_message, tl_user, tl_user_peer,
    wait_until,
};
use super::tests_wp71_live_wiring::make_tl_user_full;
use crate::LiveSession;
use crate::convert::from_data_peer;
use crate::window_waits::{in_background, while_drawing};
use tg_app_core::history::backend::ListState;
use tg_app_core::info::backend::{InfoBackend, STILL_LOADING};
use tg_app_core::info::own_profile::OwnProfile;
use tg_app_core::media::backend::MediaBackend;
use tg_app_core::stand_in::types::PeerId;

const SOON: Duration = Duration::from_secs(10);

/// What the server says about the own account now.
#[derive(Clone)]
struct Account {
    about: String,
    gifts: i32,
    stories: Vec<i32>,
    albums: Vec<(i32, String)>,
    saved_chats: Vec<i32>,
    on_top: Vec<i32>,
    is_down: bool,
}

type Server = Arc<Mutex<Account>>;

fn me() -> PeerId {
    from_data_peer(DataPeerId::from_user(DataUserId(SELF_ID as u64)))
}

fn full_user(account: &Account) -> Vec<u8> {
    let tl_enums::users::UserFull::UserFull(mut answer) =
        make_tl_user_full(SELF_ID, None, None, None);
    let tl_enums::UserFull::UserFull(full) = &mut answer.full_user;
    full.about = Some(account.about.clone());
    full.stargifts_count = Some(account.gifts);
    full.birthday = Some(tl_enums::Birthday::Birthday(tl_types::Birthday {
        day: 14,
        month: 3,
        year: Some(1994),
    }));
    full.business_location = Some(tl_enums::BusinessLocation::BusinessLocation(
        tl_types::BusinessLocation {
            geo_point: None,
            address: "12 Harbour Street".to_owned(),
        },
    ));
    let hours = tl_types::BusinessWorkHours {
        open_now: true,
        timezone_id: "Etc/Test".to_owned(),
        weekly_open: vec![tl_enums::BusinessWeeklyOpen::BusinessWeeklyOpen(
            tl_types::BusinessWeeklyOpen {
                start_minute: 540,
                end_minute: 1080,
            },
        )],
    };
    let rating = |stars, level| {
        tl_enums::StarsRating::StarsRating(tl_types::StarsRating {
            level,
            current_level_stars: 100 * i64::from(level),
            stars,
            next_level_stars: Some(100 * i64::from(level) + 100),
        })
    };
    full.stars_rating = Some(rating(250, 2));
    full.stars_my_pending_rating = Some(rating(340, 3));
    full.stars_my_pending_rating_date = Some(1_795_400_000);
    full.business_work_hours = Some(tl_enums::BusinessWorkHours::BusinessWorkHours(hours));
    answer.users = Vec::new();
    tl_enums::users::UserFull::UserFull(answer).to_bytes()
}

fn stories(ids: &[i32], on_top: &[i32]) -> Vec<u8> {
    let items = ids.iter().rev();
    let items = items.map(|id| sample_tl_story_item(*id, "A post", true, Some(vec![7])));
    tl_enums::stories::Stories::Stories(tl_types::stories::Stories {
        count: ids.len() as i32,
        stories: items.collect(),
        pinned_to_top: (!on_top.is_empty()).then(|| on_top.to_vec()),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

/// The stories that can be seen: all but the first one are new.
fn active(ids: &[i32]) -> Vec<u8> {
    let items = ids
        .iter()
        .map(|id| sample_tl_story_item(*id, "Now", false, None));
    let stories = tl_types::PeerStories {
        peer: tl_user_peer(SELF_ID),
        max_read_id: ids.first().copied(),
        stories: items.collect(),
    };
    tl_enums::stories::PeerStories::PeerStories(tl_types::stories::PeerStories {
        stories: tl_enums::PeerStories::PeerStories(stories),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

fn albums(albums: &[(i32, String)]) -> Vec<u8> {
    let album = |(album_id, title): &(i32, String)| {
        tl_enums::StoryAlbum::StoryAlbum(tl_types::StoryAlbum {
            album_id: *album_id,
            title: title.clone(),
            icon_photo: None,
            icon_video: None,
        })
    };
    tl_enums::stories::Albums::Albums(tl_types::stories::Albums {
        hash: 0,
        albums: albums.iter().map(album).collect(),
    })
    .to_bytes()
}

fn answer(server: &Server, ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    use tg_tl::Deserializable;
    use tl_fns::stories as s;
    let mut account = server.lock().expect("server");
    if account.is_down {
        return None;
    }
    match ctor {
        c if c == tl_fns::users::GetFullUser::CONSTRUCTOR_ID => Some(full_user(&account)),
        c if c == s::GetPeerStories::CONSTRUCTOR_ID => Some(active(&account.stories)),
        c if c == s::GetPinnedStories::CONSTRUCTOR_ID
            || c == s::GetStoriesArchive::CONSTRUCTOR_ID
            || c == s::GetAlbumStories::CONSTRUCTOR_ID =>
        {
            Some(stories(&account.stories, &account.on_top))
        }
        c if c == s::GetAlbums::CONSTRUCTOR_ID => Some(albums(&account.albums)),
        c if c == s::CreateAlbum::CONSTRUCTOR_ID => {
            let ask = s::CreateAlbum::from_bytes(bytes).expect("request");
            let id = 100 + account.albums.len() as i32;
            account.albums.push((id, ask.title.clone()));
            let album = tl_types::StoryAlbum {
                album_id: id,
                title: ask.title,
                icon_photo: None,
                icon_video: None,
            };
            Some(tl_enums::StoryAlbum::StoryAlbum(album).to_bytes())
        }
        c if c == s::UpdateAlbum::CONSTRUCTOR_ID => {
            let ask = s::UpdateAlbum::from_bytes(bytes).expect("request");
            let album = account.albums.iter_mut().find(|a| a.0 == ask.album_id)?;
            if let Some(title) = ask.title {
                album.1 = title;
            }
            let album = tl_types::StoryAlbum {
                album_id: album.0,
                title: album.1.clone(),
                icon_photo: None,
                icon_video: None,
            };
            Some(tl_enums::StoryAlbum::StoryAlbum(album).to_bytes())
        }
        c if c == s::DeleteAlbum::CONSTRUCTOR_ID => {
            let ask = s::DeleteAlbum::from_bytes(bytes).expect("request");
            account.albums.retain(|album| album.0 != ask.album_id);
            Some(true.to_bytes())
        }
        c if c == s::TogglePinnedToTop::CONSTRUCTOR_ID => {
            account.on_top = s::TogglePinnedToTop::from_bytes(bytes).expect("request").id;
            Some(true.to_bytes())
        }
        c if c == s::ReorderAlbums::CONSTRUCTOR_ID => {
            let order = s::ReorderAlbums::from_bytes(bytes).expect("request").order;
            let place = |id: i32| order.iter().position(|known| *known == id);
            account.albums.sort_by_key(|album| place(album.0));
            Some(true.to_bytes())
        }
        c if c == s::DeleteStories::CONSTRUCTOR_ID => {
            let ids = s::DeleteStories::from_bytes(bytes).expect("request").id;
            account.stories.retain(|id| !ids.contains(id));
            Some(ids.to_bytes())
        }
        c if c == s::TogglePinned::CONSTRUCTOR_ID => {
            // It names only those it changed.
            let ids = s::TogglePinned::from_bytes(bytes).expect("request").id;
            Some(ids[..1].to_vec().to_bytes())
        }
        c if c == tl_fns::messages::GetSavedDialogs::CONSTRUCTOR_ID => {
            let ids = &account.saved_chats;
            let answer = super::tests_list_pages::dialogs_answer(ids, ids.len(), false);
            Some(answer)
        }
        c if c == tl_fns::messages::GetPinnedSavedDialogs::CONSTRUCTOR_ID => {
            Some(super::tests_list_pages::dialogs_answer(&[], 0, false))
        }
        _ => None,
    }
}

fn session() -> (FakeRpcClient, LiveSession, Server) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let (rpc, live) = build_live(peer, vec![message]);
    let server = Arc::new(Mutex::new(Account {
        about: "Climbs hills.".to_owned(),
        gifts: 3,
        stories: vec![1, 2, 3],
        albums: vec![(7, "Hills".to_owned())],
        saved_chats: vec![1_001, 1_002],
        on_top: vec![1],
        is_down: false,
    }));
    let asked = Arc::clone(&server);
    rpc.set_handler(move |ctor, bytes| answer(&asked, ctor, bytes));
    (rpc, live, server)
}

fn look(live: &LiveSession) -> OwnProfile {
    while_drawing(|| live.own_profile()).expect("the own account is always known")
}

/// The page as it is once everything has come; drawn as the window does, one frame after another.
fn until(live: &LiveSession, is_there: impl Fn(&OwnProfile) -> bool) -> OwnProfile {
    let there = wait_until(|| is_there(&look(live)));
    let page = look(live);
    assert!(there, "{page:?}");
    page
}

fn push(rpc: &FakeRpcClient, update: tl_enums::Update) {
    rpc.push_updates(tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![update],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_795_350_000,
        seq: 0,
    }));
}

fn user_changed(rpc: &FakeRpcClient) {
    let update = tl_types::UpdateUser { user_id: SELF_ID };
    push(rpc, tl_enums::Update::User(update));
}

#[test]
fn the_page_opens_at_once_and_fills_when_the_server_answers() {
    let (rpc, live, _server) = session();
    rpc.hold();
    let first = look(&live);
    assert_eq!(first.profile.title, "Self Tester", "not \"Saved Messages\"");
    assert_eq!(first.profile.status, tg_lang::tr::lng_status_online());
    assert_eq!(first.state, ListState::Loading);
    assert!(first.hours.is_none());
    let posts = while_drawing(|| live.peer_pinned_stories(me(), 0, 50));
    assert_eq!(posts.expect_err("on its way"), STILL_LOADING);
    rpc.answer();

    let page = until(&live, |page| {
        page.state == ListState::Ready && !page.active_stories.is_empty()
    });
    assert_eq!(page.profile.bio, "Climbs hills.");
    assert!(page.profile.birthday.is_some());
    assert_eq!(page.gifts_count, 3);
    assert_eq!(page.location.expect("place").address, "12 Harbour Street");
    assert!(page.hours.is_some());
    // The first of the three was seen already.
    assert_eq!(page.active_stories, [1, 2, 3]);
    assert_eq!(page.look.story_ring, [false, true, true]);
    assert!(live.wait_box_work(SOON));
    // More frames ask nothing more.
    let asked = rpc.constructors().len();
    let _ = look(&live);
    assert!(live.wait_box_work(SOON));
    assert_eq!(rpc.constructors().len(), asked);
}

#[test]
fn a_page_that_did_not_come_says_so_and_is_tried_again() {
    let (_rpc, live, server) = session();
    server.lock().expect("server").is_down = true;
    let page = until(&live, |page| page.state == ListState::Failed);
    assert_eq!(page.profile.title, "Self Tester", "what is known stays");
    let failed = wait_until(|| {
        let posts = while_drawing(|| live.peer_pinned_stories(me(), 0, 50));
        posts.is_err_and(|why| why != STILL_LOADING)
    });
    assert!(failed);

    server.lock().expect("server").is_down = false;
    live.retry_reads_now();
    let page = until(&live, |page| page.state == ListState::Ready);
    assert_eq!(page.profile.bio, "Climbs hills.");
}

#[test]
fn what_another_device_changes_shows_on_the_open_page() {
    let (rpc, live, server) = session();
    until(&live, |page| {
        page.state == ListState::Ready && page.active_stories.len() == 3
    });
    assert!(live.wait_box_work(SOON));

    // The bio and the gifts: `updateUser` says only that something changed.
    {
        let mut account = server.lock().expect("server");
        account.about = "Swims now.".to_owned();
        account.gifts = 4;
    }
    user_changed(&rpc);
    let page = until(&live, |page| page.gifts_count == 4);
    assert_eq!(page.profile.bio, "Swims now.");

    // The name comes with its update.
    let name = tl_types::UpdateUserName {
        user_id: SELF_ID,
        first_name: "New".to_owned(),
        last_name: "Name".to_owned(),
        usernames: Vec::new(),
    };
    push(&rpc, tl_enums::Update::UserName(name));
    until(&live, |page| page.profile.title == "New Name");

    // A story that was posted is in the ring and in the lists.
    let posts = |live: &LiveSession| {
        let page = while_drawing(|| live.peer_stories_archive(me(), 0, 50));
        page.map_or(0, |page| page.stories.len())
    };
    assert!(wait_until(|| posts(&live) == 3));
    server.lock().expect("server").stories.push(4);
    let story = tl_types::UpdateStory {
        peer: tl_user_peer(SELF_ID),
        story: sample_tl_story_item(4, "New", false, None),
    };
    push(&rpc, tl_enums::Update::Story(story));
    until(&live, |page| page.active_stories == [1, 2, 3, 4]);
    assert!(wait_until(|| posts(&live) == 4));
}

#[test]
fn albums_are_made_renamed_and_deleted() {
    let (rpc, mut live, _server) = session();
    let names = |live: &LiveSession| -> Vec<String> {
        let albums = while_drawing(|| live.peer_story_albums(me())).unwrap_or_default();
        albums.into_iter().map(|album| album.title).collect()
    };
    assert!(wait_until(|| names(&live) == ["Hills"]));
    let id = in_background(|| live.create_story_album(me(), "Sea"));
    let id = id.expect("made");
    user_changed(&rpc);
    assert!(wait_until(|| names(&live) == ["Hills", "Sea"]));
    in_background(|| {
        live.update_story_album(me(), id, Some("Lake"), &[2, 3], &[1])
            .expect("renamed");
    });
    let ask = rpc.calls::<tl_fns::stories::UpdateAlbum>().remove(0);
    assert_eq!(ask.add_stories, Some(vec![2, 3]));
    assert_eq!(ask.delete_stories, Some(vec![1]));
    user_changed(&rpc);
    assert!(wait_until(|| names(&live) == ["Hills", "Lake"]));
    in_background(|| live.delete_story_album(me(), id)).expect("deleted");
    user_changed(&rpc);
    assert!(wait_until(|| names(&live) == ["Hills"]));
}

#[test]
fn saved_chats_load_and_a_failure_is_told_and_tried_again() {
    let (rpc, live, server) = session();
    let chats = || while_drawing(|| live.saved_chats(me()));
    rpc.hold();
    assert_eq!(chats().state, ListState::Loading);
    assert!(chats().rows.is_empty());
    server.lock().expect("server").is_down = true;
    rpc.answer();
    assert!(wait_until(|| chats().state == ListState::Failed));

    server.lock().expect("server").is_down = false;
    live.list_loads.retry_all_now();
    assert!(wait_until(|| chats().rows.len() == 2));
    let shown = chats();
    assert_eq!(shown.rows[0].title, "Person 2", "the newest is first");
    assert_eq!(shown.rows[0].preview, "note 1002");
    assert_eq!(shown.state, ListState::Ready);
}

/// `messages.getMessageReactionsList` with the own account: the row has its name, not the title of
/// Saved Messages.
#[test]
fn the_own_account_has_its_name_among_other_people() {
    let _background = crate::window_waits::as_background();
    let (rpc, live, _server) = session();
    rpc.set_handler(|ctor, _| {
        let reaction = |id| {
            tl_enums::MessagePeerReaction::MessagePeerReaction(tl_types::MessagePeerReaction {
                big: false,
                unread: false,
                my: id == SELF_ID,
                peer_id: tl_user_peer(id),
                date: 1_795_350_000,
                reaction: tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
                    emoticon: "👍".to_owned(),
                }),
            })
        };
        let list = tl_types::messages::MessageReactionsList {
            count: 2,
            reactions: vec![reaction(SELF_ID), reaction(PEER_ID)],
            chats: Vec::new(),
            users: vec![tl_user(PEER_ID, "Peer Two")],
            next_offset: None,
        };
        let list = tl_enums::messages::MessageReactionsList::MessageReactionsList(list);
        (ctor == tl_fns::messages::GetMessageReactionsList::CONSTRUCTOR_ID).then(|| list.to_bytes())
    });
    let group = PeerId::from_channel(GROUP_ID as u64);
    let who = tg_app_core::stand_in::types::MsgId(42);
    let page = live.message_reactions_list_live(group, who, None, None, 50);
    let names: Vec<_> = page
        .expect("who reacted")
        .entries
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["Self Tester", "Peer Two"]);
}

/// The name under a photo of a profile and under one of a chat (`OverlayWidget::_from`).
#[test]
fn the_viewer_knows_whose_photo_it_is() {
    let mut message = tl_message(10, tl_user_peer(PEER_ID), SELF_ID, "look", None);
    if let tl_enums::Message::Message(message) = &mut message {
        message.media = Some(super::tests_reply_preview_wave4::tl_photo_media(5));
    }
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let (_rpc, live) = build_live(peer, vec![message]);
    let item = live.read_session(|session| {
        let id = tg_data::FullMsgId::new(peer, tg_data::MsgId(10));
        crate::convert::message_to_viewer_media_item(session, session.message(id)?)
    });
    let mut item = item.expect("the photo");
    assert_eq!(item.sender_name, "Self Tester");
    assert_eq!(live.item_sender(&item), Some(me().0));
    item.msg_id = 0;
    assert_eq!(live.item_sender(&item), Some(from_data_peer(peer).0));
}

/// "Delete" is about the photo that is there now, not about the one before it.
#[test]
fn a_new_photo_is_the_one_that_delete_takes() {
    use tg_app_core::info::backend::EmojiUserpicRequest;
    use tg_tl::Identifiable as _;
    let photo =
        |id: i64| super::tests_wp71_live_wiring::make_tl_photo(id, id * 10 + 1, vec![id as u8]);
    let with_photo = |id: i64| {
        let mut user = tl_user(SELF_ID, "Self");
        if let tl_enums::User::User(user) = &mut user {
            user.photo = Some(tl_enums::UserProfilePhoto::UserProfilePhoto(
                tl_types::UserProfilePhoto {
                    has_video: false,
                    personal: false,
                    photo_id: id,
                    stripped_thumb: None,
                    dc_id: 2,
                },
            ));
        }
        user
    };
    let (rpc, mut live, _server) = session();
    live.write_session(|session| {
        session.cache_photo(tg_api::convert::photo_from_tl(&photo(1)).expect("photo"));
        tg_api::convert::apply_tl_users_and_chats(session, &[with_photo(1)], &[]);
    });
    let shown = |live: &LiveSession| {
        let photo = while_drawing(|| live.active_profile_photo_ref(me()));
        photo.map(|photo| photo.id)
    };
    assert!(wait_until(|| shown(&live) == Some(1)));

    let answer = tl_enums::photos::Photo::Photo(tl_types::photos::Photo {
        photo: photo(2),
        users: vec![with_photo(2)],
    });
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::photos::UploadProfilePhoto::CONSTRUCTOR_ID).then(|| answer.to_bytes())
    });
    let emoji = EmojiUserpicRequest {
        emoji_id: 5,
        emoji_glyph: "🚀".to_owned(),
        background_colors: vec![0x54A9EB],
    };
    {
        let _background = crate::window_waits::as_background();
        live.upload_emoji_userpic(me(), emoji).expect("uploaded");
    }
    assert_ne!(shown(&live), Some(1), "the old photo would be deleted");
    assert!(wait_until(|| shown(&live) == Some(2)));
}

/// The request replaces the whole list: a pin that this device has not seen must not be lost.
#[test]
fn a_new_pin_keeps_the_pins_of_other_devices() {
    let (rpc, mut live, server) = session();
    let on_top = |live: &LiveSession| {
        let page = while_drawing(|| live.peer_pinned_stories(me(), 0, 50));
        page.map(|page| page.pinned_to_top).unwrap_or_default()
    };
    assert!(wait_until(|| on_top(&live) == [1]));
    server.lock().expect("server").on_top = vec![2, 1];
    in_background(|| live.pin_stories(me(), &[3], true)).expect("pinned");
    let ask = rpc.calls::<tl_fns::stories::TogglePinnedToTop>().remove(0);
    assert_eq!(ask.id, [3, 2, 1]);
    // Nobody tells about an own change: the open page reads the list again.
    assert!(wait_until(|| on_top(&live) == [3, 2, 1]));
    in_background(|| live.pin_stories(me(), &[2, 1], false)).expect("unpinned");
    assert!(wait_until(|| on_top(&live) == [3]));
}

#[test]
fn posts_and_albums_are_changed_and_read_again() {
    let (rpc, mut live, server) = session();
    let sea = (8, "Sea".to_owned());
    server.lock().expect("server").albums.push(sea);
    let names = |live: &LiveSession| -> Vec<String> {
        let albums = while_drawing(|| live.peer_story_albums(me())).unwrap_or_default();
        albums.into_iter().map(|album| album.title).collect()
    };
    let posts = |live: &LiveSession| {
        let page = while_drawing(|| live.peer_pinned_stories(me(), 0, 50));
        page.map_or(0, |page| page.stories.len())
    };
    assert!(wait_until(|| names(&live) == ["Hills", "Sea"]));
    assert!(wait_until(|| posts(&live) == 3));
    in_background(|| live.reorder_story_albums(me(), &[8, 7])).expect("sorted");
    assert!(wait_until(|| names(&live) == ["Sea", "Hills"]));
    in_background(|| live.reorder_album_stories(me(), 7, &[2, 1, 3])).expect("sorted");
    let ask = rpc.calls::<tl_fns::stories::UpdateAlbum>().remove(0);
    assert_eq!(ask.order, Some(vec![2, 1, 3]));
    assert_eq!((ask.add_stories, ask.delete_stories), (None, None));
    // One of the two was in the archive already.
    in_background(|| live.set_stories_in_profile(me(), &[1, 2], false)).expect("hidden");
    in_background(|| live.delete_stories(me(), &[2])).expect("deleted");
    assert!(wait_until(|| posts(&live) == 2));
}

#[test]
fn the_rating_and_a_worn_gift_are_on_the_cover() {
    use tg_app_core::info::own_profile::{Rating, WornColors};
    let (rpc, live, _server) = session();
    let page = until(&live, |page| page.state == ListState::Ready);
    let rating = page.look.rating.expect("a rating");
    let now = Rating {
        level: 2,
        stars: 250,
        this_level_stars: 200,
        next_level_stars: 300,
    };
    assert_eq!(rating.now, now);
    let (later, when) = rating.pending.expect("another one is coming");
    assert_eq!((later.level, later.stars, when), (3, 340, 1_795_400_000));
    assert_eq!(page.look.worn, None);

    let worn = |till| {
        let status = tl_types::EmojiStatusCollectible {
            collectible_id: 5,
            document_id: 50,
            title: "Star".to_owned(),
            slug: "Star-5".to_owned(),
            pattern_document_id: 51,
            center_color: 0x01_02_03,
            edge_color: 0x04_05_06,
            pattern_color: 0x07_08_09,
            text_color: 0x0A_0B_0C,
            until: till,
        };
        let update = tl_types::UpdateUserEmojiStatus {
            user_id: SELF_ID,
            emoji_status: tl_enums::EmojiStatus::Collectible(status),
        };
        push(&rpc, tl_enums::Update::UserEmojiStatus(update));
    };
    worn(None);
    let page = until(&live, |page| page.look.worn.is_some());
    let colors = WornColors {
        center: 0x01_02_03,
        edge: 0x04_05_06,
        pattern: 0x07_08_09,
        text: 0x0A_0B_0C,
    };
    assert_eq!(page.look.worn, Some(colors));
    assert_eq!(page.look.pattern_emoji_id, Some(51));
    // Its time is over.
    worn(Some(1_000));
    until(&live, |page| page.look.worn.is_none());
}
