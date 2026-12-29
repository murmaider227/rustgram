//! What lies over the "Send a Gift" box: whom the gift is for, the text of the gift with its
//! preview, gifts that are sold out, and the boxes of [`super::gift_resale`] and
//! [`super::gift_auction`].
//!
//! Ports `ChooseStarGiftRecipient`, `SendGiftBox`, `DefaultGiftHandler` and
//! `CheckMaybeGiftLocked` (`boxes/star_gift_box.cpp`).

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Pos2, Rect, RichText, Sense, Ui, Vec2,
    WidgetInfo,
};
use tg_app_core::payments::backend::{
    CatalogGiftItem, GiftBoxFacts, GiftOrder, GiftRecipient, GiftRecipientKind, PaymentsBackend,
    PremiumGift, ask_payments,
};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};
use tg_lang::tr;
use tg_payments::star_gifts::CanSendGiftResult;
use tg_ui::fonts::{family_regular, family_semibold};
use tg_ui::stand_in::ToggleStyle;
use tg_ui::text::{RichTextOptions, render_text_with_entities};
use tg_ui::theme::DayPalette;
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::rich_input::{RichEditState, RichInputPalette, show_rich_text_edit};

use crate::payments::asking::{asking_button, show_turning};
use crate::payments::gift_auction::{AuctionPage, BidPage, ChangePage};
use crate::payments::gift_card::{format_gift_price, paint_gift_sticker};
use crate::payments::gift_premium::PremiumPage;
use crate::payments::gift_resale::{OfferPage, ResalePage, UniquePage};
use crate::payments::gift_transfer::TransferPage;
use crate::payments::ui_helpers::format_unix_date;

/// `boxRowPadding`.
pub(super) const ROW_PADDING: f32 = 22.0;
/// The bar with the title of a box.
const TITLE_HEIGHT: f32 = 48.0;
/// The bar with the button of a box.
const BUTTON_BAR: f32 = 62.0;
/// `chatIntroStickerSize`.
const PREVIEW_STICKER: f32 = 96.0;
/// The first text of a preview pill and card: `msgServiceBg` over the default chat background.
const PREVIEW_BACK: Color32 = Color32::from_rgb(0x9f, 0xc0, 0x8d);
const PREVIEW_CARD: Color32 = Color32::from_rgba_premultiplied(0x2b, 0x3d, 0x22, 0x7f);

/// A step of the flow. The last one is on screen.
pub(super) enum Page {
    /// The list of recipients.
    Recipients(RecipientsPage),
    /// The text of a gift, and the button that pays.
    Send(Box<SendPage>),
    /// The same for a subscription.
    Premium(Box<PremiumPage>),
    /// A gift nobody can buy any more (`SoldOutBox`).
    SoldOut(Box<CatalogGiftItem>),
    /// A title and a text.
    Inform(String, String),
    /// The gifts of one kind that others sell.
    Resale(Box<ResalePage>),
    /// One unique gift.
    Unique(Box<UniquePage>),
    /// An offer for it.
    Offer(Box<OfferPage>),
    /// An auction.
    Auction(Box<AuctionPage>),
    /// An own gift goes to the recipient.
    Transfer(Box<TransferPage>),
    /// The own bid is for somebody else.
    Change(Box<ChangePage>),
    /// A bid in it.
    Bid(Box<BidPage>),
}

/// Whom the gift is for.
#[derive(Debug, Clone, Default)]
pub struct GiftFor {
    /// The person or channel; zero while nobody was chosen.
    pub peer: PeerId,
    /// Its name.
    pub name: String,
    /// The account itself.
    pub is_self: bool,
    /// The rest.
    pub facts: GiftBoxFacts,
}

impl GiftFor {
    /// Whether somebody was chosen.
    #[must_use]
    pub fn is_known(&self) -> bool {
        !self.peer.is_zero()
    }
}

/// What the window has to do for the flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowEnd {
    /// Show the gifts for this recipient.
    GiftsFor(PeerId),
    /// The gift is there: the panel closes, and its chat opens with this note.
    Sent(PeerId, String),
    /// This needs Premium (`ShowPremiumGiftPremium`).
    Premium,
    /// The form for this invoice opens: nothing is paid yet.
    Invoice(String),
    /// Where Stars are bought.
    Stars,
}

/// Where the chosen recipient is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChosenFor {
    /// The box with all gifts.
    Gifts,
    /// A bid in the auction under the list.
    Auction,
}

pub(super) struct RecipientsPage {
    query: String,
    then: ChosenFor,
}

/// `SendGiftBox`.
pub(super) struct SendPage {
    item: CatalogGiftItem,
    text: RichEditState,
    hide_name: bool,
    upgraded: bool,
}

/// The text of a gift that is to be sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct GiftText {
    pub text: String,
    pub entities: Vec<tg_text::EntityInText>,
}

impl GiftText {
    /// What was written; nothing for somebody who takes no text.
    pub(super) fn of(text: &RichEditState, facts: &GiftBoxFacts) -> Self {
        if !facts.takes_text {
            return Self::default();
        }
        let text = text.to_send_text_with_entities();
        Self {
            text: text.text,
            entities: text.entities,
        }
    }
}

/// The steps over the gift box, and what they ask the server.
#[derive(Default)]
pub struct GiftFlow {
    pages: Vec<(u64, Page)>,
    numbers: u64,
    /// Whom the gifts are for.
    pub to: GiftFor,
    pub(super) work: ViewWork<Self>,
    end: Option<FlowEnd>,
    /// Where the emoji button of the text is, while there is one.
    emoji_button: Option<Rect>,
    emoji_pressed: bool,
}

