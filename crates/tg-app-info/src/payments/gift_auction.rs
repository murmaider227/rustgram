//! An auction of a gift: what is known of it, and a bid. It is opened from the gifts or from a
//! link (`t.me/auction/…`).
//!
//! Ports `ShowStarGiftAuction`, `AuctionInfoBox`, `AuctionBidBox` and `PlaceAuctionBid`
//! (`boxes/star_gift_auction_box.cpp`).

use std::time::{Duration, Instant};

use egui::{FontId, RichText, Ui, Vec2};
use tg_app_core::payments::backend::{CatalogGiftItem, PaymentsBackend, ask_payments};
use tg_app_core::payments::marketplace_backend::AuctionBid;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::view_work::Asks;
use tg_lang::tr;
use tg_payments::star_gift_auctions::GiftAuctionState;
use tg_text::EntityInText;
use tg_ui::fonts::family_semibold;
use tg_ui::widgets::star_slider::{Scale, StarSlider};

use crate::payments::gift_card::{colors, format_gift_price};
use crate::payments::gift_flow::{
    Button, ChosenFor, Frame, GiftFlow, Page, ROW_PADDING, big_sticker, centered, show_loading,
    stars_text, table_row, toast_error,
};
use crate::payments::ui_helpers::format_unix_datetime;

/// The question for the state of an auction.
const STATE: &str = "auction";
const BID: &str = "bid";
/// The server says how long its answer is good; it is not asked more often than this.
const MIN_PAUSE: Duration = Duration::from_secs(3);
const MAX_PAUSE: Duration = Duration::from_secs(60);

/// What opened the auction.
#[derive(Debug, Clone)]
enum Of {
    Gift(u64),
    Link(String),
}

/// `AuctionInfoBox`.
pub(super) struct AuctionPage {
    of: Of,
    state: Option<GiftAuctionState>,
    read_at: Instant,
    is_new: bool,
}

impl AuctionPage {
    pub(super) fn of_gift(gift_id: u64) -> Self {
        Self::new(Of::Gift(gift_id))
    }

    pub(super) fn of_link(slug: &str) -> Self {
        Self::new(Of::Link(slug.to_owned()))
    }

    fn new(of: Of) -> Self {
        Self {
            of,
            state: None,
            read_at: Instant::now(),
            is_new: true,
        }
    }

    pub(super) fn state(&self) -> Option<GiftAuctionState> {
        self.state.clone()
    }

    pub(super) fn is_of(&self, gift_id: u64) -> bool {
        let gift = self.state.as_ref().and_then(|state| state.gift.as_ref());
        gift.is_some_and(|gift| gift.id == gift_id)
    }

