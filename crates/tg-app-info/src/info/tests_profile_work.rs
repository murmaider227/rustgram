//! A profile and a slow server: the profile goes on, a card stays until it is saved, and the
//! result is told also when the profile shows something else by then.

use crate::info::backend::InfoBackend;
use crate::info::mock::{MockBackend, mock_peers};
use crate::info::profile_controls::{ContactNoteDraft, DeleteOwnPhotoDraft};
use crate::info::profile_work::Card;
use crate::info::wrap_widget::{InfoWrapEvent, InfoWrapWidget};
use tg_app_core::user_error;

const NO_ANSWER: &str = "request timed out";
const MIRA: tg_app_core::stand_in::types::PeerId = mock_peers::USER_MIRA;
const CORE: tg_app_core::stand_in::types::PeerId = mock_peers::GROUP_CORE;

fn profile() -> (InfoWrapWidget, MockBackend) {
    let mut backend = MockBackend::new();
    backend.server.hold();
    (InfoWrapWidget::for_peer(MIRA), backend)
}

fn note_card(profile: &mut InfoWrapWidget, backend: &mut MockBackend, text: &str) {
    if profile.contact_note_draft.is_none() {
        profile.contact_note_draft = Some(ContactNoteDraft::new(MIRA, "Mira", Some(text)));
    }
    let note = tg_text::TextWithEntities::simple(text);
    profile.ask_card(Card::Note, backend, MIRA, move |backend| {
        backend
            .update_contact_note(MIRA, note)
            .map(|_| "Saved".to_owned())
    });
}

