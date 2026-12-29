//! What the cover of the own profile has besides its photo and name: the pinned gifts around the
//! photo (`TopBar::setupPinnedToTopGifts`) and the box about the rating (`AboutRatingBox`,
//! `ui/controls/stars_rating.cpp`).

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Ui, Vec2};
use tg_app_core::info::own_profile::{Rating, RatingDetails};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_payments::star_gifts::PeerGiftsFilter;
use tg_ui::fonts::font_id_from_style;
use tg_ui::layers::BoxButton;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;

use crate::info::backend::InfoBackend;
use crate::info::peer_gift_box::{Card, feature, text};
use crate::info::peer_gifts::{ListLoad, unique_of};
use crate::payments::backend::ReceivedGiftItem;
use crate::payments::gift_card::paint_gift_sticker;
use crate::payments::ui_helpers::rgb_to_color32;

/// `kMaxPinnedToTopGifts`.
const GIFTS_MAX: usize = 6;
/// `st::infoProfileTopBarGiftSize`.
const GIFT_SIDE: f32 = 20.0;

/// The gifts around the photo.
#[derive(Debug, Default)]
pub(super) struct CoverGifts {
    of: Option<PeerId>,
    last_frame: u64,
    load: ListLoad<Vec<ReceivedGiftItem>>,
    is_here: bool,
    pub(super) gifts: Vec<ReceivedGiftItem>,
}

impl CoverGifts {
    /// Asks for them when the page opens (`recentSharedGifts().request`).
    pub(super) fn sync(
        &mut self,
        ctx: &egui::Context,
        peer: PeerId,
        backend: &mut dyn InfoBackend,
    ) {
        let frame = ctx.cumulative_frame_nr();
        let was_open = self.last_frame + 2 >= frame && self.of == Some(peer);
        self.last_frame = frame;
        if !was_open {
            let old = std::mem::take(self);
            self.last_frame = frame;
            self.of = Some(peer);
            if old.of == Some(peer) {
                self.gifts = old.gifts;
            }
        }
        if let Some(gifts) = self.load.take(backend) {
            self.gifts = gifts;
            self.is_here = true;
        }
        if self.is_here || self.load.refused.is_some() {
            return;
        }
        self.load.ask(ctx, backend, move |gifts| {
            let worn = gifts.gift_rights(peer).worn;
            let slice = gifts.gifts_slice(peer, &PeerGiftsFilter::default(), "")?;
            // The pinned ones are the first of the list.
            let on_top = slice.gifts.into_iter().filter(|item| {
                let unique = unique_of(item);
                item.saved.pinned && unique.is_some_and(|gift| Some(gift.id) != worn)
            });
            Ok(on_top.take(GIFTS_MAX).collect())
        });
    }
}

/// `TopBar::calculateGiftPosition` of a cover that is not collapsed.
fn gift_place(position: usize, cover: Rect, photo: Rect) -> Pos2 {
    let photo_at = photo.translate(-cover.min.to_vec2());
    let (c, w, h) = (photo_at.center(), photo_at.width(), photo_at.height());
    let (x, y) = match position {
        0 => (c.x / 2.0 - 15.0, c.y - 13.0),
        1 => (c.x * 2.0 / 3.0 - 4.0, photo_at.top() - 4.0),
        2 => (c.x * 2.0 / 3.0 - 9.0, photo_at.top() + h - 16.0),
        3 => (c.x + w / 2.0 + 50.0, c.y - 13.0),
        4 => (c.x + w / 3.0 + 30.0, photo_at.top() - 4.0),
        _ => (c.x + w / 3.0 + 40.0, photo_at.top() + h - 13.0),
    };
    cover.min + Vec2::new(x, y)
}

