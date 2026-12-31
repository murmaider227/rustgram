//! Rows that boxes of tdesktop put into their vertical layout: the divider, the text under it and
//! the button of a setting.
//!
//! Port origin: `Telegram/lib_ui/ui/vertical_list.cpp` (`AddSkip`, `AddDivider`, `AddDividerText`)
//! and `Telegram/SourceFiles/settings/settings_common.cpp` (`AddButtonWithIcon`).

use egui::{Align2, CornerRadius, CursorIcon, Pos2, Rect, Sense, Ui, Vec2};
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::{Icon, st, structs};
use tg_ui::theme::{ColorsResolver, resolve_color_ref};
use tg_ui::widgets::labels::paint_box_divider;

/// `Ui::AddSkip`.
pub(super) fn skip(ui: &mut Ui) {
    ui.add_space(st::default_vertical_list_skip.0 as f32);
}

/// `Ui::AddSkip`, `Ui::AddDivider`, `Ui::AddSkip`.
pub(super) fn divider(ui: &mut Ui, colors: &dyn Colors) {
    skip(ui);
    let size = Vec2::new(ui.available_width(), st::box_divider_height.0 as f32);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_box_divider(ui.painter(), rect, colors);
    skip(ui);
}

/// `Ui::AddDividerText`: grey text on the divider.
pub(crate) fn divider_text(ui: &mut Ui, text: &str, colors: &dyn Colors) {
    let padding = st::default_box_divider_label_padding;
    let (left, right) = (padding.left.0 as f32, padding.right.0 as f32);
    let (top, bottom) = (padding.top.0 as f32, padding.bottom.0 as f32);
    let width = ui.available_width();
    let galley = ui.painter().layout(
        text.to_owned(),
        font_id_from_style(st::box_divider_label.style.font),
        resolve_color_ref(st::box_divider_label.text_fg, colors),
        width - left - right,
    );
    let size = Vec2::new(width, top + galley.size().y + bottom);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, text));
    paint_box_divider(ui.painter(), rect, colors);
    let at = rect.min + Vec2::new(left, top);
    ui.painter().galley(at, galley, egui::Color32::PLACEHOLDER);
}

/// A button of the list (`Settings::AddButtonWithIcon`); whether it was pressed.
pub(super) fn button(
    ui: &mut Ui,
    text: &str,
    look: &structs::SettingsButton,
    icon: Option<Icon>,
    colors: &dyn Colors,
) -> bool {
    let padding = look.padding;
    let height = (padding.top.0 + look.height.0 + padding.bottom.0) as f32;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, text));
    let is_over = resp.hovered() || resp.has_focus();
    if is_over {
        let back = resolve_color_ref(look.text_bg_over, colors);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, back);
    }
    let ink = if is_over {
        look.text_fg_over
    } else {
        look.text_fg
    };
    let ink = resolve_color_ref(ink, colors);
    if let Some(icon) = icon {
        let size = icon.scaled_size().map_or(Vec2::splat(24.0), |size| {
            Vec2::new(size.width as f32, size.height as f32)
        });
        let left = rect.left() + look.icon_left.0 as f32;
        let at = Pos2::new(left, (rect.center().y - size.y / 2.0).round());
        paint_style_icon(
            ui.painter(),
            Rect::from_min_size(at, size),
            icon,
            &ColorsResolver(colors),
            Some(ink),
        );
    }
    let font = font_id_from_style(look.style.font);
    let left = rect.left() + padding.left.0 as f32;
    let room = rect.right() - padding.right.0 as f32 - left;
    let text = tg_ui::elide::elide_end(ui.painter(), text, &font, room);
    ui.painter().text(
        Pos2::new(left, rect.top() + (padding.top.0 as f32)),
        Align2::LEFT_TOP,
        text,
        font,
        ink,
    );
    resp.clicked()
}
