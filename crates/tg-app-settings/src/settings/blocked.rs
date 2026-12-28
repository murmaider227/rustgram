//! "Blocked users": everybody who is blocked, and the box that blocks one more.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_blocked_peers.cpp`,
//! `BlockedBoxController` and `BlockPeerBoxController` in
//! `Telegram/SourceFiles/settings/settings_privacy_controllers.cpp`.

use egui::Ui;
use tg_lang::tr;
use tg_ui::stand_in::Colors;

use super::backend::{PeerRef, SettingsBackend, SettingsQueue, SettingsRead};
use super::boxes::{BoxButton, Pressed, SettingsBox, box_error};
use super::people::{
    RowClick, RowMark, empty_line, matches, person_row, search_field, visible_rows,
};
use super::privacy_box::link_row;
use super::widgets::{SETTINGS_LIST_SKIP, settings_divider_text, subsection_title};
use super::work::{self, CARD, Page, PageWork, Task, lock_fields};

/// Unblocking one person.
const UNBLOCK: &str = "unblock";
/// The search is there from so many on.
const SEARCH_FROM: usize = 8;

/// Persistent state of the page.
#[derive(Debug, Clone, Default)]
pub struct BlockedState {
    /// What is searched in the list.
    pub query: String,
    /// The box "Block user" with its search.
    pub adding: Option<String>,
    error: Option<String>,
    work: PageWork<Self>,
}

impl Page for BlockedState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, text: String) {
        self.error = Some(text);
    }
}

/// What a frame of the page leads to.
#[derive(Debug, Clone, Default)]
pub struct BlockedOutput {
    /// A note to show.
    pub toast: Option<String>,
    /// The chat of this person is opened.
    pub open_chat: Option<i64>,
}

impl BlockedState {
    /// Opens "Block user".
    pub fn open_adding(&mut self) {
        self.error = None;
        self.adding = Some(String::new());
    }

    /// They leave the list when the server agreed; until then their link does nothing.
    fn unblock(&mut self, id: i64, backend: &mut dyn SettingsBackend) {
        work::ask(
            self,
            backend,
            SettingsQueue::Person(id),
            (UNBLOCK, id),
            move |backend| backend.unblock_peer(id),
            |_, answer, _| super::refused("contacts.unblock", answer),
        );
    }

    fn block(&mut self, id: i64, backend: &mut dyn SettingsBackend) {
        self.error = None;
        work::save(
            self,
            backend,
            SettingsQueue::Person(id),
            CARD,
            move |backend| backend.block_peer(id),
            |state, (), is_open| {
                if is_open {
                    state.adding = None;
                }
                None
            },
        );
    }
}

/// Draws the page.
pub fn render_blocked_section(
    ui: &mut Ui,
    state: &mut BlockedState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> BlockedOutput {
    let mut out = BlockedOutput::default();
    let blocked = backend.blocked_users();
    let missing = work::missing(backend, SettingsRead::BlockedUsers);
    ui.add_space(SETTINGS_LIST_SKIP);
    // Until the list is known nobody can tell who is in it.
    if link_row(ui, &tr::lng_blocked_list_add(), colors) && missing.is_none() {
        state.open_adding();
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_blocked_list_about(), colors);

    if blocked.is_empty() {
        state.query.clear();
        let text = missing.unwrap_or_else(|| {
            let title = tr::lng_blocked_list_empty_title();
            format!("{title}\n\n{}", tr::lng_blocked_list_empty_description())
        });
        empty_line(ui, &text, colors);
    } else {
        ui.add_space(SETTINGS_LIST_SKIP);
        let count = blocked.len() as i64;
        subsection_title(ui, &tr::lng_blocked_list_subtitle(count), colors);
        if blocked.len() >= SEARCH_FROM || !state.query.is_empty() {
            search_field(ui, "settings_blocked_search", &mut state.query, colors);
        }
        let shown: Vec<&PeerRef> = blocked
            .iter()
            .filter(|peer| matches(peer, &state.query))
            .collect();
        if shown.is_empty() {
            empty_line(ui, &tr::lng_blocked_list_not_found(), colors);
        }
        let unblock = tr::lng_blocked_list_unblock();
        let mut clicked = None;
        visible_rows(
            ui,
            shown.len(),
            |n| shown[n].id,
            |ui, number| {
                let peer = shown[number];
                let asks = state.work.is_busy((UNBLOCK, peer.id));
                let mark = RowMark::Link(&unblock, !asks);
                if let Some(click) = person_row(ui, peer, None, mark, false, colors) {
                    clicked = Some((click, peer.id));
                }
            },
        );
        match clicked {
            Some((RowClick::Link, id)) => state.unblock(id, backend),
            Some((RowClick::Row, id)) => out.open_chat = Some(id),
            None => {}
        }
    }
    ui.add_space(16.0);
    show_adding(ui.ctx(), state, &blocked, backend, colors);
    out.toast = work::take_note(state, backend);
    out
}

/// `BlockedBoxController::BlockNewPeer`: a click on somebody blocks them.
fn show_adding(
    ctx: &egui::Context,
    state: &mut BlockedState,
    blocked: &[PeerRef],
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let Some(query) = &mut state.adding else {
        return;
    };
    let busy = state.work.is_busy(CARD);
    let list = backend.people_and_groups();
    let query = std::cell::RefCell::new(query);
    let mut chosen = None;
    let pressed = SettingsBox::new("settings_block_user", tr::lng_blocked_list_add_title())
        .button(BoxButton::new(tr::lng_cancel()))
        .enter_is_for_body()
        .show(
            ctx,
            colors,
            |ui| {
                lock_fields(ui, busy);
                search_field(
                    ui,
                    "settings_block_user_search",
                    &mut query.borrow_mut(),
                    colors,
                );
                box_error(ui, state.error.as_deref(), colors);
            },
            |ui| {
                lock_fields(ui, busy);
                let query = query.borrow();
                let people = list.iter().filter(|peer| !peer.is_group_or_channel);
                let shown: Vec<&PeerRef> = people.filter(|peer| matches(peer, &query)).collect();
                if shown.is_empty() {
                    empty_line(ui, &tr::lng_blocked_list_not_found(), colors);
                }
                let already = tr::lng_blocked_list_already_blocked();
                visible_rows(
                    ui,
                    shown.len(),
                    |n| shown[n].id,
                    |ui, number| {
                        let peer = shown[number];
                        let is_blocked = blocked.iter().any(|there| there.id == peer.id);
                        let (status, mark) = if is_blocked {
                            (Some(already.as_str()), RowMark::Off)
                        } else {
                            (None, RowMark::None)
                        };
                        if person_row(ui, peer, status, mark, false, colors).is_some() {
                            chosen = Some(peer.id);
                        }
                    },
                );
            },
        );
    if pressed != Pressed::Nothing {
        state.work.forget(CARD);
        state.error = None;
        state.adding = None;
    } else if let Some(id) = chosen {
        state.block(id, backend);
    }
}
