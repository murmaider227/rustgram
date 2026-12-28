//! What boxes and profiles ask the server for: the window does not wait, requests about one chat
//! keep their order, and the answer goes to the account that asked.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tg_data::rights::{ChatAdminRights, ChatBannedRights};
use tg_data::{ChannelId, PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{Identifiable, functions as tl_fns};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::convert::from_data_peer;
use crate::window_waits::while_drawing;
use tg_app_core::chat_helpers::backend::ChatHelpersBackend;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::info::backend::{
    ChannelStickerSetRef, CreateChannelRequest, CreateGroupRequest, InfoBackend, InviteLinkRequest,
    UpdatePeerColorRequest, UpdatePeerInfoRequest,
};
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error;

const SOON: Duration = Duration::from_secs(10);

fn person() -> PeerId {
    from_data_peer(DataPeerId::from_user(DataUserId(PEER_ID as u64)))
}

fn group() -> PeerId {
    from_data_peer(DataPeerId::from_channel(ChannelId(700)))
}

fn channel() -> PeerId {
    from_data_peer(DataPeerId::from_channel(ChannelId(800)))
}

fn session() -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    build_live(
        DataPeerId::from_user(DataUserId(PEER_ID as u64)),
        vec![message],
    )
}

type Save = fn(&mut dyn InfoBackend) -> Result<(), String>;

/// Everything a box, a switch or a profile saves, by the name of its first request.
fn saves() -> Vec<(&'static str, u32, Save)> {
    macro_rules! save {
        ($request:path, $save:expr) => {
            (stringify!($request), <$request>::CONSTRUCTOR_ID, $save)
        };
    }
    use tl_fns::{channels, contacts, messages};
    vec![
        save!(messages::CreateChat, |b| b
            .create_group(CreateGroupRequest {
                title: "Cats".to_owned(),
                member_ids: vec![person()],
                auto_delete_ttl_seconds: 0,
                has_custom_photo: false,
            })
            .map(drop)),
        save!(channels::CreateChannel, |b| b
            .create_channel(CreateChannelRequest {
                title: "News".to_owned(),
                description: String::new(),
                is_public: false,
                username: None,
                no_forwards: false,
                has_custom_photo: false,
            })
            .map(drop)),
        save!(channels::EditTitle, |b| b.update_peer_info(
            group(),
            UpdatePeerInfoRequest {
                title: "Another name".to_owned(),
                description: String::new(),
                is_public: false,
                username: None,
                no_forwards: false,
            },
        )),
        save!(messages::EditChatDefaultBannedRights, |b| b
            .update_default_permissions(
                group(),
                ChatBannedRights::SEND_POLLS,
                0
            )),
        save!(channels::EditAdmin, |b| b.update_admin_rights(
            group(),
            person(),
            ChatAdminRights::PIN_MESSAGES,
            String::new(),
        )),
        save!(channels::InviteToChannel, |b| b
            .add_members(group(), &[person()])
            .map(drop)),
        save!(channels::EditBanned, |b| b.remove_member(group(), person())),
        save!(messages::SetHistoryTTL, |b| b
            .set_auto_delete_ttl(group(), 86_400)),
        save!(channels::SetDiscussionGroup, |b| b
            .set_linked_discussion(channel(), None)),
        save!(channels::ToggleForum, |b| b.toggle_channel_forum(
            group(),
            true,
            false
        )),
        save!(channels::TogglePreHistoryHidden, |b| b
            .toggle_pre_history_hidden(group(), true)),
        save!(channels::ToggleParticipantsHidden, |b| b
            .toggle_participants_hidden(group(), true)),
        save!(channels::ToggleAntiSpam, |b| b
            .toggle_channel_anti_spam(group(), true)),
        save!(channels::ToggleAutotranslation, |b| b
            .toggle_channel_autotranslation(channel(), true)),
        save!(channels::SetStickers, |b| b
            .set_channel_sticker_set(group(), ChannelStickerSetRef::Empty)),
        save!(channels::UpdateColor, |b| b.update_peer_color(
            channel(),
            UpdatePeerColorRequest {
                color_index: Some(2),
                background_emoji_id: 0,
                for_profile: false,
            },
        )),
        save!(messages::ExportChatInvite, |b| b
            .export_chat_invite(group(), InviteLinkRequest::default())
            .map(drop)),
        save!(messages::HideChatJoinRequest, |b| b.hide_chat_join_request(
            group(),
            person(),
            true
        )),
        save!(contacts::ImportContacts, |b| b
            .add_contact("Ann", "Lee", "+15550100123")
            .map(drop)),
        save!(contacts::DeleteContacts, |b| b.delete_contact(person())),
        save!(contacts::Block, |b| b.toggle_block_user(person()).map(drop)),
    ]
}

