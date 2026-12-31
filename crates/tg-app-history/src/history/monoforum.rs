//! Suggested posts and Channel Direct Messages (monoforum): price/time chooser, commission
//! math, suggest-options compose bar, suggest-decision bubble card, monoforum sublist model,
//! and `MonoforumSectionWidget`.
//!
//! Port origin:
//! - `Telegram/SourceFiles/history/view/controls/history_view_suggest_options.cpp`
//! - `Telegram/SourceFiles/history/view/media/history_view_suggest_decision.cpp`
//! - `Telegram/SourceFiles/history/view/history_view_chat_section_monoforum.cpp`
//! - `Telegram/SourceFiles/api/api_suggest_post.cpp`
//! - `Telegram/SourceFiles/data/data_saved_sublist.cpp` (monoforum parts)

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Pos2, Rect, ScrollArea, Sense, Stroke,
    TextEdit, Ui, Vec2,
};

use crate::history::backend::{HistoryBackend, Layer233ExtrasBackend, ServerList};
use crate::history::bars::{button_widths, paint_button_label};
use crate::history::place_list::{PlaceList, PlaceLook};
use crate::history::sections_ui::{list_end, list_note};
use crate::history::theme::HistoryColors;
use tg_app_core::history::pending_sends::RefusedSend;
use tg_app_core::stand_in::types::{MsgId, PeerId};

pub use tg_app_core::core_types::dto::monoforum::*;

/// User action emitted by [`paint_suggested_post_card`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestCardAction {
    /// Approve this suggested post (`Api::AcceptClickHandler`).
    Accept(MsgId),
    /// Open the decline confirmation dialog (`Api::DeclineClickHandler`).
    Decline(MsgId),
    /// Propose price/time changes (`Api::SuggestChangesClickHandler`).
    SuggestChanges(MsgId),
}

/// Height reserved for a suggested-post decision card.
pub const SUGGEST_CARD_HEIGHT: f32 = 96.0;

/// Paints an interactive suggested-post offer card with Accept / Decline / Suggest Changes controls.
pub fn paint_suggested_post_card(
    ui: &mut Ui,
    msg_id: MsgId,
    data: &SuggestedPostData,
    is_admin: bool,
    rect: Rect,
    colors: &HistoryColors,
) -> Option<SuggestCardAction> {
    let mut action = None;
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), colors.msg_in_reply_bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, colors.divider),
        egui::StrokeKind::Inside,
    );

    let left = rect.left() + 10.0;
    let mut y = rect.top() + 7.0;

    let status_text = match data.status() {
        SuggestedPostStatus::Pending => "Suggested Post",
        SuggestedPostStatus::Accepted => "Suggested Post • Approved",
        SuggestedPostStatus::Rejected => "Suggested Post • Declined",
    };
    let status_col = match data.status() {
        SuggestedPostStatus::Pending => colors.active_text_fg,
        SuggestedPostStatus::Accepted => Color32::from_rgb(0x2E, 0xA0, 0x43),
        SuggestedPostStatus::Rejected => colors.attention_fg,
    };
    ui.painter().text(
        Pos2::new(left, y),
        Align2::LEFT_TOP,
        status_text,
        FontId::proportional(12.0),
        status_col,
    );
    y += 18.0;

    let price_str = data.price.as_ref().map_or_else(
        tg_lang::tr::lng_suggest_action_price_free,
        SuggestedPrice::format_label,
    );
    let time_str = format_suggest_schedule_date(data.schedule_date);
    ui.painter().text(
        Pos2::new(left, y),
        Align2::LEFT_TOP,
        format!("Price: {price_str}"),
        FontId::proportional(12.0),
        colors.text_fg,
    );
    y += 16.0;
    ui.painter().text(
        Pos2::new(left, y),
        Align2::LEFT_TOP,
        format!("Time: {time_str}"),
        FontId::proportional(12.0),
        colors.sub_text_fg,
    );
    y += 20.0;

    if data.is_pending() {
        let btn_h = 24.0;
        let btn_gap = 6.0;
        let avail = (rect.width() - 20.0).max(150.0);
        let accept_label = if is_admin {
            "Approve"
        } else {
            &tg_lang::tr::lng_suggest_action_accept()
        };
        let decline_label = tg_lang::tr::lng_suggest_action_decline();
        let edit_label = tg_lang::tr::lng_auction_change_button();
        let font = FontId::proportional(11.5);
        let labels = [accept_label, &decline_label, &edit_label];
        let widths = button_widths(ui.painter(), &labels, &font, 46.0, btn_gap, avail);
        // What is left over goes to all of them.
        let more = (avail - btn_gap * 2.0 - widths.iter().sum::<f32>()).max(0.0) / 3.0;
        let mut x = left;
        let mut next = |width: f32| {
            let size = Vec2::new(width + more, btn_h);
            let button = Rect::from_min_size(Pos2::new(x, y), size);
            x = button.right() + btn_gap;
            button
        };
        let accept_rect = next(widths[0]);
        let decline_rect = next(widths[1]);
        let edit_rect = next(widths[2]);

        let accept_resp = ui.interact(
            accept_rect,
            Id::unique(("tg_suggest_accept", msg_id.0)),
            Sense::click(),
        );
        accept_resp
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, accept_label));
        if accept_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(accept_rect, CornerRadius::same(6), colors.accent);
        paint_button_label(
            ui.painter(),
            accept_rect,
            accept_label,
            font.clone(),
            Color32::WHITE,
        );
        if accept_resp.clicked() {
            action = Some(SuggestCardAction::Accept(msg_id));
        }

        let decline_resp = ui.interact(
            decline_rect,
            Id::unique(("tg_suggest_decline", msg_id.0)),
            Sense::click(),
        );
        decline_resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tg_lang::tr::lng_suggest_action_decline(),
            )
        });
        if decline_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(decline_rect, CornerRadius::same(6), colors.reaction_in_bg);
        paint_button_label(
            ui.painter(),
            decline_rect,
            &decline_label,
            font.clone(),
            colors.attention_fg,
        );
        if decline_resp.clicked() {
            action = Some(SuggestCardAction::Decline(msg_id));
        }

        let edit_resp = ui.interact(
            edit_rect,
            Id::unique(("tg_suggest_change", msg_id.0)),
            Sense::click(),
        );
        edit_resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tg_lang::tr::lng_auction_change_button(),
            )
        });
        if edit_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(edit_rect, CornerRadius::same(6), colors.reaction_in_bg);
        paint_button_label(
            ui.painter(),
            edit_rect,
            &edit_label,
            font.clone(),
            colors.text_fg,
        );
        if edit_resp.clicked() {
            action = Some(SuggestCardAction::SuggestChanges(msg_id));
        }
    }

    action
}

