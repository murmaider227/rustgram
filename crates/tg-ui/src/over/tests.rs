use egui::{Modifiers, Pos2, RawInput, Rect, TextEdit, ViewportId, vec2};

use super::*;

/// A window with a field, and a stack of things over it that close at a step back.
#[derive(Default)]
struct Look {
    ctx: Context,
    stack: Vec<(&'static str, Kind)>,
    /// Steps back that came to the window itself.
    window: usize,
    /// Who saw which text.
    typed: Vec<(&'static str, String)>,
    /// Does not close: it pays.
    busy: bool,
    /// Opened with Enter in the window.
    opens: Vec<(&'static str, Kind)>,
}

fn key(key: Key) -> Vec<Event> {
    [true, false].map(|pressed| press(key, pressed)).to_vec()
}

fn press(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn text(text: &str) -> Event {
    Event::Text(text.to_owned())
}

fn field() -> Id {
    Id::unique("field")
}

impl Look {
    fn new(stack: &[(&'static str, Kind)]) -> Self {
        let mut look = Self {
            stack: stack.to_vec(),
            ..Self::default()
        };
        crate::key_order::install(&look.ctx);
        look.frame(Vec::new());
        look.frame(Vec::new());
        look
    }

    fn frame(&mut self, events: Vec<Event>) {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            ..RawInput::default()
        };
        let ctx = self.ctx.clone();
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            if window_back(&ctx) {
                self.window += 1;
            }
            self.see("window", &ctx);
            if ctx.input(|i| i.key_pressed(Key::Enter)) {
                self.stack.append(&mut self.opens);
            }
            ui.put(
                Rect::from_min_size(Pos2::ZERO, vec2(100.0, 20.0)),
                TextEdit::singleline(&mut String::new()).id(field()),
            );
            // What is on top is drawn last, but the order does not count.
            let mut closed = Vec::new();
            for (name, kind) in self.stack.clone() {
                let over = Over::new(&ctx, Id::unique(name), kind);
                self.see(name, &ctx);
                if over.back() && !self.busy {
                    closed.push(name);
                }
            }
            assert!(closed.len() <= 1, "one press, one step: {closed:?}");
            self.stack.retain(|(name, _)| !closed.contains(name));
        });
        out.textures_delta.clear();
    }

    fn see(&mut self, who: &'static str, ctx: &Context) {
        ctx.input(|i| {
            for event in &i.events {
                if let Event::Text(text) = event {
                    self.typed.push((who, text.clone()));
                }
            }
        });
    }

    fn escape(&mut self) {
        self.frame(key(Key::Escape));
        self.frame(Vec::new());
        self.frame(Vec::new());
    }

    fn names(&self) -> Vec<&'static str> {
        self.stack.iter().map(|(name, _)| *name).collect()
    }
}

#[test]
fn one_press_one_step() {
    let mut look = Look::new(&[
        ("page", Kind::Page),
        ("box", Kind::Page),
        ("menu", Kind::Menu),
        ("strip", Kind::Strip),
    ]);
    for left in [
        vec!["page", "box", "menu"],
        vec!["page", "box"],
        vec!["page"],
        vec![],
    ] {
        look.escape();
        assert_eq!((look.names(), look.window), (left, 0));
    }
    look.escape();
    assert_eq!(look.window, 1);
}

#[test]
fn what_was_opened_last_is_on_top_wherever_it_is_drawn() {
    let mut look = Look::new(&[("old", Kind::Page)]);
    look.stack.insert(0, ("new", Kind::Page));
    look.frame(Vec::new());
    look.escape();
    assert_eq!(look.names(), ["old"]);
}

#[test]
fn back_button_and_alt_left_and_the_command_are_a_step_too() {
    let mut look = Look::new(&[("a", Kind::Page), ("b", Kind::Page), ("c", Kind::Page)]);
    let button = |pressed| Event::PointerButton {
        pos: Pos2::new(5.0, 5.0),
        button: PointerButton::Extra1,
        pressed,
        modifiers: Modifiers::NONE,
    };
    look.frame(vec![button(true), button(false)]);
    look.frame(Vec::new());
    look.frame(Vec::new());
    assert_eq!(look.names(), ["a", "b"]);
    look.frame(vec![Event::Key {
        key: Key::ArrowLeft,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::ALT,
    }]);
    look.frame(Vec::new());
    look.frame(Vec::new());
    assert_eq!(look.names(), ["a"]);
    assert!(with_window(&look.ctx, |w| w.top().is_some()));
}

#[test]
fn quick_presses_are_all_counted() {
    let mut look = Look::new(&[("a", Kind::Page), ("b", Kind::Page), ("c", Kind::Page)]);
    look.frame([key(Key::Escape), key(Key::Escape), key(Key::Escape)].concat());
    for _ in 0..12 {
        look.frame(Vec::new());
    }
    assert_eq!((look.names(), look.window), (vec![], 0));
}

#[test]
fn a_key_that_is_held_down_is_one_press() {
    let mut look = Look::new(&[("a", Kind::Page), ("b", Kind::Page)]);
    for _ in 0..6 {
        look.frame(vec![press(Key::Escape, true)]);
    }
    assert_eq!(look.names(), ["a"]);
}

#[test]
fn only_the_top_one_sees_what_is_typed() {
    let mut look = Look::new(&[("page", Kind::Page)]);
    look.frame(vec![text("a")]);
    assert_eq!(look.typed, [("page", "a".to_owned())]);
    look.typed.clear();
    // A panel over the box: both have fields.
    look.stack.push(("strip", Kind::Strip));
    look.frame(Vec::new());
    look.frame(vec![text("p")]);
    let both = ["page", "strip"].map(|who| (who, "p".to_owned()));
    assert_eq!(look.typed, both);
    look.typed.clear();
    look.stack.push(("menu", Kind::Menu));
    look.frame(Vec::new());
    look.frame(vec![text("b")]);
    assert_eq!(look.typed, [("menu", "b".to_owned())]);
    look.typed.clear();
    look.stack.clear();
    // Nobody is there for it on this frame: it waits.
    look.frame(vec![text("c")]);
    look.frame(Vec::new());
    assert_eq!(look.typed, [("window", "c".to_owned())]);
}

#[test]
fn a_busy_page_stays_and_nothing_else_closes() {
    let mut look = Look::new(&[("chat box", Kind::Page), ("paying", Kind::Page)]);
    look.busy = true;
    look.escape();
    look.busy = false;
    look.frame(Vec::new());
    assert_eq!((look.stack.len(), look.window), (2, 0));
}

#[test]
fn the_key_that_opens_two_things_closes_neither() {
    let mut look = Look::new(&[]);
    look.opens = vec![("a", Kind::Page), ("b", Kind::Page)];
    look.frame([key(Key::Enter), key(Key::Escape)].concat());
    assert_eq!((look.names(), look.window), (vec!["a", "b"], 0));
    look.frame(Vec::new());
    assert_eq!((look.names(), look.window), (vec!["a"], 0));
    look.escape();
    assert_eq!((look.names(), look.window), (vec![], 0));
}

#[test]
fn escape_of_an_input_method_is_not_a_step() {
    let mut look = Look::new(&[("page", Kind::Page)]);
    let preedit = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.to_owned(),
            active_range_chars: None,
        })
    };
    look.frame(vec![preedit("ni")]);
    look.frame([key(Key::Escape), vec![preedit("")]].concat());
    look.frame(Vec::new());
    look.frame(Vec::new());
    assert_eq!(look.names(), ["page"]);
    look.escape();
    assert!(look.names().is_empty());
}

