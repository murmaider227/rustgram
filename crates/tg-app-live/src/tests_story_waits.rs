//! Stories: the window goes on while the server is asked, a refusal takes the change back and is
//! told, and nothing is posted or sent twice.

use std::time::Duration;

use tg_data::{ChannelId, FullStoryId, PeerId as DataPeerId, ReactionId, UserId as DataUserId};
use tg_stories::{StoriesStore, StoryPrivacy};
use tg_tl::{Deserializable, enums as tl_enums, functions as tl_fns, types as tl_types};

use super::tests_money::{Server, session, updates};
use super::tests_stories_channels_conformance::synthetic_photo_story_item;
use crate::LiveSession;
use crate::window_waits::{as_background, while_drawing};
use tg_app_core::stories::backend::{
    EditStoryRequest, SendStoryRequest, StoriesBackend, StoriesPosting, StoryPrivacyInput,
    StoryUploadMedia, UPLOAD_CANCELLED,
};

const SOON: Duration = Duration::from_secs(10);
const NOW: i32 = 1_795_300_100;

fn friend() -> DataPeerId {
    DataPeerId::from_user(DataUserId(5_001))
}

fn shop() -> DataPeerId {
    DataPeerId::from_channel(ChannelId(600))
}

fn story(id: i32) -> FullStoryId {
    FullStoryId::new(friend(), id)
}

