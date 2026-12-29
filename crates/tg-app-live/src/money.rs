//! Payments that are made once.
//!
//! Everything that costs money goes through [`pay`]: the price of the form is the one the person
//! saw, the same thing is never paid by two requests at a time, and a payment without an answer is
//! not repeated. Nobody knows then whether it was made, so the server is asked what became of it
//! ([`Trace`]): at once, and again with every further click. Only when the server has said that
//! nothing was paid can the person pay again.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tg_storage::cache::media_cache::{
    lookup_cache_key_for_path, read_encrypted_blob_bound, write_encrypted_blob_bound,
};

use tg_api::convert::{apply_tl_users_and_chats, input_peer_for};
use tg_api::{RpcClient, RpcError};
use tg_data::PeerId as DataPeerId;
use tg_payments::credits::{
    CreditsAmount, CreditsHistoryEntry, CreditsHistoryFilter, CreditsHistoryPeerType,
    build_get_stars_transactions, stars_status_from_tl,
};
use tg_payments::form::{PaymentForm, PaymentResultOutcome};
use tg_payments::star_gift_auctions::{
    auction_state_from_tl, build_get_star_gift_auction_state_by_id,
};
use tg_payments::star_gifts::{
    build_get_saved_star_gift, build_get_unique_star_gift, unique_star_gift_from_tl,
};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tracing::{debug, warn};

use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::payment_unknown_text;

use crate::convert::{now_unix_i32, to_data_peer};
use crate::media::{block_on_runtime, with_rpc_timeout};
use crate::payments::with_money;
use crate::session::LiveSession;

/// Telegram Desktop has no limit: the bank or the bot of the shop answers late.
const PAY_WITHIN: Duration = Duration::from_secs(120);
/// A request that only asks.
pub(crate) const ASK_WITHIN: Duration = Duration::from_secs(10);
/// "Nothing was paid" counts only this long after the payment was given up: until then it may
/// still be on its way through the server.
const SETTLED_AFTER: Duration = Duration::from_secs(30);
/// So many pages of transactions are read to find a payment.
const MAX_PAGES: usize = 10;
/// A link that was paid with a card looks like one that was not.
const CARD_DOES_NOT_TELL: &str = "a card does not tell";

/// Where the server shows that something was paid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Trace {
    /// A message with an invoice gets a receipt, a post with paid media is unlocked.
    Message(i64, i32),
    /// The form of a paid invoice link is refused, when the link can be paid once only. Others show
    /// in the transactions, when they cost Stars.
    Link { slug: String, stars: Option<Spent> },
    /// A new entry in the transactions: the gift for this person.
    Gift { gift_id: u64, to: i64, spent: Spent },
    /// A new entry in the transactions: so many months of Premium for this person.
    Premium { months: i32, to: i64, spent: Spent },
    /// A new entry in the transactions: the upgrade of a gift of this person or channel.
    UpgradeForSomebody { to: i64, spent: Spent },
    /// Something for a card that shows nowhere.
    Card,
    /// The gift belongs to somebody else than before.
    Resale { slug: String, to: i64 },
    /// A new entry in the transactions: the offer to the owner of a unique gift.
    Offer {
        slug: String,
        owner: i64,
        spent: Spent,
    },
    /// The own bid, or a gift more than before: a bid that has won is gone.
    Bid {
        gift_id: u64,
        bid: i64,
        got: Option<i32>,
    },
    /// The post counts so many Stars of this account.
    Reaction { peer: i64, msg: i32, stars: i32 },
    /// The gift is unique now. One that is gone was upgraded when an upgrade was paid since.
    Upgrade {
        gift: KeptGift,
        spent: Option<Spent>,
    },
}

/// A saved gift as the file of the payments keeps it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) enum KeptGift {
    /// An own one, by its message.
    Own(i32),
    /// One of a channel, with its number there.
    Channel(i64, i64),
}

/// Stars that were to be paid, and the ids of the last transactions from before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Spent {
    price: i64,
    before: HashSet<String>,
}

