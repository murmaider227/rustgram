//! "Select chats": the marks on the userpics, the bar over the search and its menu.
//!
//! Port of `Telegram/SourceFiles/dialogs/dialogs_selection.cpp`, with `Ui::ActionBar`
//! (`ui/controls/action_bar.cpp`) and `Declarative::Slide` (`ui/controls/declarative_view.cpp`).

use std::collections::{HashMap, HashSet};

use egui::{Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Sense, Ui, Vec2, WidgetInfo};
use tg_lang::tr;
use tg_ui::anim::ease_out_circ;
use tg_ui::effects::ripple::{RippleMask, update_and_paint_ripple};
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::PopupMenuStyle;
use tg_ui::style::RippleAnimationStyle;
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::Colors;
use tg_ui::widgets::checkbox::paint_round_check;

use crate::dialogs::backend::{
    DialogItem, DialogListQuery, DialogPeerKind, DialogsBackend, SpecialRowKind,
};
use crate::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use crate::dialogs::layout::DialogColors;
use tg_app_core::dialogs::removal::{ArchivedChats, ChatToRemove, ChatsRemoval};
use tg_app_core::stand_in::types::{FilterId, PeerId, PeerKind};
use tg_app_core::user_error::LimitBoxKind;

/// `ActionCount`.
const MAX_ACTIONS: usize = 4;
/// `PeerData::isNotificationsUser`.
const SERVICE_USER: u64 = 777_000;

const READ: &str = "read";
const MUTE: &str = "mute";
const ARCHIVE: &str = "archive";
const PIN: &str = "pin";
const CLEAR: &str = "clear";
const BLOCK: &str = "block";
const DELETE: &str = "delete";
const CANCEL: &str = "cancel";
const FOLDER: &str = "folder:";
/// "Create new folder" of the menu with the folders.
pub(super) const CREATE_FOLDER: &str = "folder_create";

/// What is asked about before it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionOperation {
    /// "Clear history".
    Clear,
    /// "Block selected users".
    Block,
    /// "Delete Selected".
    Delete,
}

/// The question about several chats (`Selection::confirm`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionQuestion {
    /// What is done with "yes".
    pub operation: SelectionOperation,
    /// The chats it is done with.
    pub chats: Vec<PeerId>,
    /// The question.
    pub text: String,
    /// "Delete for everyone where possible" with its state; `None`: it is not offered.
    pub revoke: Option<bool>,
    /// "Stop and block selected bots" with its state.
    pub stop_bots: Option<bool>,
}

/// What the bar or its menu leads to outside of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionEvent {
    /// Something was done.
    Toast(String),
    /// Chats went into the archive.
    Archived(ArchivedChats),
    /// "Clear history" or "Delete" for one chat: the box of that chat.
    ConfirmDelete {
        /// The chat.
        peer_id: PeerId,
        /// Only its history.
        just_clear: bool,
    },
    /// "Block user" for one chat: the box of that user.
    Block(PeerId),
    /// The question about several chats.
    Ask(SelectionQuestion),
    /// They cannot be pinned: the box that says why.
    Refused(LimitBoxKind),
    /// "Create new folder" with these chats.
    CreateFolder(Vec<PeerId>),
}

/// `AddCreateFilterAction`, when one more folder fits.
pub(super) fn create_folder_row(backend: &dyn DialogsBackend) -> Option<EntryMenuRow> {
    let icon = Some(st::menu_icon_show_in_folder);
    let row = || EntryMenuRow::action(CREATE_FOLDER, tr::lng_filters_create(), icon);
    backend.can_create_folder().then(row)
}

/// A button of the bar.
#[derive(Debug, Clone)]
struct BarAction {
    id: &'static str,
    label: String,
    icon: Icon,
}

#[derive(Debug, Clone)]
struct Drag {
    from: PeerId,
    till: PeerId,
    /// The selection before it.
    before: HashSet<PeerId>,
}