#[test]
fn the_keyboard_comes_back() {
    let mut look = Look::new(&[]);
    look.ctx.memory_mut(|m| m.request_focus(field()));
    look.frame(Vec::new());
    look.stack.push(("page", Kind::Page));
    look.frame(Vec::new());
    look.frame(Vec::new());
    let focused = |look: &Look| look.ctx.memory(|m| m.focused());
    assert_eq!(focused(&look), None, "the page has it");
    // One page goes, another one comes.
    look.stack = vec![("other", Kind::Page)];
    look.frame(Vec::new());
    look.frame(Vec::new());
    assert_eq!(focused(&look), None);
    look.escape();
    assert_eq!(focused(&look), Some(field()));
}

#[test]
fn a_call_keeps_the_keys_of_its_field() {
    let look = Look::new(&[]);
    let ctx = look.ctx;
    let in_call = Id::unique("in the call");
    let mut said = String::new();
    let mut seen = Vec::new();
    for (focus, typed) in [(None, "a"), (Some(in_call), ""), (None, "b")] {
        let input = RawInput {
            events: vec![text(typed)],
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            {
                let _over = Over::own_window(&ctx, "call");
                ui.add(TextEdit::singleline(&mut said).id(in_call));
            }
            if let Some(field) = focus {
                ctx.memory_mut(|m| m.request_focus(field));
            }
            let _over = Over::page(&ctx, "page");
            seen.push(ui.input(|i| i.events.contains(&text("b"))));
        });
        out.textures_delta.clear();
        // The frame that draws the field with the keyboard.
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            {
                let _over = Over::own_window(&ctx, "call");
                ui.add(TextEdit::singleline(&mut said).id(in_call));
            }
            let _over = Over::page(&ctx, "page");
        });
        out.textures_delta.clear();
    }
    assert_eq!(said, "b");
    assert_eq!(seen, [false, false, false], "the page does not get it");
}