fn done<T: Send + 'static>(later: &Later<T>, live: &LiveSession) -> T {
    let mut answer = None;
    assert!(wait_until(|| match later.poll(live) {
        Progress::Waiting => false,
        Progress::Done(value) => {
            answer = Some(value);
            true
        }
        Progress::Lost => panic!("the work is lost"),
    }));
    answer.expect("an answer")
}

#[test]
fn nothing_a_box_saves_holds_up_the_window() {
    for (name, request, save) in saves() {
        let (rpc, mut live) = session();
        rpc.hold();
        rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
        let later = while_drawing(|| Later::ask(&mut live, Some(group()), save));
        assert!(wait_until(|| !rpc.constructors().is_empty()), "{name}");
        assert_eq!(rpc.constructors(), [request], "{name}");
        let polled = while_drawing(|| later.poll(&live));
        assert_eq!(polled, Progress::Waiting, "{name}: no answer yet");
        assert!(!live.wait_box_work(Duration::ZERO), "{name}");
        rpc.answer();
        let raw = done(&later, &live).expect_err(name);
        assert_eq!(
            user_error::box_error("box", &raw),
            user_error::server_refusal("CHAT_ADMIN_REQUIRED"),
            "{name}: {raw}"
        );
        assert!(live.wait_box_work(SOON), "{name}");
        assert_eq!(rpc.constructors().len(), 1, "{name} is asked once");
    }
}

#[test]
fn a_lost_connection_is_told_without_technical_words() {
    for (name, _, save) in saves() {
        let (rpc, mut live) = session();
        rpc.refuse_with(None);
        let later = Later::ask(&mut live, None, save);
        let raw = done(&later, &live).expect_err(name);
        let told = user_error::box_error("box", &raw);
        assert_eq!(told, user_error::no_answer_text(), "{name}: {raw}");
    }
}

/// Work that notes when it ran.
fn note(log: &Arc<Mutex<Vec<u32>>>, number: u32) -> impl FnOnce(&mut dyn InfoBackend) + use<> {
    let log = Arc::clone(log);
    move |_| log.lock().expect("log").push(number)
}

#[test]
fn works_about_one_chat_keep_the_order_of_the_clicks() {
    let (rpc, mut live) = session();
    rpc.hold();
    rpc.refuse_with(Some("X"));
    let log = Arc::default();
    let first = Later::ask(&mut live, Some(group()), |backend| {
        backend.toggle_participants_hidden(group(), true)
    });
    let later: Vec<_> = (1..=5)
        .map(|n| Later::ask(&mut live, Some(group()), note(&log, n)))
        .collect();
    // Another chat does not wait for this one.
    let other = Later::ask(&mut live, Some(channel()), |_| "done");
    assert_eq!(done(&other, &live), "done");
    assert!(log.lock().expect("log").is_empty());
    rpc.answer();
    assert!(done(&first, &live).is_err());
    for work in &later {
        done(work, &live);
    }
    assert_eq!(*log.lock().expect("log"), [1, 2, 3, 4, 5]);
}

#[test]
fn a_work_that_panics_does_not_block_its_chat() {
    let (_rpc, mut live) = session();
    let broken = Later::ask(&mut live, Some(group()), |_| panic!("on purpose"));
    let next = Later::ask(&mut live, Some(group()), |_| 7);
    assert_eq!(done(&next, &live), 7);
    assert_eq!(broken.poll(&live), Progress::<()>::Lost);
    assert!(live.wait_box_work(SOON));
}

