//! What an offer to buy a gift says in the HTML export.
//!
//! Port of `HtmlWriter::GiftOfferText` (`export/output/export_output_html_gift_offer.cpp`).

use crate::data::{
    ServiceAction, format_date_text_with_offset, format_decimal_amount,
    format_time_text_with_offset,
};
use crate::stand_in::{CreditsAmount, ONE_STAR_IN_NANO, credits_is_ton};

fn price_text(price: CreditsAmount) -> String {
    let nanos = i128::from(price.whole()) * i128::from(ONE_STAR_IN_NANO) + i128::from(price.nano());
    let absolute = nanos.unsigned_abs();
    let part = |value: u128| u64::try_from(value).unwrap_or(u64::MAX);
    let one = u128::from(ONE_STAR_IN_NANO.unsigned_abs());
    let number = format_decimal_amount(nanos < 0, part(absolute / one), part(absolute % one));
    let currency = if credits_is_ton(price) {
        " TON"
    } else {
        " stars"
    };
    number + currency
}

/// The text of an offer, or of what became of it. `other_name` is the other side of the deal.
pub(crate) fn gift_offer_text(
    action: &ServiceAction,
    out: bool,
    other_name: &str,
    utc_offset_seconds: i32,
) -> String {
    let ServiceAction::StarGift {
        title,
        num,
        offer_price,
        offer_expire_at,
        offer_accepted,
        offer_declined,
        offer_expired,
        offer_outcome,
        ..
    } = action
    else {
        return String::new();
    };
    let unique = !title.is_empty();
    let name = if unique {
        format!("{title} #{num}")
    } else {
        "a gift".to_owned()
    };
    let price = price_text(*offer_price);
    if *offer_outcome {
        let yours = if unique {
            format!("your {name}")
        } else {
            "your gift".to_owned()
        };
        return match (out, *offer_expired) {
            (true, true) => {
                format!("The offer from {other_name} to buy {yours} for {price} has expired.")
            }
            (true, false) => {
                format!("You rejected {other_name}'s offer to buy {yours} for {price}.")
            }
            (false, true) => format!("Your offer to buy {name} for {price} has expired."),
            (false, false) => {
                format!("{other_name} rejected your offer to buy {name} for {price}.")
            }
        };
    }
    let lead = if out {
        format!("You offered {price} for {name}. ")
    } else {
        format!("An offer to buy {name} for {price}. ")
    };
    let state = if *offer_accepted {
        "This offer was accepted.".to_owned()
    } else if *offer_declined {
        "This offer was rejected.".to_owned()
    } else {
        format!(
            "This offer expires on {} at {}.",
            format_date_text_with_offset(*offer_expire_at, utc_offset_seconds),
            format_time_text_with_offset(*offer_expire_at, utc_offset_seconds)
        )
    };
    lead + &state
}