#[test]
fn every_window_has_its_own() {
    let look = Look::new(&[("page", Kind::Page)]);
    assert!(is_covered(&look.ctx));
    let other = ViewportId::from_hash_of("chat");
    let empty = Window::default();
    look.ctx
        .plugin::<Overs>()
        .lock()
        .windows
        .insert(other, empty);
    let overs = look.ctx.plugin::<Overs>();
    let overs = overs.lock();
    assert!(overs.windows[&other].last.is_empty());
    assert_eq!(overs.windows[&ViewportId::ROOT].last.len(), 1);
}

#[test]
fn a_command_finds_its_keys_under_a_page() {
    let look = Look::new(&[("page", Kind::Page)]);
    let input = RawInput {
        events: key(Key::Q),
        ..RawInput::default()
    };
    let mut out = look.ctx.run_ui(input, |ui| {
        assert!(!ui.input(|i| i.key_pressed(Key::Q)));
        assert_eq!(all_keys(ui.ctx()).len(), 2);
    });
    out.textures_delta.clear();
}

#[test]
fn escape_works_again_when_a_call_goes_with_its_field() {
    let mut look = Look::new(&[("page", Kind::Page)]);
    let ctx = look.ctx.clone();
    let in_call = Id::unique("in the call");
    for _ in 0..2 {
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            {
                let _over = Over::own_window(&ctx, "call");
                ui.add(TextEdit::singleline(&mut String::new()).id(in_call));
                ctx.memory_mut(|m| m.request_focus(in_call));
            }
            let _over = Over::page(&ctx, "page");
        });
        out.textures_delta.clear();
    }
    // The account was logged out: nothing draws calls any more.
    look.frame(Vec::new());
    look.frame(Vec::new());
    look.escape();
    assert!(look.names().is_empty());
}

#[test]
fn a_composition_that_nobody_ended_does_not_keep_escape() {
    let mut look = Look::new(&[]);
    look.ctx.memory_mut(|m| m.request_focus(field()));
    look.frame(vec![Event::Ime(ImeEvent::Preedit {
        text: "ni".to_owned(),
        active_range_chars: None,
    })]);
    // The keyboard goes away from the field: the input method is switched off and says nothing.
    look.ctx.memory_mut(|m| m.surrender_focus(field()));
    look.stack.push(("page", Kind::Page));
    look.frame(Vec::new());
    look.frame(Vec::new());
    look.escape();
    assert!(look.names().is_empty());
}

#[test]
fn a_click_that_closes_a_list_of_choices_leaves_the_box() {
    let ctx = Context::default();
    crate::key_order::install(&ctx);
    let list = Id::unique("list");
    let mut closed = 0;
    let mut frame = |events: Vec<Event>, opens: bool| {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            let over = Over::page(&ctx, "box");
            let backdrop = ui.allocate_response(vec2(400.0, 300.0), egui::Sense::click());
            if opens {
                egui::Popup::open_id(&ctx, list);
            }
            egui::Popup::new(list, ctx.clone(), Pos2::new(5.0, 5.0), ui.layer_id())
                .open_memory(None)
                .show(|ui| ui.label("one"));
            closed += usize::from(over.beside(backdrop.clicked()));
        });
        out.textures_delta.clear();
        (closed, egui::Popup::is_id_open(&ctx, list))
    };
    let click = |pressed| Event::PointerButton {
        pos: Pos2::new(300.0, 200.0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let moved = || Event::PointerMoved(Pos2::new(300.0, 200.0));
    frame(vec![], false);
    frame(vec![moved()], true);
    assert_eq!(frame(vec![moved()], false), (0, true));
    frame(vec![click(true)], false);
    frame(vec![click(false)], false);
    assert_eq!(frame(vec![], false), (0, false), "only the list closes");
    frame(vec![click(true)], false);
    frame(vec![click(false)], false);
    assert_eq!(frame(vec![], false).0, 1, "and then the box");
}

/// A search inside a page is newer than the page, and has nothing beside it.
#[test]
fn a_click_beside_a_page_with_a_search_in_it_closes_the_page() {
    let ctx = Context::default();
    crate::key_order::install(&ctx);
    let mut closed = false;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let over = Over::page(ui.ctx(), "page");
            let backdrop = ui.allocate_response(vec2(400.0, 300.0), egui::Sense::click());
            let _search = Over::strip(ui.ctx(), "search");
            closed |= over.beside(backdrop.clicked());
        });
        out.textures_delta.clear();
    };
    let at = Pos2::new(300.0, 200.0);
    let click = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for events in [
        vec![],
        vec![Event::PointerMoved(at)],
        vec![click(true)],
        vec![click(false)],
    ] {
        frame(events);
    }
    assert!(closed);
}
