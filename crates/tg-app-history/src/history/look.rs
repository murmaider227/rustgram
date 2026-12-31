//! Colours and icons of the open chat, taken from the tdesktop palette and `.style` files by name.
//!
//! [`HistoryColors::from_palette`] carries values that were typed in by hand; [`history_colors`]
//! replaces them with the entries of `colors.palette` / `night.tdesktop-theme`.

use egui::{Color32, Painter, Pos2, Rect, Vec2};
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_ui::icons::paint_style_icon;
use tg_ui::tg_style::Icon;
use tg_ui::tg_style::structs::{IconButton, IconEmoji, TwoIconButton};
use tg_ui::theme::{Colors, ColorsResolver};

use crate::history::theme::HistoryColors;

/// `kInNonChosenOpacity` / `kOutNonChosenOpacity` (`history_view_reactions.cpp`).
const IN_NON_CHOSEN_OPACITY: f32 = 0.12;
const OUT_NON_CHOSEN_OPACITY: f32 = 0.18;

/// The colours of the chat for `palette`, every one that tdesktop names read by that name.
#[must_use]
pub fn history_colors(palette: &Palette) -> HistoryColors {
    let mut out = HistoryColors::from_palette(palette);
    let c = |name: &str| palette.color(name);
    out.msg_in_bg_selected = c("msgInBgSelected");
    out.msg_out_bg_selected = c("msgOutBgSelected");
    out.msg_in_shadow = c("msgInShadow");
    out.msg_out_shadow = c("msgOutShadow");
    out.msg_in_date_fg = c("msgInDateFg");
    out.msg_out_date_fg = c("msgOutDateFg");
    out.msg_in_date_fg_selected = c("msgInDateFgSelected");
    out.msg_out_date_fg_selected = c("msgOutDateFgSelected");
    out.msg_in_reply_bar = c("msgInReplyBarColor");
    out.msg_out_reply_bar = c("msgOutReplyBarColor");
    out.link_in_fg = c("historyLinkInFg");
    out.link_out_fg = c("historyLinkOutFg");
    out.mono_in_fg = c("msgInMonoFg");
    out.mono_out_fg = c("msgOutMonoFg");
    // Code in a line has no background of its own.
    out.mono_bg = Color32::TRANSPARENT;
    out.service_bg = c("msgServiceBg");
    out.service_fg = c("msgServiceFg");
    out.date_img_bg = c("msgDateImgBg");
    out.date_img_fg = c("msgDateImgFg");
    out.unread_bar_bg = c("historyUnreadBarBg");
    out.unread_bar_fg = c("historyUnreadBarFg");
    out.select_overlay = c("msgSelectOverlay");
    out.msg_sticker_overlay = c("msgStickerOverlay");
    out.wave_in_active = c("msgWaveformInActive");
    out.wave_in_inactive = c("msgWaveformInInactive");
    out.wave_out_active = c("msgWaveformOutActive");
    out.wave_out_inactive = c("msgWaveformOutInactive");
    out.reaction_in_bg = c("msgFileInBg").gamma_multiply(IN_NON_CHOSEN_OPACITY);
    out.reaction_out_bg = c("msgFileOutBg").gamma_multiply(OUT_NON_CHOSEN_OPACITY);
    out.reaction_chosen_bg = c("msgFileInBg");
    out.reaction_chosen_fg = c("historyFileInIconFg");
    out.to_down_bg = c("historyToDownBg");
    out.to_down_bg_over = c("historyToDownBgOver");
    out.to_down_fg = c("historyToDownFg");
    out
}

/// A colour of the day or night palette `colors` belongs to.
#[must_use]
pub fn named(colors: &HistoryColors, name: &str) -> Color32 {
    built_in(colors).color(name)
}

const fn built_in(colors: &HistoryColors) -> Palette {
    Palette::for_mode(if colors.is_night {
        ThemeMode::Night
    } else {
        ThemeMode::Day
    })
}

/// Logical size of `icon` (`style::icon::size`).
#[must_use]
pub fn icon_size(icon: Icon) -> Vec2 {
    icon.scaled_size().map_or(Vec2::ZERO, |size| {
        Vec2::new(size.width as f32, size.height as f32)
    })
}

