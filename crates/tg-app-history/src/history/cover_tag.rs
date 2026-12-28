//! The tag in the middle of covered media: "18+", or what a paid photo costs.
//!
//! Port of `Media::drawSpoilerTag`, `Media::spoilerTagLink` and `Media::drawPurchasedTag`
//! (`history/view/media/history_view_media.cpp`).

use egui::{
    Color32, CornerRadius, CursorIcon, Id, Painter, Pos2, Rect, Role, Sense, Vec2, WidgetInfo,
};
use tg_app_core::core_types::dto::inline_media::CoverTag;
use tg_app_core::stand_in::types::MsgId;
use tg_lang::tag::format_count_decimal;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::st;

use super::inline_media::HistoryMediaRuntime;
use super::media::MediaInteraction;

/// `st::paidTagPadding`.
const PADDING: Vec2 = Vec2::new(16.0, 6.0);
/// `st::purchasedTagPadding`: left, top, right, bottom.
const BOUGHT_PADDING: (f32, f32, f32, f32) = (3.0, 2.0, 6.0, 2.0);
/// `st::msgDateImgDelta`.
const BOUGHT_DELTA: f32 = 4.0;
/// `mediaMenuIconStealth.width()`.
const STEALTH_ICON: f32 = 24.0;
const STAR: f32 = 14.0;
const STAR_SMALL: f32 = 11.0;
/// `creditsBg1`, the colour of a star.
const STAR_COLOR: Color32 = Color32::from_rgb(0xFF, 0xAA, 0x00);
/// `msgDateImgBg`.
const BACK: Color32 = Color32::from_black_alpha(0x7F);

/// What the tag says, as assistive technology reads it.
#[must_use]
pub fn cover_tag_text(tag: CoverTag) -> String {
    match tag {
        CoverTag::Sensitive => tr::lng_sensitive_tag(),
        CoverTag::Price(stars) => {
            let price = format!("\u{2b50}{}", format_count_decimal(stars));
            tr::lng_paid_price(&price)
        }
    }
}

/// The tag in words, for assistive technology: the star is read as what it is.
#[must_use]
pub fn cover_tag_name(tag: CoverTag) -> String {
    match tag {
        CoverTag::Sensitive => tr::lng_sensitive_tag(),
        CoverTag::Price(stars) => {
            let price = tr::lng_action_gift_for_stars(stars);
            tr::lng_paid_price(&price)
        }
    }
}

/// Paints the tag in the middle of `media` at `opacity` and returns its plate.
pub fn paint_cover_tag(painter: &Painter, media: Rect, tag: CoverTag, opacity: f32) -> Rect {
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let font = font_id_from_style(st::semibold_font);
    let line = |text: String| painter.layout_no_wrap(text, font.clone(), Color32::WHITE);
    let text = cover_tag_text(tag);
    // The star stands where the text has its emoji.
    let (before, after, icon) = match tag {
        CoverTag::Sensitive => (None, line(text), STEALTH_ICON),
        CoverTag::Price(_) => {
            let (before, after) = text.split_once('\u{2b50}').unwrap_or(("", &text));
            (Some(line(before.to_owned())), line(after.to_owned()), STAR)
        }
    };
    let icon_room = icon * if before.is_some() { 1.15 } else { 1.4 };
    let lead = before.as_ref().map_or(0.0, |galley| galley.size().x);
    let inner = Vec2::new(lead + icon_room + after.size().x, after.size().y);
    let plate = Rect::from_center_size(media.center(), inner + 2.0 * PADDING);
    let radius = (plate.height().min(plate.width()) / 2.0).round() as u8;
    painter.rect_filled(plate, CornerRadius::same(radius), BACK);
    let mut at = plate.min + PADDING;
    let middle = plate.center().y;
    if let Some(before) = before {
        let width = before.size().x;
        painter.galley(at, before, Color32::WHITE);
        at.x += width;
        let center = Pos2::new(at.x + icon / 2.0, middle);
        tg_app_core::ui_icons::paint_star(&painter, center, icon / 2.0, STAR_COLOR);
    } else {
        tg_app_core::ui_icons::paint_style_tinted(
            &painter,
            Rect::from_center_size(Pos2::new(at.x + icon / 2.0, middle), Vec2::splat(icon)),
            st::media_menu_icon_stealth,
            Color32::WHITE,
        );
    }
    at.x += icon_room;
    painter.galley(at, after, Color32::WHITE);
    plate
}

/// "⭐ 50" in the corner of paid media that is open (`Media::drawPurchasedTag`).
pub fn paint_purchased_tag(painter: &Painter, media: Rect, stars: i64) {
    let font = font_id_from_style(st::normal_font);
    let galley = painter.layout_no_wrap(format_count_decimal(stars), font, Color32::WHITE);
    let (left, top, right, bottom) = BOUGHT_PADDING;
    let size = Vec2::new(
        left + STAR_SMALL + 2.0 + galley.size().x + right,
        top + galley.size().y + bottom,
    );
    let corner = Pos2::new(media.right() - BOUGHT_DELTA, media.top() + BOUGHT_DELTA);
    let plate = Rect::from_min_size(Pos2::new(corner.x - size.x, corner.y), size);
    let radius = (size.y / 2.0).round() as u8;
    painter.rect_filled(plate, CornerRadius::same(radius), BACK);
    let center = Pos2::new(plate.left() + left + STAR_SMALL / 2.0, plate.center().y);
    tg_app_core::ui_icons::paint_star(painter, center, STAR_SMALL / 2.0, STAR_COLOR);
    let at = Pos2::new(plate.left() + left + STAR_SMALL + 2.0, plate.top() + top);
    painter.galley(at, galley, Color32::WHITE);
}

impl HistoryMediaRuntime {
    /// The tag on the media of `msg_id` while it is covered.
    #[must_use]
    pub fn cover_tag(&self, msg_id: MsgId) -> Option<CoverTag> {
        self.descriptor(msg_id)?
            .cover_tag
            .filter(|_| self.is_spoiler_hidden(msg_id))
    }

    /// Paints the tag of `msg_id` over `rect`, fading out with the cover. `None`: there is none.
    /// Nothing else is drawn in the middle of media with a tag (`paintInCenter`). `Some(true)`:
    /// the tag was clicked.
    pub fn show_cover_tag(
        &self,
        ui: &egui::Ui,
        msg_id: MsgId,
        rect: Rect,
        now_secs: f64,
    ) -> Option<bool> {
        let tag = self.descriptor(msg_id)?.cover_tag?;
        let opacity = self.spoiler_opacity(msg_id, now_secs);
        if opacity <= 0.0 {
            return None;
        }
        let plate = paint_cover_tag(ui.painter(), rect, tag, opacity);
        if !self.is_spoiler_hidden(msg_id) {
            return Some(false);
        }
        let id = Id::unique(("tg_cover_tag", msg_id.0));
        let resp = ui.interact(plate, id, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, cover_tag_name(tag)));
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        Some(resp.clicked())
    }

    /// A click on covered media: uncovers what is only under a spoiler, asks about media for
    /// adults, and pays for what costs Stars (`Media::spoilerTagLink`).
    pub fn cover_clicked(&mut self, msg_id: MsgId, now_secs: f64) -> Option<MediaInteraction> {
        match self.cover_tag(msg_id) {
            None => {
                self.reveal_spoiler(msg_id, now_secs);
                None
            }
            Some(CoverTag::Sensitive) => Some(MediaInteraction::AskSensitive(msg_id)),
            Some(CoverTag::Price(_)) => Some(MediaInteraction::OpenMedia {
                msg_id,
                album_index: None,
            }),
        }
    }
}
