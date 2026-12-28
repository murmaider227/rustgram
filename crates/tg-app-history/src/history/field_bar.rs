//! The bar above the message field: the page of a link, the edited message, the answered one, or
//! the forwarded ones. There is one bar; what comes first in this list is shown.
//!
//! Port origin: `HistoryWidget::drawField`, `mousePressEvent`, `cancelFieldAreaState`
//! (`history/history_widget.cpp`) and `DrawWebPageDataPreview`
//! (`history/view/controls/history_view_webpage_processor.cpp`).

use std::time::Duration;

use egui::{
    ColorImage, CornerRadius, CursorIcon, PointerButton, Pos2, Rect, Role, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use tg_app_core::core_types::platform_call::{PlatformCall, PlatformCallState};
use tg_app_core::info::backend::SharedMediaThumb;
use tg_lang::tr;
use tg_ui::style::{FontSpec, px};
use tg_ui::tg_style::{Icon, st};

use crate::history::backend::HistoryBackend;
use crate::history::compose::{ComposeControls, ComposeEvent, ComposeMode};
use crate::history::reply_preview::decode_reply_thumb;
use crate::history::theme::HistoryColors;

/// `st::historyReplyHeight`.
#[must_use]
pub fn field_bar_height() -> f32 {
    px(st::history_reply_height)
}

/// `st::msgServiceNameFont->height`.
const BAR_LINE: f32 = 18.0;

/// How often a picture that is still downloaded is asked for again.
const ASK_AGAIN: Duration = Duration::from_millis(250);

/// The picture of the page in the bar.
#[derive(Default)]
pub(super) struct BarPicture {
    /// The link it is of.
    link: String,
    made: Option<PlatformCall<Option<ColorImage>>>,
    texture: Option<TextureHandle>,
    ask_at: f64,
    has_none: bool,
}

impl std::fmt::Debug for BarPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BarPicture")
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

impl BarPicture {
    /// Whether the page has a picture. It is painted into `to` once it is here.
    fn show(&mut self, ui: &Ui, link: &str, to: Rect, backend: &dyn HistoryBackend) -> bool {
        if self.link != link {
            *self = Self {
                link: link.to_owned(),
                ..Self::default()
            };
        }
        if let Some(PlatformCallState::Done(image)) = self.made.as_ref().map(PlatformCall::poll) {
            self.made = None;
            self.has_none = image.is_none();
            self.texture = image.map(|image| {
                let options = TextureOptions::LINEAR;
                ui.ctx().load_texture("tg_link_bar", image, options)
            });
        }
        if let Some(texture) = &self.texture {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let image = egui::Image::new((texture.id(), to.size())).uv(uv);
            image.paint_at(ui, to);
            return true;
        }
        let now = ui.input(|i| i.time);
        if self.has_none || self.made.is_some() {
            return !self.has_none;
        }
        if now < self.ask_at {
            ui.ctx().request_repaint_after(ASK_AGAIN);
            return true;
        }
        match backend.link_page_picture(link) {
            SharedMediaThumb::Ready { bytes } => {
                let side = (to.width() * ui.ctx().pixels_per_point()).ceil() as u32;
                let work = move || decode_reply_thumb(&bytes, side, false);
                let repaint = Some(ui.ctx().clone());
                self.made = Some(PlatformCall::spawn("link-picture", repaint, work));
            }
            SharedMediaThumb::Loading { .. } => {
                self.ask_at = now + ASK_AGAIN.as_secs_f64();
                ui.ctx().request_repaint_after(ASK_AGAIN);
            }
            SharedMediaThumb::Covered { .. } | SharedMediaThumb::Unavailable => {
                self.has_none = true;
            }
        }
        !self.has_none
    }
}

/// What the bar says.
struct BarTexts {
    icon: Icon,
    title: String,
    text: String,
}

/// What a press on the bar does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pressed {
    /// The left button.
    Options,
    /// Another button, or Ctrl.
    Jump,
}

impl ComposeControls {
    /// Whether there is a bar above the field.
    #[must_use]
    pub fn has_field_bar(&self) -> bool {
        self.link_preview.is_visible() || !matches!(self.mode, ComposeMode::Normal)
    }

    fn bar_texts(&self) -> Option<BarTexts> {
        if self.link_preview.is_visible() {
            let (title, text) = match self.link_preview.page() {
                Some(page) => (page.bar_title.clone(), page.bar_text.clone()),
                None => (
                    tr::lng_preview_loading(),
                    self.link_preview.link().unwrap_or_default().to_owned(),
                ),
            };
            return Some(BarTexts {
                icon: st::history_link_icon,
                title,
                text,
            });
        }
        let (icon, title, text) = match &self.mode {
            ComposeMode::Normal => return None,
            ComposeMode::Edit {
                original_preview, ..
            } => (
                st::history_edit_icon,
                tr::lng_edit_message(),
                original_preview.clone(),
            ),
            ComposeMode::Reply {
                author,
                preview,
                quote,
                ..
            } => match quote {
                Some(quote) => (
                    st::history_quote_icon,
                    tr::lng_preview_reply_to_quote(author),
                    quote.text.clone(),
                ),
                None => (
                    st::history_reply_icon,
                    tr::lng_preview_reply_to(author),
                    preview.clone(),
                ),
            },
            ComposeMode::Forward {
                summary,
                msg_ids,
                options,
                ..
            } => (
                st::history_forward_icon,
                // `ForwardPanel::updateTexts`.
                if options.drop_author {
                    tr::lng_forward_sender_names_removed()
                } else if msg_ids.len() == 1 {
                    tr::lng_forward_title()
                } else {
                    tr::lng_forward_many_title(msg_ids.len() as i64)
                },
                summary.clone(),
            ),
        };
        Some(BarTexts { icon, title, text })
    }