// ---------------------------------------------------------------------------
// SuggestOptionsBar & SuggestOptionsBoxState (`history_view_suggest_options.cpp`)
// ---------------------------------------------------------------------------

/// Action emitted by [`paint_suggest_options_bar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestOptionsBarAction {
    /// Click bar body to edit offer price/time.
    Edit,
    /// Click close button to clear suggested post options.
    Clear,
}

/// Paints the compose-header bar showing the active suggested post offer (`SuggestOptionsBar`).
pub fn paint_suggest_options_bar(
    ui: &mut Ui,
    rect: Rect,
    options: &SuggestOptions,
    mode: SuggestMode,
    colors: &HistoryColors,
) -> Option<SuggestOptionsBarAction> {
    let mut action = None;
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, colors.bar_bg);
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.top()),
            Pos2::new(rect.right(), rect.top()),
        ],
        Stroke::new(1.0, colors.divider),
    );

    let title = match mode {
        SuggestMode::New => "Suggested Post",
        SuggestMode::Change => "Suggest Changes",
        SuggestMode::Publish => "Schedule Publication",
    };
    let price_text = options.price.as_ref().map_or_else(
        tg_lang::tr::lng_suggest_action_price_free,
        SuggestedPrice::format_label,
    );
    let date_text = format_suggest_schedule_date(options.schedule_date);
    let subtitle = format!("{price_text}  •  {date_text}");

    let body_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 12.0, rect.top() + 4.0),
        Pos2::new(rect.right() - 36.0, rect.bottom() - 4.0),
    );
    let body_resp = ui.interact(body_rect, Id::unique("tg_suggest_bar_body"), Sense::click());
    if body_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().text(
        Pos2::new(body_rect.left(), body_rect.top() + 2.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(12.0),
        colors.active_text_fg,
    );
    ui.painter().text(
        Pos2::new(body_rect.left(), body_rect.top() + 18.0),
        Align2::LEFT_TOP,
        subtitle,
        FontId::proportional(11.5),
        colors.sub_text_fg,
    );
    if body_resp.clicked() {
        action = Some(SuggestOptionsBarAction::Edit);
    }

    let close_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 32.0, rect.center().y - 12.0),
        Vec2::splat(24.0),
    );
    let close_resp = ui.interact(
        close_rect,
        Id::unique("tg_suggest_bar_close"),
        Sense::click(),
    );
    close_resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear Suggested Post")
    });
    if close_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    tg_app_core::ui_icons::paint_close_cross(
        ui.painter(),
        close_rect.center(),
        13.0,
        colors.sub_text_fg,
    );
    if close_resp.clicked() {
        action = Some(SuggestOptionsBarAction::Clear);
    }

    action
}

/// Outcome emitted by [`SuggestOptionsBoxState::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestOptionsBoxAction {
    /// Confirmed valid suggested post options.
    Confirmed(SuggestOptions),
    /// User cancelled.
    Cancelled,
}

/// Modal dialog for selecting suggested post price (Stars or TON) and optional publish time
/// (`ChooseSuggestPriceBox` + `ChooseSuggestTimeBox` in `history_view_suggest_options.cpp`).
#[derive(Debug, Clone)]
pub struct SuggestOptionsBoxState {
    /// Modal operating mode (`New`, `Change`, `Publish`).
    pub mode: SuggestMode,
    /// True if opened by a channel admin (shows commission payout preview).
    pub is_admin: bool,
    /// Active currency tab (`Stars` or `Ton`).
    pub currency: SuggestedCurrency,
    /// Stars amount text input.
    pub stars_input: String,
    /// TON amount text input.
    pub ton_input: String,
    /// Whether a specific publish time is enabled (false = "Any time").
    pub use_schedule: bool,
    /// Selected delay in hours from `now_unix` when `use_schedule == true`.
    pub delay_hours: u32,
    /// Reference current Unix timestamp for clamping `[now + min, now + max]`.
    pub now_unix: i32,
    /// Optional validation error message.
    pub error: Option<String>,
    /// The post the new terms are for (`SuggestMode::Change`).
    pub change_of: Option<MsgId>,
}

