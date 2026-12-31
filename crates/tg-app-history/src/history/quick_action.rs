//! History bubble quick actions: configurable double-click Reply/React and hover corner buttons.
//!
//! Port origin:
//! - `Telegram/SourceFiles/history/view/history_view_quick_action.h`
//! - `Telegram/SourceFiles/history/view/history_view_quick_action.cpp`

use egui::{CursorIcon, Pos2, Rect, Sense, Ui, Vec2};
use tg_core::settings::DoubleClickQuickAction;
use tg_ui::anim::{SimpleAnimation, Transition};
use tg_ui::painter::BoxShadow;
use tg_ui::stand_in::{BoxShadowStyle, Point};
use tg_ui::tg_style::st;

use crate::history::backend::HistoryMessage;
use crate::history::bubble_info::date_font;
use crate::history::look;
use crate::history::theme::HistoryColors;
use tg_app_core::stand_in::types::MsgId;

/// Default quick reaction emoji used when double-clicking a bubble with
/// [`DoubleClickQuickAction::React`].
pub const DEFAULT_QUICK_REACTION_EMOJI: &str = "❤️";

/// Duration of the hover corner quick-action fade-in (`kToggleDuration`, ms).
pub const BUBBLE_QUICK_ACTION_FADE_MS: u32 = 120;
/// The pointer stays on a bubble this long before the buttons show (`kButtonShowDelay`, seconds).
pub const BUBBLE_QUICK_ACTION_DELAY_SECS: f64 = 0.3;

/// Action resolved from a double-click or corner quick-action button on a message bubble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryQuickActionOutcome {
    /// Start replying to `msg_id`.
    Reply(MsgId),
    /// Toggle quick reaction `emoji` on `msg_id`.
    React {
        /// Target message ID.
        msg_id: MsgId,
        /// Emoji to toggle.
        emoji: String,
    },
    /// Forward `msg_id`.
    Forward(MsgId),
}

/// Resolves the double-click quick action on `msg` matching
/// `HistoryView::CurrentQuickAction()` (`history_view_quick_action.cpp`).
#[must_use]
pub fn resolve_double_click_action(
    configured: DoubleClickQuickAction,
    msg: &HistoryMessage,
    default_reaction: &str,
) -> Option<HistoryQuickActionOutcome> {
    if msg.is_service() || !msg.id.is_regular() {
        return None;
    }
    match configured {
        DoubleClickQuickAction::Reply => Some(HistoryQuickActionOutcome::Reply(msg.id)),
        DoubleClickQuickAction::React => {
            let emoji = if default_reaction.trim().is_empty() {
                DEFAULT_QUICK_REACTION_EMOJI.to_owned()
            } else {
                default_reaction.trim().to_owned()
            };
            Some(HistoryQuickActionOutcome::React {
                msg_id: msg.id,
                emoji,
            })
        }
        DoubleClickQuickAction::None => None,
    }
}

/// Tracks hover opacity animation for bubble corner quick-action pills.
#[derive(Debug, Default)]
pub struct BubbleHoverQuickActions {
    hovered_msg: Option<MsgId>,
    /// Since when, until the buttons show.
    waiting_since: Option<f64>,
    fade_anim: SimpleAnimation,
}

impl BubbleHoverQuickActions {
    /// Updates hovered message and returns opacity in `0.0..=1.0` for `msg_id`.
    pub fn opacity_for(
        &mut self,
        msg_id: MsgId,
        is_hovered: bool,
        now_secs: f64,
        reduced_motion: bool,
    ) -> f32 {
        if is_hovered && self.hovered_msg != Some(msg_id) {
            self.hovered_msg = Some(msg_id);
            self.waiting_since = Some(now_secs);
            self.fade_anim.stop();
        }
        if self.hovered_msg == Some(msg_id)
            && is_hovered
            && let Some(since) = self.waiting_since
        {
            if now_secs - since < BUBBLE_QUICK_ACTION_DELAY_SECS {
                return 0.0;
            }
            self.waiting_since = None;
            let dur = if reduced_motion {
                0
            } else {
                BUBBLE_QUICK_ACTION_FADE_MS
            };
            self.fade_anim
                .start(now_secs, 0.0, 1.0, dur, Transition::EaseOutCubic);
        }
        if self.hovered_msg == Some(msg_id) {
            if is_hovered {
                self.fade_anim.sample(now_secs, 1.0) as f32
            } else {
                // Hover lost: hide at once and stop the fade so nothing keeps repainting.
                self.hovered_msg = None;
                self.waiting_since = None;
                self.fade_anim.stop();
                0.0
            }
        } else {
            0.0
        }
    }

