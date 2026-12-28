//! Who has the keyboard while a chat is on screen (`HistoryWidget::setInnerFocus`,
//! `ChatWidget::doSetInnerFocus`, `ComposeControls::focus`, `HistoryWidget::keyPressEvent`).
//!
//! egui takes the focus from a widget when something else is pressed or when the widget is gone, and
//! gives it to nobody. So the field takes it whenever nobody has it: after a chat was opened, a
//! button pressed, a box or a panel closed. What is being typed elsewhere stays where it is.

use egui::{Context, Event, Id, ImeEvent, Key, LayerId, Order, Rect, Ui};

use super::compose::ComposeMode;
use super::*;

/// One press of an arrow key moves the messages this far (`QScrollBar::singleStep`).
const SCROLL_KEY_STEP: f32 = 20.0;
/// How long an input method takes to give up what it was writing, in seconds.
const INPUT_METHOD_ENDS: f64 = 1.0;
/// A window of the program lower than this is a strip, the title of the main window.
const WINDOW_MIN_HEIGHT: f32 = 60.0;

/// What [`HistoryWidget::settle_focus`] remembers from frame to frame.
#[derive(Debug, Default)]
pub(super) struct FieldFocus {
    /// The field that was on screen.
    field: Option<Id>,
    /// A chat or a place was opened since the last frame.
    opened: bool,
    /// Something was selected in the messages on the last frame.
    was_selected: bool,
    /// A window of the program over the chat that was pressed last: a call, for one.
    pressed_window: Option<LayerId>,
    /// Ctrl+O was pressed.
    attach: bool,
    /// Another field or button had the keyboard on the last frame.
    was_elsewhere: bool,
    /// What an input method had not finished when the field before was left, and when that was. It
    /// stays there.
    left_unfinished: Option<(String, f64)>,
}

impl HistoryWidget {
    /// Whether something is selected in the messages: Ctrl+C and Delete are for them.
    #[must_use]
    pub fn selects_messages(&self) -> bool {
        self.list().has_selection()
    }

    /// Whether a menu outside of the chat is open: it has the keys.
    pub const fn set_menu_elsewhere(&mut self, open: bool) {
        self.menu_elsewhere = open;
    }

    /// Whether the field has the keyboard, with no box or other list of suggestions over it.
    #[must_use]
    pub fn field_has_keys(&self, ctx: &Context) -> bool {
        let compose = &self.compose;
        let field = self.field_focus.field;
        !compose.covered
            && !compose.mention_autocomplete.is_visible()
            && !compose.is_quick_reply_popup_visible()
            && field.is_some()
            && ctx.memory(|m| m.focused()) == field
    }

    /// The field is left: what an input method has not finished is a part of its text now
    /// (`QInputMethod::commit`).
    pub(super) fn finish_writing(&mut self) {
        let unfinished = self.compose.rich_edit.finish_composition();
        if let Some(text) = unfinished {
            // The first field it can come to is drawn later.
            self.field_focus.left_unfinished = Some((text, f64::INFINITY));
        }
    }

    /// Some input methods still commit it, now to the field that has the keyboard after that.
    fn drop_left_commit(&mut self, ctx: &Context) {
        let Some((text, until)) = &mut self.field_focus.left_unfinished else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if until.is_infinite() {
            *until = now + INPUT_METHOD_ENDS;
        }
        let mut done = *until < now;
        ctx.input_mut(|i| {
            i.events.retain(|event| match event {
                Event::Ime(ImeEvent::Commit(commit)) if !done => {
                    done = true;
                    commit != text
                }
                Event::Text(_) | Event::Ime(ImeEvent::Preedit { .. }) => {
                    done = true;
                    true
                }
                _ => true,
            });
        });
        if done {
            self.field_focus.left_unfinished = None;
        }
    }

    /// Another chat or place is shown: its field takes the keyboard.
    pub(super) const fn field_opened(&mut self) {
        self.field_focus.opened = true;
    }

