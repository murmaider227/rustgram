//! What lies over a window, and who has the keys and Escape because of it
//! (`Window::LayerStackWidget`, `Ui::PopupMenu`, `MainWidget::eventFilter`).
//!
//! Every menu, box and page says that it is drawn, with [`Over::menu`], [`Over::page`] or
//! [`Over::strip`], and keeps what it gets while it draws itself:
//!
//! ```ignore
//! let over = Over::page(ctx, "tg_calendar_box");
//! // … draw it …
//! if over.back() || over.beside(backdrop.clicked()) {
//!     // One step: close it, or go one page back in it.
//! }
//! ```
//!
//! What was opened last is on top. The top one, and nothing else, sees the keys while it draws itself:
//! for all others they are not in the input of the frame. One press of Escape, of the Back button of a
//! mouse or of Alt+Left is one [`Over::back`], and only for the top one of the last frame. So a thing
//! opened by a key never gets that key, and two things never close at one press.
//!
//! Nobody else reads `Key::Escape`; `tests/no_own_escape.rs` looks after that.

use std::hash::Hash;

use egui::{Context, Event, Id, ImeEvent, Key, PointerButton, Ui, ViewportIdMap};

/// How a thing over the window treats what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Covers the window: a box, a page, a viewer. It has the keys, and the chat is not seen.
    Page,
    /// Has the keys, but the chat is seen.
    Menu,
    /// Takes only Escape: a question in a bar, a field of search.
    Strip,
    /// A window of its own in Telegram Desktop that is drawn inside of ours, a call: it has the keys
    /// while one of its fields has the keyboard, and is not a part of the order.
    Own,
}

#[derive(Debug, Clone, Copy)]
struct Shown {
    id: Id,
    kind: Kind,
    /// Rises with every thing that is opened.
    order: u64,
    /// Who had the keyboard when it was opened.
    focus: Option<Id>,
}

/// One window of the program.
#[derive(Debug, Default)]
struct Window {
    /// What was drawn on the last frame, the top one last.
    last: Vec<Shown>,
    /// What was drawn on this frame so far, in any order.
    now: Vec<Shown>,
    /// What draws itself right now, the inner one last.
    drawing: Vec<(Id, Kind)>,
    /// The keys of this frame while they are not in its input.
    held: Vec<Event>,
    /// Whether they are in `held` now.
    hidden: bool,
    /// One step back is asked for and nobody has taken it.
    back: bool,
    /// The step comes on the next frame.
    back_later: bool,
    /// A popup of egui itself was open when the frame began: Escape is for it.
    popup: bool,
    /// What was on top when a button of the mouse was pressed last.
    pressed_on: Option<Id>,
    /// An input method writes something.
    composing: bool,
    /// The field it writes in.
    composing_in: Option<Id>,
    /// Fields that find the keyboard by themselves.
    own_fields: Vec<Id>,
    /// The window of its own whose field had the keyboard when it was drawn last, and that field.
    own_window: Option<(Id, Id)>,
    orders: u64,
}

impl Window {
    fn top(&self) -> Option<Id> {
        self.last.last().map(|shown| shown.id)
    }

    /// The top one of those that take the keys.
    fn keys_of(&self) -> Option<Id> {
        let mut with_keys = self.last.iter().rev().filter(|s| s.kind != Kind::Strip);
        with_keys.next().map(|shown| shown.id)
    }

    fn own_window_has_focus(&self, ctx: &Context) -> bool {
        let focused = ctx.memory(|m| m.focused());
        focused.is_some() && self.own_window.map(|(_, field)| field) == focused
    }

    /// Puts the keys into the input for the one that has them, and takes them out for others.
    fn settle_keys(&mut self, ctx: &Context) {
        let mut inner = self.drawing.iter().rev();
        let who = inner.find(|(_, kind)| *kind != Kind::Strip).copied();
        // A panel that was opened over a box shares its keys.
        let shares =
            matches!(self.drawing.last(), Some((id, Kind::Strip)) if self.top() == Some(*id));
        let hide = match who {
            Some((id, Kind::Own)) => {
                let focused = ctx.memory(|m| m.focused());
                self.keys_of().is_some() && self.own_window != focused.map(|field| (id, field))
            }
            _ if self.keys_of().is_some() && self.own_window_has_focus(ctx) => true,
            _ => who.map(|(id, _)| id) != self.keys_of() && !shares,
        };
        if hide == self.hidden {
            return;
        }
        self.hidden = hide;
        ctx.input_mut(|i| {
            if hide {
                let (keys, rest) = std::mem::take(&mut i.events)
                    .into_iter()
                    .partition(is_for_one);
                (self.held, i.events) = (keys, rest);
            } else {
                i.events.append(&mut self.held);
            }
        });
    }