/// A payment without an answer.
#[derive(Debug, Clone)]
pub(crate) struct Unknown {
    /// [`number_of`] what was ordered, with all its details.
    order: u64,
    trace: Trace,
    since: Instant,
}

/// The payments of one session.
#[derive(Default)]
pub(crate) struct Money {
    /// What is being paid now.
    paying: HashSet<u64>,
    /// By [`number_of`] what was paid.
    unknown: HashMap<u64, Unknown>,
    /// The file of the last run was read.
    is_read: bool,
}

/// A payment in the file: the program may end before its answer is there.
#[derive(Serialize, Deserialize)]
struct Kept {
    what: u64,
    order: u64,
    trace: Trace,
}

/// A number for `text` that is the same in every run (FNV-1a). The file keeps no text of a gift and
/// no name.
fn number_of(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The file is no other file of the account.
const FILE_CONTEXT: &[u8] = b"payments without an answer";

fn file_of(live: &LiveSession) -> Option<PathBuf> {
    Some(
        live.webview_bot_storage_dir()?
            .join("payments_without_answer.tdef"),
    )
}

/// Reads what the last run left. Its payments are as old as this look at them: the clock of the
/// computer may have been changed.
fn read_kept(live: &LiveSession) {
    let is_read = with_money(live, |money| std::mem::replace(&mut money.is_read, true));
    if is_read {
        return;
    }
    let bytes = file_of(live).and_then(|path| {
        let key = lookup_cache_key_for_path(path.parent()?)?;
        read_encrypted_blob_bound(&path, &key, FILE_CONTEXT).ok()
    });
    let Some(bytes) = bytes else {
        return;
    };
    let kept: Vec<Kept> = serde_json::from_slice(&bytes).unwrap_or_default();
    with_money(live, |money| {
        for kept in kept {
            money.unknown.entry(kept.what).or_insert(Unknown {
                order: kept.order,
                trace: kept.trace,
                since: Instant::now(),
            });
        }
    });
}

/// Notes in the file what is paid for now or has no answer.
fn keep(live: &LiveSession) {
    let Some(path) = file_of(live) else {
        return;
    };
    // One writer at a time: the last state wins.
    static WRITES: Mutex<()> = Mutex::new(());
    let _one = WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    let kept: Vec<Kept> = with_money(live, |money| {
        let unknown = money.unknown.iter();
        let kept = unknown.map(|(what, unknown)| Kept {
            what: *what,
            order: unknown.order,
            trace: unknown.trace.clone(),
        });
        kept.collect()
    });
    let written = if kept.is_empty() {
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    } else {
        let new = path.with_extension("new");
        // Encrypted with the key of the account, as the other files of this folder.
        let Some(key) = lookup_cache_key_for_path(&path) else {
            return;
        };
        let data = serde_json::to_vec(&kept).unwrap_or_default();
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                write_encrypted_blob_bound(&new, &key, FILE_CONTEXT, &data)
                    .map_err(std::io::Error::other)
            })
            .and_then(|()| std::fs::rename(&new, &path))
    };
    if let Err(error) = written {
        warn!(%error, "a payment without an answer is not kept for the next start");
    }
}

fn forget(live: &LiveSession, what: u64) {
    if with_money(live, |money| money.unknown.remove(&what)).is_some() {
        keep(live);
    }
}

/// What became of a payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Became {
    Paid,
    NotPaid,
    Unclear,
    /// The server has nothing that would tell.
    NeverKnown,
}

/// How a payment ended well.
#[derive(Debug)]
pub(crate) enum Paid<T = PaymentResultOutcome> {
    /// The answer, not applied yet.
    Now(T),
    /// An earlier try was paid after all: nothing was sent.
    Before,
}

fn pay_within(live: &LiveSession) -> Duration {
    #[cfg(test)]
    if let Some(limit) = live.chat_actions.answer_within.get() {
        return *limit;
    }
    let _ = live;
    PAY_WITHIN
}

