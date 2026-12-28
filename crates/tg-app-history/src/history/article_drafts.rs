//! A new Article is the draft of its chat: it is saved while it is written and when its window
//! closes, the chat shows it in place of the field, and it opens again from there
//! (`ArticleSession::saveRichDraftNow`, `HistoryWidget::shouldShowRichDraftPreview`,
//! `Controls::RichDraftPreview`).

use egui::{Align, FontId, Id, Layout, Rect, Sense, Stroke, Ui, Vec2};
use tg_app_core::core_types::dto::rich_message::RichMessagePayload;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::stand_in::types::{PeerId, PeerKind};
use tg_app_media::webview::rich_editor::{RichEditorAction, RichEditorWindow};
use tg_iv::rich_page::RichPage;
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::{IconKind, paint_icon};

use super::HistoryWidget;
use super::compose::ComposeMode;
use super::theme::HistoryColors;

/// `kRichDraftAutosaveTimeout`: a pause this long saves the Article.
const AUTOSAVE_SECS: f64 = 10.0;
/// How often the open editor is looked at for changes.
const LOOK_SECS: f64 = 1.0;
/// How often an open chat is asked for an Article written elsewhere.
const CHECK_SECS: f64 = 0.5;

#[derive(Default)]
pub(super) struct ArticleDrafts {
    /// The open Article as it was last saved.
    saved: Option<RichPage>,
    /// The open Article when it was last looked at, and since when it is like that.
    seen: Option<(RichPage, f64)>,
    next_look: f64,
    /// The Article that is the draft of the open chat, with its summary.
    shown: Option<(PeerId, RichMessagePayload, String)>,
    next_check: f64,
    /// The open Article was refused and is not the draft of its chat: a newer one is.
    beside_draft: bool,
    /// The user is asked whether to discard it.
    pub(super) discard_question: bool,
}

/// What the user did with the Article shown in place of the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArticleBarEvent {
    Open,
    Send,
    Discard,
}

/// Puts the Article of `editor` before the one that is the draft of its chat: it was written
/// earlier, and neither may be lost.
pub(super) fn put_before_draft(mut editor: RichEditorWindow, backend: &mut dyn HistoryBackend) {
    let peer_id = editor.peer_id();
    if let Some(draft) = backend.load_article_draft(peer_id) {
        let mut page = editor.page();
        page.blocks.extend(draft.to_editable_page().blocks);
        editor.set_page(page);
    }
    if let Some(article) = editor.draft() {
        backend.save_article_draft(peer_id, Some(article));
    }
}

impl HistoryWidget {
    /// Opens the editor for a new Article, with the one that is the chat's draft.
    pub fn open_article(&mut self, peer_id: PeerId, backend: &dyn HistoryBackend) {
        self.open_rich_editor_compose(peer_id);
        if let Some(draft) = backend.load_article_draft(peer_id)
            && let Some(editor) = self.rich_editor.as_mut()
        {
            editor.set_page(draft.to_editable_page());
        }
        self.article_opened();
    }

    /// The editor holds what is saved.
    pub(super) fn article_opened(&mut self) {
        self.articles.saved = self.rich_editor.as_ref().map(RichEditorWindow::page);
        self.articles.seen = None;
        self.articles.next_look = 0.0;
        self.articles.shown = None;
        self.articles.beside_draft = false;
    }

    /// The editor holds an Article the server refused. It becomes the draft of its chat, unless a
    /// newer one is.
    pub(super) fn refused_article_opened(&mut self, backend: &mut dyn HistoryBackend) {
        self.articles.saved = None;
        self.articles.beside_draft = self
            .rich_editor
            .as_ref()
            .is_some_and(|e| backend.load_article_draft(e.peer_id()).is_some());
        self.save_open_article(backend);
    }

    /// Whether the open Article is not the one that is the draft of its chat.
    pub(super) const fn is_beside_draft(&self) -> bool {
        self.articles.beside_draft
    }

    /// The editor goes: its new Article is saved, before another one that is the draft.
    pub(super) fn close_article(&mut self, backend: &mut dyn HistoryBackend) {
        self.save_open_article(backend);
        if let Some(editor) = self.rich_editor.take()
            && std::mem::take(&mut self.articles.beside_draft)
        {
            put_before_draft(editor, backend);
            self.articles.next_check = 0.0;
        }
    }

    /// Saves the new Article in the editor now, before its window or the application goes.
    pub(super) fn save_open_article(&mut self, backend: &mut dyn HistoryBackend) {
        let Some(editor) = self
            .rich_editor
            .as_ref()
            .filter(|e| e.edit_msg_id().is_none())
        else {
            return;
        };
        if self.articles.beside_draft {
            if backend.load_article_draft(editor.peer_id()).is_some() {
                return;
            }
            // The other one was sent or discarded meanwhile.
            self.articles.beside_draft = false;
        }
        let page = editor.page();
        if self.articles.saved.as_ref() != Some(&page) {
            backend.save_article_draft(editor.peer_id(), editor.draft());
            self.articles.saved = Some(page);
            self.articles.next_check = 0.0;
        }
    }

