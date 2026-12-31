//! The picture of a limit box: the bubble with the number and the line "Free | Premium".
//!
//! Port of `Ui::Premium::AddBubbleRow` (`ui/effects/premium_bubble.cpp`) and `AddLimitRow`
//! (`ui/effects/premium_graphics.cpp`) with the ratio of `SimpleLimitBox`: one half.

use egui::{Color32, Id, Pos2, Rect, Sense, TextureHandle, Ui, Vec2};
use tg_app_core::user_error::{LimitIcon, LimitPicture};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::{Colors, ColorsResolver};

/// `defaultPremiumBubble.tailRadius` of Telegram Desktop 7.6.
const TAIL_RADIUS: f32 = 3.0;
/// The shoulders and the tip in points of a polyline.
const ARC_STEPS: usize = 8;

const fn icon(icon: LimitIcon) -> Icon {
    match icon {
        LimitIcon::Groups => st::premium_icon_groups,
        LimitIcon::Chats => st::premium_icon_chats,
        LimitIcon::Folders => st::premium_icon_folders,
        LimitIcon::Pins => st::premium_icon_pins,
    }
}

fn icon_size_of(icon: Icon) -> Vec2 {
    icon.scaled_size().map_or(Vec2::ZERO, |size| {
        Vec2::new(size.width as f32, size.height as f32)
    })
}

/// Draws the picture in the width that is left.
pub fn show_limit_picture(ui: &mut Ui, picture: &LimitPicture, colors: &dyn Colors) {
    let bubble = &st::default_premium_bubble;
    let padding = st::premium_infographic_padding;
    let width = ui.available_width();
    let body = bubble.height.scaled() as f32;
    let tail = if picture.premium.is_some() {
        Vec2::new(
            bubble.tail_size.width.scaled() as f32,
            bubble.tail_size.height.scaled() as f32,
        )
    } else {
        Vec2::ZERO
    };
    let line = st::requests_accept_button.height.scaled() as f32;
    let skip = bubble.skip.scaled() as f32;
    let gap = st::premium_line_text_skip.scaled() as f32;
    let top = padding.top.scaled() as f32 + skip;
    let mut height = top + body + tail.y + gap;
    if picture.premium.is_some() {
        height += line + padding.bottom.scaled() as f32;
    }
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

    let fg = colors.color("activeButtonFg");
    let number = ui.painter().layout_no_wrap(
        picture.current.to_string(),
        font_id_from_style(bubble.font),
        fg,
    );
    let icon = icon(picture.icon);
    let icon_size = icon_size_of(icon);
    let left = bubble.padding.left.scaled() as f32;
    let before = left + icon_size.x + bubble.text_skip.scaled() as f32;
    let bubble_width = before + number.size().x + bubble.padding.right.scaled() as f32;
    let place = Rect::from_min_size(
        Pos2::new(
            (area.center().x - bubble_width / 2.0).round(),
            area.top() + top,
        ),
        Vec2::new(bubble_width.ceil(), body + tail.y),
    );
    let stops = |from: f32, till: f32| {
        let at = |x: f32| button_gradient((x - area.left()) / width.max(1.0), colors);
        [at(from), at(till)]
    };
    let fill = if picture.premium.is_some() {
        stops(place.left(), place.right())
    } else {
        [colors.color("windowBgActive"); 2]
    };
    paint_path(ui, place, &bubble_path(place.size(), tail), fill);
    let icon_place = Rect::from_min_size(
        Pos2::new(
            place.left() + left,
            place.top() + ((body - icon_size.y) / 2.0).floor(),
        ),
        icon_size,
    );
    paint_style_icon(
        ui.painter(),
        icon_place,
        icon,
        &ColorsResolver(colors),
        Some(fg),
    );
    let at = Pos2::new(
        place.left() + before,
        place.top() + (body - number.size().y) / 2.0,
    );
    ui.painter().galley(at, number, fg);

    let Some(premium) = picture.premium else {
        return;
    };
    let row = Rect::from_min_size(
        Pos2::new(area.left(), place.bottom() + gap),
        Vec2::new(width, line),
    );
    let half = Vec2::new((width / 2.0).round(), line);
    let free = Rect::from_min_size(row.min, half);
    let paid = Rect::from_min_max(free.right_top(), row.max);
    paint_path(
        ui,
        free,
        &side_path(free.size(), true),
        [colors.color("windowBgOver"); 2],
    );
    paint_path(
        ui,
        paid,
        &side_path(paid.size(), false),
        stops(paid.left(), paid.right()),
    );
    let font = font_id_from_style(st::semibold_text_style.font);
    let text = |place: Pos2, align: egui::Align2, text: String, color: Color32| {
        ui.painter().text(place, align, text, font.clone(), color);
    };
    let inside = Vec2::new(gap, 0.0);
    let free_fg = colors.color("windowFg");
    let left = egui::Align2::LEFT_CENTER;
    text(
        free.left_center() + inside,
        left,
        tr::lng_premium_free(),
        free_fg,
    );
    text(paid.left_center() + inside, left, tr::lng_premium(), fg);
    let right = egui::Align2::RIGHT_CENTER;
    text(paid.right_center() - inside, right, premium.to_string(), fg);
}