#[test]
fn another_account_does_not_get_the_answer() {
    let (_rpc, mut first) = session();
    let (_other_rpc, second) = session();
    let later = Later::ask(&mut first, None, |_| 1);
    assert!(first.wait_box_work(SOON));
    assert_eq!(later.poll(&second), Progress::Waiting);
    assert_eq!(later.poll(&first), Progress::Done(1));
    assert_ne!(first.account_number(), second.account_number());
    assert_eq!(first.clone().account_number(), first.account_number());
}

#[test]
fn a_list_is_read_once_and_later() {
    let (rpc, live) = session();
    rpc.hold();
    rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
    for _ in 0..3 {
        while_drawing(|| {
            assert!(live.peer_members(group(), "").is_empty());
            assert!(live.members_loading(group(), ""));
            assert!(live.common_groups(person()).is_empty());
            assert!(live.similar_channels(channel()).is_ok());
            assert!(live.groups_for_discussion().expect("list").is_empty());
            assert!(live.discussion_groups_loading());
            assert!(live.welcome_messages(group()).expect("list").is_empty());
            assert!(live.pinned_full_messages(group(), None).is_empty());
            assert!(
                HistoryBackend::join_requests_entries(&live, group(), "").is_empty(),
                "none known"
            );
        });
    }
    assert!(wait_until(|| rpc.constructors().len() == 7));
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    // The server refused: a view that looks again in the next frame does not ask at once.
    while_drawing(|| live.groups_for_discussion()).expect("list");
    assert!(live.wait_box_work(SOON));
    assert_eq!(
        rpc.constructors().len(),
        7,
        "a refused list is not asked for in every frame"
    );
    assert!(!live.members_loading(group(), ""));
}

fn failures(live: &mut LiveSession) -> Vec<BackgroundFailure> {
    HistoryBackend::take_background_failures(live)
}

/// What is said to be done at once, and told later when it was not.
type Click = (ChatAction, fn(&mut LiveSession));

fn clicks() -> Vec<Click> {
    vec![
        (ChatAction::AddContact, |live| {
            HistoryBackend::add_contact(live, person());
        }),
        (ChatAction::Block(true), |live| {
            assert_eq!(live.toggle_block_peer(person()), Ok(true));
        }),
        (ChatAction::DefaultReaction, |live| {
            assert_eq!(live.set_default_reaction("👍"), Ok(()));
        }),
        (ChatAction::ReportReaction, |live| {
            let done = ChatHelpersBackend::report_reaction(live, group(), MsgId(10), person());
            assert_eq!(done, Ok(true));
        }),
        (ChatAction::DeleteReaction, |live| {
            let done = ChatHelpersBackend::delete_participant_reactions(live, group(), person());
            assert_eq!(done, Ok(true));
        }),
        (ChatAction::JoinRequest, |live| {
            assert_eq!(live.decide_join_request(group(), person(), true), Ok(()));
        }),
    ]
}

#[test]
fn a_click_that_was_refused_is_told_with_a_note() {
    for refusal in [Some("CHAT_ADMIN_REQUIRED"), None] {
        for (action, click) in clicks() {
            let (rpc, mut live) = session();
            rpc.hold();
            rpc.refuse_with(refusal);
            while_drawing(|| click(&mut live));
            assert!(
                wait_until(|| !rpc.constructors().is_empty()),
                "{action:?} is sent"
            );
            assert_eq!(failures(&mut live), [], "{action:?}: no answer yet");
            rpc.answer();
            assert!(live.wait_box_work(SOON) && live.wait_chat_actions(SOON));
            let told = failures(&mut live);
            assert_eq!(told.len(), 1, "{action:?}: {told:?}");
            assert!(
                matches!(&told[0], BackgroundFailure::Action { action: a, .. } if *a == action),
                "{told:?}"
            );
            let text = user_error::background_failure(&told[0]).into_text();
            let text = text.expect("words");
            assert!(!text.contains("RPC") && !text.contains('_'), "{text}");
        }
    }
}

