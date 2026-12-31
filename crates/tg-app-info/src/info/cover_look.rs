//! What a person put on the cover of the profile: colours, the emoji around the photo, the ring of
//! stories and the level of the rating (`info/profile/info_profile_top_bar.cpp`,
//! `ui/effects/outline_segments.cpp`, `ui/controls/stars_rating.cpp`).

use egui::epaint::PathStroke;
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use tg_app_core::info::own_profile::CoverLook;
use tg_ui::fonts::family_semibold;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::Colors;
use tg_ui::style::px;
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::ColorsResolver;

/// `kMinContrast` of `TopBar::adjustColors`.
const MIN_CONTRAST: f32 = 5.5;
/// `st::infoProfileTopBarPhotoBgShift`: the bright spot is behind the photo.
const PHOTO_BG_SHIFT: f32 = 55.0;
/// `kOutlineSegmentsMax`.
const RING_PARTS_MAX: usize = 50;

fn rgb(color: u32) -> Color32 {
    Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
}

/// Whether the theme is a dark one.
pub(super) fn is_night(colors: &dyn Colors) -> bool {
    let bg = colors.color("windowBg");
    u32::from(bg.r()) + u32::from(bg.g()) + u32::from(bg.b()) < 384
}

/// `Ui::CountContrast`.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let part = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The colours of the texts and buttons on the cover (`TopBar::adjustColors`, `mapActionStyle`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CoverInk {
    /// The outer colour, when the cover has one.
    pub edge: Option<Color32>,
    pub title: Color32,
    pub status: Color32,
    /// The buttons under the status: background and text.
    pub button: Option<(Color32, Color32)>,
}

impl CoverInk {
    pub(super) fn new(look: Option<&CoverLook>, colors: &dyn Colors) -> Self {
        let set = look.and_then(|look| look.colors(is_night(colors)));
        let worn = look.and_then(|look| look.worn);
        let edge = worn.map(|worn| rgb(worn.edge));
        let edge = edge.or_else(|| set.map(|set| rgb(set.bg[0])));
        let (title, status) = (
            colors.color("windowBoldFg"),
            colors.color("windowSubTextFg"),
        );
        let Some(back) = edge else {
            return Self {
                edge,
                title,
                status,
                button: None,
            };
        };
        let title_is_hard = contrast(title, back) < MIN_CONTRAST;
        let white = colors.color("groupCallMembersFg");
        // `BlendColors(edge, black, infoProfileTopBarActionButtonBgOpacity)`.
        let button = back.lerp_to_gamma(Color32::BLACK, 0.16);
        let is_light =
            0.299 * f32::from(back.r()) + 0.587 * f32::from(back.g()) + 0.114 * f32::from(back.b())
                > 186.0;
        let own = Self {
            edge,
            title: if title_is_hard { white } else { title },
            status: if title_is_hard || contrast(status, back) < MIN_CONTRAST {
                colors.color("groupCallVideoSubTextFg")
            } else {
                status
            },
            button: Some((button, if is_light { Color32::BLACK } else { white })),
        };
        match worn.map(|worn| rgb(worn.text)) {
            Some(text) => Self {
                title: text,
                status: text,
                ..own
            },
            None => own,
        }
    }
}

/// `TopBar::paintEvent`: one colour, or `CreateTopBgGradient` (the inner colour behind the photo).
pub(super) fn paint_background(
    painter: &Painter,
    (rect, corners): (Rect, CornerRadius),
    look: &CoverLook,
    night: bool,
) {
    let (edge, inner) = match (look.worn, look.colors(night)) {
        (Some(worn), _) => (worn.edge, Some(worn.center)),
        (None, Some(set)) => (set.bg[0], set.bg.get(1).copied()),
        (None, None) => return,
    };
    let edge = rgb(edge);
    painter.rect_filled(rect, corners, edge);
    let Some(inner) = inner else {
        return;
    };
    const SECTORS: u32 = 48;
    let center = rect.center() - Vec2::new(0.0, PHOTO_BG_SHIFT);
    let radius = rect.height() / 2.0;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, rgb(inner));
    for sector in 0..SECTORS {
        let turn = sector as f32 / SECTORS as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + radius * Vec2::angled(turn), edge);
        mesh.add_triangle(0, 1 + sector, 1 + (sector + 1) % SECTORS);
    }
    let clip = rect.intersect(painter.clip_rect());
    painter.with_clip_rect(clip).add(Shape::mesh(mesh));
}