fn settled_after(live: &LiveSession) -> Duration {
    #[cfg(test)]
    if let Some(limit) = live.chat_actions.answer_within.get() {
        return *limit;
    }
    let _ = live;
    SETTLED_AFTER
}

pub(crate) fn ask<R>(live: &LiveSession, request: R, limit: Duration) -> Result<R::Return, String>
where
    R: tg_tl::RemoteCall + Send + Sync + 'static,
    R::Return: Send + 'static,
{
    let rpc = live.runtime().rpc().clone();
    block_on_runtime(live.runtime().tokio_handle(), async move {
        with_rpc_timeout(limit, async move { rpc.invoke(&request).await }).await
    })
}

/// Whether `error` says for sure that nothing was paid.
fn is_refusal(error: &str) -> bool {
    RpcError::find_in_text(error).is_some_and(|e| {
        // The same form was sent before: the first one may have paid.
        (400..500).contains(&e.code) && e.name != "FORM_SUBMIT_DUPLICATE"
    })
}

/// Ends the mark "is being paid" also when the work unwinds.
struct Paying<'a>(&'a LiveSession, u64);

impl Drop for Paying<'_> {
    fn drop(&mut self) {
        with_money(self.0, |money| money.paying.remove(&self.1));
    }
}

/// Pays for `what` with `send`, which gives the server the form the person has seen. `what` names
/// the thing that is paid, not the try; `invoice` has the details that can change between two tries.
pub(crate) fn pay_once(
    live: &LiveSession,
    what: &str,
    invoice: &tl_enums::InputInvoice,
    prepare: impl FnOnce() -> Result<Trace, String>,
    send: impl FnOnce(Duration) -> Result<tl_enums::payments::PaymentResult, String>,
) -> Result<Paid, String> {
    let paid = pay_order_once(live, what, &format!("{invoice:?}"), prepare, send)?;
    Ok(match paid {
        Paid::Now(answer) => Paid::Now(PaymentForm::apply_payment_result_tl(answer)),
        Paid::Before => Paid::Before,
    })
}

/// [`pay_once`] for something without an invoice; `order` has the details that can change.
pub(crate) fn pay_order_once<T>(
    live: &LiveSession,
    what: &str,
    order: &str,
    prepare: impl FnOnce() -> Result<Trace, String>,
    send: impl FnOnce(Duration) -> Result<T, String>,
) -> Result<Paid<T>, String> {
    let what = number_of(what);
    let order = number_of(order);
    if !with_money(live, |money| money.paying.insert(what)) {
        return Err("This payment is on its way already.".to_owned());
    }
    let _paying = Paying(live, what);
    read_kept(live);
    if let Some(unknown) = with_money(live, |money| money.unknown.get(&what).cloned()) {
        let is_settled = unknown.since.elapsed() >= settled_after(live);
        return match became(live, &unknown.trace) {
            Became::Paid => {
                forget(live, what);
                if unknown.order == order {
                    return Ok(Paid::Before);
                }
                Err("Your last order went through after all, as it was then. \
                     Nothing was paid for this one."
                    .to_owned())
            }
            Became::NotPaid if is_settled => {
                forget(live, what);
                Err(
                    "The last payment did not go through, and nothing was taken from you. \
                     You can pay now."
                        .to_owned(),
                )
            }
            Became::NeverKnown if is_settled => {
                forget(live, what);
                Err(
                    "It is not known whether the last payment went through. Look at your bank \
                     account or ask the seller first: the next click pays again."
                        .to_owned(),
                )
            }
            _ => Err(payment_unknown_text()),
        };
    }
    let trace = prepare()?;
    let mut unknown = Unknown {
        order,
        trace: trace.clone(),
        since: Instant::now(),
    };
    // Before it is sent: the program can end at any moment from now on.
    with_money(live, |money| money.unknown.insert(what, unknown.clone()));
    keep(live);
    match send(pay_within(live)) {
        Ok(answer) => {
            forget(live, what);
            Ok(Paid::Now(answer))
        }
        Err(error) if is_refusal(&error) => {
            forget(live, what);
            Err(error)
        }
        Err(error) => {
            warn!(%error, "a payment ended without an answer");
            unknown.since = Instant::now();
            with_money(live, |money| money.unknown.insert(what, unknown));
            if became(live, &trace) != Became::Paid {
                return Err(payment_unknown_text());
            }
            forget(live, what);
            Ok(Paid::Before)
        }
    }
}

