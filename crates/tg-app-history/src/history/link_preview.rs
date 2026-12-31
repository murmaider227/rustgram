//! The block of a web page inside a bubble: site name, title, up to three lines of description,
//! the picture small at the right or large below, and the button ("INSTANT VIEW").
//!
//! Port of `HistoryView::WebPage` (`history/view/media/history_view_web_page.cpp`): the sizes of
//! `countOptimalSize` / `countCurrentSize` and the order of `draw`.

use std::sync::Arc;

use egui::epaint::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Color32, FontId, Galley, Painter, Pos2, Rect, Vec2};
use tg_app_core::history::sections_model::LinkPreviewData;
use tg_ui::tg_style::st;

/// `UnitedLineHeight()`: the larger of `webPageTitleFont` and `webPageDescriptionFont`.
pub(super) const LINE: f32 = 18.0;
/// `historyPagePreview.padding: margins(10px, 5px, 7px, 7px)`.
const PAD_LEFT: f32 = 10.0;
const PAD_TOP: f32 = 5.0;
const PAD_RIGHT: f32 = 7.0;
const PAD_BOTTOM: f32 = 7.0;
/// `webPagePhotoDelta: 8px`.
const PHOTO_DELTA: f32 = 8.0;
/// `mediaInBubbleSkip: 5px`.
const MEDIA_SKIP: f32 = 5.0;
/// `historyPageButtonHeight: 36px`.
const BUTTON_HEIGHT: f32 = 36.0;
/// `linesMax` of `WebPage::countCurrentSize`: site name, title and description together.
const LINES_MAX: usize = 5;
/// `maxMediaSize: 430px`.
const MAX_MEDIA: f32 = 430.0;
/// A picture is never narrower than this in a bubble (`minPhotoSize: 100px`).
const MIN_MEDIA: f32 = 100.0;

/// Colours of a preview block.
#[derive(Debug, Clone, Copy)]
pub(super) struct PreviewColors {
    /// The bar and the button.
    pub accent: Color32,
    /// The site name.
    pub name: Color32,
    pub text: Color32,
}

/// A preview block measured at one width. Places are from its top left corner.
#[derive(Debug)]
pub(super) struct PreviewLayout {
    /// The lines of text with their tops.
    lines: Vec<(f32, Arc<Galley>, Color32)>,
    /// Where the picture goes.
    pub photo: Option<Rect>,
    /// The picture is the small one at the right.
    pub small_photo: bool,
    /// Its top, its words, and whether the lightning of an Instant View goes before them.
    button: Option<(f32, Arc<Galley>, bool)>,
    pub size: Vec2,
    /// The width the block would like to have (`countOptimalSize`).
    pub optimal_width: f32,
}

/// Room of `st::historyIvIcon` before the words of the button (`Ui::Text::IconEmoji`).
fn iv_icon_width() -> f32 {
    let icon = &st::history_iv_icon;
    crate::history::look::icon_size(icon.icon).x
        + (icon.padding.left.raw() + icon.padding.right.raw()) as f32
}

fn semibold() -> FontId {
    FontId::new(13.0, tg_ui::fonts::family_semibold())
}