    /// Before the messages are drawn: the keys that are for them while `field` or nobody has the
    /// keyboard (`HistoryWidget::keyPressEvent`, `ComposeControls::scrollKeyEvents`).
    pub(super) fn take_chat_keys(&mut self, ui: &Ui, field: Id) {
        let ctx = ui.ctx();
        self.note_pressed_window(ctx, ui.layer_id());
        tg_ui::over::finds_focus_itself(ctx, field);
        self.compose.covered =
            self.box_over_field() || self.files_blocked || tg_ui::over::is_covered(ctx);
        let focused = ctx.memory(|m| m.focused());
        let in_field = focused == Some(field);
        let blocked = self.compose.covered || self.menu_is_open(ctx) || self.window_has_keys(ctx);
        let ours = !blocked && (focused.is_none() || in_field);
        let field_selection = self.compose.rich_edit.normalized_selection();
        let field_selects = in_field && field_selection.0 != field_selection.1;
        self.list_mut().has_keys = ours && !field_selects;
        self.field_focus.attach = false;
        // The search in the chat leaves the page keys to the messages, other fields do not.
        let in_search = self.search_open && focused == Some(compose_search::field_id());
        if blocked || !(ours || in_search) {
            return;
        }
        let empty = self.compose.text.is_empty() && !self.search_open;
        let edits = empty && matches!(self.compose.mode, ComposeMode::Normal);
        let page = self.list().page_height();
        let (by, attach) = ctx.input_mut(|i| {
            let mut plain = |key| i.consume_key(egui::Modifiers::NONE, key);
            let by = if plain(Key::PageUp) {
                -page
            } else if plain(Key::PageDown) {
                page
            } else if empty && !edits && plain(Key::ArrowUp) {
                -SCROLL_KEY_STEP
            } else if empty && !self.suggests() && plain(Key::ArrowDown) {
                SCROLL_KEY_STEP
            } else {
                0.0
            };
            let attach = ours && i.consume_key(egui::Modifiers::COMMAND, Key::O);
            (by, attach)
        });
        self.field_focus.attach = attach;
        if by != 0.0 {
            self.list_mut().scroll_by(by);
            ctx.request_repaint();
        }
    }