/// What a click asks for. It runs when the page was drawn.
pub(super) type Click = Box<dyn FnOnce(&mut GiftFlow, &mut dyn PaymentsBackend) -> Option<String>>;

impl HasWork for GiftFlow {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }
}

pub(super) fn toast_error(raw: &str) -> Option<String> {
    Some(user_error::toast_error("star gifts", raw))
}

pub(super) fn stars_text(stars: i64) -> String {
    format!("⭐ {}", format_gift_price(stars))
}

impl GiftFlow {
    /// No box yet, for gifts to `to`.
    #[must_use]
    pub fn for_recipient(to: GiftFor) -> Self {
        Self {
            to,
            ..Self::default()
        }
    }

    /// Whether a box lies over the gifts.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.pages.is_empty()
    }

    /// Whether the server has answered everything.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.work.is_idle()
    }

    /// What the window has to do now.
    pub fn take_end(&mut self) -> Option<FlowEnd> {
        self.end.take()
    }

    pub(super) fn ends(&mut self, end: FlowEnd) {
        self.end = Some(end);
    }

    /// Whether only one box is open, with no question over it.
    pub(super) fn is_last(&self) -> bool {
        let is_asked = match self.pages.last() {
            Some((_, Page::Unique(page))) => page.is_asked(),
            Some((_, Page::Offer(page))) => page.is_asked(),
            _ => false,
        };
        self.pages.len() <= 1 && !is_asked
    }

    /// One step back; `false` when there is none.
    pub fn go_back(&mut self) -> bool {
        // A question over a gift goes first.
        let is_asked = match self.pages.last_mut() {
            Some((_, Page::Unique(page))) => page.go_back(),
            Some((_, Page::Offer(page))) => page.go_back(),
            _ => false,
        };
        is_asked || self.pages.pop().is_some()
    }

    /// The panel was closed: a payment that ends now finds no box and is told by a note.
    pub(super) fn leave(&mut self) {
        self.pages.clear();
    }

    pub(super) fn pages_mut(&mut self) -> &mut [(u64, Page)] {
        &mut self.pages
    }

    /// The box with the text for a bid is done with.
    pub(super) fn close_send(&mut self) {
        self.pages
            .retain(|(_, page)| !matches!(page, Page::Send(_)));
    }

    pub(super) fn open(&mut self, page: Page) {
        self.numbers += 1;
        self.pages.push((self.numbers, page));
    }

    /// Closes everything from the page `number` on.
    pub(super) fn close(&mut self, number: u64) {
        if let Some(at) = self.pages.iter().position(|(of, _)| *of == number) {
            self.pages.truncate(at);
        }
    }

    pub(super) fn page_mut(&mut self, number: u64) -> Option<&mut Page> {
        let page = self.pages.iter_mut().find(|(of, _)| *of == number);
        page.map(|(_, page)| page)
    }

    /// Opens the list of recipients.
    pub fn choose_recipient(&mut self, backend: &mut dyn PaymentsBackend) {
        self.choose_for(ChosenFor::Gifts, backend);
    }

    pub(super) fn choose_for(&mut self, then: ChosenFor, backend: &mut dyn PaymentsBackend) {
        backend.gift_recipients_opened();
        self.open(Page::Recipients(RecipientsPage {
            query: String::new(),
            then,
        }));
    }

    /// Whether the list of recipients is on screen.
    #[must_use]
    pub fn chooses_recipient(&self) -> bool {
        matches!(self.pages.last(), Some((_, Page::Recipients(_))))
    }

    /// `DefaultGiftHandler`: a gift of the catalog was clicked.
    pub fn open_gift(
        &mut self,
        item: CatalogGiftItem,
        resale: bool,
        now: i64,
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        let gift = &item.gift;
        let is_sold_out = gift.limited_count > 0 && gift.limited_left == 0;
        let needs_premium = gift.require_premium && !self.to.facts.am_premium;
        if resale {
            self.open(Page::Resale(Box::new(ResalePage::new(&item))));
            return None;
        }
        if gift.is_auction() {
            if !is_sold_out && needs_premium {
                self.ends(FlowEnd::Premium);
            } else {
                let page = AuctionPage::of_gift(gift.id);
                self.open(Page::Auction(Box::new(page)));
            }
            return None;
        }
        if is_sold_out {
            self.open(Page::SoldOut(Box::new(item)));
            return None;
        }
        if needs_premium {
            self.ends(FlowEnd::Premium);
            return None;
        }
        if i64::from(gift.locked_until_date) > now {
            return self.ask_whether_locked(item, backend);
        }
        if gift.per_user_total > 0 && gift.per_user_remains <= 0 {
            let told = tr::lng_gift_sent_finished(i64::from(gift.per_user_total));
            return Some(told.replace("**", ""));
        }
        self.open_send(item);
        None
    }

    fn open_send(&mut self, item: CatalogGiftItem) {
        let facts = &self.to.facts;
        // Somebody who takes only unique gifts gets a limited one with its upgrade.
        let upgraded = !self.to.is_self
            && facts.no_limited
            && !facts.no_unique
            && item.gift.stars_to_upgrade > 0;
        self.open(Page::Send(Box::new(SendPage {
            item,
            text: RichEditState::new(),
            hide_name: self.to.is_self,
            upgraded,
        })));
    }

    /// The page before a first bid: its text and whose name is shown.
    pub(super) fn open_send_for_auction(&mut self, item: CatalogGiftItem) {
        self.open_send(item);
    }

    /// `CheckMaybeGiftLocked`.
    fn ask_whether_locked(
        &mut self,
        item: CatalogGiftItem,
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        let id = item.gift.id;
        let number = self.numbers;
        ask_payments(
            self,
            backend,
            Asks::List,
            "locked",
            move |backend| backend.check_can_send_gift(id),
            move |flow, answer| {
                // Not over something that was opened meanwhile.
                if flow.numbers != number {
                    return None;
                }
                match answer {
                    Ok(CanSendGiftResult::Ok) => flow.open_send(item),
                    Ok(CanSendGiftResult::Fail { reason, .. }) => {
                        flow.open(Page::Inform(tr::lng_gift_locked_title(), reason));
                    }
                    Err(raw) => return toast_error(&raw),
                }
                None
            },
        )
    }

    /// A gift link: the gift, or why it cannot be shown.
    pub(super) fn open_unique(&mut self, page: UniquePage) {
        self.open(Page::Unique(Box::new(page)));
    }

    /// The card of an own unique gift was clicked.
    pub fn open_own_gift(&mut self, at: usize, now: i64) -> Option<String> {
        let gift = self.to.facts.my_unique.get(at)?.clone();
        // `ShowTransferGiftLater`.
        let later = gift.info.unique.as_ref()?.can_transfer_at;
        let wait = i64::from(later) - now;
        if wait > 0 {
            return Some(user_error::gift_locked_for(true, wait));
        }
        let page = TransferPage::new(gift, self.to.clone());
        self.open(Page::Transfer(Box::new(page)));
        None
    }

    /// The unique gift that is on screen.
    #[must_use]
    pub fn unique_slug(&self) -> Option<&str> {
        match self.pages.last() {
            Some((_, Page::Unique(page))) => Some(page.slug()),
            _ => None,
        }
    }

    /// `ShowStarGiftAuction` for a link.
    pub fn open_auction_link(&mut self, slug: &str) {
        self.pages.clear();
        self.to = GiftFor::default();
        self.open(Page::Auction(Box::new(AuctionPage::of_link(slug))));
    }

    /// Where the emoji button of the field is; `None` when no field is on screen.
    #[must_use]
    pub const fn emoji_button(&self) -> Option<Rect> {
        self.emoji_button
    }

    /// Whether the emoji button was pressed since the last call.
    pub fn take_emoji_pressed(&mut self) -> bool {
        std::mem::take(&mut self.emoji_pressed)
    }

    /// Puts an emoji of the panel into the field.
    pub fn insert_emoji(&mut self, emoji: &str) {
        if let Some(text) = self.text_with_room_for(emoji) {
            text.paste_rich(&tg_text::TextWithEntities::simple(emoji), None);
        }
    }

    /// Puts a custom emoji of the panel into the field (`Data::InsertCustomEmoji`). Everybody can
    /// use them here, also without Premium (`setAllowEmojiWithoutPremium`).
    pub fn insert_custom_emoji(&mut self, emoji: &str, document_id: u64) {
        let emoji = if emoji.is_empty() { "⭐" } else { emoji };
        if let Some(text) = self.text_with_room_for(emoji) {
            text.insert_custom_emoji(emoji, document_id, None);
        }
    }

    /// The field on screen, when `more` still fits in.
    fn text_with_room_for(&mut self, more: &str) -> Option<&mut RichEditState> {
        let (text, limit) = match self.pages.last_mut() {
            Some((_, Page::Send(page))) => (&mut page.text, self.to.facts.text_limit),
            Some((_, Page::Premium(page))) => (&mut page.text, self.to.facts.text_limit),
            Some((_, Page::Unique(page))) => page.text_mut()?,
            _ => return None,
        };
        let length = text.text.chars().count() + more.chars().count();
        (length <= limit).then_some(text)
    }

    /// The field that a page shows now has its emoji button at `button`.
    pub(super) fn has_emoji_button(&mut self, (button, pressed): (Option<Rect>, bool)) {
        self.emoji_button = button;
        self.emoji_pressed |= pressed;
    }

    /// A subscription for the recipient was clicked.
    pub fn open_premium(&mut self, gift: PremiumGift) {
        self.open(Page::Premium(Box::new(PremiumPage::new(gift))));
    }

    /// Draws the page on top, over the whole of `ui`; returns a note.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn PaymentsBackend,
        palette: &Palette,
        now: i64,
    ) -> Option<String> {
        let mut note = self.settle().pop();
        self.emoji_button = None;
        let (number, mut page) = self.pages.pop()?;
        ui.painter()
            .rect_filled(ui.max_rect(), CornerRadius::ZERO, palette.window_bg);
        let mut frame = Frame {
            number,
            closes: false,
            click: None,
            palette,
            now,
        };
        match &mut page {
            Page::Recipients(page) => self.show_recipients(ui, &mut frame, page, backend),
            Page::Send(page) => self.show_send(ui, &mut frame, page),
            Page::Premium(page) => page.show(ui, &mut frame, self),
            Page::SoldOut(item) => show_sold_out(ui, &mut frame, item),
            Page::Inform(title, text) => show_inform(ui, &mut frame, title, text),
            Page::Resale(page) => page.show(ui, &mut frame, self, backend),
            Page::Unique(page) => page.show(ui, &mut frame, self),
            Page::Offer(page) => page.show(ui, &mut frame, self),
            Page::Auction(page) => page.show(ui, &mut frame, self, backend),
            Page::Transfer(page) => page.show(ui, &mut frame, self),
            Page::Change(page) => page.show(ui, &mut frame, self),
            Page::Bid(page) => page.show(ui, &mut frame, self, backend),
        }
        if !frame.closes {
            self.pages.push((number, page));
        }
        if let Some(click) = frame.click {
            note = click(self, backend).or(note);
        }
        note
    }

    fn show_recipients(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame<'_>,
        page: &mut RecipientsPage,
        backend: &mut dyn PaymentsBackend,
    ) {
        let list = backend.gift_recipients();
        let mut chosen = None;
        let palette = frame.palette;
        frame.show(ui, &tr::lng_gift_premium_or_stars(), None, |ui, _| {
            let left = ROW_PADDING;
            ui.horizontal(|ui| {
                ui.add_space(left);
                let field = egui::TextEdit::singleline(&mut page.query)
                    .hint_text(tr::lng_participant_filter())
                    .desired_width(ui.available_width() - left);
                let field = ui.add(field);
                tg_ui::widgets::input_field::focus_on_open(ui, &field);
            });
            ui.add_space(8.0);
            let shown = found(&list, &page.query);
            let mut last = None;
            for to in &shown {
                if last != Some(to.kind) && to.kind != GiftRecipientKind::Own {
                    let title = match to.kind {
                        GiftRecipientKind::Own | GiftRecipientKind::Contact => {
                            tr::lng_contacts_header()
                        }
                        GiftRecipientKind::Channel => tr::lng_channels_your_title(),
                    };
                    subtitle(ui, &title, palette);
                }
                last = Some(to.kind);
                if recipient_row(ui, to, palette) {
                    chosen = Some(to.peer_id);
                }
            }
            if shown.is_empty() {
                centered(
                    ui,
                    &tr::lng_contacts_not_found(),
                    palette.window_sub_text_fg,
                    13.0,
                );
            }
        });
        let Some(peer) = chosen else {
            return;
        };
        match page.then {
            ChosenFor::Gifts => self.ends(FlowEnd::GiftsFor(peer)),
            ChosenFor::Auction => {
                frame.closes = true;
                frame.click = Some(Box::new(move |flow, backend| flow.bid_for(peer, backend)));
            }
        }
    }

    /// Asks what the box has to know of `peer`, then goes on with the auction under the list.
    fn bid_for(&mut self, peer: PeerId, backend: &mut dyn PaymentsBackend) -> Option<String> {
        ask_payments(
            self,
            backend,
            Asks::List,
            "facts",
            move |backend| backend.load_gift_facts(peer),
            move |flow, answer| match answer {
                Ok((name, is_self, facts)) => {
                    flow.to = GiftFor {
                        peer,
                        name,
                        is_self,
                        facts,
                    };
                    let top = flow.pages.last_mut();
                    if let Some((_, Page::Auction(auction))) = top
                        && let Some(item) = auction.item()
                    {
                        flow.open_send_for_auction(item);
                    }
                    None
                }
                Err(raw) => toast_error(&raw),
            },
        )
    }

    fn show_send(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, page: &mut SendPage) {
        let palette = frame.palette;
        let to = self.to.clone();
        let gift = page.item.gift.clone();
        let price = page.price();
        let is_auction = gift.is_auction();
        let label = if is_auction {
            tr::lng_auction_join_bid()
        } else if to.is_self {
            tr::lng_gift_send_button_self(&stars_text(price))
        } else {
            tr::lng_gift_send_button(&stars_text(price))
        };
        let mut emoji = (None, false);
        let button = Button {
            key: "send",
            label,
            enabled: true,
        };
        let clicked = frame.show(
            ui,
            &tr::lng_gift_send_title(),
            Some((&self.work, button)),
            |ui, _| {
                show_preview(ui, &to, page, palette);
                if to.facts.takes_text {
                    let limit = to.facts.text_limit;
                    emoji = text_field(ui, &mut page.text, limit, palette);
                }
                divider(ui, palette);
                let offers_upgrade = gift.stars_to_upgrade > 0
                    && !is_auction
                    && !to.is_self
                    && !to.facts.no_limited
                    && !to.facts.no_unique;
                if offers_upgrade {
                    let price = stars_text(gift.stars_to_upgrade);
                    let label = tr::lng_gift_send_unique(&price);
                    toggle_row(ui, "upgrade", &label, &mut page.upgraded, palette);
                    let about = if to.facts.is_channel {
                        tr::lng_gift_send_unique_about_channel(&to.name, "")
                    } else {
                        tr::lng_gift_send_unique_about(&to.facts.short_name, "")
                    };
                    about_text(ui, &about, palette);
                }
                anonymous_row(ui, &to, &mut page.hide_name, palette);
                if gift.limited_count > gift.limited_left && gift.limited_left > 0 {
                    left_slider(ui, gift.limited_left, gift.limited_count, palette);
                }
            },
        );
        self.has_emoji_button(emoji);
        if !clicked {
            return;
        }
        let GiftText { text, entities } = GiftText::of(&page.text, &to.facts);
        let (hide_name, number) = (page.hide_name, frame.number);
        if is_auction {
            frame.click = Some(Box::new(move |flow, _| {
                flow.open_bid(gift.id, hide_name, text, entities);
                None
            }));
            return;
        }
        let order = GiftOrder {
            gift_id: gift.id,
            recipient: to.name.clone(),
            recipient_id: Some(to.peer),
            message: text,
            entities,
            hide_name,
            include_upgrade: page.upgraded,
            price,
        };
        frame.click = Some(Box::new(move |flow, backend| {
            flow.send(number, order, &gift, backend)
        }));
    }

    /// The first bid of an auction: its state is on the page below.
    fn open_bid(
        &mut self,
        gift_id: u64,
        hide_name: bool,
        text: String,
        entities: Vec<tg_text::EntityInText>,
    ) {
        let state = self.pages.iter().rev().find_map(|(_, page)| match page {
            Page::Auction(page) if page.is_of(gift_id) => page.state(),
            _ => None,
        });
        if let Some(state) = state {
            let page = BidPage::first(state, self.to.peer, hide_name, text, entities);
            self.open(Page::Bid(Box::new(page)));
        }
    }

    pub(super) fn send(
        &mut self,
        number: u64,
        order: GiftOrder,
        gift: &tg_payments::star_gifts::StarGift,
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        let to = self.to.peer;
        let told = sent_note(gift, order.price);
        ask_payments(
            self,
            backend,
            Asks::Payment,
            "send",
            move |backend| backend.send_star_gift(&order),
            move |flow, sent| match sent {
                Ok(_) if flow.page_mut(number).is_some() => {
                    flow.close(number);
                    flow.ends(FlowEnd::Sent(to, told));
                    None
                }
                // The box was closed before the answer: the person looks at something else now.
                Ok(_) => Some(told),
                Err(raw) => toast_error(&raw),
            },
        )
    }
}