    /// The gift as the box for its text takes it.
    pub(super) fn item(&self) -> Option<CatalogGiftItem> {
        let gift = self.state.as_ref()?.gift.clone()?;
        Some(CatalogGiftItem {
            title: gift.resell_title.clone(),
            gift,
            artwork_kind: "star".to_owned(),
        })
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame<'_>,
        flow: &mut GiftFlow,
        backend: &mut dyn PaymentsBackend,
    ) {
        let palette = frame.palette;
        if std::mem::take(&mut self.is_new) {
            // What another auction was refused or still asks says nothing about this one.
            flow.work.forget_list(STATE);
            flow.work.retry_now(STATE);
        }
        if is_due(self.state.as_ref(), self.read_at) && flow.work.may_load(STATE) {
            let (of, number) = (self.of.clone(), frame.number);
            frame.click = Some(Box::new(move |flow, backend| {
                read(flow, backend, number, of)
            }));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let Some(state) = self.state.clone() else {
            frame.show(ui, &tr::lng_auction_about_title(), None, |ui, _| {
                show_loading(ui, &flow.work, STATE, palette);
            });
            return;
        };
        let gift = state.gift.clone().unwrap_or_default();
        let title = if gift.resell_title.is_empty() {
            tr::lng_auction_about_title()
        } else {
            gift.resell_title.clone()
        };
        let has_begun = i64::from(state.start_date) <= frame.now;
        let is_over = state.is_finished() || i64::from(state.end_date) <= frame.now;
        let label = if is_over {
            tr::lng_box_ok()
        } else if has_begun {
            tr::lng_auction_join_button()
        } else {
            tr::lng_auction_join_early_bid()
        };
        let button = Button {
            key: "facts",
            label,
            enabled: true,
        };
        let now = frame.now;
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            big_sticker(ui, gift.sticker_document_id.0);
            let per_round = i64::from(state.gifts_per_round());
            let about = tr::lng_auction_about_top_about(
                per_round,
                &tr::lng_auction_about_top_rounds(i64::from(state.total_rounds)),
                &tr::lng_auction_about_top_bidders(per_round),
            );
            centered(ui, &about, palette.window_sub_text_fg, 13.0);
            let starts = if has_begun {
                tr::lng_auction_start_label()
            } else {
                tr::lng_auction_starts_label()
            };
            table_row(
                ui,
                &starts,
                &format_unix_datetime(state.start_date),
                palette,
            );
            let ends = tr::lng_auction_end_label();
            table_row(ui, &ends, &format_unix_datetime(state.end_date), palette);
            if state.is_finished() {
                let label = tr::lng_auction_average_label();
                table_row(ui, &label, &stars_text(state.average_price), palette);
            } else if has_begun {
                let round = tr::lng_auction_round_value(
                    &state.current_round.to_string(),
                    &state.total_rounds.to_string(),
                );
                table_row(ui, &tr::lng_auction_round_label(), &round, palette);
                let left = i64::from(state.next_round_at) - now;
                if left > 0 {
                    let label = tr::lng_auction_bid_until();
                    table_row(ui, &label, &countdown(left), palette);
                }
            }
            let total = i64::from(gift.limited_count);
            if total > 0 {
                let left = format_gift_price(i64::from(state.gifts_left));
                let value = tr::lng_auction_availability_value(&left, &format_gift_price(total));
                table_row(ui, &tr::lng_auction_availability_label(), &value, palette);
            }
            if state.my.bid > 0 {
                show_own_bid(ui, &state, palette);
            }
        });
        if !clicked {
            return;
        }
        if is_over {
            frame.closes = true;
        } else if state.my.bid > 0
            && flow.to.is_known()
            && state.my.to_peer_id.0 != 0
            && state.my.to_peer_id.0 != flow.to.peer.0
            && let Some(item) = self.item()
        {
            // `showChangeRecipient`: the bid is for somebody else.
            let to = if flow.to.is_self {
                tr::lng_auction_change_to_me()
            } else {
                tr::lng_auction_change_to(&format!("**{}**", flow.to.name))
            };
            let page = ChangePage {
                text: format!("{} {to}", bid_is_for(&state, backend)),
                item,
            };
            frame.click = Some(Box::new(move |flow, _| {
                flow.open(Page::Change(Box::new(page)));
                None
            }));
        } else if state.my.bid > 0 {
            // The first bid said who gets the gift.
            let page = BidPage::raise(state);
            frame.click = Some(Box::new(move |flow, _| {
                flow.open(Page::Bid(Box::new(page)));
                None
            }));
        } else if flow.to.is_known() {
            let item = self.item();
            frame.click = Some(Box::new(move |flow, _| {
                if let Some(item) = item {
                    flow.open_send_for_auction(item);
                }
                None
            }));
        } else {
            frame.click = Some(Box::new(|flow, backend| {
                flow.choose_for(ChosenFor::Auction, backend);
                None
            }));
        }
    }
}

fn is_due(state: Option<&GiftAuctionState>, read_at: Instant) -> bool {
    let Some(state) = state else {
        return true;
    };
    let seconds = u64::try_from(state.timeout).unwrap_or(0);
    let pause = Duration::from_secs(seconds).clamp(MIN_PAUSE, MAX_PAUSE);
    !state.is_finished() && read_at.elapsed() >= pause
}

