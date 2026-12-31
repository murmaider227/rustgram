//! Chats that are deleted or cleared can come back for some seconds, and the server hears of it only
//! after them.

use std::time::Duration;

use tg_app_core::dialogs::backend::DialogsBackend;
use tg_app_core::dialogs::removal::{ArchivedChats, ChatToRemove, ChatsRemoval};
use tg_app_core::stand_in::types::PeerId;
use tg_tl::{Identifiable, functions as tl_fns};

use super::tests_chat_actions::{asked, chat, chat_list, failures, person, ui};
use super::tests_reply_targets::{FakeRpcClient, PEER_ID, wait_until};
use crate::LiveSession;
use crate::window_waits::while_drawing;

const SOON: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(600);
const DELETE: u32 = tl_fns::messages::DeleteHistory::CONSTRUCTOR_ID;

fn second() -> PeerId {
    ui(person(5_555))
}

fn removal(just_clear: bool) -> ChatsRemoval {
    let one = |peer_id| ChatToRemove {
        peer_id,
        revoke: false,
        stop_bot: false,
        remove_from_folders: false,
    };
    ChatsRemoval {
        chats: vec![one(second()), one(ui(person(PEER_ID as u64)))],
        just_clear,
    }
}

fn remove(live: &mut LiveSession, just_clear: bool, hold: Duration) {
    while_drawing(|| live.remove_chats_with_undo(&removal(just_clear), hold)).expect("removed");
}

fn both_ways(check: impl Fn(bool, FakeRpcClient, LiveSession)) {
    for just_clear in [false, true] {
        let (rpc, live) = chat();
        check(just_clear, rpc, live);
    }
}

#[test]
fn undo_brings_the_chats_back_and_the_server_never_hears_of_it() {
    // Several times: the chats come back in no certain order, and their pins do not.
    for _ in 0..12 {
        undo_brings_the_chats_back();
    }
}

fn undo_brings_the_chats_back() {
    both_ways(|just_clear, rpc, mut live| {
        let before = chat_list(&live);
        remove(&mut live, just_clear, LONG);
        assert_ne!(chat_list(&live), before, "gone at once");

        while_drawing(|| live.finish_removal(true));
        assert!(live.wait_chat_actions(SOON));
        assert_eq!(chat_list(&live), before);
        assert_eq!(asked(&rpc, DELETE), 0);
        assert!(
            failures(&mut live).is_empty(),
            "nobody is told of a failure"
        );
    });
}

#[test]
fn without_undo_the_server_is_asked_when_the_time_is_over() {
    both_ways(|just_clear, rpc, mut live| {
        remove(&mut live, just_clear, Duration::from_millis(150));
        let gone = chat_list(&live);
        assert_eq!(asked(&rpc, DELETE), 0, "not before");
        assert!(wait_until(|| asked(&rpc, DELETE) == 2));
        assert!(live.wait_chat_actions(SOON));
        assert_eq!(chat_list(&live), gone);
    });
}

#[test]
fn a_second_removal_does_the_first_one_now() {
    let (rpc, mut live) = chat();
    remove(&mut live, true, LONG);
    let other = ChatsRemoval {
        chats: Vec::new(),
        just_clear: false,
    };
    while_drawing(|| live.remove_chats_with_undo(&other, LONG)).expect("removed");
    assert!(wait_until(|| asked(&rpc, DELETE) == 2));
    while_drawing(|| live.finish_removal(true));
    assert!(live.wait_chat_actions(SOON));
    assert_eq!(asked(&rpc, DELETE), 2);
}

#[test]
fn a_program_that_closes_leaves_the_chats() {
    let (rpc, mut live) = chat();
    let before = chat_list(&live);
    remove(&mut live, false, LONG);
    live.finish_drafts();
    assert_eq!(asked(&rpc, DELETE), 0);
    assert_eq!(chat_list(&live), before);
}

#[test]
fn the_folders_of_a_deleted_group_change_only_when_it_goes() {
    const FOLDER: u32 = tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID;
    for undo in [true, false] {
        let (rpc, mut live) = chat();
        let mut chats = removal(false);
        chats.chats.truncate(1);
        chats.chats[0].remove_from_folders = true;
        while_drawing(|| live.remove_chats_with_undo(&chats, LONG)).expect("removed");
        while_drawing(|| live.finish_removal(undo));
        assert!(live.wait_chat_actions(SOON));
        let changed = usize::from(!undo);
        assert!(wait_until(|| asked(&rpc, FOLDER) == changed));
    }
}

#[test]
fn undo_of_the_archive_puts_the_pins_back_in_their_places() {
    let (_rpc, mut live) = chat();
    let before = chat_list(&live);
    let first = ui(person(PEER_ID as u64));
    let both = vec![first, second()];
    let all = [
        vec![second()],
        vec![first],
        both.clone(),
        both.clone(),
        both,
    ];
    for chats in all {
        let archived = ArchivedChats::archive(&mut live, &chats).expect("archived");
        assert_eq!(archived.chats, chats);
        assert!(ArchivedChats::archive(&mut live, &chats).is_none());
        archived.restore(&mut live);
        assert!(live.wait_chat_actions(SOON));
        assert_eq!(chat_list(&live), before, "{chats:?}");
    }
}