/// After the rights of an administrator were changed, the list on screen has the old ones until it
/// was read again.
#[test]
fn a_list_of_members_from_before_a_change_says_so() {
    let (rpc, mut live) = session();
    live.keep_shown(
        crate::search_and_info::members_name(group(), ""),
        Vec::<tg_app_core::info::backend::MemberEntry>::new(),
    );
    rpc.hold();
    while_drawing(|| {
        let _ = live.peer_members(group(), "");
        assert!(live.members_are_old(group(), ""));
    });
    rpc.answer();
    // A change that got no answer can be done all the same.
    rpc.refuse_with(None);
    assert!(live.wait_box_work(SOON));
    let refused = Later::ask(&mut live, Some(group()), |b| {
        b.remove_member(group(), person())
    });
    assert!(done(&refused, &live).is_err());
    assert!(live.members_are_old(group(), ""));
}

/// A list that was on its way when somebody was removed still has them.
#[test]
fn a_list_from_before_a_change_is_read_again() {
    use tg_tl::Serializable;
    use tg_tl::{enums as tl_enums, types as tl_types};
    let (rpc, mut live) = session();
    let lists = Arc::new(Mutex::new(0));
    let asked = Arc::clone(&lists);
    rpc.set_handler(move |ctor, _| {
        if ctor != tl_fns::channels::GetParticipants::CONSTRUCTOR_ID {
            return None;
        }
        let mut asked = asked.lock().expect("asked");
        *asked += 1;
        let there =
            tl_enums::ChannelParticipant::ChannelParticipant(tl_types::ChannelParticipant {
                user_id: PEER_ID,
                date: 1,
                subscription_until_date: None,
                rank: None,
            });
        let participants = if *asked == 1 { vec![there] } else { Vec::new() };
        let list = tl_types::channels::ChannelParticipants {
            count: participants.len() as i32,
            participants,
            chats: Vec::new(),
            users: Vec::new(),
        };
        Some(tl_enums::channels::ChannelParticipants::ChannelParticipants(list).to_bytes())
    });
    rpc.hold();
    while_drawing(|| live.peer_members(group(), ""));
    assert!(wait_until(|| rpc.constructors().len() == 1));
    // Somebody was removed: the answer is from before that.
    live.invalidate_members_cache(group());
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    let shown = while_drawing(|| live.peer_members(group(), ""));
    assert!(shown.is_empty(), "{shown:?}");

    // The same for every list a view shows.
    rpc.hold();
    let requests = tl_fns::channels::GetGroupsForDiscussion::CONSTRUCTOR_ID;
    let none = tl_types::messages::Chats { chats: Vec::new() };
    let none = tl_enums::messages::Chats::Chats(none).to_bytes();
    rpc.set_handler(move |ctor, _| (ctor == requests).then(|| none.clone()));
    let count = || {
        rpc.constructors()
            .iter()
            .filter(|&&c| c == requests)
            .count()
    };
    while_drawing(|| live.groups_for_discussion()).expect("a list");
    assert!(wait_until(|| count() == 1));
    let change = Later::ask(&mut live, Some(channel()), |_| ());
    done(&change, &live);
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    while_drawing(|| live.groups_for_discussion()).expect("a list");
    assert!(
        wait_until(|| count() == 2),
        "the list is from before the change"
    );
}

fn old_group() -> PeerId {
    from_data_peer(DataPeerId::from_chat(tg_data::ChatId(70)))
}

/// The basic group [`old_group`], which became [`group`] when `migrated`.
fn with_old_group(live: &LiveSession, migrated: bool) {
    live.write_session(|s| {
        let mut chat = tg_data::Chat::new(tg_data::ChatId(70));
        chat.common.name = "Old name".to_owned();
        chat.migrated_to = migrated.then_some(ChannelId(700));
        s.upsert_chat(chat, tg_data::PeerUpdateFlags::NAME);
    });
}