/// `GenerateAnimatedPattern`: the middles of the emoji around `photo` and their sizes.
fn pattern_points(photo: Rect) -> [(Pos2, f32); 18] {
    let pad = |value: f32| value * 0.8;
    let (p8, p12, p16, p24, p48, p96) = (
        pad(8.0),
        pad(12.0),
        pad(16.0),
        pad(24.0),
        pad(48.0),
        pad(96.0),
    );
    let (c, half, quarter) = (photo.center(), photo.width() / 2.0, photo.height() / 4.0);
    let cos = |degrees: f32| degrees.to_radians().cos();
    let r48 = (p48 + half) * cos(120.0);
    let r16 = (p16 + half) * cos(160.0);
    let (left, right, top, bottom) = (photo.left(), photo.right(), photo.top(), photo.bottom());
    let at = Pos2::new;
    [
        (at(c.x, top - p24), 20.0),
        (at(c.x, bottom + p24), 20.0),
        (at(left - p16, c.y - quarter - p8), 23.0),
        (at(right + p16, c.y - quarter - p8), 18.0),
        (at(left - p16, c.y + quarter + p8), 24.0),
        (at(right + p16 - 4.0, c.y + quarter + p8), 24.0),
        (at(left - p48, c.y), 19.0),
        (at(right + p48, c.y), 19.0),
        (at(c.x + r48, top - p48 + p12), 17.0),
        (at(c.x - r48, top - p48 + p12), 17.0),
        (at(c.x + r48, bottom + p48 - p12), 20.0),
        (at(c.x - r48, bottom + p48 - p12), 20.0),
        (at(left - p48 - p8, c.y + r16), 20.0),
        (at(right + p48 + p8, c.y + r16), 19.0),
        (at(left - p48 - p8, c.y - r16), 21.0),
        (at(right + p48 + p8, c.y - r16), 18.0),
        (at(left - p96, c.y), 19.0),
        (at(right + p96, c.y), 19.0),
    ]
}

/// How strong an emoji of the pattern is: weaker away from the photo and under it.
fn pattern_alpha(photo: Rect, at: Pos2) -> f32 {
    let far = (at.distance(photo.center()) / (photo.width() * 2.0)).clamp(0.0, 1.0);
    let below = at.y - (photo.bottom() + 8.0);
    let under = 1.0 - (below / 56.0).clamp(0.0, 1.0);
    (1.0 - far) * 0.5 * under
}

/// `CalculatePatternColors`.
fn pattern_tint(look: &CoverLook, night: bool) -> Color32 {
    if let Some(worn) = look.worn {
        let (own, edge) = (rgb(worn.pattern), rgb(worn.edge));
        let part = if night { 140.0 } else { 160.0 } / 255.0;
        let dark = own.lerp_to_gamma(Color32::BLACK, part);
        if contrast(dark, edge) > contrast(own, edge) {
            dark
        } else {
            own
        }
    } else if look.colors(night).is_some() {
        Color32::from_black_alpha(204)
    } else {
        let base = if night { 128 } else { 77 };
        Color32::from_rgba_unmultiplied(base, base, base, 153)
    }
}

/// `TopBar::paintAnimatedPattern`. Paints nothing until the emoji is here.
pub(super) fn paint_pattern(
    painter: &Painter,
    photo: Rect,
    emoji_id: u64,
    look: &CoverLook,
    night: bool,
) {
    use crate::dialogs::emoji_status::{StatusLoops, is_loaded, paint_status};
    if !is_loaded(emoji_id) {
        return;
    }
    let tint = pattern_tint(look, night);
    for (at, size) in pattern_points(photo) {
        let tint = tint.gamma_multiply(pattern_alpha(photo, at));
        paint_status(
            painter,
            egui::Id::unique("cover_pattern"),
            emoji_id,
            Rect::from_center_size(at, Vec2::splat(size * 0.91)),
            tint,
            0.0,
            StatusLoops::Forever,
        );
    }
}