    /// Whether Delete or Backspace is for the selected messages (`HistoryInner::keyPressEvent`).
    pub(super) fn deletes_selected(&self, ctx: &Context) -> bool {
        self.list().has_keys
            && self.list().selected_count() > 0
            && ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, Key::Delete)
                    || i.consume_key(egui::Modifiers::NONE, Key::Backspace)
            })
    }

    /// The first step of Escape: what is selected in the messages is not any more. Boxes and menus
    /// over them come before. The search in the chat stays (`HistoryWidget::escape`).
    pub fn escape_selection(&mut self, ctx: &Context) -> bool {
        let first = self.list().has_keys && self.list().has_selection();
        if !first || self.box_over_field() || self.menu_is_open(ctx) {
            return false;
        }
        self.list_mut().clear_selection();
        true
    }

    /// Escape in the field of the chat ends an edit or a forward before it closes the suggestions
    /// (`HistoryWidget::escape`); places have it the other way round
    /// (`ComposeControls::handleCancelRequest`).
    pub fn escape_edit_or_forward(&mut self, ctx: &Context) -> bool {
        let begun = matches!(
            self.compose.mode,
            ComposeMode::Edit { .. } | ComposeMode::Forward { .. }
        );
        begun
            && self.open_place.is_none()
            && !self.search_open
            && !self.box_over_field()
            && !self.menu_is_open(ctx)
            && self.escape_in_place()
    }

    /// No message to edit: the key scrolls (`HistoryWidget::keyPressEvent`).
    pub(super) fn scroll_up_by_key(&mut self) {
        self.list_mut().scroll_by(-SCROLL_KEY_STEP);
    }

    /// Whether Ctrl+O asked for files, once.
    pub(super) const fn take_attach_key(&mut self) -> bool {
        std::mem::replace(&mut self.field_focus.attach, false)
    }

    /// Right before `field` is drawn, so that the keys of this very frame are written in it.
    /// `usable` is `false` when it is not there or takes no text now.
    pub(super) fn settle_focus(&mut self, ui: &Ui, field: Id, usable: bool) {
        let ctx = ui.ctx();
        self.drop_left_commit(ctx);
        let usable = usable && !self.compose.is_recording() && self.compose.link_dialog.is_none();
        let selected = self.list().has_selection();
        let was_selected = std::mem::replace(&mut self.field_focus.was_selected, selected);
        let before = std::mem::replace(&mut self.field_focus.field, usable.then_some(field));
        let focused = ctx.memory(|m| m.focused());
        let elsewhere = focused.is_some() && focused != Some(field) && focused != before;
        let was_elsewhere = std::mem::replace(&mut self.field_focus.was_elsewhere, elsewhere);
        // The place in which it was asked for has gone, or it waits for the end of a recording.
        let opened = std::mem::take(&mut self.field_focus.opened);
        self.compose.keys_elsewhere = elsewhere || was_elsewhere;
        if !usable {
            // What is typed is for the box of a link over it.
            if focused == Some(field) {
                ctx.memory_mut(|m| m.surrender_focus(field));
            }
            self.compose.focus_requested = false;
            return;
        }
        if self.compose.covered || !ctx.input(|i| i.focused) {
            self.field_focus.opened = opened;
            return;
        }
        let asked = std::mem::take(&mut self.compose.focus_requested);
        if focused == Some(field) {
            // A menu of the field shows what is selected in the field.
            let menu = !self.compose.format_menu.open
                && !self.compose.spellchecker.is_menu_open()
                && self.menu_is_open(ctx);
            if menu || (selected && !was_selected) {
                ctx.memory_mut(|m| m.surrender_focus(field));
            }
            return;
        }
        // The field of the chat that was here a frame ago has nobody any more.
        let free = focused.is_none() || focused == before;
        let busy = ctx.input(|i| i.pointer.any_down())
            || self.menu_is_open(ctx)
            || self.window_has_keys(ctx);
        let takes = if selected {
            // Ctrl+C and Delete are for the selection; what is typed is a message.
            if free && !busy {
                offer_input_method(ctx, self.last_compose_rect);
            }
            free && !busy && is_typed(ctx)
        } else {
            asked
                || (free && !busy)
                || (opened && ctx.input(|i| i.events.iter().any(is_opening_key)))
        };
        if takes {
            if opened || was_elsewhere {
                // The key that opened the chat, or ended the typing in another field, neither sends
                // nor breaks a line in this one.
                ctx.input_mut(|i| i.events.retain(|event| !is_opening_key(event)));
            }
            ctx.memory_mut(|m| m.request_focus(field));
        } else if let Some(old) = focused.filter(|_| focused == before) {
            ctx.memory_mut(|m| m.surrender_focus(old));
        }
    }

    /// The search in the chat is in the place of the field: it has the keyboard instead of it
    /// (`ComposeSearch::setInnerFocus`).
    pub(super) fn settle_search_focus(&mut self, ctx: &Context) {
        self.field_focus.field = None;
        self.field_focus.opened = false;
        self.compose.focus_requested = false;
        let selected = self.list().has_selection();
        self.field_focus.was_selected = selected;
        let free = !selected
            && !self.compose.covered
            && ctx.input(|i| i.focused && !i.pointer.any_down())
            && ctx.memory(|m| m.focused()).is_none()
            && !self.menu_is_open(ctx)
            && !self.window_has_keys(ctx);
        if free {
            self.compose_search.take_focus();
        }
    }

    /// Whether a list over the field takes the arrow keys.
    fn suggests(&self) -> bool {
        self.compose.mention_autocomplete.is_visible()
            || self.compose.is_quick_reply_popup_visible()
    }

    /// A menu has the keys until it is closed (`Ui::PopupMenu`).
    fn menu_is_open(&self, ctx: &Context) -> bool {
        let compose = &self.compose;
        egui::Popup::is_any_open(ctx)
            || tg_ui::over::has_keys(ctx)
            || self.menu_elsewhere
            || self.list().is_menu_open()
            || compose.send_menu_open
            || compose.send_as.open
            || compose.effects.open
            || compose.format_menu.open
            || compose.spellchecker.is_menu_open()
            || self.stash_menu_open
            || self.translate_bar.menu_open
    }

    /// Calls are windows of their own in Telegram Desktop: one that was pressed has the keys while
    /// it is there and nothing else was pressed.
    fn note_pressed_window(&mut self, ctx: &Context, own: LayerId) {
        let pressed = ctx.input(|i| {
            let any = i.pointer.any_pressed();
            any.then(|| i.pointer.interact_pos()).flatten()
        });
        if let Some(at) = pressed {
            self.field_focus.pressed_window = ctx.layer_id_at(at).filter(|layer| {
                let height = ctx.memory(|m| m.area_rect(layer.id).map(|rect| rect.height()));
                *layer != own
                    && layer.order == Order::Middle
                    && height.is_some_and(|height| height >= WINDOW_MIN_HEIGHT)
            });
        }
    }

    fn window_has_keys(&self, ctx: &Context) -> bool {
        self.field_focus
            .pressed_window
            .is_some_and(|layer| ctx.memory(|m| m.areas().is_visible(&layer)))
    }
}

/// Whether text comes in this frame, from the keys or from an input method.
fn is_typed(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|event| match event {
            Event::Text(text) | Event::Ime(ImeEvent::Commit(text)) => {
                text.chars().any(|c| !c.is_control())
            }
            Event::Ime(ImeEvent::Preedit { text, .. }) => !text.is_empty(),
            _ => false,
        })
    })
}

/// Whether `event` is a key that writes nothing: a chat can be opened with it.
fn is_opening_key(event: &Event) -> bool {
    let Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return false;
    };
    modifiers.ctrl
        || modifiers.command
        || modifiers.alt
        || matches!(
            key,
            Key::Enter | Key::Tab | Key::ArrowUp | Key::ArrowDown | Key::Escape
        )
}

/// Nobody has the keyboard, and what is typed is for the field: the input method has to be on for
/// the first letter already.
fn offer_input_method(ctx: &Context, field: Rect) {
    ctx.output_mut(|out| {
        out.ime.get_or_insert(egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect: field,
            cursor_rect: Rect::from_min_size(field.left_top(), egui::vec2(1.0, field.height())),
            should_interrupt_composition: false,
        });
    });
}
