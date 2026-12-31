//! Votes, reactions, pins, checklists and the like show at once, whatever the server does. Every
//! action goes through the same scenes ([`Scene`]): a slow server, a refusal, no answer, two and
//! three quick clicks, and another account.

use std::collections::BTreeSet;
use std::time::Duration;

use tg_data::{
    ChannelId, DialogKey, FullMsgId as DataFullMsgId, Message, MessageContent, MessageMedia,
    MsgId as DataMsgId, PeerId as DataPeerId, PollAnswer, PollAnswerVoters, PollData, PollId,
    PollResults, TextWithEntities as DataText, TodoCompletionData, TodoItemData, TodoListData,
};
use tg_text::TextWithEntities;
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{FakeRpcClient, PEER_ID, build_live, tl_message, wait_until};
use crate::LiveSession;
use crate::window_waits::while_drawing;
use tg_app_core::core_types::dto::todo::{CreateTodoListRequest, TodoItemInput};
use tg_app_core::dialogs::backend::{DialogListQuery, DialogsBackend};
use tg_app_core::history::backend::{
    BackgroundFailure, ChatAction, HistoryBackend, Layer233ExtrasBackend,
};
use tg_app_core::payments::backend::PaymentsBackend;
use tg_app_core::stand_in::types::{FilterId, MsgId, PeerId};

const SOON: Duration = Duration::from_secs(10);
const TEXT: MsgId = MsgId(10);
const OTHER_TEXT: MsgId = MsgId(11);
const POLL: MsgId = MsgId(12);
const QUIZ: MsgId = MsgId(13);
const LIST: MsgId = MsgId(14);
const VOTED: MsgId = MsgId(15);

fn data_group() -> DataPeerId {
    DataPeerId::from_channel(ChannelId(700))
}

fn group() -> PeerId {
    PeerId(data_group().0)
}

fn full(id: MsgId) -> DataFullMsgId {
    DataFullMsgId::new(data_group(), DataMsgId(id.0.into()))
}

fn plain(text: &str) -> DataText {
    DataText::plain(text.to_owned())
}

fn poll(quiz: bool, chosen: Option<u8>) -> MessageMedia {
    MessageMedia::Poll(Box::new(PollData {
        id: PollId(77 + u64::from(quiz)),
        question: plain("Where?"),
        answers: (0..3)
            .map(|at| PollAnswer {
                text: plain(&format!("Answer {at}")),
                option: vec![at],
            })
            .collect(),
        quiz,
        results: PollResults {
            results: (0..3)
                .map(|at| PollAnswerVoters {
                    option: vec![at],
                    voters: 5,
                    chosen: chosen == Some(at),
                    correct: false,
                    recent_voters: Vec::new(),
                })
                .collect(),
            total_voters: Some(15),
            ..PollResults::default()
        },
        ..PollData::default()
    }))
}

fn checklist() -> MessageMedia {
    MessageMedia::TodoList(Box::new(TodoListData {
        title: plain("Trip"),
        items: (1..=3)
            .map(|id| TodoItemData {
                id,
                title: plain(&format!("Task {id}")),
            })
            .collect(),
        completions: vec![TodoCompletionData {
            id: 3,
            completed_by: DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)),
            date: 5,
        }],
        others_can_append: true,
        others_can_complete: true,
    }))
}

/// A group with a text, polls and a checklist, on a server that takes everything it is asked.
pub(super) fn chat() -> (FakeRpcClient, LiveSession) {
    let peer = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 700 });
    let texts = (TEXT.0..=VOTED.0)
        .map(|id| tl_message(id, peer.clone(), PEER_ID, "text", None))
        .collect();
    let (rpc, live) = build_live(data_group(), texts);
    live.write_session(|s| {
        for (id, with) in [
            (POLL, poll(false, None)),
            (QUIZ, poll(true, None)),
            (VOTED, poll(false, Some(1))),
            (LIST, checklist()),
        ] {
            let Some(Message { content, .. }) = s.message_mut(full(id)) else {
                panic!("message {id:?}");
            };
            if let MessageContent::Regular { media, .. } = content {
                *media = with;
            }
        }
    });
    set_up_chat_list(&live);
    rpc.set_handler(|ctor, _| Some(agree(ctor)));
    (rpc, live)
}

pub(super) fn person(id: u64) -> DataPeerId {
    DataPeerId::from_user(tg_data::UserId(id))
}

pub(super) fn ui(peer: DataPeerId) -> PeerId {
    PeerId(peer.0)
}

/// The chats with two people are pinned, the group is not; the second one has a folder.
fn set_up_chat_list(live: &LiveSession) {
    live.write_session(|s| {
        let users = [super::tests_reply_targets::tl_user(5_555, "Second")];
        tg_api::convert::apply_tl_users_and_chats(s, &users, &[]);
        for (id, user) in [(3, person(PEER_ID as u64)), (4, person(5_555))] {
            let text = plain("hi");
            s.insert_message(Message::new_text(
                user,
                DataMsgId(id),
                Some(user),
                1_000,
                text,
            ));
            s.set_history_unread_count(user, 1);
            s.set_history_folder(user, None);
            s.set_pinned(DialogKey::History(user), 0, true);
        }
        let history = s.ensure_history(data_group());
        history.unread_mentions_count = 2;
        history.unread_mentions.insert(DataMsgId(TEXT.0.into()));
        s.set_history_folder(data_group(), None);
        let mention = s.message_mut(full(TEXT)).expect("message");
        let flags = tg_data::MessageFlags::MENTIONS_ME | tg_data::MessageFlags::MEDIA_IS_UNREAD;
        mention.flags.insert(flags);
        s.set_filter(tg_data::ChatFilter::new(
            5,
            plain("Work"),
            "",
            None,
            tg_data::ChatFilterFlags::empty(),
            BTreeSet::from([data_group(), person(5_555)]),
            Vec::new(),
            BTreeSet::new(),
        ));
        if let Some(peer) = s.peer_mut(person(5_555)) {
            peer.common_mut().bar_settings = tg_data::PeerBarSettings::REPORT_SPAM;
        }
    });
}

/// What the chat list shows, and the marks of its chats.
pub(super) fn chat_list(live: &LiveSession) -> String {
    live.read_session(|s| {
        let chat = |peer: DataPeerId| {
            let h = s.history(peer).expect("history");
            let common = s.peer(peer).expect("peer").common();
            let mut ids: Vec<_> = crate::convert::history_messages_ordered(s, peer)
                .iter()
                .map(|m| m.id.0)
                .collect();
            ids.sort_unstable();
            format!(
                "{} {} {:?} {} {} {:?} {:?} {:?} {:?} {ids:?}\n",
                h.in_chat_list,
                h.is_archived(),
                h.unread_count,
                h.unread_mark,
                h.muted,
                (h.unread_mentions_count, h.top_message_id),
                (common.notify.mute_until, &common.notify.sound),
                common.block_status,
                common.bar_settings,
            )
        };
        let chats = [data_group(), person(PEER_ID as u64), person(5_555)].map(chat);
        format!(
            "{}main {:?}\narchive {:?}\nfolder {:?}",
            chats.concat(),
            (s.main_dialogs(), s.main_list().pinned().order()),
            (s.archive_dialogs(), s.archive().chats_list.pinned().order()),
            s.filters().get(5).map(|f| (&f.pinned, &f.always, &f.never)),
        )
    })
}

const MAIN: DialogListQuery = DialogListQuery::Filter(FilterId::ALL);
const FOLDER: DialogListQuery = DialogListQuery::Filter(FilterId(5));