    fn take_back(&mut self, ctx: &Context) -> bool {
        if self.popup || !std::mem::take(&mut self.back) {
            return false;
        }
        self.held.retain(|event| !is_escape(event));
        ctx.input_mut(|i| i.events.retain(|event| !is_escape(event)));
        true
    }
}

/// All windows of the program.
#[derive(Debug, Default)]
struct Overs {
    windows: ViewportIdMap<Window>,
}

impl egui::Plugin for Overs {
    fn debug_name(&self) -> &'static str {
        "tg_over"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let window = self.windows.entry(ctx.viewport_id()).or_default();
        window.last = std::mem::take(&mut window.now);
        window.last.sort_by_key(|shown| shown.order);
        window.drawing.clear();
        window.held.clear();
        window.hidden = false;
        window.own_fields.clear();
        window.popup = egui::Popup::is_any_open(ctx);

        let was_composing = window.composing;
        let (mut escape, mut other) = (false, false);
        // On a Mac Option+Left goes one word back in a text.
        let in_text = cfg!(target_os = "macos") && ctx.memory(|m| m.focused()).is_some();
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                match event {
                    Event::Ime(ImeEvent::Preedit { text, .. }) => {
                        window.composing = !text.is_empty();
                    }
                    Event::Ime(ImeEvent::Commit(_)) => window.composing = false,
                    _ => {}
                }
                escape |= is_press_of_escape(event);
                let back = is_back(event) && !(in_text && matches!(event, Event::Key { .. }));
                other |= back;
                !back
            });
        });
        if ctx.input(|i| i.pointer.any_pressed()) {
            // A list of choices of egui itself that is open closes by this click, and nothing else.
            // A strip has nothing beside it.
            let mut with_backdrop = window.last.iter().rev().filter(|s| s.kind != Kind::Strip);
            window.pressed_on = with_backdrop
                .next()
                .map(|shown| shown.id)
                .filter(|_| !window.popup);
        }
        // The Escape that ends what an input method was writing is not ours, and neither is the one
        // that leaves the field of a call.
        let ours = !was_composing && window.own_window.is_none();
        window.back = (escape && ours) || other || std::mem::take(&mut window.back_later);
        if window.back && !escape && window.popup {
            // It knows Escape only.
            egui::Popup::close_all(ctx);
            window.back = false;
        }
        window.settle_keys(ctx);
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let id = ctx.viewport_id();
        let window = self.windows.entry(id).or_default();
        let has = |list: &[Shown], id| list.iter().any(|s| s.id == id);

        // A call that went away, or a field that lost the keyboard, says nothing about it itself.
        let focused = ctx.memory(|m| m.focused());
        if window.composing_in.is_some() && window.composing_in != focused {
            window.composing = false;
        }
        window.composing_in = focused.filter(|_| window.composing);
        window.own_window = window
            .own_window
            .filter(|(_, field)| Some(*field) == focused);

        // What was for a thing that is not there any more waits for the next one.
        let gone = window.top().is_some_and(|top| !has(&window.now, top));
        if gone && window.back {
            window.back_later = true;
        }
        if window.keys_of().is_some_and(|id| !has(&window.now, id)) && !window.held.is_empty() {
            let mut keys = std::mem::take(&mut window.held);
            keys.retain(|event| !is_escape(event));
            crate::key_order::give_back(ctx, keys);
        }

        // The keyboard goes back to where it was.
        let mut back_to = None;
        for shown in &window.last {
            if has(&window.now, shown.id) {
                continue;
            }
            let above = window.now.iter_mut().filter(|s| s.order > shown.order);
            match above.min_by_key(|s| s.order) {
                Some(above) => above.focus = shown.focus,
                None => back_to = back_to.or(shown.focus),
            }
        }
        if let Some(field) = back_to
            && !window.own_fields.contains(&field)
            && ctx.memory(|m| m.focused()).is_none()
            && ctx.read_response(field).is_some()
        {
            ctx.memory_mut(|m| m.request_focus(field));
        }

        // The next frame gives the keys to whoever has them now.
        let changed = window.last.len() != window.now.len()
            || window.now.iter().any(|s| !has(&window.last, s.id));
        if changed {
            ctx.request_repaint_of(id);
        }
    }
}

