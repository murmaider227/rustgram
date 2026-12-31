//! Dialogs top-bar promo suggestions banner (`help.getPromoData` / `help.dismissSuggestion`).
//!
//! Port of `Telegram/SourceFiles/dialogs/suggestions/*`:
//! - `suggestion.h` / `suggestion.cpp` (priority ordering & lifecycle)
//! - `suggestion_userpic_setup.cpp`, `suggestion_premium_offer.cpp`,
//!   `suggestion_birthday_setup.cpp`, `suggestion_birthday_contacts.cpp`,
//!   `suggestion_low_credits_subs.cpp`, `suggestion_premium_grace.cpp`,
//!   `suggestion_custom_promo.cpp`, `suggestion_gift_auctions.cpp`,
//!   `suggestion_unreviewed_auth.cpp`.

use std::collections::BTreeSet;
use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{
    Color32, CornerRadius, CursorIcon, Galley, Key, Painter, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};
use tg_ui::effects::ripple::{RippleMask, update_and_paint_ripple};
use tg_ui::fonts::font_id_from_style;
use tg_ui::painter::BoxShadow;
use tg_ui::style::{BoxShadowStyle, RippleAnimationStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::userpic::EmptyUserpic;

use crate::dialogs::layout::{DialogColors, paint_text_from_top};
use crate::dialogs::widget::icon_button_at;
use tg_app_core::core_types::dto::contacts_extras::ContactBirthdayEntry;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;

pub use tg_app_core::core_types::misc::{
    PromoDataSnapshot, PromoSuggestion, PromoSuggestionKind, SuggestionAction, SuggestionPriority,
};

/// Server suggestion key for the Today's Birthdays top-bar banner
/// (`kSugBirthdayContacts` in `suggestion_birthday_contacts.cpp:30`).
pub const KEY_BIRTHDAY_CONTACTS_TODAY: &str = "BIRTHDAY_CONTACTS_TODAY";

/// Stateful container selecting the active top-bar suggestion and tracking local dismissals.
#[derive(Debug, Default, Clone)]
pub struct PromoSuggestionsState {
    items: Vec<PromoSuggestion>,
    dismissed: BTreeSet<String>,
    expires: i32,
    today_birthdays: Vec<ContactBirthdayEntry>,
    birthdays_synced: bool,
}

impl PromoSuggestionsState {
    /// Creates an empty suggestions state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the current suggestions from a server [`PromoDataSnapshot`].
    pub fn apply_snapshot(&mut self, snapshot: PromoDataSnapshot) {
        self.expires = snapshot.expires;
        for key in snapshot.dismissed_suggestions {
            self.dismissed.insert(key);
        }

        let mut next = Vec::new();
        for key in snapshot.pending_suggestions {
            if let Some(built) = suggestion_from_server_key(&key, snapshot.promo_peer) {
                next.push(built);
            }
        }
        if let Some(custom) = snapshot.custom_suggestion {
            next.push(custom);
        }
        next.sort_by_key(|s| s.priority);
        self.items = next;
        if self.birthdays_synced {
            self.rebuild_birthday_contacts_suggestion();
        }
    }

    /// Synchronizes today's contact birthdays from `contacts.getBirthdays`
    /// (`PromoSuggestions::requestContactBirthdays` + `suggestion_birthday_contacts.cpp`).
    ///
    /// Filters `entries` to contacts whose birthday falls on `(today_month, today_day)`.
    /// When one or more contacts have a birthday today (and the banner was not dismissed),
    /// populates or enriches the `"BIRTHDAY_CONTACTS_TODAY"` suggestion banner; when none
    /// match, clears any stale birthday-contacts banner.
    pub fn sync_contact_birthdays(
        &mut self,
        today_month: u8,
        today_day: u8,
        entries: Vec<ContactBirthdayEntry>,
    ) {
        self.birthdays_synced = true;
        self.today_birthdays = entries
            .into_iter()
            .filter(|entry| {
                (1..=12).contains(&entry.birthday.month)
                    && (1..=31).contains(&entry.birthday.day)
                    && entry.birthday.month == today_month
                    && entry.birthday.day == today_day
            })
            .collect();
        self.rebuild_birthday_contacts_suggestion();
    }

    /// Returns contacts whose birthday matches today from the last `contacts.getBirthdays` sync.
    #[must_use]
    pub fn today_birthdays(&self) -> &[ContactBirthdayEntry] {
        &self.today_birthdays
    }

    fn rebuild_birthday_contacts_suggestion(&mut self) {
        if self.today_birthdays.is_empty() {
            self.items.retain(|s| s.key != KEY_BIRTHDAY_CONTACTS_TODAY);
            return;
        }
        if self.dismissed.contains(KEY_BIRTHDAY_CONTACTS_TODAY) {
            return;
        }
        let is_single = self.today_birthdays.len() == 1;
        let (title, description, peer_id) = if is_single {
            let first = &self.today_birthdays[0];
            let short_name = first
                .display_name
                .split_whitespace()
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&first.display_name);
            (
                strip_bold_markers(
                    &tg_lang::tr::lng_dialogs_suggestions_birthday_contact_title(short_name),
                ),
                tg_lang::tr::lng_dialogs_suggestions_birthday_contact_about(),
                Some(first.peer_id),
            )
        } else {
            (
                strip_bold_markers(
                    &tg_lang::tr::lng_dialogs_suggestions_birthday_contacts_title(
                        self.today_birthdays.len() as i64,
                    ),
                ),
                tg_lang::tr::lng_dialogs_suggestions_birthday_contacts_about(),
                None,
            )
        };
        self.push(PromoSuggestion {
            key: KEY_BIRTHDAY_CONTACTS_TODAY.to_owned(),
            priority: SuggestionPriority::BirthdayContacts,
            kind: PromoSuggestionKind::BirthdayContacts,
            title,
            description,
            peer_id,
            dismissible: true,
        });
    }

    /// Adds a custom/local suggestion (useful for tests or client-side offers).
    pub fn push(&mut self, suggestion: PromoSuggestion) {
        self.items.retain(|existing| existing.key != suggestion.key);
        self.items.push(suggestion);
        self.items.sort_by_key(|s| s.priority);
    }

    /// Marks `key` as dismissed locally so it is no longer returned by [`Self::active`].
    pub fn mark_dismissed(&mut self, key: &str) {
        self.dismissed.insert(key.to_owned());
        self.items.retain(|s| s.key != key);
    }

    /// Returns the highest-priority non-dismissed suggestion, if any.
    #[must_use]
    pub fn active(&self) -> Option<&PromoSuggestion> {
        self.items.iter().find(|s| !self.dismissed.contains(&s.key))
    }

    /// Returns expiration timestamp from the last `help.getPromoData` response.
    #[must_use]
    pub const fn expires(&self) -> i32 {
        self.expires
    }

    /// Returns whether `key` has been dismissed.
    #[must_use]
    pub fn is_dismissed(&self, key: &str) -> bool {
        self.dismissed.contains(key)
    }
}