impl SendPage {
    /// What the button says: the gift, and its upgrade when it is paid for too.
    fn price(&self) -> i64 {
        let upgrade = if self.upgraded {
            self.item.gift.stars_to_upgrade
        } else {
            0
        };
        self.item.gift.stars.saturating_add(upgrade)
    }
}

/// `ShowSentToast`.
fn sent_note(gift: &tg_payments::star_gifts::StarGift, price: i64) -> String {
    let mut told = tr::lng_gift_sent_about(price);
    if gift.per_user_total > 0 {
        let remains = i64::from(gift.per_user_remains) - 1;
        let total = i64::from(gift.per_user_total);
        told = if remains > 0 {
            format!("{told} {}", tr::lng_gift_sent_remains(remains))
        } else {
            tr::lng_gift_sent_finished(total)
        };
    }
    format!("{} {}", tr::lng_gift_sent_title(), told).replace("**", "")
}

/// The recipients whose name or user name has a word that starts with every word of `query`.
pub(super) fn found<'a>(list: &'a [GiftRecipient], query: &str) -> Vec<&'a GiftRecipient> {
    let query = query.trim().trim_start_matches('@').to_lowercase();
    let wanted: Vec<&str> = query.split_whitespace().collect();
    list.iter()
        .filter(|to| {
            let name = to.name.to_lowercase();
            let username = to.username.to_lowercase();
            wanted.iter().all(|word| {
                username.starts_with(word)
                    || name.split_whitespace().any(|part| part.starts_with(word))
            })
        })
        .collect()
}