    /// Saves the new Article in the editor once the writing pauses. Call every frame.
    pub(super) fn autosave_article(
        &mut self,
        backend: &mut dyn HistoryBackend,
        ctx: &egui::Context,
        now_secs: f64,
    ) {
        let Some(editor) = self
            .rich_editor
            .as_ref()
            .filter(|e| e.edit_msg_id().is_none())
        else {
            return;
        };
        if now_secs >= self.articles.next_look {
            self.articles.next_look = now_secs + LOOK_SECS;
            let page = editor.page();
            if self.articles.seen.as_ref().map(|(seen, _)| seen) != Some(&page) {
                self.articles.seen = Some((page, now_secs));
            }
        }
        let Some((seen, since)) = &self.articles.seen else {
            return;
        };
        if self.articles.saved.as_ref() == Some(seen) {
            return;
        }
        if now_secs - since >= AUTOSAVE_SECS {
            self.save_open_article(backend);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(LOOK_SECS));
        }
    }

    /// Whether the open chat shows an Article in place of its field.
    pub(super) fn shows_article_draft(
        &mut self,
        peer_id: PeerId,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let is_open = self
            .rich_editor
            .as_ref()
            .is_some_and(|e| e.edit_msg_id().is_none() && e.peer_id() == peer_id);
        if is_open || matches!(self.compose.mode, ComposeMode::Edit { .. }) {
            return false;
        }
        let other_chat = self
            .articles
            .shown
            .as_ref()
            .is_some_and(|(peer, _, _)| *peer != peer_id);
        if other_chat || now_secs >= self.articles.next_check {
            self.articles.next_check = now_secs + CHECK_SECS;
            let same = |payload: &RichMessagePayload| {
                self.articles
                    .shown
                    .as_ref()
                    .is_some_and(|(peer, shown, _)| *peer == peer_id && shown == payload)
            };
            match backend.load_article_draft(peer_id) {
                Some(payload) if same(&payload) => {}
                Some(payload) => {
                    let summary = payload.summary_text();
                    self.articles.shown = Some((peer_id, payload, summary));
                }
                None => {
                    self.articles.shown = None;
                    self.articles.discard_question = false;
                }
            }
        }
        self.articles.shown.is_some()
    }

    /// Shows the Article in place of the field and does what the user asks.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show_article_draft(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        peer_id: PeerId,
        kind: PeerKind,
        colors: &HistoryColors,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some((_, _, summary)) = &self.articles.shown else {
            return;
        };
        let answer_to = match &self.compose.mode {
            ComposeMode::Reply { author, .. } => Some(author.clone()),
            _ => None,
        };
        let mut event = paint_article_bar(ui, rect, summary, answer_to.as_deref(), colors);
        if self.articles.discard_question {
            match discard_question(ui.ctx()) {
                Some(true) => {
                    self.articles.discard_question = false;
                    self.articles.shown = None;
                    backend.save_article_draft(peer_id, None);
                }
                Some(false) => self.articles.discard_question = false,
                None => {}
            }
            event = None;
        }
        match event {
            Some(ArticleBarEvent::Open) => {
                self.close_article(backend);
                self.open_article(peer_id, &*backend);
            }
            Some(ArticleBarEvent::Send) => {
                self.close_article(backend);
                self.open_article(peer_id, &*backend);
                // What cannot be sent as it is stays open in the editor, with the reason.
                if let Some(action @ RichEditorAction::Submit { .. }) =
                    self.rich_editor.as_mut().and_then(|e| e.submit(now_secs))
                {
                    self.finish_rich_editor(action, peer_id, backend, kind, now_secs);
                }
            }
            Some(ArticleBarEvent::Discard) => self.articles.discard_question = true,
            None => {}
        }
    }
}

/// Paints the bar and returns what was clicked.
fn paint_article_bar(
    ui: &mut Ui,
    rect: Rect,
    summary: &str,
    answer_to: Option<&str>,
    colors: &HistoryColors,
) -> Option<ArticleBarEvent> {
    ui.painter().rect_filled(rect, 0.0, colors.bar_bg);
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors.divider));
    let mut event = None;
    let inner = rect.shrink2(Vec2::new(12.0, 6.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let send = tg_lang::tr::lng_send_button();
            if icon_button(ui, &send, |painter, rect, _| {
                paint_icon(painter, rect.shrink(8.0), IconKind::Send, colors.accent);
            }) {
                event = Some(ArticleBarEvent::Send);
            }
            let discard = tg_lang::tr::lng_record_lock_discard();
            if icon_button(ui, &discard, |painter, rect, hovered| {
                let color = if hovered {
                    colors.text_fg
                } else {
                    colors.sub_text_fg
                };
                let icon = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
                tg_app_core::ui_icons::paint_style_tinted(
                    painter,
                    icon,
                    st::menu_icon_delete,
                    color,
                );
            }) {
                event = Some(ArticleBarEvent::Discard);
            }
            let (text_rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
            let title = tg_lang::tr::lng_article_menu_item();
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{title}: {summary}"))
            });
            let line = |text: String, size: f32, color| {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    text,
                    FontId::proportional(size),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width());
                ui.painter().layout_job(job)
            };
            let head = answer_to.map_or_else(|| title.clone(), |name| format!("{title} · {name}"));
            let head = line(head, 12.5, colors.active_text_fg);
            let body = line(summary.replace('\n', " "), 13.0, colors.text_fg);
            let top = text_rect.center().y - (head.size().y + body.size().y) * 0.5;
            let body_top = top + head.size().y;
            ui.painter().galley(
                egui::pos2(text_rect.left(), top),
                head,
                colors.active_text_fg,
            );
            ui.painter()
                .galley(egui::pos2(text_rect.left(), body_top), body, colors.text_fg);
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                event = Some(ArticleBarEvent::Open);
            }
        });
    });
    event
}