/// Maps well-known Telegram server suggestion keys from `help.promoData.pending_suggestions`
/// to structured [`PromoSuggestion`] entries.
#[must_use]
pub fn suggestion_from_server_key(key: &str, peer_id: Option<PeerId>) -> Option<PromoSuggestion> {
    // The server's other keys ("VALIDATE_PHONE_NUMBER", "AUTOARCHIVE_POPULAR") have their places
    // in the settings; the chat list has no card for them (`dialogs/suggestions/`).
    let (priority, kind, title, description) = match key {
        "USERPIC_SETUP" => (
            SuggestionPriority::UserpicSetup,
            PromoSuggestionKind::UserpicSetup,
            tg_lang::tr::lng_dialogs_suggestions_userpics_title(),
            tg_lang::tr::lng_dialogs_suggestions_userpics_about(),
        ),
        // The title names a discount that is not known here.
        "PREMIUM_ANNUAL" => (
            SuggestionPriority::PremiumOffer,
            PromoSuggestionKind::PremiumOffer,
            "Telegram Premium".to_owned(),
            tg_lang::tr::lng_dialogs_suggestions_premium_annual_about(),
        ),
        "PREMIUM_UPGRADE" => (
            SuggestionPriority::PremiumOffer,
            PromoSuggestionKind::PremiumOffer,
            "Telegram Premium".to_owned(),
            tg_lang::tr::lng_dialogs_suggestions_premium_upgrade_about(),
        ),
        "PREMIUM_RESTORE" => (
            SuggestionPriority::PremiumOffer,
            PromoSuggestionKind::PremiumOffer,
            "Telegram Premium".to_owned(),
            tg_lang::tr::lng_dialogs_suggestions_premium_restore_about(),
        ),
        "BIRTHDAY_SETUP" => (
            SuggestionPriority::BirthdaySetup,
            PromoSuggestionKind::BirthdaySetup,
            tg_lang::tr::lng_dialogs_suggestions_birthday_title(),
            tg_lang::tr::lng_dialogs_suggestions_birthday_about(),
        ),
        "BIRTHDAY_CONTACTS_TODAY" => (
            SuggestionPriority::BirthdayContacts,
            PromoSuggestionKind::BirthdayContacts,
            "Contact Birthday Today".to_owned(),
            tg_lang::tr::lng_dialogs_suggestions_birthday_contacts_about(),
        ),
        "STARS_SUBSCRIPTION_LOW_BALANCE" => (
            SuggestionPriority::LowCreditsSubs,
            PromoSuggestionKind::LowCreditsSubs,
            "Low Telegram Stars Balance".to_owned(),
            tg_lang::tr::lng_dialogs_suggestions_credits_sub_low_about(),
        ),
        "PREMIUM_GRACE" => (
            SuggestionPriority::PremiumGrace,
            PromoSuggestionKind::PremiumGrace,
            tg_lang::tr::lng_dialogs_suggestions_premium_grace_title(),
            tg_lang::tr::lng_dialogs_suggestions_premium_grace_about(),
        ),
        "GIFT_AUCTIONS" => (
            SuggestionPriority::GiftAuctions,
            PromoSuggestionKind::GiftAuctions,
            "Active Gift Auctions".to_owned(),
            "Check your bids on limited Star Gifts.".to_owned(),
        ),
        _ => return None,
    };

    Some(PromoSuggestion {
        key: key.to_owned(),
        priority,
        kind,
        title,
        description,
        peer_id,
        dismissible: true,
    })
}