/// The button at the foot of a box.
pub(super) struct Button {
    /// The question it asks: it turns meanwhile.
    pub key: &'static str,
    /// Its text.
    pub label: String,
    /// Whether it can be pressed.
    pub enabled: bool,
}

/// One box of the flow while it is drawn.
pub(super) struct Frame<'a> {
    /// The number of the page.
    pub number: u64,
    /// The page goes away.
    pub closes: bool,
    /// What was clicked.
    pub click: Option<Click>,
    /// The colors.
    pub palette: &'a Palette,
    /// The time.
    pub now: i64,
}

impl Frame<'_> {
    /// The title with its cross, a body that scrolls, the button. Returns whether that was
    /// clicked. `body` hears how far the end of the list is.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        title: &str,
        button: Option<(&ViewWork<GiftFlow>, Button)>,
        body: impl FnOnce(&mut Ui, &mut Self),
    ) -> bool {
        let palette = self.palette;
        let full = ui.max_rect();
        let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), TITLE_HEIGHT));
        ui.painter().text(
            Pos2::new(bar.left() + ROW_PADDING, bar.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::new(16.0, family_semibold()),
            palette.window_bold_fg,
        );
        let cross = Rect::from_center_size(
            Pos2::new(bar.right() - 24.0, bar.center().y),
            Vec2::splat(32.0),
        );
        let close = ui.interact(cross, Id::unique("tg_gift_flow_close"), Sense::click());
        close.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, tr::lng_close()));
        if close.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let color = palette.window_sub_text_fg;
        for (from, to) in [((-1.0, -1.0), (1.0, 1.0)), ((-1.0, 1.0), (1.0, -1.0))] {
            let at = |(x, y): (f32, f32)| cross.center() + Vec2::new(x, y) * 5.0;
            ui.painter()
                .line_segment([at(from), at(to)], egui::Stroke::new(1.5, color));
        }
        self.closes |= close.clicked();

        let foot = if button.is_some() { BUTTON_BAR } else { 0.0 };
        let inside = Rect::from_min_max(bar.left_bottom(), full.max - Vec2::new(0.0, foot));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside));
        egui::ScrollArea::vertical()
            .id_salt(("tg_gift_flow", self.number))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                body(ui, self);
                ui.add_space(12.0);
            });
        let Some((work, button)) = button else {
            return false;
        };
        let rect = Rect::from_min_max(
            Pos2::new(full.left() + ROW_PADDING, full.bottom() - BUTTON_BAR + 10.0),
            Pos2::new(full.right() - ROW_PADDING, full.bottom() - 10.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let fill = if button.enabled {
            palette.window_bg_active
        } else {
            palette.window_bg_over
        };
        let fg = if button.enabled {
            palette.window_fg_active
        } else {
            palette.window_sub_text_fg
        };
        let height = rect.height();
        let pressed = asking_button(
            &mut child,
            work,
            button.key,
            &button.label,
            fill,
            fg,
            height,
        );
        // The button of a question stands where the one before it was: the second click of a double
        // click does not answer what nobody has read.
        let is_repeated = pressed.double_clicked() || pressed.triple_clicked();
        pressed.clicked() && !is_repeated && button.enabled
    }
}