/// `style::icon::paint`: `icon` in its own size with its top left corner at `pos`. `color`
/// recolours it; without one the layers keep the colours of their style.
pub fn paint_icon(
    painter: &Painter,
    pos: Pos2,
    icon: Icon,
    color: Option<Color32>,
    colors: &HistoryColors,
) {
    let size = icon_size(icon);
    let rect = Rect::from_min_size(Pos2::new(pos.x.round(), pos.y.round()), size);
    let palette = built_in(colors);
    let resolver = ColorsResolver(&palette);
    // One layer: its colour goes into the cache key, so day and night never share a texture.
    let color = color.or_else(|| match icon.parts {
        [part] => Some(tg_ui::theme::resolve_color_ref(part.color, &palette)),
        _ => None,
    });
    paint_style_icon(painter, rect, icon, &resolver, color);
}

/// `style::icon::paintInCenter`.
pub fn paint_icon_in_center(
    painter: &Painter,
    rect: Rect,
    icon: Icon,
    color: Option<Color32>,
    colors: &HistoryColors,
) {
    let size = icon_size(icon);
    // `x + (width - icon.width()) / 2` in whole pixels.
    let pos = Pos2::new(
        rect.left() + ((rect.width() - size.x) / 2.0).trunc(),
        rect.top() + ((rect.height() - size.y) / 2.0).trunc(),
    );
    paint_icon(painter, pos, icon, color, colors);
}

/// `Ui::IconButton` with its corner at `pos`: the icon of `st` (its other one under the pointer,
/// `active` in place of both) and the ripple area while it is pressed.
pub fn icon_button(
    ui: &mut egui::Ui,
    pos: Pos2,
    id: egui::Id,
    st: &IconButton,
    active: Option<Icon>,
    label: &str,
    colors: &HistoryColors,
) -> egui::Response {
    let size = Vec2::new(st.width.raw() as f32, st.height.raw() as f32);
    let rect = Rect::from_min_size(pos, size);
    let resp = ui.interact(rect, id, egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, active.is_some(), label)
    });
    let over = resp.hovered();
    if over {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.is_pointer_button_down_on() {
        paint_ripple_area(ui.painter(), rect, st, colors);
    }
    paint_button_icon(
        ui.painter(),
        rect,
        st,
        active.unwrap_or(if over { st.icon_over } else { st.icon }),
        colors,
    );
    resp
}

/// The circle a pressed `Ui::IconButton` shows (`rippleAreaPosition`, `rippleAreaSize`).
pub fn paint_ripple_area(painter: &Painter, rect: Rect, st: &IconButton, colors: &HistoryColors) {
    let side = st.ripple_area_size.raw() as f32;
    let corner = rect.min
        + Vec2::new(
            st.ripple_area_position.x.raw() as f32,
            st.ripple_area_position.y.raw() as f32,
        );
    let color = tg_ui::theme::resolve_color_ref(st.ripple.color, &built_in(colors));
    painter.circle_filled(corner + Vec2::splat(side / 2.0), side / 2.0, color);
}

/// `icon` where a `Ui::IconButton` at `rect` draws it: at `iconPosition`, in the middle along a
/// side where that is negative.
pub fn paint_button_icon(
    painter: &Painter,
    rect: Rect,
    st: &IconButton,
    icon: Icon,
    colors: &HistoryColors,
) {
    let size = icon_size(icon);
    let place = |at: i32, outer: f32, inner: f32| {
        if at < 0 {
            ((outer - inner) / 2.0).trunc()
        } else {
            at as f32
        }
    };
    let pos = rect.min
        + Vec2::new(
            place(st.icon_position.x.raw(), rect.width(), size.x),
            place(st.icon_position.y.raw(), rect.height(), size.y),
        );
    paint_icon(painter, pos, icon, None, colors);
}

/// A line of `Ui::PlainShadow`: `st::shadowFg`, one pixel below `top`.
pub fn paint_shadow_line(
    painter: &Painter,
    left: f32,
    right: f32,
    top: f32,
    colors: &HistoryColors,
) {
    let rect = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, top + 1.0));
    painter.rect_filled(rect, egui::CornerRadius::ZERO, colors.divider);
}