/// The price the person saw.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Shown {
    /// Exactly this.
    Price(CreditsAmount),
    /// A bid: raising one costs only the difference.
    Bid(i64),
}

/// Asks for the form of `invoice`, compares its price and pays with Stars or TON. The answer is
/// applied to the session: it holds the unlocked post or the sent gift, which the server does not
/// send again.
pub(crate) fn pay_from_balance(
    live: &LiveSession,
    what: &str,
    invoice: tl_enums::InputInvoice,
    shown: Shown,
    trace: impl FnOnce() -> Result<Trace, String>,
) -> Result<(), String> {
    pay_for_answer(live, what, invoice, shown, trace).map(drop)
}

/// [`pay_from_balance`] for one who needs what the server answered; `None` when an earlier try was
/// paid after all.
pub(crate) fn pay_for_answer(
    live: &LiveSession,
    what: &str,
    invoice: tl_enums::InputInvoice,
    shown: Shown,
    trace: impl FnOnce() -> Result<Trace, String>,
) -> Result<Option<tl_enums::Updates>, String> {
    let form_id = std::cell::Cell::new(0);
    let paid = pay_once(
        live,
        what,
        &invoice,
        || {
            let (id, asked) = form_of(live, invoice.clone())?;
            check_price(&asked, shown)?;
            form_id.set(id);
            trace()
        },
        |limit| {
            let request = tl_fns::payments::SendStarsForm {
                form_id: form_id.get(),
                invoice: invoice.clone(),
            };
            ask(live, request, limit)
        },
    )?;
    take_paid(live, paid)
}

/// Does with `send` what costs nothing now but would be `invoice` for a price: it happens once, and
/// not after a payment for the same thing that has no answer.
pub(crate) fn take_for_free<R>(
    live: &LiveSession,
    what: &str,
    invoice: &tl_enums::InputInvoice,
    trace: Trace,
    send: R,
) -> Result<Option<tl_enums::Updates>, String>
where
    R: tg_tl::RemoteCall<Return = tl_enums::Updates> + Send + Sync + 'static,
{
    let send = |limit| {
        let updates = ask(live, send, limit)?;
        Ok(tl_enums::payments::PaymentResult::PaymentResult(
            tl_types::payments::PaymentResult { updates },
        ))
    };
    let paid = pay_once(live, what, invoice, || Ok(trace), send)?;
    take_paid(live, paid)
}

fn take_paid(live: &LiveSession, paid: Paid) -> Result<Option<tl_enums::Updates>, String> {
    match paid {
        Paid::Now(PaymentResultOutcome::Finished(updates)) => {
            let _ = live.apply_updates_to_session(&updates);
            Ok(Some(*updates))
        }
        Paid::Now(PaymentResultOutcome::VerificationNeeded { .. }) => {
            Err("The payment needs a verification that is not supported.".to_owned())
        }
        Paid::Before => Ok(None),
    }
}

/// The form for something that is paid with Stars or TON.
fn form_of(
    live: &LiveSession,
    invoice: tl_enums::InputInvoice,
) -> Result<(i64, tl_enums::Invoice), String> {
    let form = PaymentForm::build_get_payment_form_request(invoice, None);
    match ask(live, form, ASK_WITHIN)? {
        tl_enums::payments::PaymentForm::StarGift(f) => Ok((f.form_id, f.invoice)),
        tl_enums::payments::PaymentForm::Stars(f) => Ok((f.form_id, f.invoice)),
        tl_enums::payments::PaymentForm::PaymentForm(_) => {
            Err("This can't be paid with Stars.".to_owned())
        }
    }
}

