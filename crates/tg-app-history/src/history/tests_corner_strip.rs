//! The quick reaction at a bubble unfolds into the others.

use egui::{Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use crate::history::inner::InnerEvent;
use crate::history::tests_w4_text_snap::{InnerState, group_peer, inner_harness, message};
use tg_app_core::stand_in::types::MsgId;

type View = Harness<'static, InnerState>;

fn view() -> View {
    let text = "The plan for the week, one line after the other.";
    let list = (1..=9).map(|id| message(group_peer(), id, 1002, "Ivo Marten", text));
    let mut view = inner_harness(list.collect(), Vec2::new(620.0, 700.0));
    view.run_steps(4);
    view
}

fn point(view: &mut View, at: Pos2, steps: usize) {
    view.input_mut().events.push(egui::Event::PointerMoved(at));
    view.run_steps(steps);
}

fn click(view: &mut View, at: Pos2) {
    for pressed in [true, false] {
        view.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        view.run_steps(1);
    }
}

fn button(view: &View, id: i32) -> egui::Rect {
    view.get_by_label(&format!("Quick React (message {id})"))
        .rect()
}

/// Points at the button of message 7 and waits until the strip is open.
fn open(view: &mut View) -> egui::Rect {
    let bubble = view.state().inner.last_painted_bubble_rect(MsgId(7));
    let bubble = bubble.expect("painted");
    // The buttons come after 300 ms over the bubble.
    point(view, bubble.center(), 60);
    let closed = button(view, 7);
    assert!(closed.height() < 33.0, "one reaction: {closed:?}");
    point(view, closed.center(), 60);
    button(view, 7)
}

fn picked(view: &View) -> Vec<String> {
    let events = view.state().events.iter();
    events
        .filter_map(|event| match event {
            InnerEvent::ToggleReaction { msg_id, emoji } if *msg_id == MsgId(7) => {
                Some(emoji.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_button_unfolds_upwards_and_another_reaction_can_be_taken() {
    let mut view = view();
    let strip = open(&mut view);
    // 32 for the first and `reactionCornerAddedHeightMax` for the others.
    assert_eq!(strip.size(), Vec2::new(36.0, 132.0));
    // The second one from below.
    let second = Pos2::new(strip.center().x, strip.bottom() - 2.0 - 32.0 - 10.0);
    point(&mut view, second, 2);
    click(&mut view, second);
    let taken = picked(&view);
    assert_eq!(taken.len(), 1);

    let mut other = self::view();
    let strip = open(&mut other);
    let first = Pos2::new(strip.center().x, strip.bottom() - 12.0);
    point(&mut other, first, 2);
    click(&mut other, first);
    assert_eq!(picked(&other).len(), 1);
    assert_ne!(picked(&other), taken);
}

#[test]
fn the_strip_folds_when_the_pointer_leaves_it() {
    let mut view = view();
    let strip = open(&mut view);
    point(&mut view, strip.left_center() - Vec2::new(200.0, 0.0), 60);
    let gone = view.query_by_label("Quick React (message 7)");
    assert!(gone.is_none_or(|node| node.rect().height() < 33.0));
}
