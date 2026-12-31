//! The icon of a forum topic (`Info::Profile::TopicIconView`, `Data::ForumTopicIconFrame`).

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Shape, Stroke};
use tg_app_core::history::sections_model::{ForumTopic, extract_non_emoji_letter};
use tg_emoji::EmojiTextureCache;

/// The colors around a [`paint_forum_topic_icon`].
#[derive(Debug, Clone, Copy)]
pub struct TopicIconColors {
    /// Text, and custom emoji that take its color.
    pub text: Color32,
    /// The sign of the General topic, and the circle behind it.
    pub general: Color32,
    /// See [`Self::general`].
    pub general_bg: Color32,
}

/// Paints the emoji of a topic: an ordinary one, or a custom emoji by its number. `false` when it is
/// not there (yet): the topic keeps its bubble with a letter (`ForumTopic::validateDefaultIcon`).
pub fn paint_topic_emoji(
    painter: &egui::Painter,
    ctx: &egui::Context,
    emoji_cache: &mut EmojiTextureCache,
    icon: &str,
    rect: Rect,
    text: Color32,
) -> bool {
    if icon.chars().all(|c| c.is_ascii_digit()) {
        let now = ctx.input(|i| i.time);
        let look = tg_ui::custom_emoji::CustomEmojiPaintContext::playing(now, text);
        return tg_ui::custom_emoji::has_registered_custom_emoji(icon)
            && tg_ui::custom_emoji::paint_registered_custom_emoji(ctx, painter, icon, rect, look);
    }
    emoji_cache.paint_emoji_str(painter, ctx, icon, rect, Color32::WHITE)
}

/// Paints the icon of `topic` over `rect`: `#` for General, a custom emoji, or a colored bubble with
/// the first letter that is no emoji.
pub fn paint_forum_topic_icon(
    painter: &egui::Painter,
    ctx: &egui::Context,
    emoji_cache: &mut EmojiTextureCache,
    topic: &ForumTopic,
    rect: Rect,
    colors: TopicIconColors,
) {
    // The numbers below are those of an icon 30 px wide.
    let scale = (rect.width() / 30.0).max(1.0);
    if topic.is_general {
        painter.circle_filled(rect.center(), rect.width() * 0.48, colors.general_bg);
        let font = FontId::proportional(20.0 * scale);
        let center = Align2::CENTER_CENTER;
        painter.text(rect.center(), center, "#", font, colors.general);
        return;
    }
    if let Some(icon) = &topic.custom_emoji
        && paint_topic_emoji(
            painter,
            ctx,
            emoji_cache,
            icon,
            rect.shrink(2.0),
            colors.text,
        )
    {
        return;
    }
    let [r, g, b] = topic.icon_rgb();
    let fill = Color32::from_rgb(r, g, b);
    let body = rect.shrink(2.0 * scale);
    // Speech-bubble style forum topic icon matching `:/gui/topic_icons/*.svg`
    let round = (11.0 * scale).round() as u8;
    painter.rect_filled(body, CornerRadius::same(round), fill);
    let corner = body.left_bottom();
    let tail = [(6.0, -2.0), (2.0, 4.0), (13.0, -1.0)];
    let tail = tail.map(|(x, y)| Pos2::new(corner.x + x * scale, corner.y + y * scale));
    painter.add(Shape::convex_polygon(tail.to_vec(), fill, Stroke::NONE));

    if let Some(letter) = extract_non_emoji_letter(&topic.title) {
        let font = FontId::proportional(15.0 * scale);
        let center = Align2::CENTER_CENTER;
        painter.text(body.center(), center, letter, font, Color32::WHITE);
    }
}