/// So many Stars the form of `invoice` asks for, to be shown before the click; `None` when nothing
/// is to be paid (`RequestOurForm`).
pub(crate) fn stars_asked(
    live: &LiveSession,
    invoice: tl_enums::InputInvoice,
) -> Result<Option<i64>, String> {
    let asked = match form_of(live, invoice) {
        Ok((_, asked)) => asked,
        Err(error) if error.contains("NO_PAYMENT_NEEDED") => return Ok(None),
        Err(error) => return Err(error),
    };
    let price = price_of(&asked);
    let tl_enums::Invoice::Invoice(asked) = asked;
    if asked.currency != "XTR" || price <= 0 {
        return Err("This can't be paid with Stars.".to_owned());
    }
    Ok(Some(price))
}

fn price_of(invoice: &tl_enums::Invoice) -> i64 {
    let tl_enums::Invoice::Invoice(invoice) = invoice;
    let parts = invoice.prices.iter();
    parts
        .map(|tl_enums::LabeledPrice::LabeledPrice(part)| part.amount)
        .sum()
}

fn check_price(invoice: &tl_enums::Invoice, shown: Shown) -> Result<(), String> {
    let price = price_of(invoice);
    let tl_enums::Invoice::Invoice(invoice) = invoice;
    let in_ton = invoice.currency == "TON";
    let in_stars = invoice.currency == "XTR";
    let same = match shown {
        Shown::Price(seen) if seen.is_ton() => {
            in_ton && price == seen.whole() * 1_000_000_000 + seen.nano()
        }
        Shown::Price(seen) => in_stars && price == seen.whole(),
        Shown::Bid(bid) => in_stars && price <= bid,
    };
    if same {
        return Ok(());
    }
    if !in_ton && !in_stars {
        return Err("This can't be paid with Stars.".to_owned());
    }
    let now = if in_ton {
        let amount = CreditsAmount::from_nanoton(price);
        format!("{} TON", amount.value())
    } else {
        format!("{price} Stars")
    };
    Err(format!(
        "The price has changed: it is {now} now. Nothing was paid."
    ))
}

/// The last transactions before `price` Stars are paid. Without them nobody could tell later
/// whether a gift was paid, so it is not sent then.
pub(crate) fn before_paying(live: &LiveSession, price: i64) -> Result<Spent, String> {
    let (entries, _) = transactions(live, String::new())?;
    let before = entries.into_iter().map(|entry| entry.id).collect();
    Ok(Spent { price, before })
}

/// How many gifts the own bids have won, when the server tells.
pub(crate) fn won_gifts(live: &LiveSession, gift_id: u64) -> Option<i32> {
    let request = build_get_star_gift_auction_state_by_id(gift_id, 0);
    let answer = ask(live, request, ASK_WITHIN).ok()?;
    Some(auction_state_from_tl(&answer).my.got_count)
}

/// The own bid now, and how many gifts of the auction were won.
pub(crate) fn own_bid(live: &LiveSession, gift_id: u64) -> Result<(i64, i32), String> {
    let request = build_get_star_gift_auction_state_by_id(gift_id, 0);
    let my = auction_state_from_tl(&ask(live, request, ASK_WITHIN)?).my;
    Ok((my.bid, my.got_count))
}

/// Who owns a unique gift now.
pub(crate) fn owner_of(live: &LiveSession, slug: &str) -> Result<Option<i64>, String> {
    let answer = ask(live, build_get_unique_star_gift(slug), ASK_WITHIN)?;
    let gift = unique_star_gift_from_tl(&answer).unique;
    Ok(gift.map(|gift| gift.owner_id.0))
}