/// A click waits behind the one that made the group a supergroup: it was made for the old group.
#[test]
fn what_waited_for_the_migration_is_saved_in_the_supergroup() {
    use tg_tl::enums as tl_enums;
    use tl_fns::{channels, messages};
    let saves: Vec<(u32, Save)> = vec![
        (channels::EditTitle::CONSTRUCTOR_ID, |b| {
            b.update_peer_info(
                old_group(),
                UpdatePeerInfoRequest {
                    title: "Another name".to_owned(),
                    description: String::new(),
                    is_public: false,
                    username: None,
                    no_forwards: false,
                },
            )
        }),
        (channels::EditAdmin::CONSTRUCTOR_ID, |b| {
            b.update_admin_rights(
                old_group(),
                person(),
                ChatAdminRights::empty(),
                String::new(),
            )
        }),
        (channels::InviteToChannel::CONSTRUCTOR_ID, |b| {
            b.add_members(old_group(), &[person()]).map(drop)
        }),
        (channels::EditBanned::CONSTRUCTOR_ID, |b| {
            b.remove_member(old_group(), person())
        }),
        (channels::ToggleParticipantsHidden::CONSTRUCTOR_ID, |b| {
            b.toggle_participants_hidden(old_group(), true)
        }),
        (channels::ToggleAntiSpam::CONSTRUCTOR_ID, |b| {
            b.toggle_channel_anti_spam(old_group(), true)
        }),
    ];
    for (request, save) in saves {
        let (rpc, mut live) = session();
        with_old_group(&live, true);
        rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
        let _ = done(&Later::ask(&mut live, Some(old_group()), save), &live);
        assert_eq!(rpc.constructors(), [request]);
    }

    let (rpc, mut live) = session();
    with_old_group(&live, true);
    rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
    let work = Later::ask(&mut live, Some(old_group()), |b| {
        let _ = b.set_auto_delete_ttl(old_group(), 86_400);
        let _ = b.update_default_permissions(old_group(), ChatBannedRights::SEND_POLLS, 0);
        let _ = b.export_chat_invite(old_group(), InviteLinkRequest::default());
    });
    done(&work, &live);
    let peers = [
        rpc.calls::<messages::SetHistoryTTL>()[0].peer.clone(),
        rpc.calls::<messages::EditChatDefaultBannedRights>()[0]
            .peer
            .clone(),
        rpc.calls::<messages::ExportChatInvite>()[0].peer.clone(),
    ];
    for peer in peers {
        assert!(
            matches!(peer, tl_enums::InputPeer::Channel(_)),
            "saved in {peer:?}"
        );
    }
}

/// The first "Save" did a part of the work before something was refused: the server says so about
/// that part when it is saved again.
#[test]
fn what_the_server_has_already_does_not_stop_the_next_save() {
    let (rpc, mut live) = session();
    let info = |title: &str, description: &str, username: Option<&str>| UpdatePeerInfoRequest {
        title: title.to_owned(),
        description: description.to_owned(),
        is_public: username.is_some(),
        username: username.map(str::to_owned),
        no_forwards: false,
    };
    type Try = Box<dyn FnOnce(&mut dyn InfoBackend) -> Result<(), String> + Send>;
    let name = live.peer_profile(group()).expect("the group").title;
    let same = info(&name, "All about cats", None);
    let linked = info(&name, "", Some("cats_and_dogs"));
    let tries: Vec<(&'static str, Try)> = vec![
        (
            "CHAT_ABOUT_NOT_MODIFIED",
            Box::new(move |b| b.update_peer_info(group(), same)),
        ),
        (
            "CHAT_NOT_MODIFIED",
            Box::new(|b| b.update_default_permissions(group(), ChatBannedRights::SEND_POLLS, 30)),
        ),
        (
            "USERNAME_NOT_MODIFIED",
            Box::new(move |b| b.update_peer_info(group(), linked)),
        ),
        (
            "CHAT_NOT_MODIFIED",
            Box::new(|b| b.set_auto_delete_ttl(group(), 86_400)),
        ),
        (
            "LINK_NOT_MODIFIED",
            Box::new(|b| b.set_linked_discussion(channel(), Some(group()))),
        ),
        (
            "CHAT_NOT_MODIFIED",
            Box::new(|b| b.toggle_channel_anti_spam(group(), true)),
        ),
        (
            "CHAT_NOT_MODIFIED",
            Box::new(|b| b.set_peer_available_reactions(group(), Default::default())),
        ),
    ];
    for (refusal, save) in tries {
        rpc.refuse_with(Some(refusal));
        let answer = done(&Later::ask(&mut live, None, save), &live);
        assert_eq!(answer, Ok(()), "{refusal}");
    }
    let saved = live.peer_profile(group()).expect("the group");
    assert_eq!(saved.slowmode_seconds, 30);
    assert_eq!(saved.primary_username(), Some("cats_and_dogs"));
}