/// Draws the gifts; returns the number of the one that was clicked.
pub(super) fn show_gifts(
    ui: &Ui,
    cover: Rect,
    photo: Rect,
    gifts: &[ReceivedGiftItem],
) -> Option<usize> {
    let mut clicked = None;
    // Not the same places in every profile, but always the same in one.
    let first = gifts.first().and_then(unique_of);
    let turn = first.map_or(0, |gift| gift.number.unsigned_abs() as usize);
    for (index, item) in gifts.iter().take(GIFTS_MAX).enumerate() {
        let Some(gift) = unique_of(item) else {
            continue;
        };
        let at = gift_place((turn + index) % GIFTS_MAX, cover, photo);
        let painter = ui.painter().with_clip_rect(cover.intersect(ui.clip_rect()));
        glow(&painter, at, rgb_to_color32(gift.backdrop.center_color));
        let place = Rect::from_center_size(at, Vec2::splat(GIFT_SIDE));
        paint_gift_sticker(ui, &painter, place, gift.model.document_id.0);
        let id = ui.make_persistent_id(("info_cover_gift", gift.id));
        let resp = ui.interact(place, id, Sense::click());
        resp.widget_info(|| {
            let name = format!(
                "{}: {} #{}",
                tr::lng_profile_action_short_gift(),
                gift.title,
                gift.number
            );
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

/// The colour of the backdrop that fades away around a gift.
fn glow(painter: &egui::Painter, at: Pos2, center: Color32) {
    const SECTORS: u32 = 24;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(at, center);
    for sector in 0..SECTORS {
        let turn = sector as f32 / SECTORS as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(at + GIFT_SIDE * Vec2::angled(turn), Color32::TRANSPARENT);
        mesh.add_triangle(0, 1 + sector, 1 + (sector + 1) % SECTORS);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The open box about the rating.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RatingBox {
    details: RatingDetails,
    /// The rating that is coming is shown.
    future: bool,
}

/// `BubbleTextFactory`: a long number in short, both of a pair the same way.
fn short_count(count: i32, scale: i32) -> String {
    let tenths = |part: i32| {
        let tenths = count / part;
        match tenths % 10 {
            0 => (tenths / 10).to_string(),
            rest => format!("{}.{}", tenths / 10, rest.abs()),
        }
    };
    match scale {
        ..10_000 => tg_lang::tag::format_count_decimal(i64::from(count)),
        10_000..10_000_000 => format!("{}K", tenths(100)),
        _ => format!("{}M", tenths(100_000)),
    }
}

/// `FillRatingLimit`: how far the bar is, `0..=1`.
fn bar_part(rating: Rating) -> f32 {
    let (from, till) = (rating.this_level_stars, rating.next_level_stars);
    if rating.level < 0 {
        0.5
    } else if till <= from {
        // The last level has nothing after it.
        1.0
    } else {
        let part = f64::from(rating.stars.saturating_sub(from)) / f64::from(till - from);
        part.clamp(0.0, 1.0) as f32
    }
}

impl RatingBox {
    pub(super) const fn new(details: RatingDetails) -> Self {
        Self {
            details,
            future: false,
        }
    }

    /// Draws it. Returns whether it stays open.
    pub(super) fn show(&mut self, ctx: &egui::Context, now: i32, colors: &dyn Colors) -> bool {
        let pending = self.details.pending;
        let shown = match pending {
            Some((rating, _)) if self.future => rating,
            _ => self.details.now,
        };
        let is_negative = self.details.now.level < 0;
        let done = tr::lng_stars_rating_understood();
        let card = Card {
            number: u64::MAX,
            title: String::new(),
            buttons: vec![BoxButton::default_btn("done", done)],
            wide: true,
            ready: true,
            busy: false,
        };
        let mut switched = false;
        let body = |ui: &mut Ui| {
            show_bar(ui, shown, colors);
            ui.add_space(12.0);
            if is_negative {
                let owed = i64::from(self.details.now.stars).abs();
                let line = tr::lng_stars_rating_negative_your(owed);
                text(ui, &line, "attentionButtonFg", true, colors);
                ui.add_space(8.0);
            }
            let title = if self.future {
                tr::lng_stars_rating_future()
            } else {
                tr::lng_stars_rating_title()
            };
            text(ui, &format!("**{title}**"), "windowBoldFg", true, colors);
            if let Some((rating, date)) = pending {
                let days = (date.saturating_sub(now).saturating_add(43_200) / 86_400).max(1);
                let when = tr::lng_stars_rating_updates(i64::from(days));
                let more = i64::from(rating.stars) - i64::from(self.details.now.stars);
                let line = tr::lng_stars_rating_pending(more, &when, "");
                text(ui, line.trim_end(), "windowSubTextFg", true, colors);
                let link = if self.future {
                    tr::lng_stars_rating_pending_back("\u{203A}")
                } else {
                    tr::lng_stars_rating_pending_preview("\u{203A}")
                };
                ui.vertical_centered(|ui| {
                    let label = egui::RichText::new(link)
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowActiveTextFg"));
                    switched = ui.link(label).clicked();
                });
            }
            ui.add_space(6.0);
            let about = tr::lng_stars_rating_about_your();
            text(ui, &about, "windowFg", true, colors);
            ui.add_space(12.0);
            let added = format!("{}:", tr::lng_stars_rating_added());
            let deducted = format!("{}:", tr::lng_stars_rating_deducted());
            feature(
                ui,
                st::menu_icon_rating_gifts,
                &tr::lng_stars_title_gifts_telegram(),
                &tr::lng_stars_about_gifts_telegram(&added),
                colors,
            );
            feature(
                ui,
                st::menu_icon_rating_users,
                &tr::lng_stars_title_gifts_users(),
                &tr::lng_stars_about_gifts_users(&added),
                colors,
            );
            feature(
                ui,
                st::menu_icon_rating_refund,
                &tr::lng_stars_title_refunds(),
                &tr::lng_stars_about_refunds(&deducted),
                colors,
            );
        };
        let clicked = card.show(ctx, colors, |_| {}, body);
        if switched {
            self.future = !self.future;
        }
        clicked.is_none()
    }
}

/// The points over the bar with this level and the next one.
fn show_bar(ui: &mut Ui, rating: Rating, colors: &dyn Colors) {
    const SIDE: f32 = 24.0;
    const HEIGHT: f32 = 28.0;
    let bubble_h = 32.0;
    let size = Vec2::new(ui.available_width(), 20.0 + bubble_h + 10.0 + HEIGHT);
    let (area, resp) = ui.allocate_exact_size(size, Sense::hover());
    let bar = Rect::from_min_max(
        Pos2::new(area.left() + SIDE, area.bottom() - HEIGHT),
        Pos2::new(area.right() - SIDE, area.bottom()),
    );
    let is_negative = rating.level < 0;
    let ink = colors.color(if is_negative {
        "attentionButtonFg"
    } else {
        "windowBgActive"
    });
    let scale = rating.stars;
    let points = short_count(rating.stars, scale);
    let next = (rating.next_level_stars > 0)
        .then(|| format!("/{}", short_count(rating.next_level_stars, scale)));
    let points = format!("{points}{}", next.unwrap_or_default());
    let (left, right) = if is_negative {
        (String::new(), tr::lng_stars_rating_negative_label())
    } else {
        let level = |level: i32| tr::lng_boost_level(i64::from(level));
        (level(rating.level), level(rating.level.saturating_add(1)))
    };
    let said = format!("{left} {right}: {points}");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.trim()));
    let round = CornerRadius::same((HEIGHT / 2.0) as u8);
    let painter = ui.painter();
    painter.rect_filled(bar, round, colors.color("windowBgOver"));
    let edge = bar.left() + bar.width() * bar_part(rating);
    let full = Rect::from_min_max(bar.min, Pos2::new(edge, bar.bottom()));
    painter
        .with_clip_rect(full.intersect(ui.clip_rect()))
        .rect_filled(bar, round, ink);
    let font = font_id_from_style(st::semibold_font);
    let rest = Rect::from_min_max(Pos2::new(edge, bar.top()), bar.max);
    // The words change their colour where the bar ends.
    for (part, color) in [(full, "windowFgActive"), (rest, "windowBoldFg")] {
        let painter = painter.with_clip_rect(part.intersect(ui.clip_rect()));
        let color = colors.color(color);
        for (x, align, words) in [
            (bar.left() + 12.0, Align2::LEFT_CENTER, &left),
            (bar.right() - 12.0, Align2::RIGHT_CENTER, &right),
        ] {
            let at = Pos2::new(x, bar.center().y);
            painter.text(at, align, words, font.clone(), color);
        }
    }
    let white = colors.color("windowFgActive");
    let words = painter.layout_no_wrap(points, font, white);
    let size = Vec2::new(words.size().x + 28.0, bubble_h);
    let half = size.x / 2.0;
    let x = edge.clamp(
        bar.left() + half,
        (bar.right() - half).max(bar.left() + half),
    );
    let bubble = Rect::from_center_size(Pos2::new(x, bar.top() - 10.0 - bubble_h / 2.0), size);
    painter.rect_filled(bubble, CornerRadius::same((bubble_h / 2.0) as u8), ink);
    let tip = Pos2::new(
        edge.clamp(bubble.left() + 16.0, bubble.right() - 16.0),
        bar.top() - 3.0,
    );
    let foot = Vec2::new(7.0, 8.0);
    let points = vec![tip, tip - foot, tip + Vec2::new(foot.x, -foot.y)];
    painter.add(egui::Shape::convex_polygon(points, ink, egui::Stroke::NONE));
    painter.galley(bubble.center() - words.size() / 2.0, words, white);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_shows_how_far_the_next_level_is() {
        let rating = |level, stars, this_level_stars, next_level_stars| Rating {
            level,
            stars,
            this_level_stars,
            next_level_stars,
        };
        assert!((bar_part(rating(3, 150, 100, 200)) - 0.5).abs() < 1e-6);
        assert!(bar_part(rating(3, 100, 100, 200)).abs() < 1e-6);
        assert!((bar_part(rating(90, 500, 500, 0)) - 1.0).abs() < 1e-6);
        assert!((bar_part(rating(-1, -40, 0, 0)) - 0.5).abs() < 1e-6);
        // Numbers that do not fit each other are no reason to leave the bar.
        assert!(bar_part(rating(3, 50, 100, 200)).abs() < 1e-6);
        assert_eq!(short_count(12_340, 12_340), "12.3K");
        assert_eq!(short_count(20_000, 12_340), "20K");
        assert_eq!(short_count(950, 950), "950");
    }

    #[test]
    fn the_gifts_are_beside_the_photo_and_beside_each_other() {
        let cover = Rect::from_min_size(Pos2::new(300.0, 40.0), Vec2::new(392.0, 240.0));
        let photo = Rect::from_min_size(Pos2::new(456.0, 72.0), Vec2::splat(80.0));
        let places: Vec<Rect> = (0..GIFTS_MAX)
            .map(|at| gift_place(at, cover, photo))
            .map(|at| Rect::from_center_size(at, Vec2::splat(GIFT_SIDE)))
            .collect();
        for (index, place) in places.iter().enumerate() {
            assert!(cover.contains_rect(*place), "{index}: {place:?}");
            let away = place.center().distance(photo.center());
            assert!(away > 45.0, "{index} is on the photo");
            for other in &places[index + 1..] {
                assert!(!place.intersects(*other), "{index}");
            }
        }
    }
}