/// The actions of the chat list.
fn list_scenes() -> Vec<Scene> {
    use tl_fns::{account, channels, contacts, folders, messages as m};
    let scene = |request, action, click, again| Scene {
        request,
        action,
        click,
        again,
        look: chat_list,
        marks_waiting: false,
    };
    vec![
        scene(
            account::UpdateNotifySettings::CONSTRUCTOR_ID,
            ChatAction::Mute,
            |live| assert!(DialogsBackend::toggle_mute_dialog(live, group())),
            |live| assert!(!DialogsBackend::toggle_mute_dialog(live, group())),
        ),
        scene(
            account::UpdateNotifySettings::CONSTRUCTOR_ID,
            ChatAction::Sound,
            |live| assert_eq!(live.set_dialog_sound_enabled(group(), false), Ok(false)),
            |live| assert_eq!(live.set_dialog_sound_enabled(group(), true), Ok(true)),
        ),
        scene(
            folders::EditPeerFolders::CONSTRUCTOR_ID,
            ChatAction::Archive,
            |live| assert!(live.toggle_archive(ui(person(5_555)))),
            |live| assert!(!live.toggle_archive(ui(person(5_555)))),
        ),
        scene(
            m::ToggleDialogPin::CONSTRUCTOR_ID,
            ChatAction::PinChat,
            |live| assert!(live.toggle_pin(group(), MAIN)),
            |live| assert!(!live.toggle_pin(group(), MAIN)),
        ),
        // The place of a chat that is unpinned comes back too.
        scene(
            m::ToggleDialogPin::CONSTRUCTOR_ID,
            ChatAction::PinChat,
            |live| assert!(!live.toggle_pin(ui(person(PEER_ID as u64)), MAIN)),
            |live| assert!(live.toggle_pin(ui(person(PEER_ID as u64)), MAIN)),
        ),
        scene(
            m::ReorderPinnedDialogs::CONSTRUCTOR_ID,
            ChatAction::OrderPins,
            |live| assert!(live.reorder_pinned(MAIN, 0, 1)),
            |live| assert!(live.reorder_pinned(MAIN, 1, 0)),
        ),
        scene(
            m::UpdateDialogFilter::CONSTRUCTOR_ID,
            ChatAction::PinChat,
            |live| assert!(live.toggle_pin(group(), FOLDER)),
            |live| assert!(!live.toggle_pin(group(), FOLDER)),
        ),
        scene(
            m::UpdateDialogFilter::CONSTRUCTOR_ID,
            ChatAction::Folder,
            |live| live.remove_peer_from_folder(ui(person(5_555)), FilterId(5)),
            |live| live.add_peer_to_folder(ui(person(5_555)), FilterId(5)),
        ),
        scene(
            m::MarkDialogUnread::CONSTRUCTOR_ID,
            ChatAction::MarkUnread(true),
            |live| live.mark_dialog_unread(group()),
            |live| live.mark_dialog_unread(group()),
        ),
        scene(
            m::ReadMentions::CONSTRUCTOR_ID,
            ChatAction::ReadAll,
            |live| assert!(live.read_unread_mentions(group(), None).is_ok()),
            |live| assert!(live.read_unread_mentions(group(), None).is_ok()),
        ),
        scene(
            channels::DeleteHistory::CONSTRUCTOR_ID,
            ChatAction::ClearHistory,
            |live| live.clear_history_for(group(), false).expect("clear"),
            |live| live.clear_history_for(group(), false).expect("clear"),
        ),
        scene(
            m::DeleteHistory::CONSTRUCTOR_ID,
            ChatAction::ClearHistory,
            |live| live.clear_history(ui(person(5_555))),
            |live| live.clear_history(ui(person(5_555))),
        ),
        scene(
            channels::LeaveChannel::CONSTRUCTOR_ID,
            ChatAction::DeleteChat,
            |live| live.delete_chat(group(), false).expect("leave"),
            |live| live.delete_chat(group(), false).expect("leave"),
        ),
        scene(
            m::DeleteHistory::CONSTRUCTOR_ID,
            ChatAction::DeleteChat,
            |live| live.delete_chat(ui(person(5_555)), true).expect("delete"),
            |live| live.delete_dialog(ui(person(5_555))),
        ),
        scene(
            contacts::Block::CONSTRUCTOR_ID,
            ChatAction::Block(true),
            |live| {
                assert!(
                    live.report_spam_and_block(ui(person(5_555)), false, false)
                        .is_ok()
                )
            },
            |live| assert!(live.unblock_and_restart_bot(ui(person(5_555))).is_ok()),
        ),
    ]
}

/// An answer that says yes and changes nothing.
fn agree(ctor: u32) -> Vec<u8> {
    use tl_fns::messages as m;
    match ctor {
        m::UnpinAllMessages::CONSTRUCTOR_ID
        | m::DeleteHistory::CONSTRUCTOR_ID
        | m::ReadMentions::CONSTRUCTOR_ID => tl_enums::messages::AffectedHistory::AffectedHistory(
            tl_types::messages::AffectedHistory {
                pts: 0,
                pts_count: 0,
                offset: 0,
            },
        )
        .to_bytes(),
        m::TogglePaidReactionPrivacy::CONSTRUCTOR_ID
        | m::ToggleDialogPin::CONSTRUCTOR_ID
        | m::ReorderPinnedDialogs::CONSTRUCTOR_ID
        | m::UpdateDialogFilter::CONSTRUCTOR_ID
        | m::MarkDialogUnread::CONSTRUCTOR_ID
        | m::ReportSpam::CONSTRUCTOR_ID
        | tl_fns::contacts::Block::CONSTRUCTOR_ID
        | tl_fns::contacts::Unblock::CONSTRUCTOR_ID
        | tl_fns::account::UpdateNotifySettings::CONSTRUCTOR_ID => true.to_bytes(),
        _ => tl_enums::Updates::Updates(tl_types::Updates {
            updates: Vec::new(),
            users: Vec::new(),
            chats: Vec::new(),
            date: 1,
            seq: 0,
        })
        .to_bytes(),
    }
}

type Act = fn(&mut LiveSession);

/// One action: a click, a second click on the same thing, and what is seen of it.
struct Scene {
    request: u32,
    action: ChatAction,
    click: Act,
    /// Another click on the same thing.
    again: Act,
    look: fn(&LiveSession) -> String,
    /// While the server is asked it looks different from the state afterwards.
    marks_waiting: bool,
}

fn media_of(live: &LiveSession, id: MsgId) -> String {
    live.read_session(|s| format!("{:?}", s.message(full(id)).and_then(|m| m.media())))
}

fn reactions_of(live: &LiveSession, id: MsgId) -> String {
    live.read_session(|s| {
        let reactions = s.message(full(id)).and_then(|m| m.reactions.as_ref());
        format!("{:?}", reactions.map_or(&[][..], |r| &r.results))
    })
}

fn pins(live: &LiveSession) -> String {
    live.read_session(|s| {
        let ids = (TEXT.0..=VOTED.0).map(MsgId);
        let pinned = ids.filter(|&id| s.message(full(id)).is_some_and(Message::is_pinned));
        format!("{:?}", pinned.collect::<Vec<_>>())
    })
}

fn react(live: &mut LiveSession, emoji: &str) {
    live.toggle_reaction(group(), TEXT, emoji).expect("react");
}

fn tick(live: &mut LiveSession, done: &[i32], open: &[i32]) {
    live.toggle_todo_completed(group(), LIST, done, open)
        .expect("tick");
}

