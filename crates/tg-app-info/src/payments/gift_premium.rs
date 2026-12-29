//! Subscriptions as gifts: their block in the "Send a Gift" box (`MakePremiumGifts`,
//! `GiftsPremium`) and the box with the text of one (`SendGiftBox` for `GiftTypePremium`,
//! `boxes/star_gift_box.cpp`).

use egui::{Align2, Color32, FontId, Id, Pos2, Rect, Ui, Vec2};
use tg_app_core::payments::backend::{PremiumGift, PremiumGiftOrder, ask_payments};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::view_work::Asks;
use tg_lang::tr;
use tg_payments::currency::fill_amount_and_currency;
use tg_ui::fonts::{family_regular, family_semibold};
use tg_ui::widgets::rich_input::RichEditState;

use crate::payments::gift_card::{
    GiftBadge, GiftCardSpec, GiftPrice, colors, format_gift_price, gift_card,
};
use crate::payments::gift_flow::{
    Button, FlowEnd, Frame, GiftFlow, GiftText, Preview, about_text, divider, stars_text,
    text_field, toast_error, toggle_row,
};

/// `giftBoxPremiumTextTop`, `giftBoxPremiumTextTopByStars`.
const TEXT_TOP: f32 = 84.0;
const TEXT_TOP_BY_STARS: f32 = 78.0;
/// `giftBoxByStarsSkip` over the bottom of the card.
const BY_STARS_BOTTOM: f32 = 9.0;

/// The card of one subscription. Returns whether it was clicked.
pub(super) fn premium_card(ui: &mut Ui, rect: Rect, gift: &PremiumGift, palette: &Palette) -> bool {
    let months = tr::lng_months(i64::from(gift.months));
    let premium = tr::lng_gift_premium_label();
    let cost = fill_amount_and_currency(gift.cost, &gift.currency, true);
    let by_stars = gift
        .stars
        .map(|stars| tr::lng_gift_premium_by_stars(&stars_text(stars)));
    let spec = GiftCardSpec {
        sticker_document_id: gift.sticker_document_id,
        price: GiftPrice::Text(cost.clone()),
        badge: (gift.discount > 0).then(|| GiftBadge {
            text: format!("\u{2212}{}%", gift.discount),
            bg: colors::PREMIUM_BUTTON_BG2,
            fg: Color32::WHITE,
        }),
        backdrop: None,
        premium_border: false,
        small: false,
        lifted: true,
        userpic: None,
        hidden: false,
        label: format!("{premium}, {months}, {cost}"),
    };
    let id = Id::unique(("tg_gift_box_premium", gift.months));
    let clicked = gift_card(ui, rect, id, &spec, palette.window_bg).clicked();
    let top = if by_stars.is_some() {
        TEXT_TOP_BY_STARS
    } else {
        TEXT_TOP
    };
    let painter = ui.painter_at(rect);
    let line = |y: f32, text: String, size: f32, is_bold: bool, color: Color32| {
        let family = if is_bold {
            family_semibold()
        } else {
            family_regular()
        };
        let at = Pos2::new(rect.center().x, rect.top() + y);
        painter.text(
            at,
            Align2::CENTER_TOP,
            text,
            FontId::new(size, family),
            color,
        );
    };
    line(top, months, 13.0, true, palette.window_fg);
    line(top + 17.0, premium, 13.0, false, palette.window_fg);
    if let Some(by_stars) = by_stars {
        let y = rect.height() - BY_STARS_BOTTOM - 8.0;
        line(y, by_stars, 10.0, false, colors::CREDITS_FG);
    }
    clicked
}

/// The box with the text for a subscription.
pub(super) struct PremiumPage {
    gift: PremiumGift,
    pub(super) text: RichEditState,
    by_stars: bool,
}

