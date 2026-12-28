//! An own unique gift goes to the person the gift box is for (`ShowTransferGiftBox`,
//! `info/peer_gifts/info_peer_gifts_common.cpp`).

use egui::Ui;
use tg_app_core::info::peer_gifts::GiftCost;
use tg_app_core::payments::backend::{PaymentsBackend, ask_payments};
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, may_come_later};
use tg_lang::tr;
use tg_payments::star_gifts::SavedStarGift;

use crate::payments::gift_flow::{
    Button, FlowEnd, Frame, GiftFlow, GiftFor, Page, big_sticker, centered, show_loading,
    stars_text,
};

const COST: &str = "transfer cost";
const TRANSFER: &str = "transfer";

/// The question for whom and for how much; without the price nothing can be clicked.
pub(super) struct TransferPage {
    gift: SavedStarGift,
    to: GiftFor,
    cost: Option<GiftCost>,
    /// The price was on screen before this frame.
    was_shown: bool,
    is_new: bool,
}

impl TransferPage {
    pub(super) const fn new(gift: SavedStarGift, to: GiftFor) -> Self {
        Self {
            gift,
            to,
            cost: None,
            was_shown: false,
            is_new: true,
        }
    }

    fn name(&self) -> String {
        let unique = self.gift.info.unique.as_ref();
        unique
            .map(|unique| unique.display_name())
            .unwrap_or_default()
    }

    pub(super) fn show(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, flow: &mut GiftFlow) {
        let palette = frame.palette;
        let (number, peer) = (frame.number, self.to.peer);
        if std::mem::take(&mut self.is_new) {
            // The price of another gift says nothing about this one.
            flow.work.forget_list(COST);
            flow.work.retry_now(COST);
        }
        if self.cost.is_none() && flow.work.may_load(COST) {
            let gift = self.gift.clone();
            frame.click = Some(Box::new(move |flow, backend| {
                load_cost(flow, backend, number, gift, peer)
            }));
        }
        let name = self.name();
        let short = &self.to.facts.short_name;
        let to = if short.is_empty() {
            &self.to.name
        } else {
            short
        };
        let (gift, bold) = (format!("**{name}**"), format!("**{to}**"));
        let (question, label) = match self.cost {
            Some(GiftCost::Stars(price)) => (
                tr::lng_gift_transfer_sure_for(
                    &gift,
                    &bold,
                    &format!("**{}**", tr::lng_action_gift_for_stars(price)),
                ),
                tr::lng_gift_transfer_button_for(&stars_text(price)),
            ),
            _ => (
                tr::lng_gift_transfer_sure(&gift, &bold),
                tr::lng_gift_transfer_button(),
            ),
        };
        let button = Button {
            key: TRANSFER,
            label,
            enabled: self.was_shown,
        };
        self.was_shown = self.cost.is_some();
        if self.was_shown && !button.enabled {
            ui.ctx().request_repaint();
        }
        let title = tr::lng_gift_transfer_title(&name);
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            big_sticker(ui, self.gift.info.sticker_document_id.0);
            if self.cost.is_some() {
                centered(ui, &question, palette.window_fg, 14.0);
            } else {
                show_loading(ui, &flow.work, COST, palette);
            }
        });
        let Some(cost) = self.cost.filter(|_| clicked) else {
            return;
        };
        let gift = self.gift.clone();
        let told = format!(
            "{} {}",
            tr::lng_gift_transferred_title(),
            tr::lng_gift_transferred_about(&name, to)
        );
        let told = told.replace("**", "");
        frame.click = Some(Box::new(move |flow, backend| {
            transfer(flow, backend, number, (gift, peer, cost), told)
        }));
    }
}

fn load_cost(
    flow: &mut GiftFlow,
    backend: &mut dyn PaymentsBackend,
    number: u64,
    gift: SavedStarGift,
    to: tg_app_core::stand_in::types::PeerId,
) -> Option<String> {
    ask_payments(
        flow,
        backend,
        Asks::List,
        COST,
        move |backend| backend.own_gift_cost(&gift, to),
        move |flow, answer| {
            let error = answer.as_ref().err().cloned();
            flow.work.loaded(COST, error.as_deref());
            let Some(Page::Transfer(page)) = flow.page_mut(number) else {
                return None;
            };
            match answer {
                Ok(cost) => {
                    page.cost = Some(cost);
                    None
                }
                Err(raw) => {
                    if !may_come_later(&raw) {
                        flow.close(number);
                    }
                    Some(user_error::gift_refused(&raw))
                }
            }
        },
    )
}

fn transfer(
    flow: &mut GiftFlow,
    backend: &mut dyn PaymentsBackend,
    number: u64,
    (gift, to, cost): (
        SavedStarGift,
        tg_app_core::stand_in::types::PeerId,
        GiftCost,
    ),
    told: String,
) -> Option<String> {
    let key = gift.copy_key();
    ask_payments(
        flow,
        backend,
        Asks::Payment,
        TRANSFER,
        move |backend| backend.give_own_gift(&gift, to, cost),
        move |flow, answer| match answer {
            Ok(()) => {
                flow.to
                    .facts
                    .my_unique
                    .retain(|gift| gift.copy_key() != key);
                if flow.page_mut(number).is_none() {
                    return Some(told);
                }
                flow.close(number);
                flow.ends(FlowEnd::Sent(to, told));
                None
            }
            Err(raw) => {
                // The price can be another one now. While nobody knows whether it was paid, the
                // next click asks what became of it.
                if raw != user_error::payment_unknown_text() {
                    flow.work.retry_now(COST);
                    if let Some(Page::Transfer(page)) = flow.page_mut(number) {
                        page.cost = None;
                    }
                }
                Some(user_error::gift_refused(&raw))
            }
        },
    )
}