fn edit_list(live: &mut LiveSession, title: &str) {
    let request = CreateTodoListRequest {
        title: TextWithEntities::simple(title.to_owned()),
        items: vec![TodoItemInput {
            id: 3,
            text: TextWithEntities::simple("Only one".to_owned()),
        }],
        others_can_append: false,
        others_can_complete: false,
    };
    live.edit_todo_list(group(), LIST, request).expect("edit");
}

fn scenes() -> Vec<Scene> {
    let mut all = message_scenes();
    all.extend(list_scenes());
    all
}

fn message_scenes() -> Vec<Scene> {
    use tl_fns::messages as m;
    vec![
        Scene {
            request: m::SendVote::CONSTRUCTOR_ID,
            action: ChatAction::Vote,
            click: |live| live.vote_poll(group(), POLL, &[0]).expect("vote"),
            again: |live| live.vote_poll(group(), POLL, &[2]).expect("vote"),
            look: |live| media_of(live, POLL),
            marks_waiting: true,
        },
        Scene {
            request: m::SendVote::CONSTRUCTOR_ID,
            action: ChatAction::RetractVote,
            click: |live| live.retract_poll_vote(group(), VOTED).expect("retract"),
            again: |live| live.retract_poll_vote(group(), VOTED).expect("retract"),
            look: |live| media_of(live, VOTED),
            marks_waiting: false,
        },
        Scene {
            request: m::EditMessage::CONSTRUCTOR_ID,
            action: ChatAction::StopPoll,
            click: |live| live.stop_poll(group(), POLL).expect("stop"),
            again: |_| {},
            look: |live| media_of(live, POLL),
            marks_waiting: false,
        },
        Scene {
            request: m::SendReaction::CONSTRUCTOR_ID,
            action: ChatAction::Reaction,
            click: |live| react(live, "👍"),
            again: |live| react(live, "🔥"),
            look: |live| reactions_of(live, TEXT),
            marks_waiting: false,
        },
        Scene {
            request: m::UpdatePinnedMessage::CONSTRUCTOR_ID,
            action: ChatAction::Pin,
            click: |live| drop(live.pin_message(group(), TEXT, false).expect("pin")),
            again: |live| drop(live.pin_message(group(), TEXT, true).expect("unpin")),
            look: pins,
            marks_waiting: false,
        },
        Scene {
            request: m::ToggleTodoCompleted::CONSTRUCTOR_ID,
            action: ChatAction::Tick,
            click: |live| tick(live, &[1], &[]),
            again: |live| tick(live, &[], &[1]),
            look: |live| media_of(live, LIST),
            marks_waiting: false,
        },
        Scene {
            request: m::ToggleTodoCompleted::CONSTRUCTOR_ID,
            action: ChatAction::Tick,
            // Somebody else ticked this one.
            click: |live| tick(live, &[], &[3]),
            again: |live| tick(live, &[], &[3]),
            look: |live| media_of(live, LIST),
            marks_waiting: false,
        },
        Scene {
            request: m::EditMessage::CONSTRUCTOR_ID,
            action: ChatAction::EditChecklist,
            click: |live| edit_list(live, "First"),
            again: |live| edit_list(live, "Second"),
            look: |live| media_of(live, LIST),
            marks_waiting: false,
        },
        Scene {
            request: m::TogglePaidReactionPrivacy::CONSTRUCTOR_ID,
            action: ChatAction::PaidPrivacy,
            click: |live| hide(live, true),
            again: |live| hide(live, false),
            look: |live| {
                format!(
                    "{:?}",
                    live.cached_message_paid_reaction_privacy(group(), TEXT)
                )
            },
            marks_waiting: false,
        },
    ]
}

fn hide(live: &mut LiveSession, hide: bool) {
    use tg_app_core::chat_helpers::backend::PaidReactionPrivacy;
    let privacy = if hide {
        PaidReactionPrivacy::Anonymous
    } else {
        PaidReactionPrivacy::Default
    };
    let done = live.toggle_paid_reaction_privacy_live(group(), TEXT, privacy);
    assert_eq!(done, Ok(true));
}

pub(super) fn asked(rpc: &FakeRpcClient, request: u32) -> usize {
    let all = rpc.constructors();
    all.into_iter().filter(|&ctor| ctor == request).count()
}

pub(super) fn failures(live: &mut LiveSession) -> Vec<BackgroundFailure> {
    assert!(live.wait_chat_actions(SOON), "the server answered");
    live.take_background_failures()
}

fn expect_note(live: &mut LiveSession, scene: &Scene) {
    let failures = failures(live);
    let [failure @ BackgroundFailure::Action { action, .. }] = &failures[..] else {
        panic!("{:?}: {failures:?}", scene.action);
    };
    assert_eq!(*action, scene.action);
    let note = tg_app_core::user_error::background_failure(failure);
    assert!(
        note.text().is_some_and(|t| !t.is_empty()),
        "a visible note: {note:?}"
    );
}

#[test]
fn a_click_shows_at_once_while_the_server_is_slow() {
    for scene in scenes() {
        let (rpc, mut live) = chat();
        let before = (scene.look)(&live);
        rpc.hold();
        let version = live.chat_version(group());
        while_drawing(|| (scene.click)(&mut live));
        let shown = (scene.look)(&live);
        assert_ne!(shown, before, "{:?} shows at once", scene.action);
        assert!(live.chat_version(group()) > version, "the view reads it");
        assert!(wait_until(|| asked(&rpc, scene.request) == 1));
        rpc.answer();
        assert_eq!(failures(&mut live), [], "{:?}", scene.action);
        if !scene.marks_waiting {
            assert_eq!((scene.look)(&live), shown, "{:?} stays", scene.action);
        }
        assert_eq!(asked(&rpc, scene.request), 1, "asked once");
    }
}

#[test]
fn a_refusal_takes_the_change_back_and_says_so() {
    for scene in scenes() {
        let (rpc, mut live) = chat();
        let before = (scene.look)(&live);
        rpc.set_handler(|_, _| None);
        rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
        while_drawing(|| (scene.click)(&mut live));
        expect_note(&mut live, &scene);
        assert_eq!((scene.look)(&live), before, "{:?} is back", scene.action);
        let drained = live.drain_history_updates(group());
        let of_list = (scene.look)(&live) == chat_list(&live);
        assert!(
            of_list || !drained.is_empty(),
            "{:?}: the open chat reads it again",
            scene.action
        );
    }
}

#[test]
fn no_answer_takes_the_change_back_and_says_so() {
    for scene in scenes() {
        let (rpc, mut live) = chat();
        let limit = Duration::from_millis(50);
        live.chat_actions.answer_within.set(limit).expect("limit");
        let before = (scene.look)(&live);
        rpc.hold();
        while_drawing(|| (scene.click)(&mut live));
        expect_note(&mut live, &scene);
        assert_eq!((scene.look)(&live), before, "{:?} is back", scene.action);
        assert_eq!(asked(&rpc, scene.request), 1, "it is not sent again");
    }
}