fn day_palette() -> &'static DayPalette {
    static PALETTE: std::sync::OnceLock<DayPalette> = std::sync::OnceLock::new();
    PALETTE.get_or_init(DayPalette::new)
}

fn subtitle(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING);
        ui.label(
            RichText::new(text)
                .font(FontId::new(13.0, family_semibold()))
                .color(palette.window_active_text_fg),
        );
    });
    ui.add_space(4.0);
}

fn recipient_row(ui: &mut Ui, to: &GiftRecipient, palette: &Palette) -> bool {
    let size = Vec2::new(ui.available_width(), 52.0);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    row.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &to.name));
    if !ui.is_rect_visible(rect) {
        return false;
    }
    if row.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, palette.window_bg_over);
    }
    let photo = Rect::from_center_size(
        Pos2::new(rect.left() + ROW_PADDING + 18.0, rect.center().y),
        Vec2::splat(36.0),
    );
    if !tg_ui::userpic_images::paint_userpic_image(ui.painter(), photo, to.peer_id.0) {
        EmptyUserpic::for_peer(to.peer_id.0.unsigned_abs(), &to.name, day_palette())
            .paint_circle(ui.painter(), photo);
    }
    let status = match to.kind {
        GiftRecipientKind::Own => tr::lng_gift_self_status(),
        _ if to.username.is_empty() => String::new(),
        _ => format!("@{}", to.username),
    };
    let left = photo.right() + 12.0;
    let middle = rect.center().y;
    let name_at = if status.is_empty() {
        middle
    } else {
        middle - 9.0
    };
    let painter = ui.painter_at(rect);
    painter.text(
        Pos2::new(left, name_at),
        Align2::LEFT_CENTER,
        &to.name,
        FontId::new(14.0, family_semibold()),
        palette.window_bold_fg,
    );
    painter.text(
        Pos2::new(left, middle + 9.0),
        Align2::LEFT_CENTER,
        status,
        FontId::new(13.0, family_regular()),
        palette.window_sub_text_fg,
    );
    row.clicked()
}

