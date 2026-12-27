//! A reaction flies from the menu to its button (`Message::animateReaction`).

use egui::{PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backend::HistoryBackend;
use super::tests_places::{
    LINK, OWN, Place, SIZE, Stage, bubble, click, contents, open_with, store_with,
};
use tg_app_core::stand_in::types::MsgId;

/// Puts the first reaction of the strip on `id`; returns where it was clicked.
pub(super) fn react(harness: &mut Harness<'static, Stage>, id: MsgId) -> Pos2 {
    let pos = bubble(harness, id).left_bottom() + Vec2::new(24.0, -10.0);
    click(harness, pos, PointerButton::Secondary);
    let emoji = harness.state().store.reaction_strip_emojis(None)[0].clone();
    let at = harness.get_by_label(&emoji).rect().center();
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    at
}

#[test]
fn a_reaction_flies_from_the_menu_to_its_button() {
    for id in [OWN, LINK] {
        let store = store_with(Place::Topic, contents());
        let mut harness = open_with(Place::Topic, store, SIZE, false, false);
        let from = react(&mut harness, id);
        let mut flight = None;
        for _ in 0..6 {
            flight = flight.or_else(|| harness.state().widget.reaction_flight_path());
            harness.step();
        }
        let (start, end) = flight.expect("it flies");
        assert!(start.center().distance(from) < 2.0, "{id:?}: from the menu");
        // The button is under the text: own messages are on the right.
        let bubble = bubble(&harness, id);
        assert!(
            bubble.expand(4.0).contains_rect(end),
            "{id:?}: {end:?} in {bubble:?}"
        );
        assert!(end.center().y > bubble.center().y, "{id:?}");
    }
}

#[test]
fn a_reaction_taken_back_does_not_fly() {
    let store = store_with(Place::Topic, contents());
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    react(&mut harness, OWN);
    for _ in 0..60 {
        harness.step();
    }
    react(&mut harness, OWN);
    for _ in 0..6 {
        assert!(harness.state().widget.reaction_flight_path().is_none());
        harness.step();
    }
}