#[test]
fn two_quick_clicks_end_in_the_state_of_the_last_one() {
    for scene in scenes() {
        // The same clicks with a server that answers at once.
        let (_, mut calm) = chat();
        (scene.click)(&mut calm);
        assert!(calm.wait_chat_actions(SOON));
        (scene.again)(&mut calm);
        assert!(calm.wait_chat_actions(SOON));
        let wanted = (scene.look)(&calm);

        let (rpc, mut live) = chat();
        rpc.hold();
        while_drawing(|| (scene.click)(&mut live));
        assert!(wait_until(|| asked(&rpc, scene.request) == 1));
        while_drawing(|| (scene.again)(&mut live));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(asked(&rpc, scene.request), 1, "one after another");
        rpc.answer();
        assert_eq!(failures(&mut live), []);
        let strip = |look: String| look.replace(|c: char| c.is_ascii_digit(), "");
        let digits_are_dates =
            scene.request == tl_fns::messages::ToggleTodoCompleted::CONSTRUCTOR_ID;
        if digits_are_dates {
            assert_eq!(strip((scene.look)(&live)), strip(wanted));
        } else {
            assert_eq!((scene.look)(&live), wanted, "{:?}", scene.action);
        }
        assert!(asked(&rpc, scene.request) <= 2, "nothing twice");
    }
}

#[test]
fn both_of_two_clicks_refused_go_back_to_the_start_with_one_note() {
    for scene in scenes() {
        let (rpc, mut live) = chat();
        let before = (scene.look)(&live);
        rpc.hold();
        rpc.set_handler(|_, _| None);
        rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
        while_drawing(|| (scene.click)(&mut live));
        assert!(wait_until(|| asked(&rpc, scene.request) == 1));
        while_drawing(|| (scene.again)(&mut live));
        rpc.answer();
        assert_eq!(failures(&mut live).len(), 1, "{:?}", scene.action);
        assert_eq!((scene.look)(&live), before, "{:?} is back", scene.action);
    }
}

#[test]
fn a_click_that_was_not_sent_yet_is_replaced_by_the_next_one() {
    let (rpc, mut live) = chat();
    rpc.hold();
    let click = |live: &mut LiveSession, emoji| while_drawing(|| react(live, emoji));
    click(&mut live, "👍");
    assert!(wait_until(|| {
        rpc.calls::<tl_fns::messages::SendReaction>().len() == 1
    }));
    for emoji in ["🔥", "🎉", "❤"] {
        click(&mut live, emoji);
    }
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let sent: Vec<_> = rpc
        .calls::<tl_fns::messages::SendReaction>()
        .into_iter()
        .map(|call| match &call.reaction.expect("reaction")[..] {
            [tl_enums::Reaction::Emoji(e)] => e.emoticon.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sent, ["👍", "❤"], "the ones between were never sent");
    assert!(reactions_of(&live, TEXT).contains("❤"));
}

#[test]
fn requests_about_one_chat_keep_the_order_of_the_clicks() {
    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| {
        react(&mut live, "👍");
        live.pin_message(group(), TEXT, false).expect("pin");
        live.vote_poll(group(), POLL, &[1]).expect("vote");
        tick(&mut live, &[1], &[]);
        react(&mut live, "👍");
        live.unpin_all_messages(group(), None).expect("unpin");
    });
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    use tl_fns::messages as m;
    let mut wanted = vec![
        m::SendReaction::CONSTRUCTOR_ID,
        m::UpdatePinnedMessage::CONSTRUCTOR_ID,
        m::SendVote::CONSTRUCTOR_ID,
        m::ToggleTodoCompleted::CONSTRUCTOR_ID,
        m::SendReaction::CONSTRUCTOR_ID,
        m::UnpinAllMessages::CONSTRUCTOR_ID,
    ];
    let sent = rpc.constructors();
    if sent.len() == 5 {
        // The first request had not gone out yet when the reaction was taken away.
        wanted.remove(0);
    }
    assert_eq!(sent, wanted);
    assert_eq!(pins(&live), "[]");
}

#[test]
fn another_account_sees_nothing_of_it() {
    for scene in scenes() {
        let (first_rpc, mut first) = chat();
        let (second_rpc, mut second) = chat();
        let before = (scene.look)(&second);
        first_rpc.hold();
        first_rpc.set_handler(|_, _| None);
        while_drawing(|| (scene.click)(&mut first));
        // The account is switched while the server is asked.
        assert_eq!((scene.look)(&second), before);
        first_rpc.answer();
        assert_eq!(failures(&mut first).len(), 1);
        assert_eq!((scene.look)(&second), before);
        assert!(second.take_background_failures().is_empty());
        assert_eq!(asked(&second_rpc, scene.request), 0);
    }
}

#[test]
fn a_log_out_while_the_server_is_asked_does_no_harm() {
    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| react(&mut live, "👍"));
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    drop(live);
    rpc.answer();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(rpc.calls::<tl_fns::messages::SendReaction>().len(), 1);
}

#[test]
fn a_refusal_about_a_message_that_is_gone_is_not_told() {
    let (rpc, mut live) = chat();
    rpc.hold();
    rpc.set_handler(|_, _| None);
    while_drawing(|| react(&mut live, "👍"));
    live.write_session(|s| s.delete_messages(data_group(), &[DataMsgId(TEXT.0.into())]));
    rpc.answer();
    assert_eq!(failures(&mut live), []);
}

#[test]
fn an_update_of_others_is_kept_when_the_own_reaction_is_refused() {
    let (rpc, mut live) = chat();
    rpc.hold();
    rpc.set_handler(|_, _| None);
    while_drawing(|| react(&mut live, "👍"));
    live.write_session(|s| {
        let message = s.message_mut(full(TEXT)).expect("message");
        let reactions = message.reactions.as_mut().expect("reactions");
        reactions.results[0].count += 4;
    });
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    let left = live.read_session(|s| s.message(full(TEXT)).and_then(|m| m.reactions.clone()));
    let left = left.expect("reactions").results;
    assert_eq!((left.len(), left[0].count), (1, 4));
    assert!(!left[0].is_chosen());
}

#[test]
fn a_quiz_takes_the_first_answer() {
    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| {
        live.vote_poll(group(), QUIZ, &[0]).expect("vote");
        live.vote_poll(group(), QUIZ, &[2]).expect("second click");
    });
    let slice = live.slice_around_now(group(), QUIZ, 0, 0);
    let shown = slice.messages.iter().find(|m| m.id == QUIZ).expect("quiz");
    let Some(tg_app_core::history::backend::HistoryMedia::Poll(shown)) = &shown.media else {
        panic!("{shown:?}");
    };
    assert_eq!(shown.sending, [0]);
    // Whether the answer is right is not known yet.
    assert!(shown.options.iter().all(|o| !o.chosen));
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let votes = rpc.calls::<tl_fns::messages::SendVote>();
    assert_eq!(votes.len(), 1);
    assert_eq!(votes[0].options, [vec![0]]);
}

#[test]
fn added_tasks_show_at_once_and_a_refusal_names_them() {
    let items = || {
        vec![TodoItemInput {
            id: 4,
            text: TextWithEntities::simple("Buy tickets".to_owned()),
        }]
    };
    let (rpc, mut live) = chat();
    let before = media_of(&live, LIST);
    rpc.hold();
    while_drawing(|| live.append_todo_list(group(), LIST, items())).expect("append");
    assert!(media_of(&live, LIST).contains("Buy tickets"));
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    assert!(media_of(&live, LIST).contains("Buy tickets"));

    let (rpc, mut live) = chat();
    rpc.set_handler(|_, _| None);
    while_drawing(|| live.append_todo_list(group(), LIST, items())).expect("append");
    let failures = failures(&mut live);
    let [failure] = &failures[..] else {
        panic!("{failures:?}");
    };
    let note = tg_app_core::user_error::background_failure(failure);
    assert!(note.text().is_some_and(|t| t.contains("Buy tickets")));
    assert_eq!(media_of(&live, LIST), before);
}