    /// A button did what it is for: the buttons go, and come back like for a new bubble.
    pub fn hide(&mut self) {
        *self = Self::default();
    }

    /// Whether the buttons of `msg_id` show.
    #[must_use]
    pub fn shown_for(&self, msg_id: MsgId) -> bool {
        self.hovered_msg == Some(msg_id) && self.waiting_since.is_none()
    }

    /// Seconds until the buttons of the bubble under the pointer show, while it waits.
    #[must_use]
    pub fn shows_in(&self, now_secs: f64) -> Option<f64> {
        self.waiting_since
            .map(|since| (since + BUBBLE_QUICK_ACTION_DELAY_SECS - now_secs).max(0.0))
    }

    /// Returns `true` while the fade animation is running.
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.fade_anim.animating()
    }
}

#[cfg(test)]
mod tests_wp75 {
    use super::*;

    #[test]
    fn hover_loss_stops_the_fade_animation_immediately() {
        let mut quick = BubbleHoverQuickActions::default();
        let msg = MsgId(7);
        assert_eq!(quick.opacity_for(msg, true, 9.0, false), 0.0);
        assert!(!quick.is_animating() && quick.shows_in(9.0).is_some());
        let shown = quick.opacity_for(msg, true, 10.0, false);
        assert!(shown < 1.0, "fade-in starts from transparent");
        assert!(quick.is_animating());
        assert_eq!(quick.opacity_for(msg, false, 10.01, false), 0.0);
        assert!(
            !quick.is_animating(),
            "hover loss must stop the fade animation (history_view_quick_action.cpp)"
        );
    }
}

/// Where the two corner buttons of a bubble are, at their full size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerButtonPlaces {
    /// The quick reaction, at the bottom corner.
    pub reaction: Rect,
    /// "Reply", at the top right corner.
    pub reply: Rect,
}

/// `Message::reactionButtonParameters` and `Message::replyButtonParameters`: the reaction is on
/// the side the chat has room on, `reply_text` wide "Reply" above the right end.
#[must_use]
pub fn corner_button_places(
    bubble: Rect,
    row: Rect,
    has_right_layout: bool,
    has_share_button: bool,
    reply_text: f32,
) -> CornerButtonPlaces {
    let px = |value: tg_ui::tg_style::Pixels| value.raw() as f32;
    let size = Vec2::new(
        px(st::reaction_corner_size.width),
        px(st::reaction_corner_size.height),
    );
    let shift = st::reaction_corner_center;
    let x = if has_right_layout {
        bubble.left() - px(shift.x)
    } else if has_share_button {
        bubble.right()
    } else {
        bubble.right() + px(shift.x)
    };
    let shadow = st::reaction_corner_shadow;
    let min_skip = (px(shadow.left) + size.x + px(shadow.right)) / 2.0;
    let x = x.max(row.left() + min_skip).min(row.right() - min_skip);
    let reaction = Rect::from_center_size(Pos2::new(x, bubble.bottom() + px(shift.y)), size);

    let padding = st::reply_corner_text_padding;
    let width = px(padding.left) + reply_text + px(padding.right);
    let inner_right = px(shift.x) + size.x / 2.0;
    let center = Pos2::new(
        bubble.right() + inner_right - width,
        bubble.top() + px(st::reply_corner_center.y),
    );
    CornerButtonPlaces {
        reaction,
        reply: Rect::from_center_size(center, Vec2::new(width, px(st::reply_corner_height))),
    }
}

/// What [`show_bubble_hover_quick_actions`] offers beside a bubble.
#[derive(Debug, Clone, Copy)]
pub struct CornerButtons {
    /// `Message::displayFastReply` with `CoreSettings::corner_reply`.
    pub reply: bool,
    /// The quick reaction, with `CoreSettings::corner_reaction`.
    pub reaction: bool,
    /// A share button stands beside the bubble.
    pub has_share_button: bool,
    /// The bubble's `MessageLayout::has_right_layout`.
    pub has_right_layout: bool,
    /// The bubble and the row it is in.
    pub place: (Rect, Rect),
}

