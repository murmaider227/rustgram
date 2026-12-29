//! The warning over the profile of a person whose Telegram client the server calls insecure.
//!
//! Port of `AddUnofficialSecurityRiskWarning` (`info/profile/info_profile_inner_widget.cpp`) and
//! `Ui::AttentionMarkEmoji` (`ui/new_badges.cpp`).

use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{Align2, Role, Sense, Ui, Vec2, WidgetInfo};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::widgets::labels::paint_box_divider;

/// Stands for the attention mark in the text.
const MARK: &str = "\u{FFFC}";

/// The note about the person called `name`: `st::defaultDividerLabel` with the mark in its text.
pub(super) fn show_unofficial_note(ui: &mut Ui, name: &str, colors: &dyn Colors) {
    let text = tr::lng_profile_unofficial_warning(MARK, name);
    let (before, after) = text.split_once(MARK).unwrap_or(("", &text));
    let size = st::info_security_risk_icon_size.scaled() as f32;
    let color = colors.color("windowSubTextFg");
    let font = font_id_from_style(st::box_divider_label.style.font);
    let format = TextFormat::simple(font, color);
    let mut job = LayoutJob::default();
    job.append(before, 0.0, format.clone());
    job.append(after, size, format);

    let pad = st::default_box_divider_label_padding;
    let [left, top, right, bottom] =
        [pad.left, pad.top, pad.right, pad.bottom].map(|side| side.scaled() as f32);
    let width = ui.available_width();
    job.wrap.max_width = width - left - right;
    let galley = ui.painter().layout_job(job);
    let height = galley.size().y + top + bottom;
    let (rect, note) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let spoken = format!("{before}{}", after.trim_start());
    note.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));

    let painter = ui.painter();
    paint_box_divider(painter, rect, colors);
    let at = rect.min + Vec2::new(left, top);
    let place = galley.pos_from_cursor(CCursor::new(before.chars().count()));
    let left = place.left().max(size) - size;
    let center = at + Vec2::new(left + size / 2.0, place.center().y);
    painter.galley(at, galley, color);
    painter.circle_filled(center, size / 2.0, colors.color("attentionButtonFg"));
    painter.text(
        center,
        Align2::CENTER_CENTER,
        "!",
        font_id_from_style(st::semibold_font),
        colors.color("windowFgActive"),
    );
}
