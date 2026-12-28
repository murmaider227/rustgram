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
    SendStoryRequest, StoriesBackend, StoryPrivacyInput, StoryUploadMedia,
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