#[test]
fn unpinning_all_shows_at_once_and_a_refusal_pins_them_again() {
    let (rpc, mut live) = chat();
    live.write_session(|s| {
        s.set_message_pinned(full(TEXT), true);
        s.set_message_pinned(full(POLL), true);
    });
    let before = pins(&live);
    rpc.hold();
    while_drawing(|| live.unpin_all_messages(group(), None)).expect("unpin");
    assert_eq!(pins(&live), "[]");
    rpc.set_handler(|_, _| None);
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    assert_eq!(pins(&live), before);
}

/// Every click on the button for Stars pays: none replaces another.
#[test]
fn stars_are_added_at_once_and_given_back_when_refused() {
    let (rpc, mut live) = chat();
    crate::payments::record_self_stars_balance(
        &live,
        tg_payments::credits::CreditsAmount::stars(100),
    );
    crate::payments::set_boosts_channel(&live, group());
    let stars = |live: &LiveSession| {
        live.read_session(|s| {
            let m = s.message(full(OTHER_TEXT)).expect("message");
            let all = m.reactions.iter().flat_map(|r| &r.results);
            all.map(|r| (r.count, r.is_chosen())).collect::<Vec<_>>()
        })
    };
    rpc.hold();
    let left = while_drawing(|| {
        let first = live.confirm_paid_reaction(OTHER_TEXT.0, 20, false);
        first.expect("first");
        live.confirm_paid_reaction(OTHER_TEXT.0, 30, false)
    });
    assert_eq!(left.expect("second").whole(), 50);
    assert_eq!(stars(&live), [(50, true)]);
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let sent = rpc.calls::<tl_fns::messages::SendPaidReaction>();
    assert_eq!(sent.iter().map(|s| s.count).collect::<Vec<_>>(), [20, 30]);
    assert_ne!(sent[0].random_id, sent[1].random_id);
    assert_eq!(stars(&live), [(50, true)]);

    rpc.set_handler(|_, _| None);
    rpc.refuse_with(Some("BALANCE_TOO_LOW"));
    while_drawing(|| live.confirm_paid_reaction(OTHER_TEXT.0, 40, false)).expect("third");
    assert_eq!(failures(&mut live).len(), 1);
    assert_eq!(stars(&live), [(50, true)]);
    let balance = crate::payments::cached_self_profile_balance(&live).expect("balance");
    assert_eq!(balance.stars_balance, 50, "the Stars are back");
}

#[test]
fn a_chat_marked_as_read_stays_read_like_telegram_desktop_does_it() {
    let (rpc, mut live) = chat();
    live.write_session(|s| s.set_history_unread_mark(data_group(), true));
    rpc.set_handler(|_, _| None);
    while_drawing(|| live.mark_dialog_read(group()));
    assert_eq!(failures(&mut live), []);
    let marked = live.read_session(|s| s.history(data_group()).is_some_and(|h| h.unread_mark));
    assert!(!marked);
}

#[test]
fn read_and_unread_reach_the_server_in_the_order_of_the_clicks() {
    let (rpc, mut live) = chat();
    rpc.hold();
    let peer = ui(person(5_555));
    while_drawing(|| {
        live.mark_dialog_read(peer);
        live.mark_dialog_unread(peer);
    });
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    use tl_fns::messages as m;
    let wanted = [
        m::ReadHistory::CONSTRUCTOR_ID,
        m::MarkDialogUnread::CONSTRUCTOR_ID,
    ];
    assert_eq!(rpc.constructors(), wanted);
    let marked = live.read_session(|s| s.history(person(5_555)).is_some_and(|h| h.unread_mark));
    assert!(marked);
}

#[test]
fn blocking_reporting_and_deleting_go_out_one_after_another() {
    let (rpc, mut live) = chat();
    rpc.hold();
    let peer = ui(person(5_555));
    while_drawing(|| live.report_spam_and_block(peer, true, true)).expect("block");
    let gone = live.read_session(|s| {
        let common = s.peer(person(5_555)).expect("peer").common();
        let blocked = common.block_status == tg_data::BlockStatus::Blocked;
        let listed = s.history(person(5_555)).is_some_and(|h| h.in_chat_list);
        blocked && common.bar_settings.is_empty() && !listed
    });
    assert!(gone, "all of it shows at once");
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let wanted = [
        tl_fns::contacts::Block::CONSTRUCTOR_ID,
        tl_fns::messages::ReportSpam::CONSTRUCTOR_ID,
        tl_fns::messages::DeleteHistory::CONSTRUCTOR_ID,
    ];
    assert_eq!(rpc.constructors(), wanted);
}

/// The mute that was refused does not go out again with the sound that was changed after it.
#[test]
fn a_refused_mute_is_not_part_of_the_next_change() {
    let (rpc, mut live) = chat();
    rpc.hold();
    let refuse_first = std::sync::atomic::AtomicBool::new(true);
    rpc.set_handler(move |ctor, _| {
        let refuse = refuse_first.swap(false, std::sync::atomic::Ordering::AcqRel);
        (!refuse).then(|| agree(ctor))
    });
    while_drawing(|| {
        live.mute_dialog_for(group(), i32::MAX).expect("mute");
        live.set_dialog_sound_enabled(group(), false)
            .expect("sound");
    });
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    let sent = rpc.calls::<tl_fns::account::UpdateNotifySettings>();
    assert_eq!(sent.len(), 2);
    let tl_enums::InputPeerNotifySettings::InputPeerNotifySettings(second) = &sent[1].settings;
    assert_eq!(second.mute_until, None);
    assert_eq!(second.sound, Some(tl_enums::NotificationSound::None));
}

/// The new balance is asked for after the Stars were sent. A server that is slow with it must not
/// make a payment look like one that failed: the person would pay again.
#[test]
fn stars_that_were_sent_are_not_called_unsent_because_the_balance_is_slow() {
    let (rpc, mut live) = chat();
    crate::payments::set_boosts_channel(&live, group());
    let limit = Duration::from_millis(200);
    live.chat_actions.answer_within.set(limit).expect("limit");
    rpc.never_answer(tl_fns::payments::GetStarsStatus::CONSTRUCTOR_ID);
    while_drawing(|| live.confirm_paid_reaction(OTHER_TEXT.0, 20, false)).expect("pay");
    assert_eq!(failures(&mut live), [], "the Stars were sent");
    assert_eq!(
        asked(&rpc, tl_fns::messages::SendPaidReaction::CONSTRUCTOR_ID),
        1
    );
    assert!(reactions_of(&live, OTHER_TEXT).contains("count: 20"));
}

fn stars_of(live: &LiveSession) -> Vec<(i32, bool)> {
    live.read_session(|s| {
        let m = s.message(full(OTHER_TEXT)).expect("message");
        let all = m.reactions.iter().flat_map(|r| &r.results);
        all.map(|r| (r.count, r.is_chosen())).collect()
    })
}

/// What the server says about the Stars of the message, without those of this account.
fn stars_of_others(live: &LiveSession, count: i32) {
    live.write_session(|s| {
        let message = s.message_mut(full(OTHER_TEXT)).expect("message");
        message.reactions.get_or_insert_default().results = vec![tg_data::MessageReactionCount {
            id: tg_data::ReactionId::Paid,
            count,
            chosen_order: None,
        }];
    });
}