/// A page of what was spent, the newest first, and where the next one starts.
fn transactions(
    live: &LiveSession,
    offset: String,
) -> Result<(Vec<CreditsHistoryEntry>, String), String> {
    let request = build_get_stars_transactions(
        tl_enums::InputPeer::Self_,
        CreditsHistoryFilter {
            outbound: true,
            ..CreditsHistoryFilter::default()
        },
        offset,
        50,
        None,
    );
    let answer = ask(live, request, ASK_WITHIN)?;
    let own = live.read_session(tg_data::Session::self_peer_id);
    let page = stars_status_from_tl(&answer, own, now_unix_i32());
    Ok((page.list, page.token))
}

impl Spent {
    /// Whether the price was paid since, for something that `is_it`. The entries after a known one
    /// are older than the payment; without a known one the list is read on.
    fn is_paid(
        &self,
        live: &LiveSession,
        is_it: impl Fn(&CreditsHistoryEntry) -> bool,
    ) -> Result<bool, String> {
        let mut offset = String::new();
        for _ in 0..MAX_PAGES {
            let (entries, next) = transactions(live, offset)?;
            for entry in entries {
                if self.before.contains(&entry.id) {
                    return Ok(false);
                }
                if !entry.failed
                    && !entry.refunded
                    && entry.credits.whole().abs() == self.price
                    && is_it(&entry)
                {
                    return Ok(true);
                }
            }
            if next.is_empty() {
                return if self.before.is_empty() {
                    Ok(false)
                } else {
                    Err("the transactions from before are gone".to_owned())
                };
            }
            offset = next;
        }
        Err("too many transactions since".to_owned())
    }
}

/// Asks the server what became of a payment.
fn became(live: &LiveSession, trace: &Trace) -> Became {
    let answer = match trace {
        Trace::Message(peer, msg) => message_is_paid(live, PeerId(*peer), MsgId(*msg)),
        Trace::Link { slug, stars } => link_is_paid(live, slug, stars.as_ref()),
        Trace::Gift { gift_id, to, spent } => spent.is_paid(live, |entry| {
            let is_other =
                entry.peer_type == CreditsHistoryPeerType::Peer && entry.peer_id.0 != *to;
            entry.stargift && !is_other && entry.gift_id == *gift_id
        }),
        Trace::Premium { months, to, spent } => spent.is_paid(live, |entry| {
            let is_other =
                entry.peer_type == CreditsHistoryPeerType::Peer && entry.peer_id.0 != *to;
            !is_other && entry.premium_months_for_stars == *months
        }),
        Trace::UpgradeForSomebody { to, spent } => spent.is_paid(live, |entry| {
            let is_other =
                entry.peer_type == CreditsHistoryPeerType::Peer && entry.peer_id.0 != *to;
            entry.gift_prepaid_upgrade && !is_other
        }),
        Trace::Card => Err(CARD_DOES_NOT_TELL.to_owned()),
        Trace::Offer { slug, owner, spent } => spent.is_paid(live, |entry| {
            let gift = entry.unique_gift.as_ref();
            let is_other =
                entry.peer_type == CreditsHistoryPeerType::Peer && entry.peer_id.0 != *owner;
            entry.gift_offer && !is_other && gift.is_none_or(|gift| gift.slug == *slug)
        }),
        Trace::Resale { slug, to } => owner_of(live, slug).map(|owner| owner == Some(*to)),
        Trace::Bid { gift_id, bid, got } => {
            let request = build_get_star_gift_auction_state_by_id(*gift_id, 0);
            ask(live, request, ASK_WITHIN).and_then(|answer| {
                let my = auction_state_from_tl(&answer).my;
                match got {
                    _ if my.bid == *bid => Ok(true),
                    Some(got) => Ok(my.got_count > *got),
                    None => Err("the bid may have won".to_owned()),
                }
            })
        }
        Trace::Upgrade { gift, spent } => is_upgraded(live, *gift, spent.as_ref()),
        Trace::Reaction { peer, msg, stars } => own_stars_on(live, PeerId(*peer), MsgId(*msg))
            .and_then(|now| {
                let now = now.ok_or_else(|| "the own Stars are not told".to_owned())?;
                Ok(now >= *stars)
            }),
    };
    match answer {
        Ok(true) => Became::Paid,
        Ok(false) => Became::NotPaid,
        Err(error) if error == CARD_DOES_NOT_TELL => Became::NeverKnown,
        Err(error) => {
            debug!(%error, "what became of a payment is not known");
            Became::Unclear
        }
    }
}