/// Paints "Reply" beside the bubble (`ReplyButton::Manager`) and returns it when it was pressed;
/// `painted` gets where it is, and `reaction` where the quick reaction goes, which
/// [`crate::history::corner_strip`] shows over all messages.
pub fn show_bubble_hover_quick_actions(
    ui: &mut Ui,
    msg: &HistoryMessage,
    buttons: CornerButtons,
    opacity: f32,
    colors: &HistoryColors,
    painted: &mut Vec<Rect>,
    reaction: &mut Option<Rect>,
) -> Option<HistoryQuickActionOutcome> {
    if msg.is_service() || !msg.id.is_regular() || opacity <= 0.02 {
        return None;
    }
    let reply_text = ui.painter().layout_no_wrap(
        tg_lang::tr::lng_fast_reply(),
        date_font(),
        colors.msg_in_date_fg,
    );
    let (bubble_rect, row_rect) = buttons.place;
    let places = corner_button_places(
        bubble_rect,
        row_rect,
        buttons.has_right_layout,
        buttons.has_share_button,
        reply_text.size().x.ceil(),
    );
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    let button = |ui: &mut Ui, index: usize, rect: Rect, label: &str| {
        let id = ui
            .scope_id()
            .with(("tg_bubble_quick_action", msg.id.0, index));
        let resp = ui.interact(rect, id, Sense::click());
        let accessible = format!("{label} (message {})", msg.id.0);
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, accessible.clone())
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        resp
    };
    let mut triggered = None;
    if buttons.reply {
        let rect = places.reply;
        let resp = button(ui, 0, rect, "Quick Reply");
        painted.push(rect);
        paint_pill(&painter, rect, colors);
        let left = rect.left() + st::reply_corner_text_padding.left.raw() as f32;
        let top = rect.center().y - reply_text.size().y / 2.0;
        painter.galley(
            Pos2::new(left.round(), top.round()),
            reply_text,
            colors.msg_in_date_fg,
        );
        if resp.clicked() {
            triggered = Some(HistoryQuickActionOutcome::Reply(msg.id));
        }
    }
    if buttons.reaction {
        *reaction = Some(places.reaction);
    }
    triggered
}

/// The white pill with its shadow (`Ui::RoundAreaWithShadow`).
fn paint_pill(painter: &egui::Painter, rect: Rect, colors: &HistoryColors) {
    let radius = rect.height() / 2.0;
    BoxShadow::new(BoxShadowStyle {
        blur_radius: st::reaction_corner_shadow.left.raw() as f32,
        offset: Point::new(0.0, 0.0),
        opacity: f32::from(look::named(colors, "shadowFg").a()) / 255.0,
    })
    .paint(painter.ctx(), painter, rect, radius);
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(radius.round() as u8),
        look::named(colors, "windowBg"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::mock::MockHistoryStore;
    use tg_app_core::history::backend::HistoryBackend;
    use tg_app_core::stand_in::types::PeerId;

    #[test]
    fn the_reaction_is_on_the_side_with_room() {
        let row = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(600.0, 100.0));
        let incoming = Rect::from_min_max(Pos2::new(16.0, 10.0), Pos2::new(200.0, 60.0));
        let places = corner_button_places(incoming, row, false, false, 33.0);
        assert_eq!(places.reaction.center(), Pos2::new(207.0, 51.0));
        assert_eq!(places.reply.center(), Pos2::new(180.0, 8.0));
        let outgoing = Rect::from_min_max(Pos2::new(400.0, 10.0), Pos2::new(584.0, 60.0));
        let places = corner_button_places(outgoing, row, true, false, 33.0);
        assert_eq!(places.reaction.center(), Pos2::new(393.0, 51.0));
        // A post leaves the room to its share button.
        let places = corner_button_places(incoming, row, false, true, 33.0);
        assert_eq!(places.reaction.center().x, 200.0);
    }

    #[test]
    fn resolve_double_click_respects_configured_action() {
        let mut store = MockHistoryStore::new();
        let peer_id = PeerId(1);
        let msg = store
            .send_message(
                peer_id,
                tg_app_core::history::backend::SendMessageRequest {
                    text: tg_text::TextWithEntities::simple("Quick action sample".to_owned()),
                    reply_to: None,
                    silent: false,
                },
            )
            .expect("send sample message");

        assert_eq!(
            resolve_double_click_action(DoubleClickQuickAction::Reply, &msg, "🔥"),
            Some(HistoryQuickActionOutcome::Reply(msg.id))
        );
        assert_eq!(
            resolve_double_click_action(DoubleClickQuickAction::React, &msg, "🔥"),
            Some(HistoryQuickActionOutcome::React {
                msg_id: msg.id,
                emoji: "🔥".to_owned(),
            })
        );
        assert_eq!(
            resolve_double_click_action(DoubleClickQuickAction::None, &msg, "🔥"),
            None
        );
    }
}