impl SuggestOptionsBoxState {
    /// Creates a new `SuggestOptionsBoxState` seeded with `initial`.
    #[must_use]
    pub fn new(mode: SuggestMode, is_admin: bool, initial: &SuggestOptions, now_unix: i32) -> Self {
        let (currency, stars_input, ton_input) = match initial.price {
            Some(p) if p.currency == SuggestedCurrency::Ton && !p.is_free() => {
                let ton = if p.nanos == 0 {
                    p.whole.to_string()
                } else {
                    let frac = format!("{:09}", p.nanos.unsigned_abs());
                    format!("{}.{}", p.whole, frac.trim_end_matches('0'))
                };
                (SuggestedCurrency::Ton, String::new(), ton)
            }
            Some(p) if !p.is_free() => {
                (SuggestedCurrency::Stars, p.whole.to_string(), String::new())
            }
            _ => (SuggestedCurrency::Stars, String::new(), String::new()),
        };
        let (use_schedule, delay_hours) = match initial.schedule_date.filter(|&d| d > now_unix) {
            Some(ts) => (true, ((ts - now_unix) / 3600).clamp(1, 744) as u32),
            None => (false, 24),
        };
        Self {
            mode,
            is_admin,
            currency,
            stars_input,
            ton_input,
            use_schedule,
            delay_hours,
            now_unix,
            error: None,
            change_of: None,
        }
    }

    /// Computes and validates the current [`SuggestOptions`].
    pub fn validate_and_build(&self) -> Result<SuggestOptions, String> {
        let price = match self.currency {
            SuggestedCurrency::Stars => {
                let s = self.stars_input.trim();
                if s.is_empty() || s == "0" {
                    None
                } else {
                    let n: i64 = s
                        .parse()
                        .map_err(|_| "Enter a valid whole number of Stars.".to_owned())?;
                    if !(SUGGESTED_POST_STARS_MIN..=SUGGESTED_POST_STARS_MAX).contains(&n) {
                        return Err(format!(
                            "Stars offer must be between {SUGGESTED_POST_STARS_MIN} and {SUGGESTED_POST_STARS_MAX}."
                        ));
                    }
                    Some(SuggestedPrice::stars(n))
                }
            }
            SuggestedCurrency::Ton => {
                let s = self.ton_input.trim();
                if s.is_empty() || s == "0" {
                    None
                } else {
                    let nanos = SuggestedPrice::parse_ton_nanos(s)
                        .ok_or_else(|| "Enter a valid TON amount (e.g. 1.5).".to_owned())?;
                    if nanos == 0 {
                        None
                    } else if !(SUGGESTED_POST_NANOTON_MIN..=SUGGESTED_POST_NANOTON_MAX)
                        .contains(&nanos)
                    {
                        return Err("TON offer must be between 0.01 and 10,000 TON.".to_owned());
                    } else {
                        Some(SuggestedPrice::ton_nanos(nanos))
                    }
                }
            }
        };

        let schedule_date = if self.use_schedule {
            let min_ts = self
                .now_unix
                .saturating_add(SUGGESTED_POST_DELAY_MIN_SECS + 60);
            let max_ts = self.now_unix.saturating_add(SUGGESTED_POST_DELAY_MAX_SECS);
            let raw = self
                .now_unix
                .saturating_add((self.delay_hours as i32).saturating_mul(3600));
            Some(raw.clamp(min_ts, max_ts))
        } else {
            None
        };

        Ok(SuggestOptions {
            price,
            schedule_date,
        })
    }

    /// Renders `SuggestOptionsBoxState`.
    pub fn show(&mut self, ui: &mut Ui, colors: &HistoryColors) -> Option<SuggestOptionsBoxAction> {
        let over = tg_ui::over::Over::page(ui.ctx(), "tg_suggest_options_box");
        let mut action = over.back().then_some(SuggestOptionsBoxAction::Cancelled);
        let title = match self.mode {
            SuggestMode::New => "Suggest Post Offer",
            SuggestMode::Change => "Suggest Changes",
            SuggestMode::Publish => "Publish Suggested Post",
        };
        egui::Window::new(title)
            .id(Id::unique("tg_suggest_options_box"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(360.0, 270.0))
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    let sel_bg = ui.visuals().selection.bg_fill;
                    let star_painter = |p: &egui::Painter, c: Pos2, sz: f32, col: Color32| {
                        tg_app_core::ui_icons::paint_star(p, c, sz * 0.45, col);
                    };
                    if tg_app_core::ui_icons::selectable_icon_chip(
                        ui,
                        "tg_suggest_cur_stars",
                        self.currency == SuggestedCurrency::Stars,
                        &tg_lang::tr::lng_credits_summary_title(),
                        12.5,
                        colors.text_fg,
                        sel_bg,
                        colors.bar_bg_over,
                        Color32::from_rgb(0xF5, 0xB8, 0x2E),
                        Some(&star_painter),
                    )
                    .clicked()
                    {
                        self.currency = SuggestedCurrency::Stars;
                    }
                    let ton_painter = |p: &egui::Painter, c: Pos2, sz: f32, col: Color32| {
                        tg_app_core::ui_icons::paint_diamond(p, c, sz, col);
                    };
                    if tg_app_core::ui_icons::selectable_icon_chip(
                        ui,
                        "tg_suggest_cur_ton",
                        self.currency == SuggestedCurrency::Ton,
                        "TON",
                        12.5,
                        colors.text_fg,
                        sel_bg,
                        colors.bar_bg_over,
                        colors.active_text_fg,
                        Some(&ton_painter),
                    )
                    .clicked()
                    {
                        self.currency = SuggestedCurrency::Ton;
                    }
                });
                ui.add_space(6.0);