/// Telegram Desktop waits for a new group as long as it takes. Whoever is told after ten seconds
/// that there is none creates it again.
#[test]
fn a_group_that_takes_the_server_long_is_not_given_up() {
    let create: [(u32, Save); 3] = [
        (tl_fns::messages::CreateChat::CONSTRUCTOR_ID, |b| {
            b.create_group(CreateGroupRequest {
                title: "Cats".to_owned(),
                member_ids: vec![person()],
                auto_delete_ttl_seconds: 0,
                has_custom_photo: false,
            })
            .map(drop)
        }),
        (tl_fns::channels::CreateChannel::CONSTRUCTOR_ID, |b| {
            b.create_channel(CreateChannelRequest {
                title: "News".to_owned(),
                description: String::new(),
                is_public: false,
                username: None,
                no_forwards: false,
                has_custom_photo: false,
            })
            .map(drop)
        }),
        (tl_fns::messages::ExportChatInvite::CONSTRUCTOR_ID, |b| {
            b.export_chat_invite(group(), InviteLinkRequest::default())
                .map(drop)
        }),
    ];
    let waiting = create.map(|(request, save)| {
        let (rpc, mut live) = session();
        rpc.hold();
        rpc.refuse_with(Some("CHAT_TITLE_EMPTY"));
        let later = Later::ask(&mut live, None, save);
        assert!(wait_until(|| rpc.constructors() == [request]));
        (rpc, live, later)
    });
    // The other requests end after ten seconds.
    std::thread::sleep(Duration::from_millis(10_500));
    for (rpc, live, later) in waiting {
        assert_eq!(later.poll(&live), Progress::Waiting);
        rpc.answer();
        assert!(done(&later, &live).is_err());
    }
}

#[test]
fn the_other_people_are_added_when_one_was_refused() {
    use tg_tl::{Deserializable, Serializable, enums as tl_enums, types as tl_types};
    let (rpc, mut live) = session();
    with_old_group(&live, false);
    let others: Vec<PeerId> = [901, 902, 903]
        .map(|id| from_data_peer(DataPeerId::from_user(DataUserId(id))))
        .to_vec();
    rpc.refuse_with(Some("USER_PRIVACY_RESTRICTED"));
    rpc.set_handler(|_, bytes| {
        let request = tl_fns::messages::AddChatUser::from_bytes(bytes).ok()?;
        let tl_enums::InputUser::InputUser(user) = request.user_id else {
            return None;
        };
        let updates = tl_enums::Updates::Updates(tl_types::Updates {
            updates: Vec::new(),
            users: Vec::new(),
            chats: Vec::new(),
            date: 1,
            seq: 0,
        });
        let invited = tl_types::messages::InvitedUsers {
            updates,
            missing_invitees: Vec::new(),
        };
        let invited = tl_enums::messages::InvitedUsers::InvitedUsers(invited);
        (user.user_id != 901).then(|| invited.to_bytes())
    });
    let add = move |b: &mut dyn InfoBackend| b.add_members(old_group(), &others);
    let answer = done(&Later::ask(&mut live, None, add), &live);
    assert!(answer.is_err_and(|e| e.contains("USER_PRIVACY_RESTRICTED")));
    assert_eq!(rpc.calls::<tl_fns::messages::AddChatUser>().len(), 3);

    // Whoever is there already does not stop the rest.
    rpc.refuse_with(Some("USER_ALREADY_PARTICIPANT"));
    rpc.set_handler(|_, _| None);
    let add = |b: &mut dyn InfoBackend| b.add_members(old_group(), &[person()]);
    assert!(done(&Later::ask(&mut live, None, add), &live).is_ok());
}