#[test]
fn two_refused_payments_leave_no_stars_on_the_message() {
    let (rpc, mut live) = chat();
    crate::payments::set_boosts_channel(&live, group());
    stars_of_others(&live, 100);
    rpc.hold();
    rpc.set_handler(|_, _| None);
    rpc.refuse_with(Some("BALANCE_TOO_LOW"));
    while_drawing(|| {
        for stars in [20, 30] {
            let paid = live.confirm_paid_reaction(OTHER_TEXT.0, stars, false);
            paid.expect("pay");
        }
    });
    assert_eq!(stars_of(&live), [(150, true)]);
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 2);
    assert_eq!(stars_of(&live), [(100, false)]);
}

#[test]
fn a_refused_payment_does_not_take_the_stars_of_others() {
    let (rpc, mut live) = chat();
    crate::payments::set_boosts_channel(&live, group());
    stars_of_others(&live, 100);
    rpc.hold();
    rpc.set_handler(|_, _| None);
    while_drawing(|| live.confirm_paid_reaction(OTHER_TEXT.0, 20, false)).expect("pay");
    // Somebody else pays 5: the server tells the whole number, without the 20.
    stars_of_others(&live, 105);
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    assert_eq!(stars_of(&live), [(105, false)]);
}

fn stars_status(amount: i64) -> Vec<u8> {
    tl_enums::payments::StarsStatus::StarsStatus(tl_types::payments::StarsStatus {
        balance: tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount { amount, nanos: 0 }),
        subscriptions: None,
        subscriptions_next_offset: None,
        subscriptions_missing_balance: None,
        history: None,
        next_offset: None,
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

/// The balance after the first payment does not know of the second one, which is still to be sent.
#[test]
fn a_refused_second_payment_does_not_raise_the_balance() {
    let (rpc, mut live) = chat();
    let amount = tg_payments::credits::CreditsAmount::stars;
    crate::payments::record_self_stars_balance(&live, amount(100));
    crate::payments::set_boosts_channel(&live, group());
    rpc.hold();
    let paid = std::sync::atomic::AtomicUsize::new(0);
    rpc.set_handler(move |ctor, _| {
        use std::sync::atomic::Ordering::AcqRel;
        if ctor == tl_fns::payments::GetStarsStatus::CONSTRUCTOR_ID {
            return Some(stars_status(80));
        }
        (paid.fetch_add(1, AcqRel) == 0).then(|| agree(ctor))
    });
    while_drawing(|| {
        for stars in [20, 30] {
            let paid = live.confirm_paid_reaction(OTHER_TEXT.0, stars, false);
            paid.expect("pay");
        }
    });
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    let balance = || {
        let balance = crate::payments::cached_self_profile_balance(&live);
        balance.map(|b| b.stars_balance)
    };
    assert!(wait_until(|| balance() == Some(80)), "{:?}", balance());
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(balance(), Some(80), "the server has 80");
}

/// A message that comes while the server deletes the older ones: it is newer than what was asked
/// to be deleted, so the server keeps it, and the chat with it.
#[test]
fn a_message_that_comes_while_a_chat_is_deleted_keeps_the_chat() {
    type Remove = fn(&mut LiveSession, PeerId);
    let ways: [(Remove, &str); 2] = [
        (|live, peer| live.clear_history(peer), "clear"),
        (|live, peer| live.delete_dialog(peer), "delete"),
    ];
    for (remove, name) in ways {
        for refused in [false, true] {
            let (rpc, mut live) = chat();
            rpc.hold();
            if refused {
                rpc.set_handler(|_, _| None);
            }
            while_drawing(|| remove(&mut live, ui(person(5_555))));
            live.write_session(|s| {
                let from = Some(person(5_555));
                let text = plain("still there?");
                let new = Message::new_text(person(5_555), DataMsgId(20), from, 2_000, text);
                s.insert_new_unread_message(new);
            });
            let state = |live: &LiveSession| {
                live.read_session(|s| {
                    let h = s.history(person(5_555)).expect("history");
                    (h.in_chat_list, h.unread_count)
                })
            };
            rpc.answer();
            assert_eq!(failures(&mut live).len(), usize::from(refused));
            let unread = if refused { 2 } else { 1 };
            assert_eq!(
                state(&live),
                (true, Some(unread)),
                "{name}, refused: {refused}"
            );
            let kept = live.read_session(|s| {
                s.message(DataFullMsgId::new(person(5_555), DataMsgId(20)))
                    .is_some()
            });
            assert!(kept);
        }
    }
}

/// The bot is unblocked; only the "/start" after it was refused.
#[test]
fn a_bot_stays_unblocked_when_its_start_is_refused() {
    let (rpc, mut live) = chat();
    let bot = person(5_555);
    live.write_session(|s| {
        let tg_data::Peer::User(user) = s.peer_mut(bot).expect("peer") else {
            panic!("a user");
        };
        user.bot_info = Some(tg_data::BotInfo::default());
        user.common.block_status = tg_data::BlockStatus::Blocked;
    });
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::contacts::Unblock::CONSTRUCTOR_ID).then(|| agree(ctor))
    });
    rpc.refuse_with(Some("USER_BANNED_IN_CHANNEL"));
    while_drawing(|| live.unblock_and_restart_bot(ui(bot))).expect("unblock");
    let failures = failures(&mut live);
    assert_eq!(
        asked(&rpc, tl_fns::messages::SendMessage::CONSTRUCTOR_ID),
        1
    );
    let status = live.read_session(|s| s.peer(bot).map(|p| p.common().block_status));
    assert_eq!(status, Some(tg_data::BlockStatus::NotBlocked));
    let [BackgroundFailure::Action { action, .. }] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!(*action, ChatAction::StartBot);
}

/// What is told to have failed must not happen later: an edit behind a send that takes long.
#[test]
fn a_poll_that_was_not_closed_in_time_is_not_closed_later() {
    let (rpc, mut live) = chat();
    let limit = Duration::from_millis(100);
    live.chat_actions.answer_within.set(limit).expect("limit");
    rpc.hold();
    // The lane of the runtime waits for this one.
    let request = tg_app_core::history::backend::SendMessageRequest {
        text: TextWithEntities::simple("a slow message".to_owned()),
        reply_to: None,
        silent: false,
    };
    HistoryBackend::send_message(&mut live, group(), request).expect("send");
    let sent = || asked(&rpc, tl_fns::messages::SendMessage::CONSTRUCTOR_ID);
    assert!(wait_until(|| sent() == 1));
    while_drawing(|| live.stop_poll(group(), POLL)).expect("stop");
    let told = failures(&mut live).len();
    assert_eq!(told, 1, "the server did not answer in time");
    let edits = || asked(&rpc, tl_fns::messages::EditMessage::CONSTRUCTOR_ID);
    let before = edits();
    rpc.answer();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(edits(), before, "nothing goes out after the note");
}

fn folder(live: &LiveSession) -> tg_data::ChatFilter {
    live.read_session(|s| s.filters().get(5).cloned())
        .expect("folder")
}

/// The other device puts a chat into the folder, and the server sends the folder as it is there.
fn folder_from_another_device(live: &LiveSession, change: impl FnOnce(&mut tg_data::ChatFilter)) {
    // The server does not know what is still to be sent from here.
    let mut there = tg_data::ChatFilter::new(
        5,
        plain("Work"),
        "",
        None,
        tg_data::ChatFilterFlags::empty(),
        BTreeSet::from([data_group(), person(5_555)]),
        Vec::new(),
        BTreeSet::new(),
    );
    change(&mut there);
    live.write_session(|s| s.set_filter(there));
}