/// `ButtonGradientStops` at `part` of the box.
fn button_gradient(part: f32, colors: &dyn Colors) -> Color32 {
    let stops = [
        (0.0, colors.color("premiumButtonBg1")),
        (0.6, colors.color("premiumButtonBg2")),
        (1.0, colors.color("premiumButtonBg3")),
    ];
    let part = part.clamp(0.0, 1.0);
    let [first, second, third] = stops;
    let (from, till) = if part < second.0 {
        (first, second)
    } else {
        (second, third)
    };
    from.1
        .lerp_to_gamma(till.1, (part - from.0) / (till.0 - from.0))
}

/// `Bubble::bubblePath` with the tail in the middle.
fn bubble_path(size: Vec2, tail: Vec2) -> String {
    let body = size.y - tail.y;
    let radius = body.min(size.x) / 2.0;
    let (width, middle) = (size.x, size.x / 2.0);
    let mut path = format!(
        "M0 {radius}A{radius} {radius} 0 0 1 {radius} 0H{}A{radius} {radius} 0 0 1 {width} \
         {radius}A{radius} {radius} 0 0 1 {} {body}",
        width - radius,
        width - radius,
    );
    if tail.y > 0.0 {
        let tip = TAIL_RADIUS.min(tail.y / 2.0);
        // The flank is the tangent of the circles of the shoulder and of the tip.
        let shoulder = tail.x / 2.0 + tip;
        let vertical = tail.y - 2.0 * tip;
        let distance = shoulder.hypot(vertical);
        let angle = vertical.atan2(shoulder) + (2.0 * tip / distance).min(1.0).asin();
        let mut arc = |x: f32, y: f32, from: f32, till: f32| {
            for step in 0..=ARC_STEPS {
                let turn = from + (till - from) * step as f32 / ARC_STEPS as f32;
                let (at_x, at_y) = (x + tip * turn.sin(), y - tip * turn.cos());
                path.push_str(&format!("L{at_x} {at_y}"));
            }
        };
        let tip_turn = std::f32::consts::PI;
        arc(middle + shoulder, body + tip, 0.0, -angle);
        arc(middle, size.y - tip, tip_turn - angle, tip_turn + angle);
        arc(middle - shoulder, body + tip, angle, 0.0);
    }
    path.push_str(&format!(
        "L{radius} {body}A{radius} {radius} 0 0 1 0 {radius}Z"
    ));
    path
}

/// One half of the line, round at its outer end.
fn side_path(size: Vec2, at_left: bool) -> String {
    let radius = st::premium_line_radius.scaled() as f32;
    let (width, height) = (size.x, size.y);
    let (inner, bottom) = (width - radius, height - radius);
    if at_left {
        format!(
            "M{width} 0H{radius}A{radius} {radius} 0 0 0 0 {radius}V{bottom}A{radius} {radius} 0 0 \
             0 {radius} {height}H{width}Z"
        )
    } else {
        format!(
            "M0 0H{inner}A{radius} {radius} 0 0 1 {width} {radius}V{bottom}A{radius} {radius} 0 0 \
             1 {inner} {height}H0Z"
        )
    }
}

/// Fills `path` with a gradient from left to right. The picture is kept while it stays the same.
fn paint_path(ui: &Ui, place: Rect, path: &str, [from, till]: [Color32; 2]) {
    let pixels = place.size() * ui.ctx().pixels_per_point();
    let (width, height) = (pixels.x.round() as u32, pixels.y.round() as u32);
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}' viewBox='0 0 \
         {} {}'><defs><linearGradient id='g' x1='0' x2='1' y1='0' y2='0'><stop offset='0' \
         stop-color='{}'/><stop offset='1' stop-color='{}'/></linearGradient></defs><path \
         fill='url(#g)' d='{path}'/></svg>",
        place.width(),
        place.height(),
        hex(from),
        hex(till),
    );
    let id = Id::unique(("tg_limit_picture", &svg));
    let kept: Option<TextureHandle> = ui.ctx().data(|data| data.get_temp(id));
    let texture = kept.or_else(|| {
        let image = rasterize(&svg, width, height)?;
        let options = egui::TextureOptions::LINEAR;
        let texture = ui.ctx().load_texture("tg_limit_picture", image, options);
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter()
            .image(texture.id(), place, whole, Color32::WHITE);
    }
}

fn rasterize(svg: &str, width: u32, height: u32) -> Option<egui::ColorImage> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let whole = resvg::tiny_skia::Transform::identity();
    resvg::render(&tree, whole, &mut pixmap.as_mut());
    let size = [width as usize, height as usize];
    let data = pixmap.data();
    Some(egui::ColorImage::from_rgba_premultiplied(size, data))
}