impl PremiumPage {
    pub(super) fn new(gift: PremiumGift) -> Self {
        Self {
            gift,
            text: RichEditState::new(),
            by_stars: false,
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, flow: &mut GiftFlow) {
        let palette = frame.palette;
        let to = flow.to.clone();
        let stars = self.gift.stars.filter(|_| self.by_stars);
        let money = fill_amount_and_currency(self.gift.cost, &self.gift.currency, true);
        let price = stars.map_or_else(|| money.clone(), stars_text);
        let button = Button {
            key: "send",
            label: tr::lng_gift_send_button(&price),
            enabled: true,
        };
        let mut emoji = (None, false);
        let mut wants_stars = false;
        let title = tr::lng_gift_send_title();
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            let cost = stars.map_or(money, tr::lng_gift_stars_title);
            let preview = Preview {
                head: tr::lng_action_gift_received(&to.facts.own_name, &cost),
                sticker: self.gift.sticker_document_id,
                title: tr::lng_action_gift_premium_months(i64::from(self.gift.months)),
                about: tr::lng_action_gift_premium_about(),
                view: tr::lng_sticker_premium_view(),
            };
            let text = to.facts.takes_text.then_some(&self.text);
            preview.show(ui, text, palette);
            if to.facts.takes_text {
                emoji = text_field(ui, &mut self.text, to.facts.text_limit, palette);
                let about = tr::lng_gift_send_premium_about(&to.facts.short_name);
                about_text(ui, &about, palette);
            }
            let Some(stars) = self.gift.stars else {
                return;
            };
            if !to.facts.takes_text {
                divider(ui, palette);
            }
            let label = tr::lng_gift_send_pay_with_stars(&stars_text(stars));
            toggle_row(ui, "stars", &label, &mut self.by_stars, palette);
            if let Some(balance) = to.facts.balance {
                let balance = format!("⭐ {}", format_gift_price(balance.whole()));
                let about = tr::lng_gift_send_stars_balance(&balance, "");
                about_text(ui, &about, palette);
                ui.horizontal(|ui| {
                    ui.add_space(super::gift_flow::ROW_PADDING);
                    let more = tr::lng_gift_send_stars_balance_link();
                    wants_stars = ui.link(more).clicked();
                });
            }
            ui.allocate_space(Vec2::new(1.0, 8.0));
        });
        flow.has_emoji_button(emoji);
        if wants_stars {
            flow.ends(FlowEnd::Stars);
            return;
        }
        if !clicked {
            return;
        }
        let text = GiftText::of(&self.text, &to.facts);
        let order = PremiumGiftOrder {
            recipient: to.peer,
            gift: self.gift.clone(),
            message: text.text,
            entities: text.entities,
        };
        let (number, by_stars) = (frame.number, stars.is_some());
        frame.click = Some(Box::new(move |flow, backend| {
            if by_stars {
                flow.pay_premium(number, order, backend)
            } else {
                match backend.premium_gift_invoice(&order) {
                    Ok(invoice) => {
                        flow.ends(FlowEnd::Invoice(invoice));
                        None
                    }
                    Err(raw) => toast_error(&raw),
                }
            }
        }));
    }
}

impl GiftFlow {
    fn pay_premium(
        &mut self,
        number: u64,
        order: PremiumGiftOrder,
        backend: &mut dyn tg_app_core::payments::backend::PaymentsBackend,
    ) -> Option<String> {
        let to = order.recipient;
        // `ShowSentToast`.
        let about = tr::lng_action_gift_premium_about();
        let told = format!("{} {about}", tr::lng_gift_sent_title()).replace("**", "");
        ask_payments(
            self,
            backend,
            Asks::Payment,
            "send",
            move |backend| backend.send_premium_gift(&order),
            move |flow, sent| match sent {
                Ok(()) if flow.page_mut(number).is_some() => {
                    flow.close(number);
                    flow.ends(FlowEnd::Sent(to, told));
                    None
                }
                Ok(()) => Some(told),
                Err(raw) => toast_error(&raw),
            },
        )
    }
}
