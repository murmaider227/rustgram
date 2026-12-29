//! The slider for a number of Stars with the number over its knob (`PaidReactionSlider`,
//! `AddStarSelectBubble`, `payments/ui/payments_reaction_box.cpp`).

use egui::{
    Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2, WidgetInfo,
};

use crate::fonts::family_semibold;
use crate::style::{MediaSliderStyle, Size};
use crate::widgets::sliders::MediaSlider;

/// `st::paidReactSlider`: its height and the size of its knob.
const KNOB: f32 = 16.0;

/// `Ui::StarSelectDiscreterForMax`: where the slider stands for a number of Stars. Small numbers
/// have more room than big ones.
#[derive(Debug, Clone)]
pub struct Scale(Vec<(f64, i32)>);

impl Scale {
    /// The scale from one Star to `max`.
    #[must_use]
    pub fn for_max(max: i32) -> Self {
        let max = max.max(2);
        let steps: &[(f64, i32)] = match max {
            ..=40 => &[],
            41..=300 => &[(1. / 4., 10)],
            301..=600 => &[(1. / 8., 10), (1. / 2., 100)],
            601..=1_900 => &[(1. / 8., 10), (1. / 3., 100)],
            1_901..=10_000 => &[(1. / 8., 10), (1. / 3., 100), (2. / 3., 1_000)],
            _ => &[(1. / 10., 10), (1. / 6., 100), (1. / 3., 1_000)],
        };
        let mut all = vec![(0., 1)];
        all.extend_from_slice(steps);
        all.push((1., max));
        Self(all)
    }

    /// The Stars at `place`, from 0 to 1.
    #[must_use]
    pub fn stars(&self, place: f64) -> i32 {
        let place = place.clamp(0., 1.);
        let found = self.0.windows(2).find(|pair| place <= pair[1].0);
        let Some(&[(from, low), (till, high)]) = found else {
            return self.0.last().map_or(1, |(_, max)| *max);
        };
        let part = (place - from) / (till - from);
        (f64::from(low) + f64::from(high - low) * part).round() as i32
    }

    /// Where `stars` are, from 0 to 1.
    #[must_use]
    pub fn place(&self, stars: i32) -> f64 {
        let found = self.0.windows(2).find(|pair| stars <= pair[1].1);
        let Some(&[(from, low), (till, high)]) = found else {
            return 1.;
        };
        let part = f64::from(stars.max(low) - low) / f64::from(high - low);
        from + (till - from) * part
    }
}

/// How a slider looks.
#[derive(Debug, Clone)]
pub struct StarSlider<'a> {
    /// What it is for, for a screen reader.
    pub label: &'a str,
    /// The Stars at its end.
    pub max: i32,
    /// Nothing below this can be chosen.
    pub min: i32,
    /// Writes a number.
    pub format: fn(i64) -> String,
    /// A second line in the bubble.
    pub below: &'a str,
    /// The free space at both sides.
    pub padding: f32,
    /// The part up to the knob, and the bubble.
    pub active: Color32,
    /// The rest.
    pub inactive: Color32,
}