/// The parts of the ring as angles in radians, clockwise from the top (`PaintOutlineSegments`).
fn ring_arcs(count: usize) -> Vec<(f32, f32)> {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let count = count.min(RING_PARTS_MAX);
    if count < 2 {
        return vec![(-FRAC_PI_2, TAU - FRAC_PI_2); count];
    }
    // 160 of the 5760 parts of a circle.
    let small = 10.0_f32.to_radians();
    let separator = if TAU > 1.1 * small * count as f32 {
        small
    } else {
        TAU / (count as f32 * 1.1)
    };
    let length = TAU / count as f32 - separator;
    let start = |i: usize| -FRAC_PI_2 + separator / 2.0 + i as f32 * (length + separator);
    (0..count).map(|i| (start(i), start(i) + length)).collect()
}

/// `TopBar::paintStoryOutline`: one part for each story, the ones not seen yet thicker.
pub(super) fn paint_ring(painter: &Painter, photo: Rect, look: &CoverLook, colors: &dyn Colors) {
    let ring = &look.story_ring;
    // `padding + outlineWidth / 2` around the photo.
    let radius = photo.width() / 2.0 + 5.0;
    let set = look.colors(is_night(colors));
    let own = set.filter(|set| set.story.len() > 1);
    let (from, till) = own.map_or(
        (
            colors.color("groupCallLive1"),
            colors.color("groupCallMuted1"),
        ),
        |set| (rgb(set.story[0]), rgb(set.story[1])),
    );
    let edge = set.filter(|_| own.is_none()).map(|set| rgb(set.bg[0]));
    let light = edge.map(|edge| edge.lerp_to_gamma(Color32::WHITE, 0.5));
    for ((start, end), is_new) in ring_arcs(ring.len()).into_iter().zip(ring) {
        let steps = (((end - start) * radius / 3.0).ceil() as usize).clamp(4, 96);
        let point = |i: usize| {
            let turn = start + (end - start) * i as f32 / steps as f32;
            photo.center() + radius * Vec2::angled(turn)
        };
        let points: Vec<Pos2> = (0..=steps).map(point).collect();
        let shape = match (is_new, light) {
            (true, Some(light)) => Shape::line(points, Stroke::new(3.0, light)),
            (true, None) => {
                let corner = photo.right_top();
                let way = photo.left_bottom() - corner;
                let shade = move |_: Rect, at: Pos2| {
                    let part = ((at - corner).dot(way) / way.length_sq()).clamp(0.0, 1.0);
                    from.lerp_to_gamma(till, part)
                };
                Shape::line(points, PathStroke::new_uv(3.0, shade))
            }
            (false, light) => {
                let seen = light.map_or_else(
                    || colors.color("dialogsUnreadBgMuted"),
                    |light| light.gamma_multiply(0.5),
                );
                Shape::line(points, Stroke::new(1.5, seen))
            }
        };
        painter.add(shape);
    }
}

/// `SelectShape`.
fn level_icon(level: i32) -> Icon {
    match level {
        i32::MIN..0 => st::level_negative.icon,
        0..=1 => st::level1.icon,
        2 => st::level2.icon,
        3 => st::level3.icon,
        4 => st::level4.icon,
        5 => st::level5.icon,
        6 => st::level6.icon,
        7 => st::level7.icon,
        8 => st::level8.icon,
        9 => st::level9.icon,
        10..=19 => st::level10.icon,
        20..=29 => st::level20.icon,
        30..=39 => st::level30.icon,
        40..=49 => st::level40.icon,
        50..=59 => st::level50.icon,
        60..=69 => st::level60.icon,
        70..=79 => st::level70.icon,
        80..=89 => st::level80.icon,
        _ => st::level90.icon,
    }
}

/// The side of the shape with the level in it.
const LEVEL_SIDE: f32 = 26.0;

/// The room the level takes before the status (`StarsRating::updateData`).
pub(super) fn rating_width() -> f32 {
    LEVEL_SIDE + px(st::level_margin.right) - px(st::level_margin.left)
}