fn text_block(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    max_rows: usize,
) -> Arc<Galley> {
    let format = TextFormat {
        font_id: font,
        color,
        line_height: Some(LINE),
        ..TextFormat::default()
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping {
        max_width: width.max(20.0),
        max_rows,
        ..TextWrapping::default()
    };
    painter.layout_job(job)
}

fn height(galley: &Galley) -> f32 {
    galley.rows.len() as f32 * LINE
}

/// `ArticleThumbWidth`: never wider than high.
fn thumb_width((width, height): (i32, i32), thumb_height: f32) -> f32 {
    if height <= 0 {
        return 1.0;
    }
    (thumb_height * width as f32 / height as f32).clamp(1.0, thumb_height)
}

/// Lays the block of `page` out in `width` pixels (`WebPage::countCurrentSize`).
pub(super) fn layout(
    painter: &Painter,
    page: &LinkPreviewData,
    width: f32,
    colors: PreviewColors,
) -> PreviewLayout {
    let inner = (width - PAD_LEFT - PAD_RIGHT).max(40.0);
    let photo_size = page.photo.as_ref().map(|photo| (photo.width, photo.height));
    let small = photo_size.filter(|_| !page.large_media);
    // The site name is a link; without one the title is (`tr::link(title, url)`).
    let title_color = if page.site_name.is_empty() {
        colors.name
    } else {
        colors.text
    };
    let site = (!page.site_name.is_empty())
        .then(|| text_block(painter, &page.site_name, semibold(), colors.name, inner, 1));
    let texts = |wrap: f32| {
        let title = (!page.title.is_empty())
            .then(|| text_block(painter, &page.title, semibold(), title_color, wrap, 2));
        let used = usize::from(site.is_some()) + title.as_ref().map_or(0, |t| t.rows.len());
        let description = (!page.description.is_empty()).then(|| {
            let font = FontId::proportional(13.0);
            let rest = LINES_MAX.saturating_sub(used).max(1);
            text_block(
                painter,
                page.description.trim(),
                font,
                colors.text,
                wrap,
                rest,
            )
        });
        (title, description)
    };
    let text_height = |title: &Option<Arc<Galley>>, description: &Option<Arc<Galley>>| {
        site.as_ref().map_or(0.0, |_| LINE)
            + title.as_deref().map_or(0.0, height)
            + description.as_deref().map_or(0.0, height)
    };

    let mut photo = None;
    let (title, description) = match small {
        Some(size) => {
            // The picture is as high as the text beside it, in whole lines.
            let mut side = LINE * LINES_MAX as f32;
            loop {
                let photo_w = thumb_width(size, side).max(LINE);
                let (title, description) = texts(inner - PHOTO_DELTA - photo_w);
                if text_height(&title, &description) >= side || side <= 2.0 * LINE {
                    let left = PAD_LEFT + inner - photo_w;
                    photo = Some(Rect::from_min_size(
                        Pos2::new(left, PAD_TOP),
                        Vec2::new(photo_w, side),
                    ));
                    break (title, description);
                }
                side -= LINE;
            }
        }
        None => texts(inner),
    };

    let wrap = small.map_or(inner, |_| {
        inner - PHOTO_DELTA - photo.map_or(0.0, |rect: Rect| rect.width())
    });
    let mut widest = 0.0_f32;
    for (text, font) in [
        (&page.site_name, semibold()),
        (&page.title, semibold()),
        (&page.description, FontId::proportional(13.0)),
    ] {
        if !text.is_empty() {
            let line = painter.layout_no_wrap(text.clone(), font, colors.text);
            widest = widest.max(line.size().x);
        }
    }
    let mut optimal_width = widest + (inner - wrap);
    let mut top = PAD_TOP;
    let mut lines = Vec::new();
    for (galley, color) in [
        (site.clone(), colors.name),
        (title, title_color),
        (description, colors.text),
    ] {
        if let Some(galley) = galley {
            let lines_height = height(&galley);
            lines.push((top, galley, color));
            top += lines_height;
        }
    }
    if let (Some((w, h)), None) = (photo_size, small) {
        if !lines.is_empty() {
            top += MEDIA_SKIP;
        }
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let shown_w = inner.min(w.clamp(MIN_MEDIA, MAX_MEDIA));
        let shown_h = (shown_w * h / w).clamp(MIN_MEDIA.min(shown_w), MAX_MEDIA);
        photo = Some(Rect::from_min_size(
            Pos2::new(PAD_LEFT, top),
            Vec2::new(shown_w, shown_h.floor()),
        ));
        optimal_width = optimal_width.max(w.clamp(MIN_MEDIA, MAX_MEDIA));
        top += shown_h.floor();
    } else if let Some(rect) = photo {
        top = top.max(rect.bottom());
    }
    top += PAD_BOTTOM;
    let button = page.button.as_ref().map(|text| {
        let galley = text_block(painter, text, semibold(), colors.accent, inner, 1);
        let instant_view = *text == tg_lang::tr::lng_view_button_iv().to_uppercase();
        let icon = if instant_view { iv_icon_width() } else { 0.0 };
        optimal_width = optimal_width.max(icon + galley.size().x);
        (top, galley, instant_view)
    });
    if button.is_some() {
        top += BUTTON_HEIGHT;
    }
    PreviewLayout {
        lines,
        photo,
        small_photo: small.is_some(),
        button,
        size: Vec2::new(width, top.ceil()),
        optimal_width: optimal_width.ceil() + PAD_LEFT + PAD_RIGHT,
    }
}

/// Draws the text and the button of the block; the picture is the caller's.
pub(super) fn paint_texts(painter: &Painter, layout: PreviewLayout, block: Rect, accent: Color32) {
    for (top, galley, color) in layout.lines {
        painter.galley(block.min + Vec2::new(PAD_LEFT, top), galley, color);
    }
    if let Some((top, galley, instant_view)) = layout.button {
        let line = Rect::from_min_max(
            Pos2::new(block.left() + PAD_LEFT, block.top() + top),
            Pos2::new(block.right() - PAD_RIGHT, block.top() + top + 1.0),
        );
        painter.rect_filled(line, 0.0, accent.gamma_multiply(0.3));
        let icon_width = if instant_view { iv_icon_width() } else { 0.0 };
        let width = icon_width + galley.size().x.ceil();
        let at = Pos2::new(
            line.left() + ((line.width() - width) / 2.0).trunc(),
            line.top() + st::history_page_button_padding.top.raw() as f32,
        );
        if instant_view {
            let icon = &st::history_iv_icon;
            let size = crate::history::look::icon_size(icon.icon);
            let pad = Vec2::new(
                icon.padding.left.raw() as f32,
                icon.padding.top.raw() as f32,
            );
            tg_app_core::ui_icons::paint_style_tinted(
                painter,
                Rect::from_min_size(at + pad, size),
                icon.icon,
                accent,
            );
        }
        painter.galley(at + Vec2::new(icon_width, 0.0), galley, accent);
    }
}