/// The chosen chats of the list (`Dialogs::Selection`).
#[derive(Debug, Default)]
pub struct ChatSelection {
    chosen: HashSet<PeerId>,
    /// Where a range begins that ends with a click with Shift.
    anchor: Option<PeerId>,
    drag: Option<Drag>,
    /// When the mark of a chat began to change.
    changing: HashMap<PeerId, f64>,
    /// When the bar began to open or close.
    bar_changed: Option<f64>,
    bar_open: bool,
    /// The number the bar shows while it closes.
    last_count: usize,
    menu: EntryMenu,
    /// The rows of the list and how many of them are pinned, from the last frame.
    order: Vec<PeerId>,
    pinned: usize,
}

/// Whether the chat can be selected (`Selection::CanSelect`): never the promoted one.
#[must_use]
pub fn can_select(backend: &dyn DialogsBackend, peer_id: PeerId) -> bool {
    backend
        .promo_data()
        .is_none_or(|promo| promo.promo_peer != Some(peer_id))
}

impl ChatSelection {
    /// Whether chats are chosen: a click chooses one more and opens nothing.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.chosen.is_empty()
    }

    /// How many are chosen.
    #[must_use]
    pub fn count(&self) -> usize {
        self.chosen.len()
    }

    /// Whether `peer_id` is chosen.
    #[must_use]
    pub fn contains(&self, peer_id: PeerId) -> bool {
        self.chosen.contains(&peer_id)
    }

    /// Chooses the chat or takes it back; with `range` all from the last chosen one to it.
    pub fn toggle(&mut self, peer_id: PeerId, range: bool, now: f64) {
        let place = |peer| self.order.iter().position(|&row| row == peer);
        let start = self.anchor.filter(|&anchor| range && anchor != peer_id);
        if let Some((from, till)) = start.and_then(|start| Some((place(start)?, place(peer_id)?))) {
            for &row in &self.order[from.min(till)..=from.max(till)] {
                if self.chosen.insert(row) {
                    self.changing.insert(row, now);
                }
            }
        } else {
            let is_new = self.chosen.insert(peer_id);
            if !is_new {
                self.chosen.remove(&peer_id);
            }
            self.anchor = is_new.then_some(peer_id);
            self.changing.insert(peer_id, now);
        }
    }

    /// `updateDrag`: the pointer was pressed on `from` and is over `till`: all between them become
    /// what `from` is not.
    pub fn drag_to(&mut self, from: PeerId, till: PeerId, now: f64) {
        if self.drag.is_none() && from == till {
            return;
        }
        let drag = self.drag.get_or_insert_with(|| Drag {
            from,
            till: from,
            before: self.chosen.clone(),
        });
        if drag.till == till && self.chosen != drag.before {
            return;
        }
        drag.till = till;
        let place = |peer| self.order.iter().position(|&row| row == peer);
        let (Some(first), Some(last)) = (place(drag.from), place(till)) else {
            return;
        };
        let choose = !drag.before.contains(&drag.from);
        let mut chosen = drag.before.clone();
        for row in &self.order[first.min(last)..=first.max(last)] {
            if choose {
                chosen.insert(*row);
            } else {
                chosen.remove(row);
            }
        }
        for &changed in chosen.symmetric_difference(&self.chosen) {
            self.changing.insert(changed, now);
        }
        self.anchor = choose.then_some(drag.from);
        self.chosen = chosen;
    }

    /// Whether the pointer chooses rows now.
    #[must_use]
    pub const fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The row the pointer was pressed on, while it chooses rows.
    #[must_use]
    pub fn drag_from(&self) -> Option<PeerId> {
        self.drag.as_ref().map(|drag| drag.from)
    }

    /// The pointer was released.
    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Chooses nothing any more.
    pub fn clear(&mut self, now: f64) {
        for peer in std::mem::take(&mut self.chosen) {
            self.changing.insert(peer, now);
        }
        self.anchor = None;
        self.drag = None;
        self.menu.close();
    }

    /// [`Self::clear`] without an animation: another list is shown.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes the loaded rows of the list. Chats that are not in it any more are not chosen;
    /// `is_there` tells it of those that are not loaded.
    pub(super) fn sync(
        &mut self,
        rows: &[DialogItem],
        pinned: usize,
        is_there: impl Fn(PeerId) -> bool,
    ) {
        if !self.is_active() {
            return;
        }
        self.pinned = pinned;
        self.order.clear();
        self.order.extend(rows.iter().map(|row| row.peer_id));
        let order = &self.order;
        self.chosen
            .retain(|&peer| order.contains(&peer) || is_there(peer));
    }

    /// Takes the rows before the first chat is chosen.
    pub(super) fn begin(&mut self, rows: impl Iterator<Item = PeerId>, pinned: usize) {
        self.order = rows.collect();
        self.pinned = pinned;
    }

    /// Paints the mark over the userpic (`Selection::paint`).
    pub(super) fn paint_mark(
        &mut self,
        ui: &Ui,
        photo: Rect,
        peer_id: PeerId,
        colors: &DialogColors<'_>,
    ) {
        let style = &st::default_peer_list_check;
        let now = ui.input(|i| i.time);
        let is_chosen = self.contains(peer_id);
        let duration = f64::from(style.duration) / 1000.0;
        let progress = match self.changing.get(&peer_id) {
            Some(since) if now - since < duration => {
                ui.ctx().request_repaint();
                (now - since) / duration
            }
            Some(_) => {
                self.changing.remove(&peer_id);
                1.0
            }
            None => 1.0,
        };
        let progress = if is_chosen { progress } else { 1.0 - progress };
        if progress <= 0.0 {
            return;
        }
        // `CheckRect`: the corner of the userpic, moved by the line around the mark.
        let side = style.size.scaled() as f32;
        let place = Rect::from_min_size(
            photo.right_bottom() - Vec2::splat(side - style.width.scaled() as f32),
            Vec2::splat(side),
        );
        paint_round_check(ui.painter(), place, style, progress as f32, colors);
    }

    fn items(&self, backend: &dyn DialogsBackend) -> Vec<DialogItem> {
        let beyond = self.chosen.iter().filter(|peer| !self.order.contains(peer));
        let rows = self.order.iter().filter(|peer| self.contains(**peer));
        rows.chain(beyond)
            .filter_map(|&peer| backend.dialog_by_peer(peer))
            .collect()
    }

    fn is_pinned_here(&self, peer: PeerId) -> bool {
        self.order.iter().take(self.pinned).any(|&row| row == peer)
    }

    /// `Selection::actions`: the first one stands at the right.
    fn actions(&self, items: &[DialogItem]) -> Vec<BarAction> {
        let mut out = Vec::with_capacity(MAX_ACTIONS);
        let mut add = |id, label: String, icon| out.push(BarAction { id, label, icon });
        let is_forum = |item: &DialogItem| item.kind == DialogPeerKind::Forum;
        let read = items.iter().any(|item| item.badges.unread);
        if read {
            add(READ, tr::lng_context_mark_read(), st::menu_icon_mark_read);
        } else if !items.iter().any(is_forum) {
            add(
                READ,
                tr::lng_context_mark_unread(),
                st::menu_icon_mark_unread,
            );
        }
        if !items.iter().any(|item| is_saved(item) || is_forum(item)) {
            if items.iter().any(|item| !item.muted) {
                add(MUTE, tr::lng_mute_menu_mute(), st::menu_icon_mute);
            } else {
                add(MUTE, tr::lng_mute_menu_unmute(), st::menu_icon_unmute);
            }
        }
        if items.iter().all(can_archive) {
            if items.iter().all(|item| !item.archived) {
                add(ARCHIVE, tr::lng_archived_add(), st::menu_icon_archive);
            } else {
                add(ARCHIVE, tr::lng_archived_remove(), st::menu_icon_unarchive);
            }
        }
        if items.iter().all(|item| self.is_pinned_here(item.peer_id)) {
            add(PIN, tr::lng_context_unpin_from_top(), st::menu_icon_unpin);
        } else {
            add(PIN, tr::lng_context_pin_to_top(), st::menu_icon_pin);
        }
        out
    }

    /// `Selection::showMenu`: the buttons without room first.
    fn menu_rows(
        &self,
        items: &[DialogItem],
        hidden: &[BarAction],
        has_cancel: bool,
        backend: &dyn DialogsBackend,
    ) -> Vec<EntryMenuRow> {
        let action = |item: &BarAction| EntryMenuRow::action(item.id, &item.label, Some(item.icon));
        let mut rows: Vec<EntryMenuRow> = hidden.iter().map(action).collect();
        let folders = backend.chat_folders();
        let folders = folders.iter().filter(|folder| folder.id != FilterId::ALL);
        let mut folders: Vec<EntryMenuRow> = folders
            .map(|folder| {
                let has_all = items.iter().all(|item| item.folders.contains(&folder.id));
                let check = has_all.then_some(st::media_player_menu_check);
                let id = format!("{FOLDER}{}:{}", folder.id.0, i32::from(!has_all));
                EntryMenuRow::action(id, &folder.title, check)
            })
            .collect();
        folders.extend(create_folder_row(backend));
        if !folders.is_empty() {
            rows.push(EntryMenuRow::submenu(
                tr::lng_filters_title(),
                Some(st::menu_icon_add_to_folder),
                folders,
            ));
        }
        if allows(SelectionOperation::Clear, items, backend) {
            rows.push(EntryMenuRow::action(
                CLEAR,
                tr::lng_profile_clear_history(),
                Some(st::menu_icon_clear),
            ));
        }
        if allows(SelectionOperation::Block, items, backend) {
            let label = match items {
                [item] if item.kind == DialogPeerKind::Bot => tr::lng_profile_block_bot(),
                [_] => tr::lng_profile_block_user(),
                _ => tr::lng_dialogs_block(),
            };
            let icon = Some(st::menu_icon_block_attention);
            rows.push(EntryMenuRow::attention(BLOCK, label, icon));
        }
        if allows(SelectionOperation::Delete, items, backend) {
            rows.push(EntryMenuRow::attention(
                DELETE,
                tr::lng_context_delete_selected(),
                Some(st::menu_icon_delete_attention),
            ));
        }
        if !has_cancel {
            rows.push(EntryMenuRow::Separator);
            rows.push(EntryMenuRow::action(
                CANCEL,
                tr::lng_selected_clear(),
                Some(st::menu_icon_cancel),
            ));
        }
        rows
    }

    /// Opens the menu at the pointer: a right click on the list.
    pub(super) fn open_menu(&mut self, ctx: &egui::Context, at: Pos2) {
        self.menu.open_at(ctx, at);
    }

    /// Draws the bar over `header` (`Selection::setupBar`), and its menu.
    pub(super) fn show_bar(
        &mut self,
        ui: &mut Ui,
        header: Rect,
        backend: &mut dyn DialogsBackend,
        list: DialogListQuery,
        colors: &DialogColors<'_>,
    ) -> Option<SelectionEvent> {
        let now = ui.input(|i| i.time);
        if self.bar_open != self.is_active() {
            self.bar_open = self.is_active();
            self.bar_changed = Some(now);
        }
        let duration = f64::from(st::slide_wrap_duration) / 1000.0;
        let passed = self.bar_changed.map_or(duration, |since| now - since);
        let part = ease_out_circ((passed / duration).clamp(0.0, 1.0), 1.0) as f32;
        let shown = if self.bar_open { part } else { 1.0 - part };
        if shown <= 0.0 {
            return None;
        }
        if part < 1.0 {
            ui.ctx().request_repaint();
        }
        if self.is_active() {
            self.last_count = self.count();
        }
        let bar = header.translate(Vec2::new(0.0, -(header.height() * (1.0 - shown)).round()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        let ui = &mut child;
        ui.set_clip_rect(header.intersect(ui.clip_rect()));
        ui.painter()
            .rect_filled(bar, CornerRadius::ZERO, colors.color("dialogsBg"));
        // Nothing under it is clicked.
        let base = Id::unique("tg_dialogs_selection_bar");
        let back = ui.interact(bar, base, Sense::click_and_drag());
        let label = tr::lng_dialogs_selected(i64::try_from(self.last_count).unwrap_or(i64::MAX));
        back.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &label));

        let items = self.items(&*backend);
        let actions = self.actions(&items);
        let side = st::dialogs_selection_button.width.scaled() as f32;
        let edge = st::dialogs_filter_padding.x.scaled() as f32;
        let skip = st::dialogs_filter_skip.scaled() as f32;
        let top = bar.top() + ((bar.height() - side) / 2.0).floor();
        let button = |ui: &Ui, left: f32, name: &str, icon: Icon| {
            let place = Rect::from_min_size(Pos2::new(left, top), Vec2::splat(side));
            bar_button(ui, base.with(name), place, name, icon, colors)
        };
        let font = font_id_from_style(st::semibold_font);
        let fg = colors.color("windowFg");
        let line = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), fg)
        };
        let number_width = line("0000").size().x.ceil();
        let is_wide = bar.width() >= 2.0 * (edge + side + skip) + number_width;

        let mut chosen = None;
        let mut shown_actions = 0;
        let menu_left = if is_wide {
            bar.right() - edge - side
        } else {
            (bar.center().x - side / 2.0).floor()
        };
        if is_wide {
            if button(
                ui,
                bar.left() + edge,
                &tr::lng_cancel(),
                st::menu_icon_cancel,
            ) {
                chosen = Some(CANCEL.to_owned());
            }
            let number_left = bar.left() + edge + side + skip;
            let number = line(&self.last_count.to_string());
            let at = Pos2::new(number_left, bar.center().y - number.size().y / 2.0);
            ui.painter().galley(at, number, fg);
            // `ActionBar::layoutButtons`.
            let room = (menu_left - number_left - number_width - skip).max(0.0);
            let widest = st::dialogs_menu_toggle.width.scaled() as f32;
            let step = (room / MAX_ACTIONS as f32).floor().clamp(side, widest);
            shown_actions = ((room / side) as usize).min(actions.len());
            for (index, action) in actions.iter().take(shown_actions).enumerate() {
                let left = menu_left - (index + 1) as f32 * step;
                if button(ui, left, &action.label, action.icon) {
                    chosen = Some(action.id.to_owned());
                }
            }
        }
        let more = tr::lng_profile_action_short_more();
        if button(ui, menu_left, &more, st::dialogs_selection_button.icon) {
            let corner = Pos2::new(menu_left + side, top + side);
            self.menu.open_below(ui.ctx(), corner);
        }
        if self.menu.is_open() && self.is_active() {
            let rows = self.menu_rows(&items, &actions[shown_actions..], is_wide, &*backend);
            let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, colors);
            let id = base.with("menu");
            let picked = self.menu.show(ui.ctx(), id, &rows, &style, colors);
            chosen = picked.or(chosen);
        }
        let chosen = chosen.filter(|_| self.is_active())?;
        self.perform(&chosen, &items, backend, list, now)
    }

    fn perform(
        &mut self,
        action: &str,
        items: &[DialogItem],
        backend: &mut dyn DialogsBackend,
        list: DialogListQuery,
        now: f64,
    ) -> Option<SelectionEvent> {
        let operation = match action {
            CLEAR => Some(SelectionOperation::Clear),
            BLOCK => Some(SelectionOperation::Block),
            DELETE => Some(SelectionOperation::Delete),
            _ => None,
        };
        if let Some(operation) = operation {
            return self.confirm(operation, items, &*backend, now);
        }
        // The last row first: each one goes to the top.
        let place = |item: &&DialogItem| self.order.iter().position(|&row| row == item.peer_id);
        let mut to_pin: Vec<&DialogItem> = items.iter().collect();
        to_pin.sort_by_key(|item| std::cmp::Reverse(place(item)));
        let pinned_here = |item: &DialogItem| self.is_pinned_here(item.peer_id);
        let all_pinned = items.iter().all(pinned_here);
        to_pin.retain(|item| pinned_here(item) == all_pinned);
        let to_pin: Vec<PeerId> = to_pin.iter().map(|item| item.peer_id).collect();
        if action == PIN
            && !all_pinned
            && let Some(refusal) = backend.pin_refusal(&to_pin, list)
        {
            return Some(SelectionEvent::Refused(refusal));
        }
        self.clear(now);
        match action {
            READ => {
                let read = items.iter().any(|item| item.badges.unread);
                for item in items.iter().filter(|item| item.badges.unread == read) {
                    if read {
                        backend.mark_dialog_read(item.peer_id);
                    } else {
                        backend.mark_dialog_unread(item.peer_id);
                    }
                }
            }
            MUTE => {
                let mute = items.iter().any(|item| !item.muted);
                let seconds = if mute { i32::MAX } else { 0 };
                for item in items.iter().filter(|item| item.muted != mute) {
                    if backend.mute_dialog_for(item.peer_id, seconds).is_err() {
                        backend.toggle_mute_dialog(item.peer_id);
                    }
                }
            }
            ARCHIVE => {
                let peers = |item: &DialogItem| item.peer_id;
                if items.iter().all(|item| !item.archived) {
                    let chats: Vec<PeerId> = items.iter().map(peers).collect();
                    let archived = ArchivedChats::archive(backend, &chats);
                    return archived.map(SelectionEvent::Archived);
                }
                for peer in items.iter().filter(|item| item.archived).map(peers) {
                    backend.toggle_archive(peer);
                }
            }
            PIN => {
                for peer in to_pin {
                    backend.toggle_pin(peer, list);
                }
            }
            CREATE_FOLDER => {
                let chats = items.iter().map(|item| item.peer_id).collect();
                return Some(SelectionEvent::CreateFolder(chats));
            }
            _ => {
                let folder = action.strip_prefix(FOLDER)?;
                let (id, add) = folder.split_once(':')?;
                let (id, add) = (FilterId(id.parse().ok()?), add == "1");
                for item in items.iter().filter(|i| i.folders.contains(&id) != add) {
                    if add {
                        backend.add_peer_to_folder(item.peer_id, id);
                    } else {
                        backend.remove_peer_from_folder(item.peer_id, id);
                    }
                }
            }
        }
        None
    }

    fn confirm(
        &mut self,
        operation: SelectionOperation,
        items: &[DialogItem],
        backend: &dyn DialogsBackend,
        now: f64,
    ) -> Option<SelectionEvent> {
        if !allows(operation, items, backend) {
            return None;
        }
        if let [item] = items {
            let peer_id = item.peer_id;
            self.clear(now);
            return Some(match operation {
                SelectionOperation::Block => SelectionEvent::Block(peer_id),
                _ => SelectionEvent::ConfirmDelete {
                    peer_id,
                    just_clear: operation == SelectionOperation::Clear,
                },
            });
        }
        let is_block = operation == SelectionOperation::Block;
        let chats = items
            .iter()
            .filter(|item| !is_block || can_block(item, backend));
        let chats: Vec<PeerId> = chats.map(|item| item.peer_id).collect();
        let count = i64::try_from(chats.len()).unwrap_or(i64::MAX);
        let text = match operation {
            SelectionOperation::Clear => tr::lng_dialogs_clear_sure(count),
            SelectionOperation::Block => tr::lng_dialogs_block_sure(count),
            SelectionOperation::Delete if items.iter().any(|item| !is_user(item)) => {
                tr::lng_dialogs_delete_leave_sure(count)
            }
            SelectionOperation::Delete => tr::lng_dialogs_delete_sure(count),
        };
        let revokes =
            |item: &DialogItem| is_user(item) && backend.can_revoke_full_history(item.peer_id);
        let stops =
            |item: &DialogItem| item.kind == DialogPeerKind::Bot && can_block(item, backend);
        let is_delete = operation == SelectionOperation::Delete;
        Some(SelectionEvent::Ask(SelectionQuestion {
            operation,
            chats,
            text,
            revoke: (!is_block && items.iter().any(revokes)).then_some(false),
            stop_bots: (is_delete && items.iter().any(stops)).then_some(false),
        }))
    }
}