fn stories(of: &[i32]) -> tl_enums::stories::PeerStories {
    let list = of.iter().map(|id| photo_story(*id)).collect();
    tl_enums::stories::PeerStories::PeerStories(tl_types::stories::PeerStories {
        stories: tl_enums::PeerStories::PeerStories(tl_types::PeerStories {
            peer: tl_enums::Peer::User(tl_types::PeerUser { user_id: 5_001 }),
            max_read_id: None,
            stories: list,
        }),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

fn photo_story(id: i32) -> tl_enums::StoryItem {
    synthetic_photo_story_item(id, NOW - 60, NOW + 3_600)
}

type PeerStories = tl_fns::stories::GetPeerStories;
type React = tl_fns::stories::SendReaction;
type ById = tl_fns::stories::GetStoriesByID;

/// What the window does in every frame.
fn frame(live: &mut LiveSession, store: &mut StoriesStore) -> Vec<String> {
    while_drawing(|| {
        let actions = store.take_actions();
        live.execute_actions(store, actions, NOW);
        live.drain_story_updates(store, NOW);
        live.take_notes()
    })
}

/// A store with story 7 of a friend.
fn store_with_story(server: &Server, live: &mut LiveSession) -> StoriesStore {
    let mut store = StoriesStore::new(DataPeerId::from_user(DataUserId(1)));
    server.answers::<PeerStories>(&stories(&[7]));
    store.request_peer_stories(friend());
    frame(live, &mut store);
    assert!(live.wait_stories(SOON));
    frame(live, &mut store);
    assert!(store.lookup(story(7)).is_ok());
    store
}

#[test]
fn stories_load_while_the_window_goes_on() {
    let server = Server::default();
    let mut live = session(&server);
    let mut store = StoriesStore::new(DataPeerId::from_user(DataUserId(1)));
    server.answers::<PeerStories>(&stories(&[7]));
    server.is_slow(true);
    store.request_peer_stories(friend());
    frame(&mut live, &mut store);
    // Asked for in the next frames too: one request.
    store.request_peer_stories(friend());
    frame(&mut live, &mut store);
    assert!(store.lookup(story(7)).is_err());
    assert!(!live.wait_stories(Duration::ZERO));
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    frame(&mut live, &mut store);
    assert!(store.lookup(story(7)).is_ok());
    assert_eq!(server.times::<PeerStories>(), 1);
}

fn thumb(emoji: &str) -> Option<ReactionId> {
    Some(ReactionId::Emoji(emoji.to_owned()))
}

fn shown(store: &StoriesStore) -> Option<ReactionId> {
    store.lookup(story(7)).expect("story").sent_reaction.clone()
}

#[test]
fn a_refused_reaction_goes_back_with_a_note() {
    let server = Server::default();
    let mut live = session(&server);
    let mut store = store_with_story(&server, &mut live);
    server.refuses::<React>(400, "REACTION_INVALID");
    server.answers::<ById>(&tl_enums::stories::Stories::Stories(
        tl_types::stories::Stories {
            count: 1,
            stories: vec![photo_story(7)],
            pinned_to_top: None,
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    store.send_reaction(story(7), thumb("👍"));
    assert_eq!(shown(&store), thumb("👍"), "at once");
    frame(&mut live, &mut store);
    assert!(live.wait_stories(SOON));
    let notes = frame(&mut live, &mut store);
    assert_eq!(
        notes,
        ["The reaction was not changed. This reaction is not allowed here."]
    );
    frame(&mut live, &mut store);
    assert!(live.wait_stories(SOON));
    frame(&mut live, &mut store);
    assert_eq!(shown(&store), None, "as the server has it");
}

#[test]
fn two_quick_reactions_end_in_the_last_one() {
    let server = Server::default();
    let mut live = session(&server);
    let mut store = store_with_story(&server, &mut live);
    server.answers::<React>(&updates());
    server.is_slow(true);
    store.send_reaction(story(7), thumb("👍"));
    frame(&mut live, &mut store);
    store.send_reaction(story(7), thumb("🔥"));
    frame(&mut live, &mut store);
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    assert!(frame(&mut live, &mut store).is_empty());
    assert_eq!(shown(&store), thumb("🔥"));
    let sent = server.requests::<React>();
    let last = React::from_bytes(sent.last().expect("sent")).expect("decode");
    assert_eq!(sent.len(), 2);
    assert_eq!(
        last.reaction,
        tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
            emoticon: "🔥".to_owned()
        })
    );
}

#[test]
fn stories_that_were_not_hidden_come_back_with_a_note() {
    type Hide = tl_fns::stories::TogglePeerStoriesHidden;
    let server = Server::default();
    let mut live = session(&server);
    let mut store = store_with_story(&server, &mut live);
    let mut contact = store.peer_meta(friend());
    contact.is_contact = true;
    store.set_peer_meta(friend(), contact);
    server.refuses::<Hide>(400, "PEER_ID_INVALID");
    server.is_slow(true);
    store.toggle_hidden(friend(), true);
    frame(&mut live, &mut store);
    assert!(store.peer_meta(friend()).stories_hidden, "at once");
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    let notes = frame(&mut live, &mut store);
    assert_eq!(
        notes,
        ["The stories were not hidden. The server refused it."]
    );
    frame(&mut live, &mut store);
    assert!(!store.peer_meta(friend()).stories_hidden);
}

fn new_story() -> SendStoryRequest {
    SendStoryRequest {
        peer_id: DataPeerId::from_user(DataUserId(1)),
        media: StoryUploadMedia::Photo {
            bytes: vec![7; 64],
            file_name: "a.jpg".to_owned(),
        },
        caption: tg_text::TextWithEntities::default(),
        privacy: StoryPrivacyInput {
            privacy: StoryPrivacy::Public,
            ..StoryPrivacyInput::default()
        },
        period: None,
        pinned: false,
        noforwards: false,
        albums: Vec::new(),
        locations: Vec::new(),
        suggested_reactions: Vec::new(),
        channel_posts: Vec::new(),
        url_areas: Vec::new(),
        weather_areas: Vec::new(),
    }
}

#[test]
fn a_story_without_an_answer_is_not_posted_twice() {
    let _background = as_background();
    type Post = tl_fns::stories::SendStory;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    server.refuses::<Post>(500, "RPC_CALL_FAIL");
    let post = |live: &mut LiveSession, story| {
        StoriesBackend::send_story(live, None, story, NOW).map(drop)
    };
    assert!(post(&mut live, new_story()).is_err());
    server.refuses::<Post>(400, "RANDOM_ID_DUPLICATE");
    post(&mut live, new_story()).expect("the first try was posted");
    server.answers::<Post>(&updates());
    post(&mut live, new_story()).expect("another one");
    let numbers: Vec<i64> = server
        .requests::<Post>()
        .iter()
        .map(|bytes| Post::from_bytes(bytes).expect("decode").random_id)
        .collect();
    let [first, .., duplicate, another] = numbers[..] else {
        panic!("{numbers:?}");
    };
    assert_eq!(first, duplicate, "the same story has the same number");
    assert_ne!(first, another);
}

#[test]
fn a_shared_story_reaches_every_chat_that_takes_it() {
    let _background = as_background();
    type Share = tl_fns::messages::SendMedia;
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<Share>(400, "CHAT_WRITE_FORBIDDEN");
    let error = live
        .share_story(story(7), &[friend(), shop()], "look")
        .expect_err("refused");
    assert!(error.contains("Ann and 1 more"), "{error}");
    assert_eq!(server.times::<Share>(), 2, "both were asked");
}

#[test]
fn a_reply_without_an_answer_keeps_its_number() {
    let _background = as_background();
    type Reply = tl_fns::messages::SendMessage;
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<Reply>(500, "RPC_CALL_FAIL");
    assert!(live.send_story_reply(story(7), "Hi", NOW).is_err());
    server.refuses::<Reply>(400, "RANDOM_ID_DUPLICATE");
    live.send_story_reply(story(7), "Hi", NOW)
        .expect("it was sent");
    let number = |bytes: &Vec<u8>| Reply::from_bytes(bytes).expect("decode").random_id;
    let numbers: Vec<i64> = server.requests::<Reply>().iter().map(number).collect();
    assert_eq!(numbers[0], numbers[1]);
}

#[test]
fn someone_the_stories_were_not_hidden_from_is_shown_as_before() {
    type Hide = tl_fns::contacts::Block;
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<Hide>(400, "PEER_ID_INVALID");
    server.is_slow(true);
    while_drawing(|| live.set_viewer_stories_blocked(friend(), true));
    assert!(live.is_viewer_stories_blocked(friend()), "at once");
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    assert!(!live.is_viewer_stories_blocked(friend()));
    let notes = live.take_notes();
    assert_eq!(
        notes,
        ["Your stories were not hidden. The server refused it."]
    );
}

#[test]
fn a_story_without_an_answer_keeps_its_number_when_another_one_was_posted_since() {
    let _background = as_background();
    type Post = tl_fns::stories::SendStory;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    let mut post = |caption: &str| {
        let mut story = new_story();
        story.caption = tg_text::TextWithEntities::simple(caption.to_owned());
        let _ = StoriesBackend::send_story(&mut live, None, story, NOW);
        let bytes = server.requests::<Post>().pop().expect("asked");
        Post::from_bytes(&bytes).expect("decode").random_id
    };
    server.refuses::<Post>(500, "RPC_CALL_FAIL");
    let first = post("one");
    server.answers::<Post>(&updates());
    assert_ne!(post("two"), first);
    assert_eq!(post("one"), first, "it may be posted already");
}

#[test]
fn two_refused_clicks_on_who_sees_the_stories_leave_what_the_server_has() {
    let server = Server::default();
    let mut live = session(&server);
    server.refuses::<tl_fns::contacts::Block>(400, "PEER_ID_INVALID");
    server.refuses::<tl_fns::contacts::Unblock>(400, "PEER_ID_INVALID");
    server.is_slow(true);
    while_drawing(|| {
        live.set_viewer_stories_blocked(friend(), true);
        live.set_viewer_stories_blocked(friend(), false);
    });
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    assert!(!live.is_viewer_stories_blocked(friend()), "they see them");
}

#[test]
fn two_refused_clicks_on_hide_stories_leave_them_where_they_were() {
    type Hide = tl_fns::stories::TogglePeerStoriesHidden;
    let server = Server::default();
    let mut live = session(&server);
    let mut store = store_with_story(&server, &mut live);
    let mut contact = store.peer_meta(friend());
    contact.is_contact = true;
    store.set_peer_meta(friend(), contact);
    server.refuses::<Hide>(400, "PEER_ID_INVALID");
    server.is_slow(true);
    for hidden in [true, false] {
        store.toggle_hidden(friend(), hidden);
        frame(&mut live, &mut store);
    }
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
    frame(&mut live, &mut store);
    frame(&mut live, &mut store);
    assert!(!store.peer_meta(friend()).stories_hidden);
}

fn options(texts: &[&str]) -> tl_enums::ReportResult {
    let option = |text: &&str| {
        tl_enums::MessageReportOption::MessageReportOption(tl_types::MessageReportOption {
            text: (*text).to_owned(),
            option: text.as_bytes().to_vec(),
        })
    };
    tl_enums::ReportResult::ChooseOption(tl_types::ReportResultChooseOption {
        title: "Why?".to_owned(),
        options: texts.iter().map(option).collect(),
    })
}

#[test]
fn a_story_is_called_reported_only_when_it_was_and_for_the_reason_that_was_chosen() {
    let _background = as_background();
    type Report = tl_fns::stories::Report;
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<Report>(&options(&["Child abuse", "Violence"]));
    assert!(
        live.report_story(story(7), "Spam").is_err(),
        "no such reason"
    );
    let sent = server.requests::<Report>();
    assert_eq!(sent.len(), 1, "nothing was chosen for the person");
    // The server goes on asking.
    server.answers::<Report>(&options(&["Spam"]));
    assert!(live.report_story(story(7), "Spam").is_err());
    server.answers::<Report>(&tl_enums::ReportResult::Reported);
    live.report_story(story(7), "Spam").expect("reported");
}

#[test]
fn a_new_reaction_stays_when_the_story_was_read_before_it() {
    let server = Server::default();
    let mut live = session(&server);
    let mut store = store_with_story(&server, &mut live);
    server.answers::<React>(&updates());
    server.answers::<ById>(&tl_enums::stories::Stories::Stories(
        tl_types::stories::Stories {
            count: 1,
            stories: vec![photo_story(7)],
            pinned_to_top: None,
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    store.resolve(story(7), true);
    store.flush_resolve_requests();
    frame(&mut live, &mut store);
    // It is read, and the answer waits for the next frame.
    assert!(live.wait_stories(SOON));
    server.is_slow(true);
    store.send_reaction(story(7), thumb("🔥"));
    let actions = store.take_actions();
    while_drawing(|| live.execute_actions(&mut store, actions, NOW));
    frame(&mut live, &mut store);
    assert_eq!(shown(&store), thumb("🔥"));
    server.is_slow(false);
    assert!(live.wait_stories(SOON));
}

fn me() -> DataPeerId {
    DataPeerId::from_user(DataUserId(1))
}

type Post = tl_fns::stories::SendStory;
type Edit = tl_fns::stories::EditStory;

fn uploads(live: &LiveSession) -> Vec<(u64, bool)> {
    let uploads = live.pending_uploads();
    uploads.iter().map(|u| (u.id, u.failed)).collect()
}

fn new_picture(caption: &str) -> EditStoryRequest {
    EditStoryRequest {
        peer_id: me(),
        story_id: 7,
        media: Some(new_story().media),
        media_areas: None,
        caption: Some(tg_text::TextWithEntities::simple(caption.to_owned())),
        privacy: None,
    }
}

/// "Try Again" (`Api::Stories::retry`): the same story goes out once more, with the same number,
/// and nothing else does.
#[test]
fn a_story_that_failed_is_posted_again() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    server.refuses::<Post>(500, "RPC_CALL_FAIL");
    let mut other = new_story();
    other.caption = tg_text::TextWithEntities::simple("other".to_owned());
    assert!(live.post_story(901, new_story(), NOW).is_err());
    assert!(live.post_story(902, other, NOW).is_err());
    assert_eq!(
        uploads(&live),
        [(901, true), (902, true)],
        "each has a mark"
    );
    assert!(live.retry_upload(901, NOW).is_err());
    assert_eq!(uploads(&live), [(901, true), (902, true)]);
    server.answers::<Post>(&updates());
    assert_eq!(live.retry_upload(901, NOW), Ok(()));
    assert_eq!(uploads(&live), [(902, true)]);
    let numbers: Vec<i64> = server
        .requests::<Post>()
        .iter()
        .map(|bytes| Post::from_bytes(bytes).expect("decode").random_id)
        .collect();
    let [one, two, again, last] = numbers[..] else {
        panic!("{numbers:?}");
    };
    assert!(
        one != two && one == again && one == last,
        "maybe posted already"
    );

    live.remove_upload(902);
    let gone = live.retry_upload(902, NOW);
    assert_eq!(gone, Err(UPLOAD_CANCELLED.to_owned()));
    assert_eq!(server.times::<Post>(), 4);
}

/// An old edit that comes after a newer one would undo it, and may show the story to more people.
#[test]
fn a_newer_edit_ends_the_older_ones_of_the_same_story() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    server.refuses::<Edit>(400, "MEDIA_INVALID");
    let other = EditStoryRequest {
        story_id: 8,
        ..new_picture("other story")
    };
    assert!(live.post_edit(903, new_picture("old"), NOW).is_err());
    assert!(live.post_edit(904, other, NOW).is_err());
    server.answers::<Edit>(&updates());
    let caption_only = EditStoryRequest {
        media: None,
        ..new_picture("new")
    };
    assert_eq!(live.post_edit(905, caption_only, NOW), Ok(()));
    assert_eq!(uploads(&live), [(904, true)]);
    assert!(live.retry_upload(903, NOW).is_err());
    assert_eq!(server.times::<Edit>(), 3, "the old one is not sent");
    assert_eq!(live.retry_upload(904, NOW), Ok(()));

    // Also when the older one is still on its way.
    server.is_slow(true);
    let mut older = live.clone();
    let older = std::thread::spawn(move || {
        let _background = as_background();
        older.post_edit(906, new_picture("old"), NOW)
    });
    while uploads(&live).is_empty() {
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut newer = live.clone();
    let newer = std::thread::spawn(move || {
        let _background = as_background();
        newer.post_edit(907, new_picture("new"), NOW)
    });
    while uploads(&live) != [(907, false)] {
        std::thread::sleep(Duration::from_millis(2));
    }
    server.is_slow(false);
    let older = older.join().expect("no panic");
    assert_eq!(older, Err(UPLOAD_CANCELLED.to_owned()));
    assert_eq!(newer.join().expect("no panic"), Ok(()));
    let last = Edit::from_bytes(server.requests::<Edit>().last().expect("sent"));
    assert_eq!(last.expect("decode").caption.as_deref(), Some("new"));
}

/// "Stop uploading" is about one upload.
#[test]
fn stopping_an_upload_leaves_the_others() {
    let _background = as_background();
    let server = Server::default();
    let live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    server.answers::<Post>(&updates());
    server.is_slow(true);
    let post = |upload: u64| {
        let mut live = live.clone();
        std::thread::spawn(move || {
            let _background = as_background();
            let mut story = new_story();
            story.period = Some(i32::try_from(upload).expect("small"));
            live.post_story(upload, story, NOW)
        })
    };
    let (one, two) = (post(908), post(909));
    while uploads(&live).len() < 2 {
        std::thread::sleep(Duration::from_millis(2));
    }
    live.clone().remove_upload(908);
    assert_eq!(uploads(&live), [(909, false)]);
    server.is_slow(false);
    let one = one.join().expect("no panic");
    assert_eq!(one, Err(UPLOAD_CANCELLED.to_owned()));
    assert_eq!(two.join().expect("no panic"), Ok(()));
    assert_eq!(server.times::<Post>(), 1);
}

/// A try that ends before anything is sent leaves the story where it can be tried again.
#[test]
fn a_try_that_does_not_begin_keeps_the_failed_story() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<tl_fns::upload::SaveFilePart>(&true);
    server.refuses::<Post>(400, "STORIES_TOO_MUCH");
    let mut story = new_story();
    story.privacy.disallow_peers = vec![friend()];
    assert!(live.post_story(910, story, NOW).is_err());
    // The person it is hidden from is not known any more: they would see it.
    live.write_session(|s| *s = tg_data::Session::new(DataUserId(1)));
    assert!(live.retry_upload(910, NOW).is_err());
    assert_eq!(server.times::<Post>(), 1, "nothing was sent");
    assert_eq!(uploads(&live), [(910, true)]);
}

/// Stealth Mode ends by the time of the server (`base::unixtime::now`).
#[test]
fn stories_go_by_the_clock_of_the_server() {
    let server = Server::default();
    let live = session(&server);
    let here = crate::convert::now_unix_i32();
    server.is_ahead_by(3_600);
    assert!((live.server_now() - here - 3_600).abs() < 5);
}

/// `AppConfig::storiesPostingAvailable`.
#[test]
fn stories_are_posted_only_where_the_server_lets_one() {
    let server = Server::default();
    let live = session(&server);
    let me = DataPeerId::from_user(DataUserId(1));
    let sets = |value: &str| {
        let value = tg_api::AppConfigValue::String(value.to_owned());
        let mut cache = live.cache.lock().expect("cache");
        cache.app_config.insert("stories_posting".to_owned(), value);
    };
    assert_eq!(live.stories_posting(), StoriesPosting::Enabled);
    assert!(live.can_post_stories_as(me) && !live.can_post_stories_as(friend()));
    assert!(!live.can_post_stories_as(shop()), "not an administrator");
    sets("premium");
    assert_eq!(live.stories_posting(), StoriesPosting::Premium);
    assert!(live.can_post_stories_as(me), "Premium is offered");
    sets("disabled");
    assert_eq!(live.stories_posting(), StoriesPosting::Disabled);
    assert!(!live.can_post_stories_as(me));
}

/// `Api::Stories::checkCanSend`: no story is left, or the server says why not.
#[test]
fn the_server_says_whether_one_more_story_is_allowed() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    let own = live.self_peer_id();
    let remains = |count_remains| {
        tl_enums::stories::CanSendStoryCount::CanSendStoryCount(
            tl_types::stories::CanSendStoryCount { count_remains },
        )
    };
    type Ask = tl_fns::stories::CanSendStory;
    server.answers::<Ask>(&remains(1));
    assert_eq!(live.can_send_story(own), Ok(()));
    server.answers::<Ask>(&remains(0));
    let refused = live.can_send_story(own).expect_err("none left");
    let poster = tg_app_core::user_error::StoryPoster::default();
    let told = tg_app_core::user_error::story_refused(&refused, poster);
    assert_eq!(
        told,
        tg_lang::tr::lng_story_limit_count_premium(50).replace("**", "")
    );
    server.refuses::<Ask>(400, "STORY_SEND_FLOOD_WEEKLY_86400");
    let refused = live.can_send_story(own).expect_err("refused");
    assert!(refused.contains("STORY_SEND_FLOOD_WEEKLY"), "{refused}");
}