fn is_upgraded(live: &LiveSession, gift: KeptGift, spent: Option<&Spent>) -> Result<bool, String> {
    let input = match gift {
        KeptGift::Own(msg_id) => {
            tl_enums::InputSavedStarGift::User(tl_types::InputSavedStarGiftUser { msg_id })
        }
        KeptGift::Channel(peer, saved_id) => {
            let peer = to_data_peer(PeerId(peer));
            let peer = live.read_session(|s| input_peer_for(s, peer));
            tl_enums::InputSavedStarGift::Chat(tl_types::InputSavedStarGiftChat { peer, saved_id })
        }
    };
    let found = match ask(live, build_get_saved_star_gift(vec![input]), ASK_WITHIN) {
        Ok(tl_enums::payments::SavedStarGifts::SavedStarGifts(found)) => found.gifts,
        // It has another number now, or is gone.
        Err(error) if is_refusal(&error) && !error.contains("FLOOD") => Vec::new(),
        Err(error) => return Err(error),
    };
    if let Some(tl_enums::SavedStarGift::SavedStarGift(gift)) = found.first() {
        return Ok(matches!(gift.gift, tl_enums::StarGift::Unique(_)));
    }
    if let KeptGift::Own(msg_id) = gift
        && let Some(upgraded) = message_tells_upgrade(live, msg_id)?
    {
        return Ok(upgraded);
    }
    let spent = spent.ok_or_else(|| "the gift is gone".to_owned())?;
    spent.is_paid(live, |entry| entry.gift_upgraded)
}

/// What the message a gift came with says about its upgrade.
fn message_tells_upgrade(live: &LiveSession, msg_id: i32) -> Result<Option<bool>, String> {
    let id = vec![tl_enums::InputMessage::ID(tl_types::InputMessageID {
        id: msg_id,
    })];
    let answer = ask(live, tl_fns::messages::GetMessages { id }, ASK_WITHIN)?;
    let messages = match answer {
        tl_enums::messages::Messages::Messages(m) => m.messages,
        tl_enums::messages::Messages::Slice(m) => m.messages,
        _ => return Ok(None),
    };
    Ok(messages.into_iter().find_map(|message| match message {
        tl_enums::Message::Service(message) if message.id == msg_id => match message.action {
            tl_enums::MessageAction::StarGift(gift) => Some(gift.upgraded),
            _ => None,
        },
        _ => None,
    }))
}

/// How many Stars of this account are on a post, as the server counts them now; `None` when it
/// does not say which are of this account, or whether the post exists.
pub(crate) fn own_stars_on(
    live: &LiveSession,
    peer: PeerId,
    msg: MsgId,
) -> Result<Option<i32>, String> {
    let input = live.read_session(|s| input_peer_for(s, to_data_peer(peer)));
    let request = tl_fns::messages::GetMessagesReactions {
        peer: input,
        id: vec![msg.0],
    };
    let updates = match ask(live, request, ASK_WITHIN)? {
        tl_enums::Updates::Updates(u) => u.updates,
        tl_enums::Updates::Combined(u) => u.updates,
        tl_enums::Updates::UpdateShort(u) => vec![u.update],
        _ => Vec::new(),
    };
    let reactions = updates.iter().find_map(|update| match update {
        tl_enums::Update::MessageReactions(u) if u.msg_id == msg.0 => Some(&u.reactions),
        _ => None,
    });
    let own = |reactions: &tl_enums::MessageReactions| {
        let known = tg_api::convert::reactions_from_tl(reactions);
        (!known.min).then(|| known.my_stars())
    };
    if let Some(reactions) = reactions {
        return Ok(own(reactions));
    }
    // A post without reactions is not in the answer, and one that is gone neither.
    let message = ask_message(live, peer, msg)?;
    Ok(message.and_then(|m| m.reactions.as_ref().map_or(Some(0), own)))
}