fn countdown(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

fn show_own_bid(
    ui: &mut Ui,
    state: &GiftAuctionState,
    palette: &tg_app_core::stand_in::theme::Palette,
) {
    let (text, color) = if state.is_my_bid_winning() {
        (
            tr::lng_auction_bid_your_winning(),
            crate::payments::gift_card::colors::BOX_TEXT_FG_GOOD,
        )
    } else {
        (tr::lng_auction_bid_your_outbid(), palette.attention_fg)
    };
    let text = format!("{text}  •  {}", stars_text(state.my.bid));
    centered(ui, &text, color, 14.0);
}

/// Reads the state again. All pages of this auction take it.
fn read(
    flow: &mut GiftFlow,
    backend: &mut dyn PaymentsBackend,
    number: u64,
    of: Of,
) -> Option<String> {
    ask_payments(
        flow,
        backend,
        Asks::List,
        STATE,
        move |backend| {
            let shop = backend
                .as_marketplace_backend()
                .ok_or_else(|| "There are no auctions here.".to_owned())?;
            match of {
                Of::Gift(id) => shop.load_auction_state(id, 0),
                Of::Link(slug) => shop.load_auction_by_slug(&slug),
            }
        },
        move |flow, answer| {
            let error = answer.as_ref().err().cloned();
            flow.work.loaded(STATE, error.as_deref());
            match answer {
                Ok(state) => {
                    flow.take_auction(&state, number);
                    None
                }
                Err(raw) => {
                    // An auction that is not there has no box.
                    let is_empty = matches!(
                        flow.page_mut(number),
                        Some(Page::Auction(page)) if page.state.is_none()
                    );
                    if is_empty && !tg_app_core::view_work::may_come_later(&raw) {
                        flow.close(number);
                    }
                    is_empty.then(|| toast_error(&raw)).flatten()
                }
            }
        },
    )
}

impl GiftFlow {
    fn take_auction(&mut self, new: &GiftAuctionState, number: u64) {
        let gift = new.gift.as_ref().map(|gift| gift.id);
        for (of, page) in self.pages_mut() {
            match page {
                Page::Auction(page) if *of == number => {
                    let known = page.state.as_ref().and_then(|state| state.gift.clone());
                    let mut new = new.clone();
                    // An answer about what is known already leaves the gift out.
                    new.gift = new.gift.or(known);
                    page.state = Some(new);
                    page.read_at = Instant::now();
                }
                Page::Bid(page) if gift == Some(page.gift_id) => {
                    page.state = new.clone();
                    page.read_at = Instant::now();
                }
                _ => {}
            }
        }
    }

    fn bid(
        &mut self,
        number: u64,
        bid: AuctionBid,
        per_round: i64,
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        let title = if bid.raises {
            tr::lng_auction_bid_increased_title()
        } else {
            tr::lng_auction_bid_placed_title()
        };
        let told = format!("{title}. {}", tr::lng_auction_bid_done_text(per_round));
        let told = told.replace("**", "");
        ask_payments(
            self,
            backend,
            Asks::Payment,
            BID,
            move |backend| {
                let shop = backend.as_marketplace_backend();
                shop.map_or_else(
                    || Err("There are no auctions here.".to_owned()),
                    |shop| shop.place_bid(&bid),
                )
            },
            move |flow, answer| {
                // Also without an answer: the state says what became of the bid.
                let old = Instant::now().checked_sub(MAX_PAUSE);
                for (of, page) in flow.pages_mut() {
                    match page {
                        Page::Bid(page) if *of == number => {
                            page.read_at = old.unwrap_or(page.read_at);
                        }
                        Page::Auction(page) => page.read_at = old.unwrap_or(page.read_at),
                        _ => {}
                    }
                }
                match answer {
                    Ok(()) => {
                        flow.close(number);
                        // The text of the first bid was sent with it.
                        flow.close_send();
                        Some(told)
                    }
                    Err(raw) => toast_error(&raw),
                }
            },
        )
    }
}

/// For whom the own bid is (`lng_auction_change_already`).
fn bid_is_for(state: &GiftAuctionState, backend: &dyn PaymentsBackend) -> String {
    let to = PeerId(state.my.to_peer_id.0);
    if to.is_zero() {
        return String::new();
    }
    if to == backend.own_peer() {
        return tr::lng_auction_change_already_me();
    }
    let known = backend.gift_recipients().into_iter();
    let mut names = known.filter(|other| other.peer_id == to).map(|to| to.name);
    let name = names.next();
    name.map_or_else(String::new, |name| {
        tr::lng_auction_change_already(&format!("**{name}**"))
    })
}

/// The question before the own bid goes to somebody else (`ChooseAndShowAuctionBox`).
pub(super) struct ChangePage {
    text: String,
    item: CatalogGiftItem,
}

impl ChangePage {
    pub(super) fn show(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, flow: &GiftFlow) {
        let palette = frame.palette;
        let button = Button {
            key: "change",
            label: tr::lng_auction_change_button(),
            enabled: true,
        };
        let title = tr::lng_auction_change_title();
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            centered(ui, &self.text, palette.window_fg, 14.0);
        });
        if clicked {
            let item = self.item.clone();
            frame.closes = true;
            frame.click = Some(Box::new(move |flow, _| {
                flow.open_send_for_auction(item);
                None
            }));
        }
    }
}