/// How the card is laid out in a column `width` wide (`TopBarSuggestionContent::draw`,
/// `fullHeightFor` in `dialogs/ui/dialogs_top_bar_suggestion_content.cpp`).
struct CardLayout {
    title: Arc<Galley>,
    about: Arc<Galley>,
    /// Left of the texts, from the left of the column.
    text_left: f32,
    title_top: f32,
    about_top: f32,
    height: f32,
}

/// Contacts with a birthday today that get a userpic on the card.
const MAX_CARD_USERPICS: usize = 3;

/// Height of a line of `size` px Open Sans (`style::font::height`).
fn font_height(font: tg_ui::tg_style::Font) -> f32 {
    (font.scaled_size() as f32 * 1.3618).round()
}

fn card_userpics(active: &PromoSuggestion, state: &PromoSuggestionsState) -> usize {
    if active.kind == PromoSuggestionKind::BirthdayContacts {
        state.today_birthdays().len().min(MAX_CARD_USERPICS)
    } else {
        0
    }
}

fn card_layout(
    painter: &Painter,
    state: &PromoSuggestionsState,
    active: &PromoSuggestion,
    width: f32,
    colors: &DialogColors<'_>,
) -> CardLayout {
    let margins = st::dialogs_top_bar_suggestion_margins;
    let pad = st::msg_reply_padding.top.0 as f32;
    let userpics = card_userpics(active, state);
    let left_padding = if userpics > 0 {
        let style = &st::dialogs_top_bar_suggestion_userpics;
        let strip = style.size.0 + (userpics as i32 - 1) * (style.size.0 - style.shift.0);
        (2 * st::dialogs_top_bar_suggestion_icon_padding.0 + strip) as f32
    } else {
        st::dialogs_top_bar_left_padding.0 as f32
    };
    let close = if active.dismissible {
        st::dialogs_cancel_search_in_peer.width.0 as f32
    } else {
        0.0
    };
    let text_left = margins.left.0 as f32 + left_padding;
    let available = (width - text_left - margins.right.0 as f32 - close).max(1.0);
    let title_font = st::dialogs_top_bar_suggestion_title_style.font;
    let about_font = st::dialogs_top_bar_suggestion_about_style.font;
    let lay = |text: &str, font, color, max_rows| {
        let mut job =
            LayoutJob::simple(text.to_owned(), font_id_from_style(font), color, available);
        job.wrap.max_rows = max_rows;
        painter.layout_job(job)
    };
    let title = lay(&active.title, title_font, colors.color("windowFg"), 2);
    let about_h = font_height(about_font);
    // The line that leaves less than three more of `sponsoredMessageBarMaxHeight` is cut.
    let max_card = st::sponsored_message_bar_max_height.0 as f32;
    let max_rows = ((max_card / about_h - 3.0).floor() as usize + 1).max(1);
    let about = lay(
        &active.description,
        about_font,
        colors.sub_text_fg(),
        max_rows,
    );
    let mut about_top = pad + font_height(st::semibold_font);
    if title.rows.len() > 1 {
        about_top += font_height(title_font);
    }
    let card = (about_top + about.rows.len() as f32 * about_h + pad).min(max_card);
    CardLayout {
        title,
        about,
        text_left,
        title_top: margins.top.0 as f32 + pad,
        about_top: margins.top.0 as f32 + about_top,
        height: card + (margins.top.0 + margins.bottom.0) as f32,
    }
}

