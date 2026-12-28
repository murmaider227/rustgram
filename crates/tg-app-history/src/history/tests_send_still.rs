//! The list does not jump when a message is sent: what is on the screen moves up in one
//! direction, from where it was to its new place, and the server's answer moves nothing.

use egui::Vec2;
use egui_kittest::Harness;

use crate::history::backend::HistoryMessage;
use crate::history::tests_w4_text_snap::{InnerState, group_peer, inner_harness, message};
use tg_app_core::stand_in::types::{MsgId, PeerKind};

/// A message that is being sent.
const LOCAL: MsgId = match MsgId::local(0) {
    Some(id) => id,
    None => MsgId(0),
};

type View = Harness<'static, InnerState>;

fn said(id: i32, text: &str) -> HistoryMessage {
    message(group_peer(), id, 1002, "Ivo Marten", text)
}

/// A message being sent, tall enough that a guess of its height is far off.
fn sent(id: i32) -> HistoryMessage {
    let text = "A longer answer that goes over several lines.\nThe second one.\nAnd the third.\n\
                It is a tall message, and the list learns how tall only when it lays it out.";
    let mut msg = said(id, text);
    msg.outgoing = true;
    msg.date_unix = said(31, "").date_unix;
    msg.is_sending = !msg.id.is_regular();
    msg
}

fn chat() -> View {
    let list = (1..=30)
        .map(|id| said(id, "The plan for the week, one line after the other."))
        .collect();
    let mut view = inner_harness(list, Vec2::new(620.0, 640.0));
    view.run_steps(4);
    view
}

fn bottom_of(view: &View, id: i32) -> f32 {
    let inner = &view.state().inner;
    let bubble = inner.last_painted_bubble_rect(MsgId(id));
    bubble.expect("on the screen").bottom()
}

/// Where the bottom of message 30 is in the frames after `change`.
fn follow(view: &mut View, change: impl FnOnce(&mut InnerState)) -> Vec<f32> {
    let mut places = vec![bottom_of(view, 30)];
    change(view.state_mut());
    for _ in 0..8 {
        view.step();
        places.push(bottom_of(view, 30));
    }
    places
}

#[test]
fn what_is_shown_moves_up_from_where_it_was() {
    for live in [false, true] {
        let mut view = chat();
        let places = follow(&mut view, |state| {
            let msg = sent(LOCAL.0);
            if live {
                state.inner.apply_live_added_message(msg, PeerKind::Group);
            } else {
                state.inner.append_message(msg, PeerKind::Group);
            }
        });
        // The date line of the last message may go when another one follows it: a point or two.
        assert!((places[1] - places[0]).abs() < 8.0, "it stays: {places:?}");
        assert!(
            places.windows(2).all(|two| two[1] <= two[0] + 0.5),
            "only up: {places:?}"
        );
        let last = places[places.len() - 1];
        assert!(last < places[0] - 60.0, "room for the new one: {places:?}");
        let end = bottom_of(&view, LOCAL.0);
        assert!(
            (600.0..=640.0).contains(&end),
            "at the end of the view: {end}"
        );
    }
}

#[test]
fn the_answer_of_the_server_moves_nothing() {
    let mut view = chat();
    let local = LOCAL;
    follow(&mut view, |state| {
        state.inner.append_message(sent(local.0), PeerKind::Group);
    });
    let places = follow(&mut view, |state| {
        state
            .inner
            .replace_local_message(local, sent(31), PeerKind::Group);
    });
    assert!(
        places.iter().all(|place| (place - places[0]).abs() < 0.5),
        "{places:?}"
    );
}

#[test]
fn an_edit_that_makes_the_last_message_taller_never_shows_it_cut() {
    let mut view = chat();
    let mut edited = said(30, "");
    edited.text = sent(1).text;
    view.state_mut().inner.update_message_in_place(edited);
    for _ in 0..3 {
        view.step();
        let end = bottom_of(&view, 30);
        assert!((600.0..=640.0).contains(&end), "{end}");
    }
}