/// The first frame of a bundled Lottie icon in `color` (`Lottie::Icon` with `colorizeUsingAlpha`),
/// in the middle of `rect`; it is drawn into a texture once.
pub fn paint_lottie_icon(
    painter: &Painter,
    rect: Rect,
    side: f32,
    (name, bytes): (&'static str, &'static [u8]),
    color: Color32,
) {
    let ctx = painter.ctx();
    let px = (side * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::unique(("tg_look_lottie", name, px));
    let cached = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id));
    let texture = cached.unwrap_or_else(|| {
        let texture = crate::history::birthday_cake::rasterize_cake_tgs_frame(bytes, px, Some(0))
            .map(|(w, h, mut rgba)| {
                // Only the alpha counts: a white mask that `color` tints.
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    *pixel = [pixel[3]; 4];
                }
                let image =
                    egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba);
                ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
            });
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    if let Some(texture) = texture {
        let min = Pos2::new(
            rect.left() + ((rect.width() - side) / 2.0).trunc(),
            rect.top() + ((rect.height() - side) / 2.0).trunc(),
        );
        painter.image(
            texture.id(),
            Rect::from_min_size(min, Vec2::splat(side)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            color,
        );
    }
}

/// The circle of a `Ui::JumpDownButton` in the corner of the chat (`st::historyToDown` and the
/// ones like it).
#[must_use]
pub fn corner_button_circle(button: Pos2) -> Rect {
    let st = &tg_ui::tg_style::st::history_to_down;
    let at = st.ripple_area_position;
    Rect::from_min_size(
        button + Vec2::new(at.x.raw() as f32, at.y.raw() as f32),
        Vec2::splat(st.ripple_area_size.raw() as f32),
    )
}

/// `JumpDownButton::paintEvent` for the button whose circle is `circle`: its icons and the count
/// over it.
pub fn paint_corner_button(
    painter: &Painter,
    circle: Rect,
    st: &TwoIconButton,
    over: bool,
    pressed: bool,
    unread: u32,
    colors: &HistoryColors,
) {
    let area = st.ripple_area_position;
    let button = circle.min - Vec2::new(area.x.raw() as f32, area.y.raw() as f32);
    let icon_pos = button
        + Vec2::new(
            st.icon_position.x.raw() as f32,
            st.icon_position.y.raw() as f32,
        );
    let (below, above) = if over || pressed {
        (st.icon_below_over, st.icon_above_over)
    } else {
        (st.icon_below, st.icon_above)
    };
    // Layer by layer: each has a colour of its own, and a texture that no other theme shares.
    for part in below.parts {
        let color = tg_ui::theme::resolve_color_ref(part.color, &built_in(colors));
        paint_icon(
            painter,
            icon_pos,
            Icon::new(std::slice::from_ref(part)),
            Some(color),
            colors,
        );
    }
    if pressed {
        let color = tg_ui::theme::resolve_color_ref(st.ripple.color, &built_in(colors));
        painter.circle_filled(circle.center(), circle.width() / 2.0, color);
    }
    paint_icon(painter, icon_pos, above, None, colors);
    if unread > 0 {
        let style = tg_ui::stand_in::UnreadBadgeStyle {
            align: tg_ui::stand_in::Align::Center,
            size: tg_ui::tg_style::st::history_to_down_badge_size.raw() as f32,
            font: tg_ui::style::FontSpec::from_tg(tg_ui::tg_style::st::history_to_down_badge_font),
            ..tg_ui::stand_in::UnreadBadgeStyle::default()
        };
        let center = button.x + st.width.raw() as f32 / 2.0;
        tg_ui::unread_badge::paint_unread_badge(
            painter,
            &unread.to_string(),
            Pos2::new(center, button.y),
            &style,
            tg_ui::unread_badge::UnreadBadgeKind::Dialogs,
            4,
            &colors.ui_colors(),
        );
    }
}