                match self.currency {
                    SuggestedCurrency::Stars => {
                        ui.label("Stars amount (leave empty for free):");
                        ui.add(
                            TextEdit::singleline(&mut self.stars_input)
                                .id(Id::unique("tg_suggest_stars_input"))
                                .hint_text("e.g. 250")
                                .desired_width(320.0),
                        );
                    }
                    SuggestedCurrency::Ton => {
                        ui.label("TON amount (leave empty for free):");
                        ui.add(
                            TextEdit::singleline(&mut self.ton_input)
                                .id(Id::unique("tg_suggest_ton_input"))
                                .hint_text("e.g. 1.5")
                                .desired_width(320.0),
                        );
                    }
                }

                if let Ok(preview) = self.validate_and_build()
                    && let Some(price) = preview.price
                {
                    let comm = match price.currency {
                        SuggestedCurrency::Stars => SUGGESTED_POST_COMMISSION_STARS,
                        SuggestedCurrency::Ton => SUGGESTED_POST_COMMISSION_TON,
                    };
                    let payout = price.after_commission(comm);
                    let pct = SuggestedPrice::format_commission_percent(comm);
                    let note = if self.is_admin {
                        format!("Channel receives {} ({pct}).", payout.format_label())
                    } else {
                        format!("Offer: {} (creator keeps {pct}).", price.format_label())
                    };
                    ui.label(
                        egui::RichText::new(note)
                            .size(11.5)
                            .color(colors.sub_text_fg),
                    );
                }

                ui.add_space(6.0);
                ui.checkbox(&mut self.use_schedule, "Specify publish time");
                if self.use_schedule {
                    ui.horizontal(|ui| {
                        ui.label("Publish in (hours):");
                        ui.add(egui::DragValue::new(&mut self.delay_hours).range(1..=744));
                    });
                }

                if let Some(ref err) = self.error {
                    ui.label(egui::RichText::new(err).color(colors.attention_fg));
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tg_lang::tr::lng_cancel()).clicked() {
                        action = Some(SuggestOptionsBoxAction::Cancelled);
                    }
                    if ui.button("Save Offer").clicked() {
                        match self.validate_and_build() {
                            Ok(opts) => {
                                self.error = None;
                                action = Some(SuggestOptionsBoxAction::Confirmed(opts));
                            }
                            Err(err) => {
                                self.error =
                                    Some(tg_app_core::user_error::box_error("monoforum", &err));
                            }
                        }
                    }
                });
            });

        action
    }
}

// ---------------------------------------------------------------------------
// DeclineSuggestBoxState (`RequestDeclineComment` in `api/api_suggest_post.cpp`)
// ---------------------------------------------------------------------------

/// Action emitted by [`DeclineSuggestBoxState::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclineSuggestBoxAction {
    /// Confirm declining `msg_id` with optional rejection comment.
    ConfirmDecline {
        /// Suggested post message id.
        msg_id: MsgId,
        /// Optional rejection reason.
        comment: Option<String>,
    },
    /// User cancelled.
    Cancelled,
}

/// Modal dialog asking for an optional decline reason (`RequestDeclineComment`).
#[derive(Debug, Clone)]
pub struct DeclineSuggestBoxState {
    /// Target suggested post message id.
    pub msg_id: MsgId,
    /// Optional rejection comment text.
    pub reason: String,
    /// The server is asked: only "Cancel" works.
    pub is_busy: bool,
    /// Why the post was not declined.
    pub error: Option<String>,
}

impl DeclineSuggestBoxState {
    /// Opens a decline confirmation box for `msg_id`.
    #[must_use]
    pub const fn new(msg_id: MsgId) -> Self {
        Self {
            msg_id,
            reason: String::new(),
            is_busy: false,
            error: None,
        }
    }