#[test]
fn a_folder_changed_on_two_devices_gets_both_changes() {
    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| {
        // Something else of the chat list is asked for first.
        live.toggle_pin(group(), MAIN);
        live.remove_peer_from_folder(ui(person(5_555)), FilterId(5));
    });
    let other = person(PEER_ID as u64);
    folder_from_another_device(&live, |folder| {
        folder.always.insert(other);
    });
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let sent = rpc.calls::<tl_fns::messages::UpdateDialogFilter>();
    let [call] = &sent[..] else {
        panic!("{sent:?}");
    };
    let Some(tl_enums::DialogFilter::DialogFilter(sent)) = &call.filter else {
        panic!("{call:?}");
    };
    assert_eq!(sent.exclude_peers.len(), 1, "taken out here: {sent:?}");
    assert_eq!(sent.include_peers.len(), 2, "put in there: {sent:?}");
    assert_eq!(folder(&live).always, BTreeSet::from([data_group(), other]));
}

#[test]
fn a_refused_change_of_a_folder_keeps_what_another_device_changed() {
    let (rpc, mut live) = chat();
    rpc.hold();
    rpc.set_handler(|_, _| None);
    while_drawing(|| {
        live.remove_peer_from_folder(ui(person(5_555)), FilterId(5));
        live.toggle_pin(group(), FOLDER);
    });
    let other = person(PEER_ID as u64);
    folder_from_another_device(&live, |folder| {
        folder.always.insert(other);
        folder.pinned.push(other);
    });
    rpc.answer();
    assert!(!failures(&mut live).is_empty());
    let now = folder(&live);
    let all = BTreeSet::from([data_group(), person(5_555), other]);
    assert_eq!((now.always, now.pinned), (all, vec![other]));
    assert!(now.never.is_empty());
}

/// `PinnedLimitReached`, `Selection::pin` and `FindWastedPin`.
#[test]
fn chats_over_the_limit_of_pins_are_refused_before_the_server_is_asked() {
    use tg_app_core::user_error::{LimitBoxKind, PinsPlace};
    let (rpc, mut live) = chat();
    let limit = |live: &LiveSession, key: &str, limit: f64| {
        let value = tg_api::AppConfigValue::Number(limit);
        let mut cache = live.cache.lock().expect("cache");
        cache.app_config.insert(key.to_owned(), value);
    };
    let place = |refusal: Option<LimitBoxKind>| match refusal {
        Some(LimitBoxKind::Pins(pins)) => Some((pins.place, pins.ordinary, pins.taken)),
        None => None,
        other => panic!("{other:?}"),
    };
    let new = person(9_999);
    assert_eq!(live.pin_refusal(&[group()], MAIN), None);
    limit(&live, "dialogs_pinned_limit_default", 2.0);
    let refusal = live.pin_refusal(&[group()], MAIN);
    assert_eq!(place(refusal), Some((PinsPlace::Main, 2, 2)));
    let pinned = [ui(person(5_555))];
    assert_eq!(live.pin_refusal(&pinned, MAIN), None, "it is pinned");
    // A chat that is in the folder takes no new place there.
    limit(&live, "dialog_filters_chats_limit_default", 2.0);
    assert_eq!(live.pin_refusal(&[group()], FOLDER), None);
    let refusal = live.pin_refusal(&[ui(new)], FOLDER);
    assert_eq!(place(refusal), Some((PinsPlace::ChatFolder, 2, 2)));
    assert!(live.can_create_folder());
    limit(&live, "dialog_filters_limit_default", 1.0);
    assert!(!live.can_create_folder());

    // The pin of a group that is a supergroup now is worth nothing.
    let old = DataPeerId::from_chat(tg_data::ChatId(70));
    live.write_session(|s| {
        let mut chat = tg_data::Chat::new(tg_data::ChatId(70));
        chat.flags |= tg_data::ChatFlags::DEACTIVATED;
        s.upsert_peer(
            tg_data::Peer::Chat(Box::new(chat)),
            tg_data::PeerUpdateFlags::empty(),
        );
        let order = [old, person(5_555)].map(DialogKey::History);
        s.apply_pinned_list(0, false, order.to_vec());
    });
    assert_eq!(live.pin_refusal(&[group()], MAIN), None);
    assert!(live.toggle_pin(group(), MAIN));
    assert_eq!(live.pinned_chats(), [group(), ui(person(5_555))]);
    assert_eq!(failures(&mut live), []);
    drop(rpc);
}

/// Which chats a `messages.reorderPinnedDialogs` names; the others are unpinned by it.
fn ordered(call: &tl_fns::messages::ReorderPinnedDialogs) -> Vec<i64> {
    let ids = call.order.iter().map(|peer| match peer {
        tl_enums::InputDialogPeer::InputDialogPeer(peer) => match &peer.peer {
            tl_enums::InputPeer::User(user) => user.user_id,
            tl_enums::InputPeer::Channel(channel) => channel.channel_id,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    });
    ids.collect()
}

#[test]
fn the_order_of_pinned_chats_pins_none_that_was_refused_and_unpins_none_of_another_device() {
    let (rpc, mut live) = chat();
    rpc.hold();
    rpc.set_handler(|ctor, _| {
        (ctor != tl_fns::messages::ToggleDialogPin::CONSTRUCTOR_ID).then(|| agree(ctor))
    });
    rpc.refuse_with(Some("PINNED_DIALOGS_TOO_MUCH"));
    while_drawing(|| {
        assert!(live.toggle_pin(group(), MAIN));
        assert!(live.reorder_pinned(MAIN, 0, 2));
    });
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    let calls = rpc.calls::<tl_fns::messages::ReorderPinnedDialogs>();
    let [call] = &calls[..] else {
        panic!("{calls:?}");
    };
    let mut named = ordered(call);
    named.sort_unstable();
    assert_eq!(named, [PEER_ID, 5_555], "the group was not pinned");

    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| {
        live.toggle_archive(group());
        assert!(live.reorder_pinned(MAIN, 0, 1));
    });
    live.write_session(|s| {
        let users = [super::tests_reply_targets::tl_user(6_666, "Third")];
        tg_api::convert::apply_tl_users_and_chats(s, &users, &[]);
        s.set_history_folder(person(6_666), None);
        s.set_pinned(DialogKey::History(person(6_666)), 0, true);
    });
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    let calls = rpc.calls::<tl_fns::messages::ReorderPinnedDialogs>();
    assert!(ordered(&calls[0]).contains(&6_666), "{:?}", calls[0]);
}