fn is_escape(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Escape,
            ..
        }
    )
}

/// A key that is held down is one press.
fn is_press_of_escape(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Escape,
            pressed: true,
            repeat: false,
            ..
        }
    )
}

/// The Back button of a mouse and Alt+Left.
fn is_back(event: &Event) -> bool {
    match event {
        Event::PointerButton {
            button: PointerButton::Extra1,
            pressed,
            ..
        } => *pressed,
        Event::Key {
            key: Key::ArrowLeft,
            pressed: true,
            modifiers,
            ..
        } => modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.command,
        _ => false,
    }
}

/// Whether `event` is only for the one that has the keys.
fn is_for_one(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { .. }
            | Event::Text(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
            | Event::Ime(_)
            | Event::MouseWheel { .. }
    )
}

fn with_window<R>(ctx: &Context, f: impl FnOnce(&mut Window) -> R) -> R {
    let overs = ctx.plugin_or_default::<Overs>();
    let id = ctx.viewport_id();
    let mut overs = overs.lock();
    f(overs.windows.entry(id).or_default())
}

/// Turns the order of what lies over the windows on for `ctx`; more calls do nothing.
pub fn install(ctx: &Context) {
    ctx.add_plugin(Overs::default());
}

/// Something that lies over the window, while it draws itself. See the top of this file.
#[must_use = "it has the keys as long as this lives"]
#[derive(Debug)]
pub struct Over {
    ctx: Context,
    id: Id,
    is_new: bool,
    /// The field with the keyboard was not drawn yet when a window of its own began.
    waits_for_field: Option<Id>,
}

impl Over {
    /// A box, a page or a viewer: the chat under it is not seen.
    pub fn page(ctx: &Context, id: impl Hash + std::fmt::Debug) -> Self {
        Self::new(ctx, Id::unique(id), Kind::Page)
    }

    /// A menu or a small list with keys of its own.
    pub fn menu(ctx: &Context, id: impl Hash + std::fmt::Debug) -> Self {
        Self::new(ctx, Id::unique(id), Kind::Menu)
    }

    /// Something in the window that Escape ends, while the keys are for the window.
    pub fn strip(ctx: &Context, id: impl Hash + std::fmt::Debug) -> Self {
        Self::new(ctx, Id::unique(id), Kind::Strip)
    }

    /// A call or a notification with a field: a window of its own in Telegram Desktop. What lies
    /// over ours does not take the keys from its fields.
    pub fn own_window(ctx: &Context, id: impl Hash + std::fmt::Debug) -> Self {
        let id = Id::unique(id).with("tg_over");
        with_window(ctx, |window| {
            window.drawing.push((id, Kind::Own));
            window.settle_keys(ctx);
        });
        let focused = ctx.memory(|m| m.focused());
        Self {
            ctx: ctx.clone(),
            id,
            is_new: false,
            waits_for_field: focused.filter(|field| !is_drawn(ctx, *field)),
        }
    }

    fn new(ctx: &Context, id: Id, kind: Kind) -> Self {
        let id = id.with("tg_over");
        let focused = ctx.memory(|m| m.focused());
        // A field that was not drawn yet is one of this very thing.
        let focus = focused.filter(|field| ctx.read_response(*field).is_some());
        let is_new = with_window(ctx, |window| {
            let known = window.now.iter().chain(&window.last).find(|s| s.id == id);
            let known = known.copied();
            let shown = known.unwrap_or_else(|| {
                window.orders += 1;
                Shown {
                    id,
                    kind,
                    order: window.orders,
                    focus,
                }
            });
            if !window.now.iter().any(|s| s.id == id) {
                window.now.push(shown);
            }
            window.drawing.push((id, kind));
            window.settle_keys(ctx);
            known.is_none()
        });
        if is_new
            && kind == Kind::Page
            && let Some(field) = focus
        {
            ctx.memory_mut(|m| m.surrender_focus(field));
        }
        Self {
            ctx: ctx.clone(),
            id,
            is_new,
            waits_for_field: None,
        }
    }

    /// Whether one step back is for this one: Escape, the Back button of the mouse, Alt+Left, the
    /// "Close" command. Once for one press.
    #[must_use]
    pub fn back(&self) -> bool {
        with_window(&self.ctx, |window| {
            window.top() == Some(self.id) && window.take_back(&self.ctx)
        })
    }