fn told(events: &[InfoWrapEvent]) -> Vec<&str> {
    let toast = |e: &InfoWrapEvent| matches!(e, InfoWrapEvent::Toast(_));
    assert!(events.iter().all(toast), "{events:?}");
    let texts = events.iter().filter_map(|e| match e {
        InfoWrapEvent::Toast(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

#[test]
fn a_card_stays_until_the_server_agreed() {
    let (mut profile, mut backend) = profile();
    note_card(&mut profile, &mut backend, "likes tea");
    assert!(profile.is_card_busy());
    // A second click asks nothing.
    note_card(&mut profile, &mut backend, "likes tea");
    assert_eq!(backend.server.waiting(), 1);
    assert_eq!(profile.settle(&backend), []);
    assert!(profile.contact_note_draft.is_some());
    assert!(backend.answer_next());
    assert_eq!(told(&profile.settle(&backend)), ["Saved"]);
    assert!(profile.contact_note_draft.is_none() && !profile.is_card_busy());
    let note = backend.contact_note(MIRA).expect("the note");
    assert_eq!(note.text, "likes tea");
}

#[test]
fn a_refused_card_stays_with_what_was_typed() {
    let (mut profile, mut backend) = profile();
    note_card(&mut profile, &mut backend, "likes tea");
    backend.server.refusal = Some(NO_ANSWER.to_owned());
    assert!(backend.answer_next());
    assert_eq!(profile.settle(&backend), []);
    let draft = profile.contact_note_draft.as_ref().expect("the card");
    assert_eq!(draft.text, "likes tea");
    assert_eq!(draft.error, Some(user_error::no_answer_text()));
    assert!(!profile.is_card_busy(), "it can be saved again");
}

#[test]
fn a_card_closed_too_early_still_counts_and_tells() {
    for refusal in [None, Some(NO_ANSWER.to_owned())] {
        let (mut profile, mut backend) = profile();
        note_card(&mut profile, &mut backend, "likes tea");
        // Another card is opened meanwhile.
        profile.clear_inline_drafts();
        let photo = tg_app_core::info::backend::ProfilePhotoRef {
            id: 1,
            access_hash: 2,
            file_reference: Vec::new(),
        };
        profile.delete_own_photo_draft = Some(DeleteOwnPhotoDraft { photo, error: None });
        backend.server.refusal.clone_from(&refusal);
        assert!(backend.answer_next());
        let events = profile.settle(&backend);
        let no_answer = user_error::no_answer_text();
        let wanted = if refusal.is_some() {
            no_answer.as_str()
        } else {
            "Saved"
        };
        assert_eq!(told(&events), [wanted]);
        let other = profile.delete_own_photo_draft.as_ref().expect("other card");
        assert_eq!(other.error, None, "the error is not about this card");
    }
}

#[test]
fn removing_a_member_is_told_when_the_profile_shows_something_else() {
    for (refusal, wanted) in [
        (None, "Member removed".to_owned()),
        (Some("RPC error 400: CHAT_ADMIN_REQUIRED"), {
            user_error::server_refusal("CHAT_ADMIN_REQUIRED")
        }),
        (Some(NO_ANSWER), user_error::no_answer_text()),
    ] {
        let (mut profile, mut backend) = profile();
        profile.ask(&mut backend, CORE, "members", |backend| {
            backend
                .remove_member(CORE, mock_peers::USER_KAELEN)
                .map(|()| "Member removed".to_owned())
        });
        assert_eq!(profile.settle(&backend), []);
        backend.server.refusal = refusal.map(str::to_owned);
        assert!(backend.answer_next());
        // Another account is shown for a while.
        backend.server.account = 5;
        assert_eq!(profile.settle(&backend), []);
        backend.server.account = 0;
        assert_eq!(told(&profile.settle(&backend)), [wanted.as_str()]);
        assert_eq!(profile.settle(&backend), [], "told once");
    }
}

#[test]
fn show_as_one_chat_is_shown_as_it_was_clicked_last() {
    let (mut profile, mut backend) = profile();
    profile.ask_collapsed(&mut backend, CORE, true);
    assert_eq!(profile.clicked_collapsed(CORE), Some(true));
    profile.ask_collapsed(&mut backend, CORE, false);
    assert!(backend.answer_next());
    let _ = profile.settle(&backend);
    assert_eq!(profile.clicked_collapsed(CORE), Some(false));
    assert!(backend.answer_next());
    let _ = profile.settle(&backend);
    assert_eq!(profile.clicked_collapsed(CORE), None);
}

#[test]
fn two_clicks_on_unblock_do_not_block_again() {
    for blocked in [true, false] {
        let (mut profile, mut backend) = profile();
        let is_blocked = |backend: &MockBackend| {
            let peer = backend.peer_profile(MIRA).expect("the person");
            peer.is_blocked
        };
        if is_blocked(&backend) != blocked {
            backend.toggle_block_user(MIRA).expect("toggled");
        }
        // The button does not change before the answer.
        profile.ask_block(&mut backend, MIRA, "Mira", !blocked);
        profile.ask_block(&mut backend, MIRA, "Mira", !blocked);
        while backend.answer_next() {}
        assert_eq!(is_blocked(&backend), !blocked);
        assert!(!profile.settle(&backend).is_empty());
    }
}

#[test]
fn a_member_is_removed_once() {
    let (mut profile, mut backend) = profile();
    let kaelen = mock_peers::USER_KAELEN;
    profile.ask_remove_member(&mut backend, CORE, kaelen);
    profile.ask_remove_member(&mut backend, CORE, kaelen);
    assert_eq!(backend.server.waiting(), 1);
    assert!(backend.answer_next());
    assert_eq!(told(&profile.settle(&backend)).len(), 1);
    // Whoever came back can be removed again.
    profile.ask_remove_member(&mut backend, CORE, kaelen);
    assert_eq!(backend.server.waiting(), 1);
}

/// A card is still being saved when the profile shows somebody else.
#[test]
fn the_card_of_another_profile_is_not_touched_by_a_late_answer() {
    for refusal in [None, Some(NO_ANSWER.to_owned())] {
        let (mut profile, mut backend) = profile();
        note_card(&mut profile, &mut backend, "likes tea");
        profile.set_peer(mock_peers::USER_KAELEN);
        assert!(!profile.is_card_busy(), "the card here can be saved");
        let kaelen = mock_peers::USER_KAELEN;
        profile.contact_note_draft = Some(ContactNoteDraft::new(kaelen, "Kaelen", Some("typed")));
        backend.server.refusal.clone_from(&refusal);
        assert!(backend.answer_next());
        assert_eq!(told(&profile.settle(&backend)).len(), 1);
        let draft = profile.contact_note_draft.as_ref().expect("the card");
        assert_eq!(draft.text, "typed");
        assert_eq!(draft.error, None, "the error is about somebody else");
    }
}

/// The stories of an album are being saved when their page is left.
#[test]
fn what_became_of_an_album_is_told_after_its_page_was_left() {
    use crate::info::wrap_widget::InfoSection;
    let own = mock_peers::SAVED_MESSAGES;
    let album = InfoSection::AlbumStories {
        peer_id: own,
        album_id: 1,
    };
    let archive = InfoSection::Stories {
        peer_id: own,
        archive: true,
    };
    for refusal in [None, Some(NO_ANSWER.to_owned())] {
        let (mut profile, mut backend) = profile();
        profile.show_my_profile_root(own);
        profile.push_section(album);
        profile.ask_card(Card::AlbumStories, &mut backend, own, move |backend| {
            backend.update_story_album(own, 1, None, &[1], &[])?;
            Ok("Album saved".to_owned())
        });
        assert!(profile.go_back());
        profile.push_section(archive);
        backend.server.refusal.clone_from(&refusal);
        assert!(backend.answer_next());
        assert_eq!(told(&profile.settle(&backend)).len(), 1, "{refusal:?}");
        assert_eq!(profile.current_section(), archive, "another page stays");
    }
}