    /// Renders the decline confirmation modal.
    pub fn show(&mut self, ui: &mut Ui, colors: &HistoryColors) -> Option<DeclineSuggestBoxAction> {
        let over = tg_ui::over::Over::page(ui.ctx(), "tg_decline_suggest_box");
        let mut action = over.back().then_some(DeclineSuggestBoxAction::Cancelled);
        egui::Window::new("Decline Suggested Post")
            .id(Id::unique("tg_decline_suggest_box"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(340.0, 170.0))
            .show(ui.ctx(), |ui| {
                ui.label("Optionally add a reason for declining this suggested post:");
                let field = ui.add(
                    TextEdit::singleline(&mut self.reason)
                        .id(Id::unique("tg_decline_suggest_reason"))
                        .hint_text("Reason (optional)")
                        .desired_width(310.0),
                );
                tg_ui::widgets::input_field::focus_on_open(ui, &field);
                if let Some(error) = &self.error {
                    ui.label(egui::RichText::new(error).color(colors.attention_fg));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(tg_lang::tr::lng_cancel()).clicked() {
                        action = Some(DeclineSuggestBoxAction::Cancelled);
                    }
                    if self.is_busy {
                        let ui_colors = colors.ui_colors();
                        tg_app_info::boxes::waits::show_waiting_button(ui, &ui_colors);
                    } else if ui
                        .button(
                            egui::RichText::new(tg_lang::tr::lng_suggest_action_decline())
                                .color(colors.attention_fg),
                        )
                        .clicked()
                    {
                        let trimmed = self.reason.trim();
                        action = Some(DeclineSuggestBoxAction::ConfirmDecline {
                            msg_id: self.msg_id,
                            comment: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
                        });
                    }
                });
            });
        action
    }
}

// ---------------------------------------------------------------------------
// MonoforumSectionWidget (Channel Direct Messages UI)
// ---------------------------------------------------------------------------

/// Navigation / interaction event emitted by [`MonoforumSectionWidget::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonoforumSectionAction {
    /// Return to the parent channel history.
    Back,
    /// Show a status toast message.
    Toast(String),
    /// Accept or decline a suggested post.
    Decide {
        /// The post.
        msg_id: MsgId,
        /// What was chosen.
        decision: SuggestApprovalDecision,
    },
}

const PEOPLE_FAILED: &str = "The direct messages could not be loaded.";

/// Stateful Channel Direct Messages (monoforum) section widget: renders both the admin
/// sublist inbox (`messages.getSavedDialogs`) and an individual direct-message / suggested-post
/// thread (`messages.getSavedHistory`, `messages.toggleSuggestedPostApproval`, `messages.sendMessage`).
#[derive(Debug, Default)]
pub struct MonoforumSectionWidget {
    /// Currently selected sublist peer id (`None` = show sublists inbox).
    pub active_sublist: Option<PeerId>,
    /// Search query filtering the monoforum sublists inbox.
    pub search_query: String,
    /// Open price/time modal for configuring a suggested post.
    pub suggest_box: Option<SuggestOptionsBoxState>,
    /// Open decline-reason modal for rejecting a suggested post.
    pub decline_box: Option<DeclineSuggestBoxState>,
    /// The person the boxes above belong to.
    boxes_of: Option<PeerId>,
}

impl MonoforumSectionWidget {
    /// The boxes are about one person: with another one they close.
    pub(crate) fn sync_boxes_owner(&mut self) {
        if self.boxes_of != self.active_sublist {
            self.boxes_of = self.active_sublist;
            self.suggest_box = None;
            self.decline_box = None;
        }
    }

    /// Opens the box with price and time of the post in the field.
    pub(crate) fn open_suggest_box(
        &mut self,
        offer: &SuggestOptions,
        is_admin: bool,
        now_unix: i32,
    ) {
        self.suggest_box = Some(SuggestOptionsBoxState::new(
            SuggestMode::New,
            is_admin,
            offer,
            now_unix,
        ));
    }

    /// Takes refused new terms of a post back; `false` when the box is open already.
    pub(crate) fn take_back_terms(
        &mut self,
        refused: &RefusedSend,
        is_admin: bool,
        now_unix: i32,
    ) -> bool {
        let free = self.suggest_box.is_none();
        if free && let (Some(post), Some(terms)) = (refused.change_of, &refused.suggest) {
            self.suggest_box = Some(SuggestOptionsBoxState {
                change_of: Some(post),
                ..SuggestOptionsBoxState::new(SuggestMode::Change, is_admin, terms, now_unix)
            });
        }
        free
    }