/// Another device changes the same thing while the server is asked. After a refusal its state
/// counts, not the one before the click.
#[test]
fn a_refusal_does_not_take_back_what_another_device_changed() {
    type Change = fn(&mut LiveSession);
    type Case = (&'static str, Change, Change, fn(&LiveSession) -> String);
    let cases: Vec<Case> = vec![
        (
            "mute",
            |live| live.mute_until(group(), i32::MAX),
            |live| {
                live.write_session(|s| {
                    let notify = &mut s.peer_mut(data_group()).expect("peer").common_mut().notify;
                    notify.mute_until = Some(i32::MAX - 7);
                    s.set_history_muted(data_group(), true);
                });
            },
            chat_list,
        ),
        (
            "sound",
            |live| drop(live.set_dialog_sound_enabled(group(), false)),
            |live| {
                live.write_session(|s| {
                    let notify = &mut s.peer_mut(data_group()).expect("peer").common_mut().notify;
                    notify.sound = Some("ringtone".to_owned());
                });
            },
            chat_list,
        ),
        (
            "archive",
            |live| {
                live.toggle_archive(ui(person(5_555)));
            },
            |live| live.write_session(|s| s.set_history_folder(person(5_555), None)),
            chat_list,
        ),
        (
            "pin of a chat",
            |live| {
                live.toggle_pin(ui(person(5_555)), MAIN);
            },
            |live| {
                live.write_session(|s| {
                    let key = |id| DialogKey::History(person(id));
                    let order = vec![key(PEER_ID as u64), key(5_555)];
                    s.apply_pinned_list(0, false, order);
                });
            },
            chat_list,
        ),
        (
            "reaction",
            |live| react(live, "👍"),
            |live| {
                live.write_session(|s| {
                    let message = s.message_mut(full(TEXT)).expect("message");
                    let reactions = message.reactions.get_or_insert_default();
                    reactions.results = vec![tg_data::MessageReactionCount {
                        id: tg_data::ReactionId::Emoji("🔥".to_owned()),
                        count: 1,
                        chosen_order: Some(0),
                    }];
                });
            },
            |live| reactions_of(live, TEXT),
        ),
        (
            "tick",
            |live| tick(live, &[1], &[]),
            |live| {
                live.write_session(|s| {
                    let message = s.message_mut(full(LIST)).expect("message");
                    if let MessageContent::Regular {
                        media: MessageMedia::TodoList(list),
                        ..
                    } = &mut message.content
                    {
                        list.completions.retain(|c| c.id != 1);
                        list.completions.push(TodoCompletionData {
                            id: 1,
                            completed_by: person(5_555),
                            date: 77,
                        });
                    }
                });
            },
            |live| media_of(live, LIST),
        ),
        (
            "block",
            |live| drop(live.report_spam_and_block(ui(person(5_555)), false, false)),
            |live| {
                live.write_session(|s| {
                    let peer = s.peer_mut(person(5_555)).expect("peer");
                    peer.common_mut().block_status = tg_data::BlockStatus::NotBlocked;
                });
            },
            chat_list,
        ),
        (
            "checklist",
            |live| edit_list(live, "Mine"),
            |live| {
                live.write_session(|s| {
                    let message = s.message_mut(full(LIST)).expect("message");
                    if let MessageContent::Regular {
                        media: MessageMedia::TodoList(list),
                        ..
                    } = &mut message.content
                    {
                        list.title = plain("Theirs");
                    }
                });
            },
            |live| media_of(live, LIST),
        ),
    ];
    for (name, click, elsewhere, look) in cases {
        let (rpc, mut live) = chat();
        rpc.hold();
        rpc.set_handler(|_, _| None);
        while_drawing(|| click(&mut live));
        elsewhere(&mut live);
        let there = look(&live);
        rpc.answer();
        assert_eq!(failures(&mut live).len(), 1, "{name}");
        assert_eq!(look(&live), there, "{name}");
    }
}

/// The server took the click after the change of the other device, and tells this device nothing.
#[test]
fn a_taken_click_shows_again_after_an_older_change_of_another_device() {
    let (rpc, mut live) = chat();
    rpc.hold();
    while_drawing(|| live.mute_until(group(), i32::MAX));
    live.write_session(|s| {
        let notify = &mut s.peer_mut(data_group()).expect("peer").common_mut().notify;
        notify.mute_until = Some(0);
        s.set_history_muted(data_group(), false);
    });
    rpc.answer();
    assert_eq!(failures(&mut live), []);
    assert!(live.read_session(|s| s.history(data_group()).is_some_and(|h| h.muted)));
}

#[test]
fn a_mention_that_comes_while_all_are_read_is_counted_after_a_refusal() {
    let (rpc, mut live) = chat();
    rpc.hold();
    rpc.set_handler(|_, _| None);
    while_drawing(|| live.read_unread_mentions(group(), None)).expect("read");
    live.write_session(|s| {
        let from = Some(person(5_555));
        let mut new = Message::new_text(data_group(), DataMsgId(30), from, 2_000, plain("@me"));
        let flags = tg_data::MessageFlags::MENTIONS_ME | tg_data::MessageFlags::MEDIA_IS_UNREAD;
        new.flags.insert(flags);
        s.insert_new_unread_message(new);
    });
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    let count = live.read_session(|s| s.history(data_group()).map(|h| h.unread_mentions_count));
    assert_eq!(count, Some(3), "two from before and the new one");
}

#[test]
fn view_as_messages_and_as_topics_does_not_wait_for_the_server() {
    use tg_app_core::info::backend::InfoBackend;
    use tg_app_core::session_api::AppSession;
    let (rpc, mut live) = chat();
    rpc.hold();
    for as_messages in [true, false] {
        while_drawing(|| {
            InfoBackend::toggle_view_forum_as_messages(&mut live, group(), as_messages)
                .expect("shown at once");
        });
        assert_eq!(live.views_forum_as_messages(group()), as_messages);
    }
    rpc.answer();
}

/// A change that is shown once more before its request does not cover what was clicked meanwhile.
#[test]
fn a_change_shown_before_its_request_leaves_the_later_click_on_screen() {
    use crate::chat_actions::{Answer, Change, Lane, Thing};
    use std::sync::{Arc, Mutex};
    let (_rpc, live) = chat();
    let screen = Arc::new(Mutex::new("before"));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let change = |to: &'static str| {
        let (shown, undone) = (Arc::clone(&screen), Arc::clone(&screen));
        let (sent, asked) = (Arc::clone(&screen), Arc::clone(&asked));
        let change = Change::new(
            Lane::ChatList,
            ChatAction::Folder,
            move |_| *shown.lock().expect("screen") = to,
            move |_| *undone.lock().expect("screen") = "before",
            move |_| async move {
                let now = *sent.lock().expect("screen");
                asked.lock().expect("asked").push(now);
                Ok(Answer::Done)
            },
        );
        change.of(Thing::FolderOrder).sends_the_screen()
    };
    {
        // The first one is not shown again before both clicks are done.
        let _click = live.chat_actions.click();
        live.act(change("first"));
        live.act(change("second"));
    }
    assert!(live.wait_chat_actions(SOON));
    assert_eq!(*asked.lock().expect("asked"), ["second", "second"]);
    assert_eq!(*screen.lock().expect("screen"), "second");
}

/// A chat that was left took its place among the pinned ones along, and was pinned when it came
/// back (27680774). One that could not be left keeps its pin.
#[test]
fn a_chat_that_is_left_keeps_no_pin() {
    let pinned = |live: &LiveSession| {
        live.read_session(|s| {
            let history = s.history(data_group()).expect("history");
            (history.is_pinned(0), history.is_pinned(5))
        })
    };
    let (rpc, mut live) = chat();
    live.write_session(|s| {
        for folder in [0, 5] {
            s.set_pinned(tg_data::DialogKey::History(data_group()), folder, true);
        }
    });
    assert_eq!(pinned(&live), (true, true));
    rpc.hold();
    rpc.set_handler(|_, _| None);
    rpc.refuse_with(Some("CHAT_ADMIN_REQUIRED"));
    while_drawing(|| live.delete_chat(group(), false)).expect("leave");
    rpc.answer();
    assert_eq!(failures(&mut live).len(), 1);
    assert_eq!(pinned(&live), (true, true));

    rpc.refuse_with(None);
    rpc.set_handler(|ctor, _| Some(agree(ctor)));
    while_drawing(|| live.delete_chat(group(), false)).expect("leave");
    assert_eq!(failures(&mut live), []);
    assert_eq!(pinned(&live), (false, false));
}