/// Height of the card over the chat list, `0` without a suggestion. The list keeps this much
/// room above its first row and scrolls under the card (`MountTopBarSuggestion`).
#[must_use]
pub fn top_bar_suggestion_height(
    painter: &Painter,
    state: &PromoSuggestionsState,
    width: f32,
    palette: &Palette,
) -> f32 {
    let colors = DialogColors::new(palette);
    state.active().map_or(0.0, |active| {
        card_layout(painter, state, active, width, &colors).height
    })
}

/// The bubble the card is painted on (`PaintSuggestionBubbleBackground`, `PaintPillBackground`).
fn paint_card_background(painter: &Painter, outer: Rect, card: Rect, colors: &DialogColors<'_>) {
    let bg = colors.color("dialogsBg");
    // Rows that scroll under the card fade out behind its upper half (`PaintTopFade`).
    let fade = Rect::from_min_max(outer.min, Pos2::new(outer.right(), card.center().y));
    let mut mesh = egui::Mesh::default();
    for (pos, color) in [
        (fade.left_top(), bg),
        (fade.right_top(), bg),
        (fade.right_bottom(), Color32::TRANSPARENT),
        (fade.left_bottom(), Color32::TRANSPARENT),
    ] {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));

    let radius = card_radius(card);
    BoxShadow::new(BoxShadowStyle::from_tg(
        &st::dialogs_top_bar_suggestion_shadow,
    ))
    .paint(painter.ctx(), painter, card, radius);
    let corner = CornerRadius::same(radius as u8);
    painter.rect_filled(card, corner, bg);
    // `PaintPillOutline`.
    let light =
        (u16::from(bg.r().max(bg.g()).max(bg.b())) + u16::from(bg.r().min(bg.g()).min(bg.b()))) / 2
            >= 128;
    if light {
        painter.rect_stroke(
            card,
            corner,
            Stroke::new(0.6, Color32::from_black_alpha(20)),
            StrokeKind::Outside,
        );
    } else {
        for (alpha, from, till) in [(40.0, 0.0, 0.5), (20.0, 1.0, 0.5)] {
            // White that fades from the upper and from the lower edge to the middle.
            const STEPS: usize = 8;
            for step in 0..STEPS {
                let at = |s: usize| from + (till - from) * (s as f32 / STEPS as f32);
                let (y0, y1) = (
                    card.top() + card.height() * at(step),
                    card.top() + card.height() * at(step + 1),
                );
                let band =
                    Rect::from_x_y_ranges(card.x_range().expand(1.0), y0.min(y1)..=y0.max(y1));
                let share = 1.0 - (step as f32 + 0.5) / STEPS as f32;
                painter
                    .with_clip_rect(painter.clip_rect().intersect(band))
                    .rect_stroke(
                        card,
                        corner,
                        Stroke::new(1.0, Color32::from_white_alpha((alpha * share) as u8)),
                        StrokeKind::Inside,
                    );
            }
        }
    }
}