/// A round button of the field with only an icon; returns whether it was clicked.
fn icon_button(ui: &mut Ui, label: &str, paint: impl FnOnce(&egui::Painter, Rect, bool)) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    paint(ui.painter(), rect, response.hovered());
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// "Are you sure you want to discard this message?" (`initDiscardRichDraftButton`).
fn discard_question(ctx: &egui::Context) -> Option<bool> {
    let over = tg_ui::over::Over::page(ctx, "tg_article_discard_question");
    let mut answer = over.back().then_some(false);
    egui::Modal::new(Id::unique("tg_article_discard_question")).show(ctx, |ui| {
        ui.set_max_width(320.0);
        ui.label(tg_lang::tr::lng_iv_editor_discard_draft_sure());
        ui.add_space(10.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tg_lang::tr::lng_record_lock_discard()).clicked() {
                answer = Some(true);
            }
            if ui.button(tg_lang::tr::lng_cancel()).clicked() {
                answer = Some(false);
            }
        });
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::mock::MockHistoryStore;

    fn chat() -> PeerId {
        PeerId::from_user(1001)
    }

    fn draft_text(backend: &MockHistoryStore) -> Option<String> {
        backend
            .load_article_draft(chat())
            .map(|draft| draft.summary_text())
    }

    /// A new Article with `text` in it.
    fn writing(backend: &MockHistoryStore, text: &str) -> HistoryWidget {
        let mut widget = HistoryWidget::new();
        widget.active_peer = chat();
        widget.open_article(chat(), backend);
        let editor = widget.rich_editor_mut().expect("editor");
        let _ = editor.state_mut().insert_text(text);
        widget
    }

    #[test]
    fn an_article_is_saved_ten_seconds_after_the_last_change() {
        let mut backend = MockHistoryStore::new();
        let ctx = egui::Context::default();
        let mut widget = writing(&backend, "first");
        widget.autosave_article(&mut backend, &ctx, 100.0);
        widget.autosave_article(&mut backend, &ctx, 108.0);
        assert_eq!(draft_text(&backend), None);
        let editor = widget.rich_editor_mut().expect("editor");
        let _ = editor.state_mut().insert_text(" second");
        widget.autosave_article(&mut backend, &ctx, 109.0);
        widget.autosave_article(&mut backend, &ctx, 112.0);
        assert_eq!(
            draft_text(&backend),
            None,
            "it was changed three seconds ago"
        );
        widget.autosave_article(&mut backend, &ctx, 120.0);
        assert_eq!(draft_text(&backend).as_deref(), Some("first second"));
    }

    #[test]
    fn closing_a_new_article_saves_it_and_the_chat_opens_it_again() {
        let mut backend = MockHistoryStore::new();
        let mut widget = writing(&backend, "two hours of work");
        assert!(widget.rich_editor_mut().expect("editor").request_close());
        widget.finish_rich_editor(
            RichEditorAction::Cancel,
            chat(),
            &mut backend,
            PeerKind::User,
            1.0,
        );
        assert!(widget.rich_editor().is_none());
        assert!(widget.shows_article_draft(chat(), &backend, 2.0));
        assert!(!widget.shows_article_draft(PeerId::from_user(1002), &backend, 2.0));

        widget.open_article(chat(), &backend);
        let editor = widget.rich_editor().expect("editor");
        assert_eq!(editor.state().to_markdown().trim(), "two hours of work");
        assert!(
            !widget.shows_article_draft(chat(), &backend, 3.0),
            "the field is free while the Article is open"
        );
    }

    #[test]
    fn quitting_saves_the_open_article() {
        let mut backend = MockHistoryStore::new();
        let mut widget = writing(&backend, "two hours of work");
        widget.save_open_draft(&mut backend);
        assert_eq!(draft_text(&backend).as_deref(), Some("two hours of work"));
    }

    #[test]
    fn an_emptied_article_is_no_draft() {
        let mut backend = MockHistoryStore::new();
        let mut widget = writing(&backend, "a line");
        widget.save_open_article(&mut backend);
        assert!(draft_text(&backend).is_some());
        widget
            .rich_editor_mut()
            .expect("editor")
            .set_page(RichPage::default());
        widget.save_open_article(&mut backend);
        assert_eq!(draft_text(&backend), None);
    }
}
