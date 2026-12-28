//! Whether Telegram Premium can be had by the account the window shows
//! (`Main::Session::premiumPossible`, `premiumBadgesShown`, `premiumCanBuy`): where it is not sold
//! the server sets `premium_purchase_blocked`, and nothing in the program names or offers it.

use egui::{Context, Id};

/// See the module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PremiumSold {
    /// The account has Premium or can buy it: its signs and offers are shown.
    pub possible: bool,
    /// It can be bought, for oneself or as a gift.
    pub can_buy: bool,
}

impl Default for PremiumSold {
    fn default() -> Self {
        Self {
            possible: true,
            can_buy: true,
        }
    }
}

fn id() -> Id {
    Id::unique("tg_ui_premium_sold")
}

/// Tells the widgets of `ctx`; the session does it before every frame.
pub fn set_premium_sold(ctx: &Context, sold: PremiumSold) {
    if premium_sold(ctx) != sold {
        ctx.data_mut(|d| d.insert_temp(id(), sold));
    }
}

/// What the session said last; before that Premium is taken for sold.
#[must_use]
pub fn premium_sold(ctx: &Context) -> PremiumSold {
    ctx.data(|d| d.get_temp(id())).unwrap_or_default()
}