    /// Paints the bar in `rect`; the cross at the right takes away what it is about, a press on
    /// the rest opens the box with the options.
    pub(super) fn show_field_bar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        colors: &HistoryColors,
        backend: Option<&dyn HistoryBackend>,
        events: &mut Vec<ComposeEvent>,
    ) {
        let Some(BarTexts { icon, title, text }) = self.bar_texts() else {
            return;
        };
        let cancel_width = px(st::history_reply_cancel.width);
        let (bar, cancel) = rect.split_left_right_at_x(rect.right() - cancel_width);
        let icon_at = st::history_reply_icon_position;
        let icon_rect = Rect::from_min_size(
            rect.min + vec2(px(icon_at.x), px(icon_at.y)),
            Vec2::splat(32.0),
        );
        tg_app_core::ui_icons::paint_style_tinted(ui.painter(), icon_rect, icon, colors.accent);

        let mut left = rect.left() + px(st::history_reply_skip);
        let side = px(st::history_reply_preview);
        let to = Rect::from_min_size(
            pos2(left, rect.center().y - side / 2.0).round(),
            Vec2::splat(side),
        );
        let link = self.link_preview.page().and(self.link_preview.link());
        if let (Some(link), Some(backend)) = (link.map(str::to_owned), backend)
            && self.bar_picture.show(ui, &link, to, backend)
        {
            left = to.right() + px(st::msg_reply_bar_skip);
        }

        let padding = st::msg_reply_padding;
        let width = (cancel.left() - px(padding.right) - left).max(20.0);
        let mut top = rect.top() + px(padding.top);
        let semibold = FontSpec::from_tg(st::msg_name_style.font);
        let normal = FontSpec::from_tg(st::default_text_style.font);
        for (line, font, color) in [
            (&title, semibold, colors.active_text_fg),
            (&text, normal, colors.text_fg),
        ] {
            let font = font.font_id();
            let line = tg_ui::elide::elide_end(ui.painter(), line, &font, width);
            let galley = ui.painter().layout_no_wrap(line, font, color);
            ui.painter().galley(pos2(left, top), galley, color);
            top += BAR_LINE;
        }

        let pressed = self.press_on_bar(ui, bar, &title);
        self.cross_of_bar(ui, cancel, colors);
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0, colors.divider),
        );
        if let Some(pressed) = pressed {
            self.pressed_bar(pressed, events);
        }
    }

    fn press_on_bar(&self, ui: &mut Ui, bar: Rect, title: &str) -> Option<Pressed> {
        let response = ui.interact(bar, self.id("tg_compose_bar"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, title));
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let other = [PointerButton::Secondary, PointerButton::Middle];
        if other.into_iter().any(|b| response.clicked_by(b))
            || (response.clicked() && ui.input(|i| i.modifiers.command))
        {
            return Some(Pressed::Jump);
        }
        response.clicked().then_some(Pressed::Options)
    }

    fn cross_of_bar(&mut self, ui: &mut Ui, rect: Rect, colors: &HistoryColors) {
        let id = self.id("tg_compose_preview_cancel");
        let response = ui.interact(rect, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Cancel compose mode"));
        let style = &st::history_reply_cancel;
        let color = if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let at = style.ripple_area_position;
            let area = Rect::from_min_size(
                rect.min + vec2(px(at.x), px(at.y)),
                Vec2::splat(px(style.ripple_area_size)),
            );
            let round = CornerRadius::same((area.width() / 2.0) as u8);
            ui.painter().rect_filled(area, round, colors.bar_bg_over);
            colors.text_fg
        } else {
            colors.sub_text_fg
        };
        tg_app_core::ui_icons::paint_style_tinted(ui.painter(), rect, style.icon, color);
        if !response.clicked() {
            return;
        }
        // `cancelFieldAreaState`: what is on top goes first.
        if self.link_preview.is_visible() {
            self.link_preview.remove();
        } else {
            self.cancel_mode();
        }
        let now_ms = (ui.input(|i| i.time) * 1000.0).max(0.0) as u64;
        self.draft_scheduler.mark_edited(now_ms);
    }

    fn pressed_bar(&self, pressed: Pressed, events: &mut Vec<ComposeEvent>) {
        let has_page = self.link_preview.page().is_some();
        match &self.mode {
            _ if self.link_preview.is_visible() => {
                // While the page is made there is nothing to choose, but for the answer below it.
                let below = matches!(
                    self.mode,
                    ComposeMode::Reply { .. } | ComposeMode::Forward { .. }
                );
                if has_page || below {
                    events.push(ComposeEvent::OpenDraftOptions);
                }
            }
            ComposeMode::Edit { msg_id, .. } => events.push(ComposeEvent::ShowInChat(*msg_id)),
            ComposeMode::Reply { msg_id, .. } if pressed == Pressed::Jump => {
                events.push(ComposeEvent::ShowInChat(*msg_id));
            }
            ComposeMode::Reply { .. } | ComposeMode::Forward { .. } => {
                events.push(ComposeEvent::OpenDraftOptions);
            }
            ComposeMode::Normal => {}
        }
    }
}