#[test]
fn a_transfer_without_an_answer_is_told_without_technical_words() {
    let (rpc, mut live) = session();
    for (refusal, wanted) in [
        (None, user_error::no_answer_text()),
        (
            Some("USER_PRIVACY_RESTRICTED"),
            user_error::server_refusal("USER_PRIVACY_RESTRICTED"),
        ),
    ] {
        rpc.refuse_with(refusal);
        let give = |b: &mut dyn InfoBackend| b.transfer_ownership(group(), person(), "secret");
        let error = done(&Later::ask(&mut live, None, give), &live).expect_err("refused");
        assert_eq!(error.display_message(), wanted);
    }
}

/// The bar above the chat is the only place that offers it.
#[test]
fn the_bar_comes_back_when_the_contact_was_not_added() {
    use tg_data::PeerBarSettings;
    for share_phone in [false, true] {
        let (rpc, mut live) = session();
        let bar = PeerBarSettings::ADD_CONTACT | PeerBarSettings::SHARE_CONTACT;
        let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
        live.write_session(|s| {
            let common = s.peer_mut(peer).expect("the person").common_mut();
            common.bar_settings = bar;
        });
        rpc.refuse_with(Some("PEER_FLOOD"));
        if share_phone {
            HistoryBackend::accept_contact(&mut live, person()).expect("shown as done");
        } else {
            HistoryBackend::add_contact(&mut live, person());
        }
        assert!(live.wait_box_work(SOON));
        let dismissed = live.cache.lock().expect("cache");
        assert!(!dismissed.dismissed_contact_banners.contains(&person()));
        drop(dismissed);
        let shown = live.read_session(|s| s.peer(peer).expect("the person").common().bar_settings);
        assert_eq!(shown, bar);
        assert_eq!(failures(&mut live).len(), 1);
    }
}

/// The box "Location" opens at once; the map goes to the country when the server has said it.
#[test]
fn the_country_of_the_map_is_asked_for_in_the_background() {
    let (rpc, live) = session();
    rpc.hold();
    rpc.set_handler(|constructor, _| {
        (constructor == tl_fns::help::GetNearestDc::CONSTRUCTOR_ID).then(|| {
            let answer = tg_tl::types::NearestDc {
                country: "JP".to_owned(),
                this_dc: 5,
                nearest_dc: 5,
            };
            tg_tl::Serializable::to_bytes(&tg_tl::enums::NearestDc::NearestDc(answer))
        })
    });
    let country = || while_drawing(|| live.default_location_country_iso2());
    assert_eq!(country(), None);
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    assert_eq!(country(), None, "no answer yet");
    rpc.answer();
    assert!(wait_until(|| country().as_deref() == Some("JP")));
    assert_eq!(rpc.constructors().len(), 1, "it is asked once");
}

/// A click on a track of the saved music: the window goes on while its first part is on its way.
#[test]
fn a_track_of_the_saved_music_starts_without_waiting_for_its_first_part() {
    use tg_app_core::media::backend::MediaBackend;
    use tg_audio::{AudioMsgId, MediaKind};
    let (rpc, live) = session();
    rpc.hold();
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let id = tg_data::MsgId(77);
    let document = tg_data::DocumentData {
        id: tg_data::DocumentId(5_005),
        dc_id: 2,
        size: 400_000,
        mime_type: "audio/mpeg".to_owned(),
        kind: tg_data::DocumentKind::Audio,
        ..tg_data::DocumentData::default()
    };
    let track = AudioMsgId::new(
        document.id,
        tg_data::FullMsgId::new(peer, id),
        MediaKind::AudioFile,
        60_000,
        0,
    );
    live.write_session(move |session| {
        let text = tg_data::TextWithEntities::plain("");
        let mut message = tg_data::Message::new_text(peer, id, Some(peer), 1, text.clone());
        message.content = tg_data::MessageContent::Regular {
            text,
            media: tg_data::MessageMedia::Document(Box::new(document)),
        };
        session.insert_message(message);
    });
    let source = live.audio_data_source();
    let stream = while_drawing(|| source.open_stream(&track));
    assert!(
        stream.is_ok(),
        "it plays as soon as the first part is there"
    );
    let part = tl_fns::upload::GetFile::CONSTRUCTOR_ID;
    assert!(wait_until(|| rpc.constructors().contains(&part)));
    rpc.answer();
}