/// A line in the middle.
pub(super) fn centered(ui: &mut Ui, text: &str, color: Color32, size: f32) {
    ui.add_space(6.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width() - 2.0 * ROW_PADDING);
        ui.label(
            RichText::new(text.replace("**", ""))
                .font(FontId::new(size, family_regular()))
                .color(color),
        );
    });
    ui.add_space(6.0);
}

/// `AddDivider`.
pub(super) fn divider(ui: &mut Ui, palette: &Palette) {
    let size = Vec2::new(ui.available_width(), 10.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, palette.window_bg_over);
}

/// `AddDividerText`.
pub(super) fn about_text(ui: &mut Ui, text: &str, palette: &Palette) {
    egui::Frame::NONE
        .fill(palette.window_bg_over)
        .inner_margin(egui::Margin::symmetric(ROW_PADDING as i8, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(text.trim())
                    .font(FontId::new(12.0, family_regular()))
                    .color(palette.window_sub_text_fg),
            );
        });
}

/// A row with a switch (`settingsButtonNoIcon`).
pub(super) fn toggle_row(ui: &mut Ui, id: &str, label: &str, on: &mut bool, palette: &Palette) {
    let size = Vec2::new(ui.available_width(), 44.0);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    let row = row.on_hover_cursor(CursorIcon::PointingHand);
    row.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    if row.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, palette.window_bg_over);
    }
    if row.clicked() {
        *on = !*on;
    }
    ui.painter().text(
        Pos2::new(rect.left() + ROW_PADDING, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(14.0, family_regular()),
        palette.window_fg,
    );
    let colors = Switch(palette);
    let style = ToggleStyle::default_toggle(&colors);
    let track = tg_ui::widgets::checkbox::Toggle::toggle_size(&style);
    let at = Rect::from_center_size(
        Pos2::new(rect.right() - ROW_PADDING - track.x / 2.0, rect.center().y),
        track,
    );
    let progress = ui
        .ctx()
        .animate_bool(Id::unique(("tg_gift_toggle", id.to_owned())), *on);
    let painter = ui.painter();
    tg_ui::widgets::checkbox::paint_toggle_view(painter, at, &style, f64::from(progress), 1.0);
}

/// "Hide my name", and what that means for `to`.
pub(super) fn anonymous_row(ui: &mut Ui, to: &GiftFor, on: &mut bool, palette: &Palette) {
    let label = tr::lng_gift_send_anonymous();
    toggle_row(ui, "anonymous", &label, on, palette);
    let short = &to.facts.short_name;
    let about = if to.is_self {
        tr::lng_gift_send_anonymous_self()
    } else if to.facts.is_channel {
        tr::lng_gift_send_anonymous_about_channel()
    } else if to.facts.takes_text {
        tr::lng_gift_send_anonymous_about(short, short)
    } else {
        tr::lng_gift_send_anonymous_about_paid(short, short)
    };
    about_text(ui, &about, palette);
}

