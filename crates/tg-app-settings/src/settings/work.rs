//! What a page of the settings asks the server, away from the thread that draws.
//!
//! The page goes on while the server works. A small card (name, birthday, a privacy rule, a step
//! of the two-step password) stays open: its button turns, a second click does nothing, Cancel
//! closes it. It closes when the server agreed and keeps what was typed, with an error, when not.
//! What was saved counts also after the card or the settings were closed, and a failure is told.

use std::fmt;

use egui::{Color32, Rect, Ui, Vec2};
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::user_error;
use tg_ui::effects::InfiniteRadialAnimation;
use tg_ui::stand_in::{Colors, InfiniteRadialAnimationStyle, RoundButtonStyle};
use tg_ui::widgets::buttons::RoundButton;

use super::backend::{SettingsBackend, SettingsQueue, SettingsRead};

/// What a page asks about: the name of a card or of a row, and which one of several.
pub type Task = (&'static str, i64);

/// The only card of a page that shows one at a time.
pub const CARD: Task = ("card", 0);

/// What the page does with an answer; `true`: the card that asked is still open. Returns a note.
type End<S> = Box<dyn FnOnce(&mut S, bool) -> Option<String> + Send>;

struct Running<S> {
    task: Task,
    number: u64,
    later: Later<End<S>>,
}

/// The questions of one page.
pub struct PageWork<S> {
    running: Vec<Running<S>>,
    /// What the page waits for, and the number of its question.
    open: Vec<(Task, u64)>,
    last_number: u64,
    notes: Vec<String>,
}

impl<S> Default for PageWork<S> {
    fn default() -> Self {
        Self {
            running: Vec::new(),
            open: Vec::new(),
            last_number: 0,
            notes: Vec::new(),
        }
    }
}

/// A copy of a page has asked nothing.
impl<S> Clone for PageWork<S> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<S> fmt::Debug for PageWork<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PageWork")
            .field("running", &self.running.len())
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

impl<S> PageWork<S> {
    /// Whether the page waits for the answer to `task`.
    #[must_use]
    pub fn is_busy(&self, task: Task) -> bool {
        self.open.iter().any(|(open, _)| *open == task)
    }

    /// The card of `task` was closed, or shows something else now.
    pub fn forget(&mut self, task: Task) {
        self.open.retain(|(open, _)| *open != task);
    }

    /// The next note to show.
    pub fn take_note(&mut self) -> Option<String> {
        (!self.notes.is_empty()).then(|| self.notes.remove(0))
    }
}

/// The state of a page that asks the server.
pub trait Page: Sized + 'static {
    /// Its questions.
    fn work(&mut self) -> &mut PageWork<Self>;
    /// The card of `task` shows why it was not saved.
    fn show_error(&mut self, task: Task, text: String);
}

/// Asks the server with `work`; `end` gets the answer. Nothing happens while the page waits for
/// the same `task`.
pub fn ask<S: Page, T: Send + 'static>(
    page: &mut S,
    backend: &mut dyn SettingsBackend,
    queue: SettingsQueue,
    task: Task,
    work: impl FnOnce(&mut dyn SettingsBackend) -> T + Send + 'static,
    end: impl FnOnce(&mut S, T, bool) -> Option<String> + Send + 'static,
) {
    if page.work().is_busy(task) {
        return;
    }
    let later = Later::ask_settings(backend, queue, move |backend| -> End<S> {
        let answer = work(backend);
        Box::new(move |page, is_open| end(page, answer, is_open))
    });
    let work = page.work();
    work.last_number += 1;
    let number = work.last_number;
    work.open.push((task, number));
    work.running.push(Running {
        task,
        number,
        later,
    });
    settle(page, backend);
}

/// Saves what a card shows. When the server agreed `saved` closes the card, if it is still open,
/// and returns what to tell.
pub fn save<S: Page, T: Send + 'static>(
    page: &mut S,
    backend: &mut dyn SettingsBackend,
    queue: SettingsQueue,
    task: Task,
    work: impl FnOnce(&mut dyn SettingsBackend) -> Result<T, String> + Send + 'static,
    saved: impl FnOnce(&mut S, T, bool) -> Option<String> + Send + 'static,
) {
    ask(
        page,
        backend,
        queue,
        task,
        work,
        move |page, answer, is_open| match answer {
            Ok(value) => saved(page, value, is_open),
            Err(raw) if is_open => {
                page.show_error(task, user_error::box_error("settings", &raw));
                None
            }
            Err(raw) => Some(user_error::toast_error("settings", &raw)),
        },
    );
}

/// Takes the answers that came. Every page is asked in every frame, also while it is not shown.
pub fn settle<S: Page>(page: &mut S, backend: &dyn SettingsBackend) {
    let account = backend.settings_account();
    for running in std::mem::take(&mut page.work().running) {
        let key = (running.task, running.number);
        let (end, told) = match running.later.poll_account(account) {
            Progress::Waiting => {
                page.work().running.push(running);
                continue;
            }
            Progress::Done(end) => (Some(end), None),
            Progress::Lost => (None, Some(user_error::no_answer_text())),
        };
        let work = page.work();
        let is_open = work.open.contains(&key);
        work.open.retain(|open| *open != key);
        let note = end.and_then(|end| end(page, is_open)).or(told);
        page.work().notes.extend(note);
    }
}

/// The answers for a page that is being drawn, and the note it shows in this frame.
pub fn take_note<S: Page>(page: &mut S, backend: &dyn SettingsBackend) -> Option<String> {
    settle(page, backend);
    page.work().take_note()
}

/// What a card saves does not change meanwhile, and stays readable.
pub fn lock_fields(ui: &mut Ui, busy: bool) {
    if busy {
        ui.visuals_mut().disabled_alpha = 1.0;
        ui.disable();
    }
}

/// A button that asks the server; `true` when it was clicked. While it `turns`, and while it is
/// not `enabled`, a click does nothing.
pub fn asking_button(
    ui: &mut Ui,
    label: &str,
    style: RoundButtonStyle,
    turns: bool,
    enabled: bool,
    colors: &dyn Colors,
) -> bool {
    if !turns {
        let response = RoundButton::new(label, style).enabled(enabled).show(ui);
        return enabled && response.clicked();
    }
    // `AddRoundButtonLoading`: the text gives way to the circle, the size stays.
    let mut hidden = style;
    hidden.text_fg = Color32::TRANSPARENT;
    hidden.text_fg_over = Color32::TRANSPARENT;
    let response = RoundButton::new(label, hidden).enabled(false).show(ui);
    let circle = InfiniteRadialAnimationStyle::box_loading(colors);
    let size = Vec2::new(circle.size.width, circle.size.height);
    let rect = Rect::from_center_size(response.rect.center(), size);
    InfiniteRadialAnimation::new(circle).paint(ui.ctx(), ui.painter(), rect);
    false
}

/// What a page says instead of a value the server has not told: that it loads, or that it did not
/// come and is asked for again. `None` once it is known. Until then nothing that depends on it
/// can be changed.
#[must_use]
pub fn missing(backend: &dyn SettingsBackend, read: SettingsRead) -> Option<String> {
    if backend.settings_read_failed(read) {
        Some(super::strings::READ_FAILED.to_owned())
    } else if backend.settings_read_pending(read) {
        Some(tg_lang::tr::lng_profile_loading())
    } else {
        None
    }
}