    /// Renders the Channel Direct Messages (monoforum) section inside `rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        monoforum_peer_id: PeerId,
        channel_title: &str,
        is_admin: bool,
        now_unix: i32,
        list: Option<&mut PlaceList>,
        look: &PlaceLook<'_>,
        (offer, field_height): (&mut Option<SuggestOptions>, f32),
        backend: &mut dyn HistoryBackend,
    ) -> Option<MonoforumSectionAction> {
        let colors = look.colors;
        let mut action = None;
        self.sync_boxes_owner();

        // Top bar (54px)
        let top_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 54.0));
        ui.painter()
            .rect_filled(top_rect, CornerRadius::ZERO, colors.bar_bg);
        ui.painter().line_segment(
            [
                Pos2::new(top_rect.left(), top_rect.bottom()),
                Pos2::new(top_rect.right(), top_rect.bottom()),
            ],
            Stroke::new(1.0, colors.divider),
        );

        let sublists = backend
            .as_layer233_extras_mut()
            .map(|extras| extras.monoforum_sublists(monoforum_peer_id))
            .unwrap_or_default();
        let note = list_note(
            backend.list_state(ServerList::DirectMessages(monoforum_peer_id)),
            PEOPLE_FAILED,
        );
        let active_sublist_info = self
            .active_sublist
            .and_then(|sid| sublists.iter().find(|s| s.sublist_peer_id == sid).cloned());

        let header_title = if let Some(ref sub) = active_sublist_info {
            format!("{} — {}", sub.title, channel_title)
        } else {
            format!("Direct Messages • {channel_title}")
        };

        ui.scope_builder(egui::UiBuilder::new().max_rect(top_rect), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(10.0);
                if tg_app_core::ui_icons::back_button(ui, &tg_lang::tr::lng_create_group_back())
                    .clicked()
                {
                    if self.active_sublist.is_some() {
                        self.active_sublist = None;
                    } else {
                        action = Some(MonoforumSectionAction::Back);
                    }
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(header_title)
                        .strong()
                        .size(14.5)
                        .color(colors.bold_fg),
                );
            });
        });

        let body_rect = Rect::from_min_max(Pos2::new(rect.left(), top_rect.bottom()), rect.max);
        ui.painter()
            .rect_filled(body_rect, CornerRadius::ZERO, colors.canvas_bg);

        // The person was chosen this frame: the list comes with the next one.
        if self.active_sublist.is_some() && list.is_none() {
            ui.ctx().request_repaint();
        }
        if let (Some(_), Some(list)) = (self.active_sublist, list) {
            list.inner_mut().set_offers_to_us(is_admin);
            // Sublist thread view
            let suggest_bar_h = if offer.is_some() { 44.0 } else { 0.0 };
            let compose_h = field_height;
            let list_rect = Rect::from_min_max(
                body_rect.min,
                Pos2::new(
                    body_rect.right(),
                    (body_rect.bottom() - compose_h - suggest_bar_h).max(body_rect.top() + 40.0),
                ),
            );

            list.show(
                ui,
                list_rect,
                "No direct messages in this thread yet.",
                look,
                backend,
            );

            // Optional SuggestOptionsBar above compose
            if let Some(ref opts) = offer.clone() {
                let bar_rect = Rect::from_min_size(
                    Pos2::new(body_rect.left(), list_rect.bottom()),
                    Vec2::new(body_rect.width(), suggest_bar_h),
                );
                if let Some(bar_ev) =
                    paint_suggest_options_bar(ui, bar_rect, opts, SuggestMode::New, colors)
                {
                    match bar_ev {
                        SuggestOptionsBarAction::Edit => {
                            self.suggest_box = Some(SuggestOptionsBoxState::new(
                                SuggestMode::New,
                                is_admin,
                                opts,
                                now_unix,
                            ));
                        }
                        SuggestOptionsBarAction::Clear => {
                            *offer = None;
                        }
                    }
                }
            }

            // Compose bar
            let compose_rect = Rect::from_min_size(
                Pos2::new(body_rect.left(), body_rect.bottom() - compose_h),
                Vec2::new(body_rect.width(), compose_h),
            );
            list.place_field(compose_rect, "Write a direct message or suggested post...");
        } else if self.active_sublist.is_none() {
            // Sublists inbox view
            ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.add(
                        TextEdit::singleline(&mut self.search_query)
                            .id(Id::unique("tg_monoforum_search"))
                            .hint_text("Search direct messages...")
                            .desired_width((body_rect.width() - 24.0).max(120.0)),
                    );
                });
                ui.add_space(6.0);
                let q = self.search_query.trim().to_lowercase();
                ScrollArea::vertical()
                    .id_salt(("tg_monoforum_sublists", monoforum_peer_id.0))
                    .show(ui, |ui| {
                        let filtered: Vec<&MonoforumSublist> = sublists
                            .iter()
                            .filter(|s| {
                                q.is_empty()
                                    || s.title.to_lowercase().contains(&q)
                                    || s.last_preview.to_lowercase().contains(&q)
                            })
                            .collect();
                        if filtered.is_empty() {
                            ui.add_space(24.0);
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    egui::RichText::new(
                                        note.as_deref()
                                            .unwrap_or("No channel direct messages yet."),
                                    )
                                    .color(colors.sub_text_fg),
                                );
                            });
                        }
                        for sub in filtered {
                            let row_w = (body_rect.width() - 16.0).max(160.0);
                            let (row_rect, resp) =
                                ui.allocate_exact_size(Vec2::new(row_w, 56.0), Sense::click());
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    sub.title.clone(),
                                )
                            });
                            if !ui.is_rect_visible(row_rect) {
                                continue;
                            }
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(8),
                                    colors.bar_bg_over,
                                );
                            }
                            let avatar_center =
                                Pos2::new(row_rect.left() + 26.0, row_rect.center().y);
                            let rgb = sub.avatar_rgb;
                            ui.painter().circle_filled(
                                avatar_center,
                                18.0,
                                Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                            );
                            let initial = sub
                                .title
                                .chars()
                                .next()
                                .map(|c| c.to_uppercase().to_string())
                                .unwrap_or_else(|| "?".to_owned());
                            ui.painter().text(
                                avatar_center,
                                Align2::CENTER_CENTER,
                                initial,
                                FontId::proportional(14.0),
                                Color32::WHITE,
                            );

                            let tx = row_rect.left() + 54.0;
                            ui.painter().text(
                                Pos2::new(tx, row_rect.top() + 9.0),
                                Align2::LEFT_TOP,
                                &sub.title,
                                FontId::proportional(13.5),
                                colors.bold_fg,
                            );
                            ui.painter().text(
                                Pos2::new(tx, row_rect.top() + 29.0),
                                Align2::LEFT_TOP,
                                &sub.last_preview,
                                FontId::proportional(12.0),
                                colors.sub_text_fg,
                            );

                            if sub.unread_count > 0 || sub.unread_mark {
                                let badge_text = if sub.unread_count > 0 {
                                    sub.unread_count.to_string()
                                } else {
                                    "•".to_owned()
                                };
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(row_rect.right() - 34.0, row_rect.center().y - 10.0),
                                    Vec2::new(24.0, 20.0),
                                );
                                ui.painter().rect_filled(
                                    badge_rect,
                                    CornerRadius::same(10),
                                    colors.accent,
                                );
                                ui.painter().text(
                                    badge_rect.center(),
                                    Align2::CENTER_CENTER,
                                    badge_text,
                                    FontId::proportional(11.0),
                                    Color32::WHITE,
                                );
                            }

                            if resp.clicked() {
                                // Read once it is seen in the list.
                                self.active_sublist = Some(sub.sublist_peer_id);
                            }
                        }
                        if !sublists.is_empty() {
                            let list = ServerList::DirectMessages(monoforum_peer_id);
                            list_end(ui, list, PEOPLE_FAILED, &*backend, colors);
                        }
                    });
            });
        }

        // Modals
        let Some(backend) = backend.as_layer233_extras_mut() else {
            return action;
        };
        if let Some(sublist_peer_id) = self.active_sublist
            && let Some(ref mut box_state) = self.suggest_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            match ev {
                SuggestOptionsBoxAction::Confirmed(opts) => match box_state.change_of {
                    Some(msg_id) => match backend.suggest_post_changes(
                        monoforum_peer_id,
                        sublist_peer_id,
                        is_admin,
                        msg_id,
                        opts,
                    ) {
                        Ok(()) => self.suggest_box = None,
                        Err(err) => {
                            action = Some(MonoforumSectionAction::Toast(
                                tg_app_core::user_error::toast_error("monoforum", &err),
                            ))
                        }
                    },
                    None => {
                        *offer = Some(opts);
                        self.suggest_box = None;
                    }
                },
                SuggestOptionsBoxAction::Cancelled => {
                    self.suggest_box = None;
                }
            }
        }
        if self.active_sublist.is_some()
            && let Some(ref mut decline_state) = self.decline_box
            && let Some(ev) = decline_state.show(ui, colors)
        {
            match ev {
                DeclineSuggestBoxAction::ConfirmDecline { msg_id, comment } => {
                    decline_state.is_busy = true;
                    decline_state.error = None;
                    let decision = SuggestApprovalDecision::Reject { comment };
                    action = Some(MonoforumSectionAction::Decide { msg_id, decision });
                }
                DeclineSuggestBoxAction::Cancelled => {
                    self.decline_box = None;
                }
            }
        }

        action
    }

    /// A button of the offer under a message; returns the post that is accepted.
    pub(crate) fn offer_pressed(
        &mut self,
        pressed: SuggestCardAction,
        monoforum_peer_id: PeerId,
        is_admin: bool,
        now_unix: i32,
        backend: &mut dyn Layer233ExtrasBackend,
    ) -> Option<MsgId> {
        match pressed {
            SuggestCardAction::Accept(id) => return Some(id),
            SuggestCardAction::Decline(id) => {
                self.decline_box = Some(DeclineSuggestBoxState::new(id));
            }
            SuggestCardAction::SuggestChanges(id) => {
                let post = backend.suggested_post_for(monoforum_peer_id, id)?;
                let terms = SuggestOptions {
                    price: post.price,
                    schedule_date: post.schedule_date,
                };
                self.suggest_box = Some(SuggestOptionsBoxState {
                    change_of: Some(id),
                    ..SuggestOptionsBoxState::new(SuggestMode::Change, is_admin, &terms, now_unix)
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryWidget;
    use crate::history::mock::MockHistoryStore;
    use tg_app_core::history::backend::{HistoryBackend as _, SendPlace};
    use tg_app_core::history::sections_model::ThreadKey;

    fn direct(peer_id: PeerId, sublist_peer_id: PeerId) -> SendPlace {
        SendPlace::thread(ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        })
    }

    #[test]
    fn commission_and_ton_parsing_match_tdesktop() {
        let stars = SuggestedPrice::stars(1000);
        assert_eq!(
            stars.after_commission(SUGGESTED_POST_COMMISSION_STARS),
            SuggestedPrice::stars(850)
        );
        assert_eq!(SuggestedPrice::format_commission_percent(850), "85%");
        assert_eq!(SuggestedPrice::format_commission_percent(855), "85.5%");

        let ton_nanos = SuggestedPrice::parse_ton_nanos("1.5").expect("parse 1.5 TON");
        assert_eq!(ton_nanos, 1_500_000_000);
        let ton = SuggestedPrice::ton_nanos(ton_nanos);
        assert_eq!(ton.format_label(), "💎 1.5 TON");
        let after = ton.after_commission(SUGGESTED_POST_COMMISSION_TON);
        assert_eq!(after.total_nanos(), 1_275_000_000);
    }

    #[test]
    fn monoforum_reply_required_matches_chat_section_monoforum() {
        assert!(monoforum_reply_required(true, false, false, false));
        assert!(!monoforum_reply_required(true, false, false, true));
        assert!(!monoforum_reply_required(true, false, true, false));
        assert!(!monoforum_reply_required(true, true, false, false));
        assert!(!monoforum_reply_required(false, false, false, false));
    }

    #[test]
    fn text_and_price_stay_with_the_person_they_were_typed_for() {
        let channel = PeerId::from_channel(3099);
        let (mira, sam) = (PeerId::from_user(1001), PeerId::from_user(1002));
        let mut backend = crate::history::mock::MockHistoryStore::new();
        let mut widget = HistoryWidget::new();
        widget.monoforum_active = Some((channel, "Channel".to_owned(), true));
        let offer = SuggestOptions {
            price: Some(SuggestedPrice::stars(250)),
            schedule_date: None,
        };
        let mut open = |widget: &mut HistoryWidget, who: Option<PeerId>| {
            widget.monoforum_section.active_sublist = who;
            widget.monoforum_section.sync_boxes_owner();
            widget.change_place(who.map(|who| direct(channel, who)), &mut backend);
        };

        open(&mut widget, Some(mira));
        widget.compose.text = "for Mira".to_owned();
        widget.compose.suggest = Some(offer.clone());
        widget.monoforum_section.suggest_box = Some(SuggestOptionsBoxState::new(
            SuggestMode::New,
            true,
            &offer,
            0,
        ));

        open(&mut widget, None);
        open(&mut widget, Some(sam));
        assert_eq!(widget.compose.text, "");
        assert_eq!(widget.compose.suggest, None);
        assert!(widget.monoforum_section.suggest_box.is_none());
        widget.compose.text = "for Sam".to_owned();

        // Straight to the other person, without the list between.
        open(&mut widget, Some(mira));
        assert_eq!(widget.compose.text, "for Mira");
        assert_eq!(widget.compose.suggest, Some(offer));
        open(&mut widget, Some(sam));
        assert_eq!(widget.compose.text, "for Sam");
        assert_eq!(widget.compose.suggest, None);
    }

    #[test]
    fn an_offer_without_text_is_saved_and_a_sent_one_is_gone() {
        let channel = PeerId::from_channel(3099);
        let mira = PeerId::from_user(1001);
        let place = direct(channel, mira);
        let key = place.thread;
        let mut backend = crate::history::mock::MockHistoryStore::new();
        let mut info = backend
            .peer_info(crate::history::mock_ext::DEMO_CHANNEL_PEER_ID)
            .expect("a channel");
        info.summary.id = channel;
        info.summary.can_send = true;
        backend.register_peer(info);
        let mut widget = HistoryWidget::new();
        widget.monoforum_active = Some((channel, "Channel".to_owned(), true));
        widget.change_place(Some(place), &mut backend);
        widget.compose.suggest = Some(SuggestOptions::default());
        let ctx = egui::Context::default();
        let frame = |widget: &mut HistoryWidget, backend: &mut MockHistoryStore, at: f64| {
            let input = egui::RawInput {
                time: Some(at),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let palette = tg_app_core::stand_in::theme::Palette::day();
                let colors = crate::history::look::history_colors(&palette);
                let look = PlaceLook {
                    colors: &colors,
                    palette: &palette,
                    wide: false,
                };
                let rect = ui.max_rect();
                widget.begin_field(ui, backend, at);
                if let Some(open) = &mut widget.open_place {
                    open.place_field(rect, "");
                }
                widget.show_place_field(ui, None, &look, backend, at);
            });
            out.textures_delta.clear();
        };
        frame(&mut widget, &mut backend, 1.0);
        assert!(backend.load_rich_draft(key).is_none(), "not on every frame");
        frame(&mut widget, &mut backend, 2.5);
        let saved = backend.load_rich_draft(key).expect("the offer");
        assert_eq!(saved.suggest, Some(SuggestOptions::default()));

        widget.compose.text = "The post".to_owned();
        widget.compose.pending_shortcut = Some(crate::history::compose::ComposeShortcut::Send);
        frame(&mut widget, &mut backend, 2.6);
        assert_eq!(widget.compose.suggest, None);
        assert!(backend.load_rich_draft(key).is_none());
    }

    #[test]
    fn sublist_read_till_clears_unread_count() {
        let mut sub = MonoforumSublist {
            parent_peer_id: PeerId::from_channel(3099),
            sublist_peer_id: PeerId::from_user(1001),
            title: "Mira Vance".to_owned(),
            avatar_rgb: [90, 140, 210],
            top_message_id: MsgId(20),
            last_preview: "Suggested post".to_owned(),
            last_date_unix: 1_795_341_600,
            read_inbox_max_id: MsgId(10),
            read_outbox_max_id: MsgId(10),
            unread_count: 3,
            unread_reactions_count: 0,
            unread_mark: true,
            nopaid_messages_exception: false,
            draft_text: None,
        };
        sub.apply_read_till(MsgId(20), false);
        assert_eq!(sub.read_inbox_max_id, MsgId(20));
        assert_eq!(sub.unread_count, 0);
        assert!(!sub.unread_mark);
    }
}