/// The level of the rating at `left_top` of the status line. Returns where it is.
pub(super) fn paint_rating(
    painter: &Painter,
    left_top: Pos2,
    level: i32,
    edge: Option<Color32>,
    colors: &dyn Colors,
) -> Rect {
    let margin = Vec2::new(px(st::level_margin.left), px(st::level_margin.top));
    let rect = Rect::from_min_size(
        left_top - margin - Vec2::new(0.0, 1.0),
        Vec2::splat(LEVEL_SIDE),
    );
    let hard = edge.filter(|edge| contrast(colors.color("windowBgActive"), *edge) < MIN_CONTRAST);
    let shape = hard.map(|_| colors.color("windowFgActive"));
    let resolver = ColorsResolver(colors);
    paint_style_icon(painter, rect, level_icon(level), &resolver, shape);
    if level >= 0 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            level,
            FontId::new(px(st::level_style.font.size), family_semibold()),
            hard.unwrap_or_else(|| colors.color("windowFgActive")),
        );
    }
    rect
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::info::InfoColors;
    use tg_app_core::info::own_profile::CoverColors;
    use tg_app_core::stand_in::theme::ThemeMode;

    fn look(bg: &[u32]) -> CoverLook {
        let set = CoverColors {
            bg: bg.to_vec(),
            story: Vec::new(),
        };
        CoverLook {
            day: Some(set.clone()),
            night: Some(set),
            ..CoverLook::default()
        }
    }

    #[test]
    fn the_name_can_be_read_on_every_colour() {
        for mode in [ThemeMode::Day, ThemeMode::Night] {
            let colors = InfoColors::for_mode(mode);
            let plain = CoverInk::new(None, &colors);
            assert_eq!(plain.title, colors.color("windowBoldFg"));
            assert_eq!(plain.button, None);
            for bg in [0x10_40_80, 0x00_80_40, 0x90_20_60, 0x20_20_20] {
                let ink = CoverInk::new(Some(&look(&[bg])), &colors);
                let seen = contrast(ink.title, rgb(bg));
                assert!(seen > 4.0, "{mode:?} {bg:06x}: {seen}");
                assert!(ink.button.is_some());
            }
            // Dark letters stay on a light cover by day.
            let light = CoverInk::new(Some(&look(&[0xF0_F0_E0])), &colors);
            if mode == ThemeMode::Day {
                assert_eq!(light.title, plain.title);
            }
        }
    }

    /// `TopBar::effectiveCollectible`: the worn gift goes before the colours of the profile.
    #[test]
    fn a_worn_collectible_gives_its_colours() {
        use tg_app_core::info::own_profile::WornColors;
        let worn = WornColors {
            center: 0x36_3D_4C,
            edge: 0x1A_1E_28,
            pattern: 0x6C_7A_98,
            text: 0x9F_B4_E0,
        };
        let look = CoverLook {
            worn: Some(worn),
            ..look(&[0xF0_F0_E0])
        };
        for mode in [ThemeMode::Day, ThemeMode::Night] {
            let colors = InfoColors::for_mode(mode);
            let ink = CoverInk::new(Some(&look), &colors);
            assert_eq!(ink.edge, Some(rgb(worn.edge)));
            assert_eq!((ink.title, ink.status), (rgb(worn.text), rgb(worn.text)));
            let tint = pattern_tint(&look, mode == ThemeMode::Night);
            let own = contrast(rgb(worn.pattern), rgb(worn.edge));
            assert!(contrast(tint, rgb(worn.edge)) >= own);
        }
    }

    #[test]
    fn the_ring_has_a_part_for_each_story() {
        assert!(ring_arcs(0).is_empty());
        let whole = ring_arcs(1);
        assert!((whole[0].1 - whole[0].0 - std::f32::consts::TAU).abs() < 1e-4);
        for count in [2, 3, 20, 50] {
            let arcs = ring_arcs(count);
            assert_eq!(arcs.len(), count);
            assert!(arcs.iter().all(|(from, till)| till > from), "{count}");
            assert!(arcs.windows(2).all(|two| two[1].0 > two[0].1), "{count}");
        }
        assert_eq!(ring_arcs(80).len(), RING_PARTS_MAX);
    }

    #[test]
    fn the_pattern_is_around_the_photo_and_fades() {
        let photo = Rect::from_min_size(Pos2::new(160.0, 24.0), Vec2::splat(80.0));
        for (at, _) in pattern_points(photo) {
            assert!(at.distance(photo.center()) > 40.0, "{at:?} is on the photo");
            assert!((0.0..=0.5).contains(&pattern_alpha(photo, at)));
        }
        let near = pattern_alpha(photo, photo.center_top() - Vec2::new(0.0, 20.0));
        let far = pattern_alpha(photo, photo.left_center() - Vec2::new(80.0, 0.0));
        assert!(near > far);
        let deep = photo.center_bottom() + Vec2::new(0.0, 70.0);
        assert!(pattern_alpha(photo, deep) < 0.01);
    }
}