impl StarSlider<'_> {
    /// Draws the slider for `stars`; `place` is where its knob was left. Returns the number it was
    /// moved to.
    pub fn show(&self, ui: &mut Ui, place: &mut f64, stars: i32) -> Option<i32> {
        let width = ui.available_width();
        let scale = Scale::for_max(self.max);
        let has_two = !self.below.is_empty();
        let height = if has_two { 48.0 } else { 38.0 };
        let size = Vec2::new(width, height + 16.0);
        let (bubble_row, _) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter().clone();
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.add_space(self.padding);
            let style = MediaSliderStyle {
                width: KNOB,
                active_fg: self.active,
                inactive_fg: self.inactive,
                active_fg_over: self.active,
                inactive_fg_over: self.inactive,
                active_fg_disabled: self.active,
                inactive_fg_disabled: self.inactive,
                received_till_fg: self.inactive,
                seek_size: Size::new(KNOB, KNOB),
                duration_ms: 150,
                border_fg: self.active,
                border_width: 2.0,
            };
            let moved = MediaSlider::new(place, style)
                .always_display_marker(true)
                .width(width - 2.0 * self.padding)
                .show(ui);
            moved.widget_info(|| WidgetInfo::slider(true, f64::from(stars), self.label));
            let mut shown = stars;
            if moved.changed() {
                shown = scale.stars(*place).max(self.min);
                chosen = (shown != stars).then_some(shown);
            }
            let track = moved.rect;
            let knob_x =
                track.left() + KNOB / 2.0 + (track.width() - KNOB) * scale.place(shown) as f32;
            painter.circle(
                Pos2::new(knob_x, track.center().y),
                KNOB / 2.0,
                Color32::WHITE,
                Stroke::new(2.0, self.active),
            );
            let top = Pos2::new(track.left(), bubble_row.top());
            let area = Rect::from_min_size(top, Vec2::new(track.width(), height));
            self.bubble(&painter, area, knob_x, shown);
        });
        chosen
    }

    fn bubble(&self, painter: &Painter, area: Rect, knob_x: f32, stars: i32) {
        let count = painter.layout_no_wrap(
            (self.format)(i64::from(stars)),
            FontId::new(18.0, family_semibold()),
            Color32::WHITE,
        );
        let below = painter.layout_no_wrap(
            self.below.to_owned(),
            FontId::new(11.0, family_semibold()),
            Color32::WHITE,
        );
        let wide = (count.size().x + 52.0).max(below.size().x + 32.0);
        let from = (knob_x - wide / 2.0)
            .min(area.right() - wide)
            .max(area.left());
        let bubble =
            Rect::from_min_size(Pos2::new(from, area.top()), Vec2::new(wide, area.height()));
        painter.rect_filled(bubble, CornerRadius::same(19), self.active);
        let tip = knob_x.clamp(bubble.left() + 20.0, bubble.right() - 20.0);
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(tip - 9.0, bubble.bottom() - 1.0),
                Pos2::new(tip + 9.0, bubble.bottom() - 1.0),
                Pos2::new(tip, bubble.bottom() + 8.0),
            ],
            self.active,
            Stroke::NONE,
        ));
        let has_two = !self.below.is_empty();
        let middle = bubble.center().y - if has_two { 8.0 } else { 0.0 };
        let left = bubble.center().x - (count.size().x + 26.0) / 2.0;
        paint_white_star(painter, Pos2::new(left + 10.0, middle), 9.0);
        let at = Pos2::new(left + 23.0, middle - count.size().y / 2.0);
        painter.galley(at, count, Color32::WHITE);
        if has_two {
            let at = Pos2::new(bubble.center().x - below.size().x / 2.0, middle + 9.0);
            painter.galley(at, below, Color32::WHITE);
        }
    }
}

/// A white star with rounded points.
pub fn paint_white_star(painter: &Painter, center: Pos2, radius: f32) {
    let corner = |at: usize| {
        let angle = std::f32::consts::PI * (at as f32 / 5.0 - 0.5);
        let radius = if at.is_multiple_of(2) {
            radius
        } else {
            radius * 0.5
        };
        center + radius * Vec2::angled(angle)
    };
    // From the middle: egui fills only shapes without corners that go in.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, Color32::WHITE);
    for at in 0..10 {
        mesh.colored_vertex(corner(at), Color32::WHITE);
        mesh.add_triangle(0, at as u32 + 1, (at as u32 + 1) % 10 + 1);
    }
    painter.add(mesh);
    let outline: Vec<Pos2> = (0..10).map(corner).collect();
    painter.add(egui::Shape::closed_line(
        outline,
        Stroke::new(1.0, Color32::WHITE),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_has_the_steps_of_telegram_desktop() {
        let scale = Scale::for_max(10_000);
        let stars = [0.0, 1. / 8., 1. / 3., 2. / 3., 1.0].map(|place| scale.stars(place));
        assert_eq!(stars, [1, 10, 100, 1_000, 10_000]);
        for max in [2, 40, 41, 300, 600, 1_900, 2_500, 10_000, 100_000] {
            let scale = Scale::for_max(max);
            assert_eq!((scale.stars(0.0), scale.stars(1.0)), (1, max));
            for stars in [1, 2, 7, 10, 50, 100, 777, 1_000, 9_999] {
                if stars <= max {
                    assert_eq!(scale.stars(scale.place(stars)), stars, "of {max}");
                }
            }
        }
    }
}