/// The colors of a switch.
struct Switch<'a>(&'a Palette);

impl tg_ui::stand_in::Colors for Switch<'_> {
    fn get(&self, name: &str) -> Option<Color32> {
        Some(match name {
            "windowBg" => self.0.window_bg,
            "windowBgActive" => self.0.window_bg_active,
            _ => self.0.window_sub_text_fg,
        })
    }
}

/// The field with its emoji button and what is left of the limit (`AddStarGiftMessageField`).
/// Returns where the button is and whether it was pressed.
pub(super) fn text_field(
    ui: &mut Ui,
    text: &mut RichEditState,
    limit: usize,
    palette: &Palette,
) -> (Option<Rect>, bool) {
    let mut button = None;
    let mut pressed = false;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING);
        let width = ui.available_width() - ROW_PADDING - 36.0;
        let is_dark = palette.window_bg.r() < 128;
        let colors = RichInputPalette::from_colors(
            palette.window_fg,
            palette.window_active_text_fg,
            is_dark,
        );
        let id = Id::unique("tg_gift_text");
        let hint = tr::lng_gift_send_message();
        ui.vertical(|ui| {
            ui.set_width(width);
            let before = text.clone();
            let shown = show_rich_text_edit(ui, id, text, &hint, 14.0, width, &colors, false);
            tg_ui::widgets::input_field::focus_on_open(ui, &shown.response);
            // One line (`InputField::Mode::NoNewlines`), and no more than the server takes.
            if text.text.contains(['\n', '\r']) || text.text.chars().count() > limit {
                *text = before;
            }
        });
        let (rect, emoji) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
        let emoji = emoji.on_hover_cursor(CursorIcon::PointingHand);
        let label = tr::lng_switch_emoji();
        emoji.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &label));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "☺",
            FontId::new(20.0, family_regular()),
            palette.window_sub_text_fg,
        );
        button = Some(rect);
        pressed = emoji.clicked();
    });
    let count = text.text.chars().count();
    // `AddLengthLimitLabel` counts down near the end.
    if limit - count.min(limit) <= limit / 5 {
        ui.horizontal(|ui| {
            ui.add_space(ROW_PADDING);
            ui.label(
                RichText::new((limit - count.min(limit)).to_string())
                    .size(12.0)
                    .color(palette.window_sub_text_fg),
            );
        });
    }
    ui.add_space(8.0);
    (button, pressed)
}

/// `PreviewWrap`: the message as the recipient will see it.
fn show_preview(ui: &mut Ui, to: &GiftFor, page: &SendPage, palette: &Palette) {
    let gift = &page.item.gift;
    let own = &to.facts.own_name;
    let cost = tr::lng_gift_stars_title(page.price());
    let head = if to.is_self {
        tr::lng_action_gift_self_bought(&cost)
    } else if to.facts.is_channel {
        tr::lng_action_gift_sent_channel(own, &to.name, &cost)
    } else {
        tr::lng_action_gift_received(own, &cost)
    };
    let title = if to.is_self {
        tr::lng_action_gift_self_subtitle()
    } else {
        tr::lng_action_gift_got_subtitle(own)
    };
    let converted = gift.stars_converted;
    let about = if page.upgraded {
        tr::lng_action_gift_got_upgradable_text()
    } else if to.is_self && gift.stars_to_upgrade > 0 {
        tr::lng_action_gift_self_about_unique()
    } else if to.facts.is_channel && gift.stars_to_upgrade > 0 {
        tr::lng_action_gift_channel_about_unique()
    } else if gift.is_auction() && to.facts.is_channel {
        tr::lng_action_gift_got_gift_channel()
    } else if gift.is_auction() {
        tr::lng_action_gift_got_gift_text()
    } else if to.is_self {
        tr::lng_action_gift_self_about(converted)
    } else if to.facts.is_channel {
        tr::lng_action_gift_channel_about(converted)
    } else {
        tr::lng_action_gift_got_stars_text(converted)
    };
    let view = if page.upgraded {
        tr::lng_gift_view_unpack()
    } else {
        tr::lng_sticker_premium_view()
    };
    let preview = Preview {
        head,
        sticker: gift.sticker_document_id.0,
        title,
        about,
        view,
    };
    let text = to.facts.takes_text.then_some(&page.text);
    preview.show(ui, text, palette);
}

/// The message with a gift as it will be shown.
pub(super) struct Preview {
    /// The line over the card.
    pub head: String,
    /// Its sticker.
    pub sticker: u64,
    /// The bold line.
    pub title: String,
    /// What stands there without a text.
    pub about: String,
    /// The button.
    pub view: String,
}