/// `PillRadius`, not more than half of the card.
fn card_radius(card: Rect) -> f32 {
    let one_line = 2.0 * st::msg_reply_padding.top.0 as f32
        + font_height(st::semibold_font)
        + font_height(st::dialogs_top_bar_suggestion_about_style.font);
    (one_line / 2.0)
        .floor()
        .min((card.width() / 2.0).floor())
        .min((card.height() / 2.0).floor())
}

/// Renders the active top-bar promo suggestion card at the top of `place`, over the chat list.
///
/// Mirrors `Dialogs::TopBarSuggestionContent` (`dialogs_top_bar_suggestion_content.cpp`).
pub fn render_top_bar_suggestion(
    ui: &mut Ui,
    place: Rect,
    state: &mut PromoSuggestionsState,
    palette: &Palette,
) -> Option<SuggestionAction> {
    let active = state.active()?.clone();
    let colors = DialogColors::new(palette);
    let layout = card_layout(ui.painter(), state, &active, place.width(), &colors);
    let outer = Rect::from_min_size(place.min, Vec2::new(place.width(), layout.height));
    let margins = st::dialogs_top_bar_suggestion_margins;
    let card = Rect::from_min_max(
        outer.min + Vec2::new(margins.left.0 as f32, margins.top.0 as f32),
        outer.max - Vec2::new(margins.right.0 as f32, margins.bottom.0 as f32),
    );

    let body_resp = ui.interact(
        outer,
        ui.scope_id().with(("promo_suggestion_body", &active.key)),
        Sense::click(),
    );
    body_resp
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, active.title.clone()));
    if body_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    paint_card_background(ui.painter(), outer, card, &colors);
    update_and_paint_ripple(
        ui.painter(),
        body_resp.id,
        card,
        RippleMask::RoundRect(card_radius(card)),
        &RippleAnimationStyle::from_tg(&st::default_ripple_animation_bg_over, &colors),
        body_resp.is_pointer_button_down_on(),
        None,
    );
    if body_resp.has_focus() {
        ui.painter().rect_stroke(
            card,
            CornerRadius::same(card_radius(card) as u8),
            Stroke::new(1.5, colors.color("windowBgActive")),
            StrokeKind::Inside,
        );
    }

    // Userpics of the contacts whose birthday it is (`suggestion_birthday_contacts.cpp`).
    let userpics = card_userpics(&active, state);
    if userpics > 0 {
        let style = &st::dialogs_top_bar_suggestion_userpics;
        let size = style.size.0 as f32;
        let step = (style.size.0 - style.shift.0) as f32;
        let left = card.left() + st::dialogs_top_bar_suggestion_icon_padding.0 as f32;
        let top = card.top() + ((card.height() - size) / 2.0).floor();
        for (idx, entry) in state
            .today_birthdays()
            .iter()
            .take(userpics)
            .enumerate()
            .rev()
        {
            let place =
                Rect::from_min_size(Pos2::new(left + idx as f32 * step, top), Vec2::splat(size));
            if idx > 0 {
                ui.painter().circle_filled(
                    place.center(),
                    size * 0.5 + style.stroke.0 as f32 * 0.5,
                    colors.color("dialogsBg"),
                );
            }
            EmptyUserpic::for_peer(entry.peer_id.bare(), &entry.display_name, &colors)
                .paint_circle_or_photo(ui.painter(), place, entry.peer_id.0);
        }
    }

    let texts = [
        (
            &layout.title,
            layout.title_top,
            st::dialogs_top_bar_suggestion_title_style.font,
        ),
        (
            &layout.about,
            layout.about_top,
            st::dialogs_top_bar_suggestion_about_style.font,
        ),
    ];
    for (galley, top, font) in texts {
        paint_text_from_top(
            ui.painter(),
            outer.min + Vec2::new(layout.text_left, top),
            Arc::clone(galley),
            font.scaled_size() as f32,
            Color32::PLACEHOLDER,
        );
    }

    if active.dismissible {
        // `setRightIcon(RightIcon::Close)`.
        let style = &st::dialogs_cancel_search_in_peer;
        let (area, shift) = (style.ripple_area_size.0 as f32, style.ripple_area_position);
        let padding = card_radius(Rect::EVERYTHING) - (area / 2.0).floor();
        let size = Vec2::new(style.width.0 as f32, style.height.0 as f32);
        let close_rect = Rect::from_min_size(
            Pos2::new(
                card.right() - padding + shift.x.0 as f32 - size.x,
                card.top() + ((card.height() - area) / 2.0).floor() - shift.y.0 as f32,
            ),
            size,
        );
        let close = icon_button_at(
            ui,
            close_rect,
            ui.scope_id().with(("promo_suggestion_close", &active.key)),
            style,
            &format!("Dismiss {}", active.title),
            &colors,
        );
        if close.clicked() {
            state.mark_dismissed(&active.key);
            return Some(SuggestionAction::Dismiss {
                key: active.key,
                peer_id: active.peer_id,
            });
        }
    }

    let body_kb = body_resp.has_focus()
        && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space));
    if body_resp.clicked() || body_kb {
        return Some(SuggestionAction::Activate(active));
    }

    None
}