/// Play or pause in the middle of the round button of a voice message or a file
/// (`historyFileInPlay`, `historyFileInPause` and the ones like them).
pub fn paint_play_icon(painter: &Painter, center: Pos2, playing: bool, color: Color32) {
    use tg_ui::tg_style::st;
    let icon = if playing {
        st::history_file_in_pause
    } else {
        st::history_file_in_play
    };
    let size = icon_size(icon);
    let min = center - Vec2::new((size.x / 2.0).trunc(), (size.y / 2.0).trunc());
    let rect = Rect::from_min_size(Pos2::new(min.x.round(), min.y.round()), size);
    tg_app_core::ui_icons::paint_style_tinted(painter, rect, icon, color);
}

/// Gives the scroll bar of `ui` the look of `st::historyScroll` and returns the style it had, for
/// what is inside of the scroll area.
#[must_use]
pub fn set_scroll_bar_style(
    ui: &mut egui::Ui,
    colors: &HistoryColors,
) -> std::sync::Arc<egui::Style> {
    let before = std::sync::Arc::clone(ui.style());
    let st = &tg_ui::tg_style::st::history_scroll;
    let margin = st.deltax.raw() as f32;
    let width = st.width.raw() as f32 - 2.0 * margin;
    // Until something is scrolled it is hidden.
    let shown = tg_ui::widgets::scroll_area::scroll_bars_shown(ui.ctx());
    let style = ui.style_mut();
    let scroll = &mut style.spacing.scroll;
    scroll.floating = true;
    scroll.bar_width = width;
    scroll.floating_width = width;
    scroll.floating_allocated_width = 0.0;
    scroll.bar_outer_margin = margin;
    scroll.handle_min_length = tg_ui::tg_style::st::scroll_bar_min.raw() as f32;
    scroll.foreground_color = false;
    scroll.dormant_background_opacity = 0.0;
    scroll.dormant_handle_opacity = 0.0;
    scroll.active_background_opacity = shown;
    scroll.active_handle_opacity = shown;
    scroll.interact_background_opacity = 1.0;
    scroll.interact_handle_opacity = 1.0;
    let visuals = &mut style.visuals;
    visuals.extreme_bg_color = named(colors, "historyScrollBg");
    let radius = egui::CornerRadius::same(st.round.raw().clamp(0, 255) as u8);
    for (widget, name) in [
        (&mut visuals.widgets.inactive, "historyScrollBarBg"),
        (&mut visuals.widgets.hovered, "historyScrollBarBgOver"),
        (&mut visuals.widgets.active, "historyScrollBarBgOver"),
    ] {
        widget.bg_fill = named(colors, name);
        widget.corner_radius = radius;
    }
    before
}

/// Room of an icon among words (`Ui::Text::IconEmoji`).
#[must_use]
pub fn icon_emoji_width(icon: &IconEmoji) -> f32 {
    icon_size(icon.icon).x + (icon.padding.left.raw() + icon.padding.right.raw()) as f32
}

/// Paints an icon among words in their `color`; the line starts at `pos`.
pub fn paint_icon_emoji(painter: &Painter, pos: Pos2, icon: &IconEmoji, color: Color32) {
    let pad = Vec2::new(
        icon.padding.left.raw() as f32,
        icon.padding.top.raw() as f32,
    );
    let rect = Rect::from_min_size(pos + pad, icon_size(icon.icon));
    tg_app_core::ui_icons::paint_style_tinted(painter, rect, icon.icon, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_the_ones_of_the_palette_files() {
        let day = history_colors(&Palette::for_mode(ThemeMode::Day));
        assert_eq!(day.msg_in_date_fg, Color32::from_rgb(0xa0, 0xac, 0xb6));
        assert_eq!(day.msg_out_date_fg, Color32::from_rgb(0x6d, 0xb5, 0x66));
        assert_eq!(day.unread_bar_fg, Color32::from_rgb(0x53, 0x8b, 0xb4));
        let night = history_colors(&Palette::for_mode(ThemeMode::Night));
        assert_ne!(night.unread_bar_bg, day.unread_bar_bg);
        assert_eq!(
            named(&day, "historyOutIconFg"),
            Color32::from_rgb(0x57, 0xb8, 0x4c)
        );
    }
}
