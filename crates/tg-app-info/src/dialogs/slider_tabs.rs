//! The row of tabs over the chat list and over the search.
//!
//! Port origin: `Telegram/SourceFiles/ui/widgets/chat_filters_tabs_slider.cpp`
//! (`Ui::ChatsFiltersTabs`) and `Ui::SettingsSlider` in
//! `Telegram/SourceFiles/ui/widgets/discrete_sliders.cpp`, both with `st::dialogsSearchTabs`.

use egui::{CornerRadius, CursorIcon, Pos2, Rect, ScrollArea, Sense, Ui, Vec2};
use tg_ui::effects::ripple::{RippleMask, update_and_paint_ripple};
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Align, UnreadBadgeStyle};
use tg_ui::style::RippleAnimationStyle;
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::unread_badge::{UnreadBadgeKind, paint_unread_badge, unread_badge_size_for_text_width};

use crate::dialogs::layout::{DialogColors, measure_text_i32};

/// Height of the row (`st::dialogsSearchTabs`).
pub(super) const SLIDER_TABS_HEIGHT: f32 = st::dialogs_search_tabs.height.0 as f32;

/// Between a name and its counter (`ChatsFiltersTabs::_unreadSkip`).
const BADGE_SKIP: f32 = 5.0;

/// One tab.
pub(super) struct SliderTab {
    pub label: String,
    /// The counter after the name and whether it is muted.
    pub badge: Option<(String, bool)>,
    /// What a screen reader says.
    pub spoken: String,
    pub active: bool,
}

/// Paints `tabs` in `bar`, scrolled sideways when they do not fit, with the line under them.
/// Returns the index of the clicked one.
pub(super) fn show_slider_tabs(
    ui: &mut Ui,
    id_salt: &str,
    bar: Rect,
    role: egui::Role,
    tabs: &[SliderTab],
    colors: &DialogColors<'_>,
) -> Option<usize> {
    let style = &st::dialogs_search_tabs;
    let mut clicked = None;
    ui.painter()
        .rect_filled(bar, CornerRadius::ZERO, colors.window_bg());

    // Every tab is its label and counter with half of `strictSkip` around.
    let font = font_id_from_style(style.label_style.font);
    let padding = style.padding.0 as f32;
    let half_skip = style.strict_skip.0 as f32 / 2.0;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
    ScrollArea::horizontal()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(padding);

                for (index, tab) in tabs.iter().enumerate() {
                    let fg = colors.color(if tab.active {
                        "lightButtonFg"
                    } else {
                        "windowSubTextFg"
                    });
                    let label = ui
                        .painter()
                        .layout_no_wrap(tab.label.clone(), font.clone(), fg);
                    let label_w = label.size().x.ceil();
                    let badge_style = UnreadBadgeStyle {
                        muted: tab.badge.as_ref().is_some_and(|(_, muted)| *muted),
                        align: Align::Left,
                        ..UnreadBadgeStyle::default()
                    };
                    let badge_w = tab.badge.as_ref().map_or(0.0, |(text, _)| {
                        let text_w =
                            measure_text_i32(ui.painter(), text, badge_style.font.font_id());
                        let size = unread_badge_size_for_text_width(text_w as f32, &badge_style);
                        BADGE_SKIP + size.x
                    });
                    let content_w = label_w + badge_w;
                    let (tab_rect, resp) = ui.allocate_exact_size(
                        Vec2::new(content_w + 2.0 * half_skip, SLIDER_TABS_HEIGHT),
                        Sense::click(),
                    );
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(role, true, tab.active, &tab.spoken)
                    });
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let mut ripple = RippleAnimationStyle::from_tg(&style.ripple, colors);
                    ripple.color = colors.color(if tab.active {
                        "lightButtonBgOver"
                    } else {
                        "windowBgOver"
                    });
                    update_and_paint_ripple(
                        ui.painter(),
                        resp.id,
                        Rect::from_min_max(
                            tab_rect.min,
                            tab_rect.max - Vec2::new(0.0, style.ripple_bottom_skip.0 as f32),
                        ),
                        RippleMask::Rect,
                        &ripple,
                        resp.is_pointer_button_down_on(),
                        None,
                    );

                    let at = tab_rect.min + Vec2::new(half_skip, style.label_top.0 as f32);
                    ui.painter().galley(at, label, fg);
                    if let Some((text, _)) = &tab.badge {
                        paint_unread_badge(
                            ui.painter(),
                            text,
                            at + Vec2::new(label_w + BADGE_SKIP, 0.0),
                            &badge_style,
                            UnreadBadgeKind::Dialogs,
                            0,
                            colors,
                        );
                    }

                    // The bar goes below the bottom, so that only its top is seen, rounded.
                    if tab.active {
                        let add = (style.bar_stroke.0 / 2) as f32;
                        let line = Rect::from_min_size(
                            Pos2::new(at.x - add, tab_rect.top() + style.bar_top.0 as f32),
                            Vec2::new(content_w + 2.0 * add, style.bar_stroke.0 as f32),
                        );
                        ui.painter().with_clip_rect(tab_rect).rect_filled(
                            line,
                            CornerRadius::same(style.bar_radius.0 as u8),
                            colors.color("sliderBgActive"),
                        );
                    }

                    if resp.clicked() {
                        clicked = Some(index);
                    }
                }
                ui.add_space(padding);
            });
        });

    // `Ui::PlainShadow` along the bottom.
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(bar.left(), bar.bottom() - 1.0), bar.max),
        CornerRadius::ZERO,
        colors.divider(),
    );
    clicked
}