impl SelectionQuestion {
    /// The chats that go, or lose their messages, with an "Undo"; `None` when it is about blocking.
    #[must_use]
    pub fn removal(&self, backend: &dyn DialogsBackend) -> Option<ChatsRemoval> {
        let just_clear = match self.operation {
            SelectionOperation::Clear => true,
            SelectionOperation::Delete => false,
            SelectionOperation::Block => return None,
        };
        let chats = self.chats.iter().filter_map(|&peer_id| {
            let item = backend.dialog_by_peer(peer_id)?;
            let is_bot = item.kind == DialogPeerKind::Bot;
            Some(ChatToRemove {
                peer_id,
                revoke: self.revoke == Some(true)
                    && is_user(&item)
                    && backend.can_revoke_full_history(peer_id),
                stop_bot: self.stop_bots == Some(true) && is_bot && can_block(&item, backend),
                remove_from_folders: false,
            })
        });
        let chats: Vec<ChatToRemove> = chats.collect();
        Some(ChatsRemoval { chats, just_clear })
    }

    /// Blocks the chosen people; the first refusal.
    pub fn block(&self, backend: &mut dyn DialogsBackend) -> Result<(), String> {
        let mut refused = Ok(());
        for &peer in &self.chats {
            if backend.dialog_by_peer(peer).is_some() {
                refused = refused.and(backend.report_spam_and_block(peer, false, false));
            }
        }
        refused
    }
}