/// `AuctionBidBox`.
pub(super) struct BidPage {
    gift_id: u64,
    state: GiftAuctionState,
    read_at: Instant,
    recipient: PeerId,
    hide_name: bool,
    text: String,
    entities: Vec<EntityInText>,
    input: String,
    /// Where the slider was left.
    place: f64,
}

impl BidPage {
    pub(super) fn first(
        state: GiftAuctionState,
        recipient: PeerId,
        hide_name: bool,
        text: String,
        entities: Vec<EntityInText>,
    ) -> Self {
        Self {
            recipient,
            hide_name,
            text,
            entities,
            ..Self::raise(state)
        }
    }

    fn raise(state: GiftAuctionState) -> Self {
        Self {
            gift_id: state.gift.as_ref().map_or(0, |gift| gift.id),
            input: least_bid(&state).to_string(),
            place: 0.0,
            state,
            read_at: Instant::now(),
            recipient: PeerId::ZERO,
            hide_name: false,
            text: String::new(),
            entities: Vec::new(),
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame<'_>,
        flow: &mut GiftFlow,
        backend: &mut dyn PaymentsBackend,
    ) {
        let palette = frame.palette;
        if is_due(Some(&self.state), self.read_at) && flow.work.may_load(STATE) {
            let (gift, number) = (self.gift_id, frame.number);
            frame.click = Some(Box::new(move |flow, backend| {
                read(flow, backend, number, Of::Gift(gift))
            }));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let mine = self.state.my.bid;
        let least = least_bid(&self.state);
        let amount = self.input.trim().parse::<i64>().ok();
        let amount = amount.filter(|amount| *amount >= least);
        let label = match amount {
            Some(amount) if mine > 0 => tr::lng_auction_bid_increase(&stars_text(amount - mine)),
            amount => tr::lng_auction_bid_place(&stars_text(amount.unwrap_or(least))),
        };
        let button = Button {
            key: BID,
            label,
            enabled: amount.is_some(),
        };
        let title = if i64::from(self.state.start_date) <= frame.now {
            tr::lng_auction_bid_title()
        } else {
            tr::lng_auction_bid_title_early()
        };
        let is_paying = flow.work.is_running(BID);
        let now = frame.now;
        let per_round = i64::from(self.state.gifts_per_round());
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            let subtitle = tr::lng_auction_bid_subtitle(per_round);
            centered(ui, &subtitle, palette.window_sub_text_fg, 13.0);
            if mine > 0 {
                show_own_bid(ui, &self.state, palette);
            }
            // Who gets the gift is told where nothing else says it.
            if mine > 0 && self.recipient.is_zero() {
                let text = bid_is_for(&self.state, backend);
                centered(ui, &text, palette.window_sub_text_fg, 13.0);
            }
            ui.add_space(8.0);
            let shown = amount.unwrap_or(least);
            if !is_paying {
                self.show_slider(ui, shown, least, palette);
                ui.add_space(10.0);
            }
            // A bid the slider has no place for is written here.
            ui.vertical_centered(|ui| {
                let field = egui::TextEdit::singleline(&mut self.input)
                    .desired_width(160.0)
                    .font(FontId::new(20.0, family_semibold()))
                    .align(egui::Align2::CENTER_CENTER);
                let field = ui.add_enabled(!is_paying, field);
                tg_ui::widgets::input_field::focus_on_open(ui, &field);
                self.input.retain(|c| c.is_ascii_digit());
                ui.add_space(4.0);
                let label = format!(
                    "{}: {}",
                    tr::lng_auction_bid_minimal(least),
                    stars_text(least)
                );
                if ui.link(RichText::new(label).size(13.0)).clicked() && !is_paying {
                    self.input = least.to_string();
                }
            });
            ui.add_space(12.0);
            let left = i64::from(self.state.next_round_at) - now;
            if left > 0 {
                table_row(ui, &tr::lng_auction_bid_until(), &countdown(left), palette);
            }
            let place = place_of(&self.state, amount.unwrap_or(least));
            let value = format!("#{place}  {}", stars_text(amount.unwrap_or(least)));
            table_row(ui, &tr::lng_auction_bid_your_title(), &value, palette);
            ui.add_space(12.0);
            let winners = tr::lng_auction_bid_winners_title();
            let levels = self.state.bid_levels.iter().take(3);
            for (at, level) in levels.enumerate() {
                let label = if at == 0 { winners.as_str() } else { "" };
                let value = format!("#{}  {}", level.position, stars_text(level.amount));
                table_row(ui, label, &value, palette);
            }
            ui.allocate_space(Vec2::new(1.0, 8.0));
        });
        let Some(amount) = amount.filter(|_| clicked) else {
            return;
        };
        let bid = AuctionBid {
            gift_id: self.gift_id,
            amount,
            raises: mine > 0,
            own: mine,
            recipient: self.recipient,
            hide_name: self.hide_name,
            text: self.text.clone(),
            entities: self.entities.clone(),
        };
        let number = frame.number;
        frame.click = Some(Box::new(move |flow, backend| {
            flow.bid(number, bid, per_round, backend)
        }));
    }
}