impl Preview {
    pub(super) fn show(self, ui: &mut Ui, text: Option<&RichEditState>, palette: &Palette) {
        let written = text.map(RichEditState::to_text_with_entities);
        let text = written
            .filter(|text| !text.text.trim().is_empty())
            .unwrap_or_else(|| tg_text::TextWithEntities::simple(self.about.replace("**", "")));
        egui::Frame::NONE
            .fill(PREVIEW_BACK)
            .inner_margin(egui::Margin::symmetric(12, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.vertical_centered(|ui| {
                    egui::Frame::NONE
                        .fill(PREVIEW_CARD)
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(10, 3))
                        .show(ui, |ui| {
                            let head = RichText::new(self.head.replace("**", ""));
                            let font = FontId::new(13.0, family_semibold());
                            ui.label(head.font(font).color(Color32::WHITE));
                        });
                    egui::Frame::NONE
                        .fill(PREVIEW_CARD)
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(egui::Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.set_width(200.0);
                            let size = Vec2::splat(PREVIEW_STICKER);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            paint_gift_sticker(ui, &ui.painter().clone(), rect, self.sticker);
                            let title = RichText::new(self.title.replace("**", ""));
                            let font = FontId::new(14.0, family_semibold());
                            ui.label(title.font(font).color(Color32::WHITE));
                            let options = RichTextOptions::new(Color32::WHITE, 200.0);
                            let style = tg_ui::style::TextStyle::default_style();
                            let colors = Switch(palette);
                            let palette = tg_ui::style::TextPalette::default_palette(&colors);
                            let id = Id::unique("tg_gift_preview");
                            let _ = render_text_with_entities(
                                ui, id, &text, &style, &palette, &options,
                            );
                            egui::Frame::NONE
                                .fill(PREVIEW_CARD)
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(egui::Margin::symmetric(16, 5))
                                .show(ui, |ui| {
                                    let font = FontId::new(13.0, family_semibold());
                                    ui.label(
                                        RichText::new(self.view).font(font).color(Color32::WHITE),
                                    );
                                });
                        });
                });
            });
    }
}

/// `AddSoldLeftSlider`.
fn left_slider(ui: &mut Ui, left: i32, total: i32, palette: &Palette) {
    ui.add_space(12.0);
    let width = ui.available_width() - 2.0 * ROW_PADDING;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    let bar = Rect::from_center_size(rect.center(), Vec2::new(width, 28.0));
    let round = CornerRadius::same(6);
    let painter = ui.painter();
    painter.rect_filled(bar, round, palette.window_bg_over);
    let font = FontId::new(13.0, family_semibold());
    let still = tr::lng_gift_send_limited_left(i64::from(left));
    let sold = tr::lng_gift_send_limited_sold(i64::from(total - left));
    let measure = |text: &str| {
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
        galley.size().x + 24.0
    };
    let (first, last) = (measure(&still), measure(&sold));
    let space = (width - first - last).max(0.0);
    let part = left as f32 / total.max(1) as f32;
    let mut done = bar;
    done.set_right(bar.left() + first + space * part);
    painter.rect_filled(done, round, palette.window_bg_active);
    let y = bar.center().y;
    painter.text(
        Pos2::new(bar.left() + 12.0, y),
        Align2::LEFT_CENTER,
        still,
        font.clone(),
        palette.window_fg_active,
    );
    painter.text(
        Pos2::new(bar.right() - 12.0, y),
        Align2::RIGHT_CENTER,
        sold,
        font,
        palette.window_sub_text_fg,
    );
}

/// One row of a table (`TableLayout`).
pub(super) fn table_row(ui: &mut Ui, label: &str, value: &str, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING);
        let size = Vec2::new(120.0, 30.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::new(13.0, family_semibold()),
            palette.window_bold_fg,
        );
        let width = ui.available_width() - ROW_PADDING;
        ui.add_sized(
            Vec2::new(width, 30.0),
            egui::Label::new(RichText::new(value).size(13.0).color(palette.window_fg))
                .halign(egui::Align::Min)
                .truncate(),
        );
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let line = rect.shrink2(Vec2::new(ROW_PADDING, 0.0));
    ui.painter()
        .rect_filled(line, CornerRadius::ZERO, palette.divider);
}

/// A gift in the middle of a box.
pub(super) fn big_sticker(ui: &mut Ui, document: u64) {
    let size = Vec2::new(ui.available_width(), 130.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = Rect::from_center_size(rect.center(), Vec2::splat(120.0));
    paint_gift_sticker(ui, &ui.painter().clone(), at, document);
}

fn show_sold_out(ui: &mut Ui, frame: &mut Frame<'_>, item: &CatalogGiftItem) {
    let palette = frame.palette;
    let gift = &item.gift;
    frame.show(ui, &tr::lng_gift_sold_out_title(), None, |ui, _| {
        big_sticker(ui, gift.sticker_document_id.0);
        let count = i64::from(gift.limited_count);
        let text = tr::lng_gift_sold_out_text(count);
        centered(ui, &text, palette.attention_fg, 14.0);
        ui.add_space(8.0);
        for (label, date) in [
            (tr::lng_gift_link_label_first_sale(), gift.first_sale_date),
            (tr::lng_gift_link_label_last_sale(), gift.last_sale_date),
        ] {
            if date > 0 {
                table_row(ui, &label, &format_unix_date(date), palette);
            }
        }
        let value = tr::lng_gift_link_label_value();
        table_row(ui, &value, &stars_text(gift.stars), palette);
        let none = tr::lng_gift_availability_none(&format_gift_price(count));
        table_row(ui, &tr::lng_gift_availability(), &none, palette);
    });
}

fn show_inform(ui: &mut Ui, frame: &mut Frame<'_>, title: &str, text: &str) {
    let palette = frame.palette;
    frame.show(ui, title, None, |ui, _| {
        centered(ui, text, palette.window_fg, 14.0);
    });
}

/// A list that is on its way, or that failed and comes later.
pub(super) fn show_loading(ui: &mut Ui, work: &ViewWork<GiftFlow>, key: &str, palette: &Palette) {
    if let Some(pause) = work.due_in(key) {
        ui.ctx().request_repaint_after(pause);
    }
    show_turning(ui, palette);
}