    /// Whether a click beside it is for this one: `clicked` is that of its backdrop. A click that
    /// closed a menu over it does nothing else.
    #[must_use]
    pub fn beside(&self, clicked: bool) -> bool {
        clicked && with_window(&self.ctx, |window| window.pressed_on == Some(self.id))
    }

    /// Whether a click went past this menu, which is at `rect`: it closes then, or nobody else would
    /// get the keys again. The click that opened it does not count.
    #[must_use]
    pub fn clicked_elsewhere(&self, rect: egui::Rect) -> bool {
        !self.is_new
            && self.ctx.input(|i| {
                let at = i.pointer.interact_pos();
                i.pointer.any_click() && at.is_some_and(|at| !rect.contains(at))
            })
    }

    /// Whether nothing lies over this one.
    #[must_use]
    pub fn is_top(&self) -> bool {
        with_window(&self.ctx, |window| window.top() == Some(self.id))
    }

    /// Whether this is its first frame.
    #[must_use]
    pub const fn is_new(&self) -> bool {
        self.is_new
    }
}

/// Whether `widget` was drawn on this frame already.
fn is_drawn(ctx: &Context, widget: Id) -> bool {
    ctx.viewport(|v| v.this_pass.widgets.get(widget).is_some())
}

impl Drop for Over {
    fn drop(&mut self) {
        let field = self.waits_for_field.filter(|f| is_drawn(&self.ctx, *f));
        with_window(&self.ctx, |window| {
            let own = window.drawing.contains(&(self.id, Kind::Own));
            if let Some(field) = field {
                window.own_window = Some((self.id, field));
            } else if own && window.own_window.is_some_and(|(id, _)| id == self.id) {
                window.own_window = None;
            }
            if let Some(at) = window.drawing.iter().rposition(|(id, _)| *id == self.id) {
                window.drawing.remove(at);
            }
            window.settle_keys(&self.ctx);
        });
    }
}

/// Whether one step back is for the window itself: nothing lies over it. Once for one press.
#[must_use]
pub fn window_back(ctx: &Context) -> bool {
    with_window(ctx, |window| {
        window.last.is_empty() && window.take_back(ctx)
    })
}

/// Whether one step back is for what draws itself right now, a part of it asks. Once for one press.
#[must_use]
pub fn back_here(ctx: &Context) -> bool {
    with_window(ctx, |window| {
        let here = window.drawing.last().map(|(id, _)| *id);
        window.top() == here && window.take_back(ctx)
    })
}

/// Asks the top thing over the window to go one step back, as Escape does. `false` when there is
/// none, or when it was asked already.
pub fn ask_back(ctx: &Context) -> bool {
    let popup = with_window(ctx, |window| {
        let any = !window.last.is_empty() || window.popup;
        if any && !window.popup {
            window.back = true;
        }
        any.then_some(window.popup)
    });
    if popup == Some(true) {
        egui::Popup::close_all(ctx);
    }
    popup.is_some()
}

/// Whether something covers the window: what is under it is not seen.
#[must_use]
pub fn is_covered(ctx: &Context) -> bool {
    with_window(ctx, |window| {
        window.last.iter().any(|shown| shown.kind == Kind::Page)
    })
}

/// Whether another page than `page` covers the window: [`is_covered`] for what belongs to `page`.
#[must_use]
pub fn is_covered_besides(ctx: &Context, page: impl Hash + std::fmt::Debug) -> bool {
    let page = Id::unique(page).with("tg_over");
    with_window(ctx, |window| {
        let mut shown = window.last.iter();
        shown.any(|shown| shown.kind == Kind::Page && shown.id != page)
    })
}

/// Whether something else than the window has the keys.
#[must_use]
pub fn has_keys(ctx: &Context) -> bool {
    with_window(ctx, |window| window.popup || window.keys_of().is_some())
}

/// `field` takes the keyboard by itself when nothing lies over it.
pub fn finds_focus_itself(ctx: &Context, field: Id) {
    with_window(ctx, |window| window.own_fields.push(field));
}

/// The keys of this frame, whoever they are for: for the commands that work everywhere, as "Quit".
#[must_use]
pub fn all_keys(ctx: &Context) -> Vec<Event> {
    let mut keys = with_window(ctx, |window| window.held.clone());
    keys.extend(ctx.input(|i| {
        i.events
            .iter()
            .filter(|e| is_for_one(e))
            .cloned()
            .collect::<Vec<_>>()
    }));
    keys
}

#[cfg(test)]
mod tests;
