//! How a payments screen shows that it asks the server ([`tg_app_core::view_work`]).

use egui::{Color32, Pos2, Rect, Response, Sense, Ui, Vec2};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};
use tg_ui::effects::InfiniteRadialAnimation;
use tg_ui::stand_in::{Colors, InfiniteRadialAnimationStyle};

use crate::payments::marketplace_backend::{StarGiftsMarketplaceBackend, ask_gifts};
use crate::payments::ui_helpers::{pill_button, primary_button};

/// One color for every part of a small widget.
struct One(Color32);

impl Colors for One {
    fn get(&self, _name: &str) -> Option<Color32> {
        Some(self.0)
    }
}

/// Paints the turning circle around `center`.
pub fn paint_turning(ui: &Ui, center: Pos2, color: Color32) {
    let style = InfiniteRadialAnimationStyle::box_loading(&One(color));
    let rect = Rect::from_center_size(center, Vec2::new(style.size.width, style.size.height));
    InfiniteRadialAnimation::new(style).paint(ui.ctx(), ui.painter(), rect);
}

/// A turning circle in the place of a list or page that is still loading.
pub fn show_turning(ui: &mut Ui, palette: &Palette) {
    let size = Vec2::new(ui.available_width(), 60.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_turning(ui, rect.center(), palette.window_active_text_fg);
}

/// The text gives way to the circle, the size stays (`AddRoundButtonLoading`).
fn text_color<V>(work: &ViewWork<V>, key: &str, fg: Color32) -> Color32 {
    if work.is_running(key) {
        Color32::TRANSPARENT
    } else {
        fg
    }
}

fn turns_with<V>(ui: &Ui, work: &ViewWork<V>, key: &str, fg: Color32, response: &Response) {
    if work.is_running(key) {
        paint_turning(ui, response.rect.center(), fg);
    }
}

/// A [`primary_button`] that turns while `work` asks for `key`.
#[allow(clippy::too_many_arguments)]
pub fn asking_button<V>(
    ui: &mut Ui,
    work: &ViewWork<V>,
    key: &str,
    label: &str,
    fill: Color32,
    fg: Color32,
    height: f32,
) -> Response {
    let response = primary_button(ui, label, fill, text_color(work, key, fg), height);
    turns_with(ui, work, key, fg, &response);
    response
}

/// A [`pill_button`] that turns while `work` asks for `key`.
pub fn asking_pill<V>(
    ui: &mut Ui,
    work: &ViewWork<V>,
    key: &str,
    label: &str,
    (bg, fg): (Color32, Color32),
    border: Option<Color32>,
) -> Response {
    let response = pill_button(ui, label, bg, text_color(work, key, fg), border);
    turns_with(ui, work, key, fg, &response);
    response
}

/// A view of the marketplace that loads one list.
pub(super) trait Listed: HasWork {
    /// Names the view in the log.
    const SITE: &'static str;
    /// What the server sends.
    type Page: Send + 'static;

    /// Asks for the list as the view wants it now.
    fn question(
        &self,
    ) -> impl FnOnce(&dyn StarGiftsMarketplaceBackend) -> Result<Self::Page, String> + Send + 'static;

    /// Takes the list over.
    fn show_page(&mut self, page: Self::Page);

    /// Whether a list is there.
    fn is_loaded(&self) -> bool;

    /// Something was bought or changed: the list is read again.
    fn stale(&mut self) -> &mut bool;

    /// Asks for the list. The last question counts.
    fn load(&mut self, backend: &mut dyn StarGiftsMarketplaceBackend) -> Option<String> {
        let ask = self.question();
        ask_gifts(
            self,
            backend,
            Asks::List,
            "list",
            move |backend| ask(backend),
            |view, page| view.take_page(page),
        )
    }

    /// Notes how the question ended.
    fn take_page(&mut self, page: Result<Self::Page, String>) -> Option<String> {
        let first = !self.is_loaded() && self.work().due_in("list").is_none();
        self.work()
            .loaded("list", page.as_ref().err().map(String::as_str));
        match page {
            Ok(page) => {
                self.show_page(page);
                None
            }
            // It is tried again by itself: that is told once.
            Err(raw) => {
                (first || self.is_loaded()).then(|| user_error::toast_error(Self::SITE, &raw))
            }
        }
    }

    /// Asks for the first page when it is due, and shows that it loads.
    fn load_first(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn StarGiftsMarketplaceBackend,
        palette: &Palette,
    ) -> Option<String> {
        let mut note = self.settle().pop();
        let first = !self.is_loaded() && self.work().may_load("list");
        if first || std::mem::take(self.stale()) {
            note = self.load(backend).or(note);
        }
        if let Some(pause) = self.work().due_in("list") {
            ui.ctx().request_repaint_after(pause);
        }
        if self.work().is_running("list") {
            show_turning(ui, palette);
        }
        note
    }
}

/// What a click in a [`Listed`] view asks for; it runs when the view was drawn.
pub(super) type ListClick<V> =
    Box<dyn FnOnce(&mut V, &mut dyn StarGiftsMarketplaceBackend) -> Option<String>>;

/// Runs `click` and reads the list again when it changed something.
pub(super) fn run_click<V: Listed>(
    view: &mut V,
    backend: &mut dyn StarGiftsMarketplaceBackend,
    click: Option<ListClick<V>>,
) -> Option<String> {
    let note = click?(view, backend);
    if std::mem::take(view.stale()) {
        return note.or(view.load(backend));
    }
    note
}

/// Changes something with `act`; `end` tells what came out. The list is read again, also after an
/// error: without an answer it may have been done.
pub(super) fn change<V: Listed, T: Send + 'static>(
    view: &mut V,
    backend: &mut dyn StarGiftsMarketplaceBackend,
    key: &str,
    act: impl FnOnce(&mut dyn StarGiftsMarketplaceBackend) -> Result<T, String> + Send + 'static,
    end: impl FnOnce(&mut V, T) -> String + Send + 'static,
) -> Option<String> {
    ask_gifts(
        view,
        backend,
        Asks::Change,
        key,
        act,
        move |view, answer| {
            *view.stale() = true;
            Some(match answer {
                Ok(answer) => end(view, answer),
                Err(raw) => user_error::toast_error(V::SITE, &raw),
            })
        },
    )
}