impl BidPage {
    /// `PaidReactionSlider` with the bid over its knob. It never goes below the least one that
    /// counts.
    fn show_slider(&mut self, ui: &mut Ui, shown: i64, least: i64, palette: &Palette) {
        let max = most_on_slider(&self.state, least);
        let own = self.state.my.bid;
        let below = if shown >= max {
            tr::lng_auction_bid_custom()
        } else if own > 0 && shown > own {
            format!("+{}", format_gift_price(shown - own))
        } else {
            String::new()
        };
        let as_stars = |amount: i64| i32::try_from(amount).unwrap_or(i32::MAX);
        let slider = StarSlider {
            label: &tr::lng_auction_bid_your_title(),
            max: as_stars(max),
            min: as_stars(least),
            format: format_gift_price,
            below: &below,
            padding: ROW_PADDING,
            active: colors::CREDITS_BG3,
            inactive: palette.window_bg_over,
        };
        self.place = Scale::for_max(slider.max).place(as_stars(shown));
        if let Some(bid) = slider.show(ui, &mut self.place, as_stars(shown)) {
            self.input = bid.to_string();
        }
    }
}

/// The end of the slider (`BidSliderValues::max`).
fn most_on_slider(state: &GiftAuctionState, least: i64) -> i64 {
    /// `kMaxShownBid`.
    const MAX_SHOWN: i64 = 30_000;
    let highest = state.bid_levels.first().map_or(0, |level| level.amount);
    let part = |amount: i64| amount.saturating_mul(6) / 5;
    let max = (least + 1).max(MAX_SHOWN).max(part(state.my.bid));
    if (max as f64) < highest as f64 * 1.05 {
        part(highest)
    } else {
        max
    }
}

/// `my.minBidAmount`, or that of the auction; more than the own bid in any case.
fn least_bid(state: &GiftAuctionState) -> i64 {
    state.effective_min_bid().max(state.my.bid + 1).max(1)
}

/// The place a bid of `amount` would have now (`AddBidPlaces`): behind equal ones, which are older.
fn place_of(state: &GiftAuctionState, amount: i64) -> i32 {
    let better = state.bid_levels.iter().filter(|level| {
        let is_own = level.amount == state.my.bid && level.date == state.my.date;
        level.amount >= amount && !is_own
    });
    better.map(|level| level.position).max().unwrap_or(0) + 1
}