fn is_saved(item: &DialogItem) -> bool {
    item.special == SpecialRowKind::SavedMessages
}

fn is_user(item: &DialogItem) -> bool {
    matches!(item.kind, DialogPeerKind::User | DialogPeerKind::Bot)
}

/// `Window::CanArchive`.
fn can_archive(item: &DialogItem) -> bool {
    let stays = is_saved(item) || (is_user(item) && item.peer_id.bare() == SERVICE_USER);
    !stays || item.archived
}

/// `CanBlock`.
fn can_block(item: &DialogItem, backend: &dyn DialogsBackend) -> bool {
    is_user(item)
        && item.special == SpecialRowKind::None
        && item.peer_id.bare() != SERVICE_USER
        && !backend.is_peer_blocked(item.peer_id)
}

/// `Selection::allowed`.
fn allows(
    operation: SelectionOperation,
    items: &[DialogItem],
    backend: &dyn DialogsBackend,
) -> bool {
    let is_single = items.len() == 1;
    match operation {
        SelectionOperation::Block => items.iter().any(|item| can_block(item, backend)),
        SelectionOperation::Clear => items.iter().all(|item| match item.kind {
            DialogPeerKind::Channel | DialogPeerKind::Forum => false,
            DialogPeerKind::Group if item.peer_id.kind() == PeerKind::Channel => {
                item.username.is_none()
            }
            _ => is_single || !is_saved(item),
        }),
        SelectionOperation::Delete => items.iter().all(|item| {
            let is_own = !is_user(item) && backend.can_delete_chat_for_everyone(item.peer_id);
            is_single || !(is_saved(item) || is_own)
        }),
    }
}

/// `ActionBar::Button`: the icon in `menuIconFg` with a round ripple.
fn bar_button(
    ui: &Ui,
    id: Id,
    place: Rect,
    name: &str,
    icon: Icon,
    colors: &DialogColors<'_>,
) -> bool {
    let response = ui.interact(place, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let is_over = response.hovered();
    if is_over {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    update_and_paint_ripple(
        ui.painter(),
        id,
        place,
        RippleMask::Ellipse,
        &RippleAnimationStyle::from_tg(&st::dialogs_selection_button.ripple, colors),
        response.is_pointer_button_down_on(),
        None,
    );
    let color: Color32 = colors.color(if is_over {
        "menuIconFgOver"
    } else {
        "menuIconFg"
    });
    paint_style_icon(ui.painter(), place, icon, colors, Some(color));
    response.on_hover_text(name).clicked()
}