fn strip_bold_markers(text: &str) -> String {
    text.replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_ordering_and_dismissal_selection() {
        let mut state = PromoSuggestionsState::new();
        state.apply_snapshot(PromoDataSnapshot {
            expires: 1_900_000_000,
            pending_suggestions: vec![
                "GIFT_AUCTIONS".to_owned(),
                "BIRTHDAY_SETUP".to_owned(),
                "USERPIC_SETUP".to_owned(),
            ],
            dismissed_suggestions: vec!["USERPIC_SETUP".to_owned()],
            custom_suggestion: Some(PromoSuggestion {
                key: "CUSTOM_PROMO_1".to_owned(),
                priority: SuggestionPriority::CustomPromo,
                kind: PromoSuggestionKind::CustomPromo {
                    url: "https://t.me/telegram".to_owned(),
                },
                title: "Telegram Update".to_owned(),
                description: "Explore new features".to_owned(),
                peer_id: None,
                dismissible: true,
            }),
            promo_peer: None,
            psa_type: None,
            psa_message: None,
        });

        // USERPIC_SETUP was dismissed, so BIRTHDAY_SETUP (priority 3) wins over CustomPromo (7) and GiftAuctions (8).
        assert_eq!(state.active().unwrap().key, "BIRTHDAY_SETUP");

        state.mark_dismissed("BIRTHDAY_SETUP");
        assert_eq!(state.active().unwrap().key, "CUSTOM_PROMO_1");

        state.mark_dismissed("CUSTOM_PROMO_1");
        assert_eq!(state.active().unwrap().key, "GIFT_AUCTIONS");

        state.mark_dismissed("GIFT_AUCTIONS");
        assert!(state.active().is_none());
    }
}