/// The message as the server has it now; `None`: it has none.
fn ask_message(
    live: &LiveSession,
    peer: PeerId,
    msg: MsgId,
) -> Result<Option<tl_types::Message>, String> {
    let peer = to_data_peer(peer);
    let id = vec![tl_enums::InputMessage::ID(tl_types::InputMessageID {
        id: msg.0,
    })];
    let input = live.read_session(|s| input_peer_for(s, peer));
    let answer = if let tl_enums::InputPeer::Channel(channel) = input {
        let channel = tl_enums::InputChannel::InputChannel(tl_types::InputChannel {
            channel_id: channel.channel_id,
            access_hash: channel.access_hash,
        });
        ask(
            live,
            tl_fns::channels::GetMessages { channel, id },
            ASK_WITHIN,
        )?
    } else {
        ask(live, tl_fns::messages::GetMessages { id }, ASK_WITHIN)?
    };
    let (messages, users, chats) = match answer {
        tl_enums::messages::Messages::Messages(m) => (m.messages, m.users, m.chats),
        tl_enums::messages::Messages::Slice(m) => (m.messages, m.users, m.chats),
        tl_enums::messages::Messages::ChannelMessages(m) => (m.messages, m.users, m.chats),
        tl_enums::messages::Messages::NotModified(_) => return Err("not modified".to_owned()),
    };
    live.write_session(|s| apply_tl_users_and_chats(s, &users, &chats));
    Ok(messages.into_iter().find_map(|message| match message {
        tl_enums::Message::Message(message) if message.id == msg.0 => Some(message),
        _ => None,
    }))
}

fn message_is_paid(live: &LiveSession, peer: PeerId, msg: MsgId) -> Result<bool, String> {
    match ask_message(live, peer, msg)?.and_then(|message| message.media) {
        Some(tl_enums::MessageMedia::Invoice(invoice)) => Ok(invoice.receipt_msg_id.is_some()),
        Some(tl_enums::MessageMedia::PaidMedia(paid)) => {
            let opened = |part: &tl_enums::MessageExtendedMedia| {
                matches!(
                    part,
                    tl_enums::MessageExtendedMedia::MessageExtendedMedia(_)
                )
            };
            Ok(paid.extended_media.iter().any(opened))
        }
        _ => Err("the message is gone".to_owned()),
    }
}

fn link_is_paid(live: &LiveSession, slug: &str, stars: Option<&Spent>) -> Result<bool, String> {
    let invoice = tl_enums::InputInvoice::Slug(tl_types::InputInvoiceSlug {
        slug: slug.to_owned(),
    });
    let form = PaymentForm::build_get_payment_form_request(invoice, None);
    match ask(live, form, ASK_WITHIN) {
        // Many links can be paid again and again: a form says nothing about the last payment.
        Ok(form) => {
            let bot = match form {
                tl_enums::payments::PaymentForm::Stars(form) => form.bot_id,
                _ => return Err(CARD_DOES_NOT_TELL.to_owned()),
            };
            let bot = DataPeerId::from_user(tg_data::UserId::from_tl(bot));
            let stars = stars.ok_or_else(|| "the transactions are not known".to_owned())?;
            stars.is_paid(live, |entry| {
                let is_other =
                    entry.peer_type == CreditsHistoryPeerType::Peer && entry.peer_id != bot;
                !entry.stargift && !is_other
            })
        }
        Err(error) if error.contains("INVOICE_ALREADY_PAID") => Ok(true),
        Err(error) => Err(error),
    }
}
