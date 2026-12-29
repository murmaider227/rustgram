//! Star Gifts UI: gift picker grid, per-peer gifts list with filters & collections,
//! unique gift actions (upgrade, transfer, wear/unwear, resale pricing, pin/hide/convert),
//! resale marketplace, live auctions, and crafting forge.
//!
//! Port origin: `boxes/star_gift_box.cpp`, `boxes/transfer_gift_box.cpp`,
//! `info/peer_gifts/*`, `boxes/star_gift_resale_box.cpp`,
//! `boxes/star_gift_auction_box.cpp`, and `boxes/star_gift_craft_box.cpp`.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Pos2, Rect, Sense, Stroke,
    TextEdit, Ui, Vec2,
};
use tg_data::CollectibleId;
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{
    COLLECTION_NAME_LIMIT, GiftCollection, PeerGiftsFilter, StarGiftLifecycleState,
};

use crate::payments::asking::{asking_button, asking_pill, paint_turning, show_turning};
use crate::payments::backend::{
    CatalogGiftItem, GiftBoxFacts, GiftOrder, PaymentsBackend, ReceivedGiftItem, StarGiftsBundle,
    ask_payments,
};
use crate::payments::credits::format_stars_count;
use crate::payments::gift_box::{GiftBoxState, show_gift_box};
use crate::payments::gift_flow::{FlowEnd, GiftFlow, GiftFor};
use crate::payments::gift_resale::UniquePage;
use crate::payments::marketplace_backend::{
    PeerGiftsPage, StarGiftsMarketplaceBackend, UniqueGiftDetailBundle,
};
use crate::payments::star_gifts_marketplace::{
    AuctionsView, CraftForgeView, ResaleMarketplaceView,
};
use crate::payments::ui_helpers::{
    PREMIUM_PURPLE, STAR_GOLD, STAR_SURFACE, SUCCESS_GREEN, format_unix_datetime,
    paint_gift_artwork, paint_star_emblem, pill_button, rgb_to_color32, section_divider,
    subsection_title, with_alpha,
};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};

/// Filter tab for the Star Gifts screen (`kPriceTabAll` / `kPriceTabMy` / Marketplace / Auctions / Craft).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StarGiftsTab {
    /// All catalog gifts.
    #[default]
    AllCatalog,
    /// Limited-supply catalog gifts only.
    Limited,
    /// Upgradable catalog gifts only.
    Upgradable,
    /// Received gifts on the peer's profile with filters & collections.
    Received,
    /// Resale marketplace listings (`boxes/star_gift_resale_box.cpp`).
    Resale,
    /// Live Star Gift auctions (`boxes/star_gift_auction_box.cpp`).
    Auctions,
    /// Star Gift crafting forge (`boxes/star_gift_craft_box.cpp`).
    Craft,
}

/// Withdrawal target mode in the TON blockchain withdrawal dialog (`boxes/transfer_gift_box.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TonWithdrawalMode {
    /// Generate a Fragment NFT withdrawal link (`payments.getStarGiftWithdrawalUrl`).
    #[default]
    FragmentUrl,
    /// Direct TON wallet withdrawal (`payments.withdrawStarGift`).
    TonWallet,
}

/// Active dialog over the Star Gifts screen.
#[derive(Debug, Clone)]
pub enum StarGiftModal {
    /// Send a catalog gift with optional message, anonymous flag, and pre-paid upgrade toggle.
    SendGift {
        /// Selected catalog gift item.
        item: CatalogGiftItem,
        /// Recipient display name.
        recipient: String,
        /// Optional gift message text (max 255 chars).
        message: String,
        /// Hide sender name on recipient's profile.
        hide_name: bool,
        /// Pre-pay collectible upgrade (if `gift.upgradable`).
        include_upgrade: bool,
    },
    /// View a received gift with attributes & Upgrade/Convert/Transfer/Wear/Resale/Pin actions.
    ReceivedDetail(ReceivedGiftItem),
    /// Transfer a unique collectible Star Gift to a chosen recipient (`boxes/transfer_gift_box.cpp`).
    TransferGift {
        /// Collectible gift being transferred.
        item: ReceivedGiftItem,
        /// Selected recipient username or display name.
        recipient: String,
        /// Known contact/peer candidates for quick selection.
        candidates: Vec<String>,
        /// Optional inline validation/RPC error.
        error: Option<String>,
    },
    /// Withdraw a unique collectible Star Gift to the TON blockchain / Fragment
    /// (`boxes/transfer_gift_box.cpp` — confirmation & 2FA SRP password flow).
    WithdrawToTon {
        /// Collectible gift being withdrawn.
        item: ReceivedGiftItem,
        /// Selected withdrawal mode (Fragment URL vs direct TON wallet).
        mode: TonWithdrawalMode,
        /// 2FA cloud password input (masked).
        password: String,
        /// Whether to keep the collectible visible on the profile after TON withdrawal.
        keep_on_profile: bool,
        /// Optional inline validation or RPC error.
        error: Option<String>,
        /// Returned Fragment / TON withdrawal URL when `get_star_gift_withdrawal_url` succeeds.
        result_url: Option<String>,
        /// Returned confirmation message when `withdraw_star_gift` succeeds.
        result_notice: Option<String>,
    },
    /// Confirm permanent deletion of a received Star Gift (`payments.deleteStarGift`).
    ConfirmDeleteGift {
        /// Saved gift to delete.
        item: ReceivedGiftItem,
        /// Optional inline error from the backend.
        error: Option<String>,
    },
    /// Inspect a unique collectible fetched by slug (`payments.getUniqueStarGift`).
    UniqueSlugDetail(UniqueGiftDetailBundle),
}

/// Interactive Star Gifts picker, collections, and marketplace view-model (`boxes/star_gift_box.cpp`).
pub struct StarGiftsView {
    /// User's available Stars balance.
    pub balance: CreditsAmount,
    /// Default recipient display name.
    pub default_recipient: String,
    /// Default recipient peer id.
    pub recipient_peer_id: i64,
    /// Whether the default recipient is the current user.
    pub recipient_is_self: bool,
    /// "Send a Gift" box state (`GiftBox`).
    pub gift_box: GiftBoxState,
    /// Catalog gifts list.
    pub catalog: Vec<CatalogGiftItem>,
    /// Received gifts list (filtered by `peer_filter` when loaded from marketplace backend).
    pub received: Vec<ReceivedGiftItem>,
    /// Active filter tab.
    pub active_tab: StarGiftsTab,
    /// Active modal box (Send Gift, Received Gift Detail, or Unique Slug Detail).
    pub modal: Option<StarGiftModal>,
    /// Per-peer saved gifts filter & sorting (`Info::PeerGifts::Filter`).
    pub peer_filter: PeerGiftsFilter,
    /// Loaded Star Gift collections for the current peer.
    pub collections: Vec<GiftCollection>,
    /// Currently worn unique collectible ID, if any.
    pub worn_collectible_id: Option<CollectibleId>,
    /// New collection title input (`<= 12` chars).
    pub new_collection_title: String,
    /// Slug lookup input (`payments.getUniqueStarGift`).
    pub slug_lookup_input: String,
    /// Transfer target username/name input for `payments.transferStarGift`.
    pub transfer_recipient_input: String,
    /// Resale price input (Stars) for `payments.updateStarGiftPrice`.
    pub resale_price_input: String,
    /// Whether to keep original inscription details when upgrading.
    pub upgrade_keep_details: bool,
    /// Whether per-peer gifts & collections have been synced with the marketplace backend.
    pub peer_gifts_loaded: bool,
    /// Whether notifications for new Star Gifts on this peer/channel are enabled
    /// (`payments.toggleChatStarGiftNotifications`).
    pub chat_notifications_enabled: bool,
    /// Resale marketplace sub-view.
    pub resale_view: ResaleMarketplaceView,
    /// Auctions sub-view.
    pub auctions_view: AuctionsView,
    /// Crafting forge sub-view.
    pub craft_view: CraftForgeView,
    /// Why the gift link that was opened leads nowhere.
    pub(super) failed_link: Option<String>,
    /// The boxes over the gifts.
    pub flow: GiftFlow,
    has_catalog: bool,
    /// What the server was asked for.
    work: ViewWork<Self>,
    /// Counts the boxes that were opened and closed: an answer belongs to the one that asked.
    box_number: u64,
    /// Something was changed: the gifts are read again.
    is_stale: bool,
    /// The gift, and the number of its box, that shows what the next list says.
    detail_due: Option<(u64, u64)>,
}

/// What a click asks for. It runs when the box was drawn and keeps what was typed.
type Click = Box<dyn FnOnce(&mut StarGiftsView, &mut dyn PaymentsBackend) -> Option<String>>;

/// The gifts of a profile and whether new ones are told.
type GiftsPage = Result<(PeerGiftsPage, bool), String>;

fn gift_for(peer: i64, name: &str, is_self: bool, facts: GiftBoxFacts) -> GiftFor {
    GiftFor {
        peer: PeerId(peer),
        name: name.to_owned(),
        is_self,
        facts,
    }
}

const NO_GIFTS: &str = "Star Gifts are not available here.";

fn load_gifts(mp: &dyn StarGiftsMarketplaceBackend, filter: &PeerGiftsFilter) -> GiftsPage {
    let page = mp.load_peer_gifts("", filter, "")?;
    Ok((page, mp.chat_star_gift_notifications_enabled("")))
}

fn toast_error(raw: &str) -> Option<String> {
    Some(user_error::toast_error("star gifts", raw))
}

impl HasWork for StarGiftsView {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }

    fn settle(&mut self) -> Vec<String> {
        let ends = self.work.take_ends();
        let mut notes: Vec<String> = ends.into_iter().filter_map(|end| end(self)).collect();
        notes.extend(self.flow.settle());
        notes.extend(self.resale_view.settle());
        notes.extend(self.auctions_view.settle());
        notes.extend(self.craft_view.settle());
        notes
    }
}

impl StarGiftsView {
    /// Creates a [`StarGiftsView`] from a [`StarGiftsBundle`].
    #[must_use]
    pub fn new(bundle: StarGiftsBundle) -> Self {
        let default_recipient = bundle.default_recipient.clone();
        Self {
            balance: bundle.balance,
            default_recipient: bundle.default_recipient,
            recipient_peer_id: bundle.recipient_peer_id,
            recipient_is_self: bundle.recipient_is_self,
            gift_box: GiftBoxState::default(),
            catalog: bundle.catalog,
            received: bundle.received,
            active_tab: StarGiftsTab::AllCatalog,
            modal: None,
            peer_filter: PeerGiftsFilter::default(),
            collections: Vec::new(),
            worn_collectible_id: None,
            new_collection_title: String::new(),
            slug_lookup_input: String::new(),
            transfer_recipient_input: String::new(),
            resale_price_input: "350".to_owned(),
            upgrade_keep_details: true,
            peer_gifts_loaded: false,
            chat_notifications_enabled: false,
            resale_view: ResaleMarketplaceView::default(),
            auctions_view: AuctionsView::default(),
            craft_view: CraftForgeView::default(),
            failed_link: None,
            flow: GiftFlow::for_recipient(gift_for(
                bundle.recipient_peer_id,
                &default_recipient,
                bundle.recipient_is_self,
                bundle.facts,
            )),
            has_catalog: true,
            work: ViewWork::default(),
            box_number: 0,
            is_stale: false,
            detail_due: None,
        }
    }

    /// Whether the server has answered everything the screen asked for.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.work.is_idle()
            && self.flow.is_settled()
            && self.resale_view.is_settled()
            && self.auctions_view.is_settled()
            && self.craft_view.is_settled()
    }

    /// The view of a gift link before the catalog is here.
    pub(super) fn without_catalog(mut self) -> Self {
        self.has_catalog = false;
        self
    }

    /// Whether the catalog was loaded.
    pub(super) const fn has_catalog(&self) -> bool {
        self.has_catalog
    }

    /// Takes the catalog over; the box that is open stays.
    pub(super) fn show_catalog(&mut self, bundle: StarGiftsBundle) {
        self.balance = bundle.balance;
        self.flow.to = gift_for(
            bundle.recipient_peer_id,
            &bundle.default_recipient,
            bundle.recipient_is_self,
            bundle.facts,
        );
        self.default_recipient = bundle.default_recipient;
        self.recipient_peer_id = bundle.recipient_peer_id;
        self.recipient_is_self = bundle.recipient_is_self;
        self.catalog = bundle.catalog;
        if !self.peer_gifts_loaded {
            self.received = bundle.received;
        }
        self.has_catalog = true;
    }

    /// Closes the box over the page; `false` when there is none.
    pub(super) fn go_back(&mut self) -> bool {
        // The last box of a link has nothing below it: the panel closes.
        if self.modal.is_none() && (self.has_catalog || !self.flow.is_last()) && self.flow.go_back()
        {
            return true;
        }
        let open = self.modal.is_some();
        if open {
            self.show_box(None);
        }
        open
    }

    fn show_box(&mut self, modal: Option<StarGiftModal>) {
        self.box_number += 1;
        self.modal = modal;
    }

    fn show_page(&mut self, (page, notifications): (PeerGiftsPage, bool)) {
        self.received = page.items;
        self.collections = page.collections;
        self.worn_collectible_id = page.worn_collectible_id;
        self.chat_notifications_enabled = notifications;
        self.peer_gifts_loaded = true;
    }

    /// Asks for the gifts as the filter says. The last question counts.
    fn load_page(&mut self, backend: &mut dyn PaymentsBackend) -> Option<String> {
        let filter = self.peer_filter;
        ask_payments(
            self,
            backend,
            Asks::List,
            "gifts",
            move |backend| {
                let mp = backend.as_marketplace_backend();
                mp.map_or_else(|| Err(NO_GIFTS.to_owned()), |mp| load_gifts(mp, &filter))
            },
            |view, page: GiftsPage| {
                let error = page.as_ref().err().cloned();
                view.work.loaded("gifts", error.as_deref());
                match page {
                    Ok(page) => {
                        view.show_page(page);
                        if let Some((gift_id, number)) = view.detail_due.take() {
                            view.refresh_detail(gift_id, view.box_number == number);
                        }
                        None
                    }
                    // The first page is asked for by itself, and again after a pause.
                    Err(raw) if view.peer_gifts_loaded => toast_error(&raw),
                    Err(_) => None,
                }
            },
        )
    }

    /// Reads the gifts when that is due: at first, after a pause, and after a change.
    fn load_if_due(&mut self, ui: &Ui, backend: &mut dyn PaymentsBackend) -> Option<String> {
        if let Some(pause) = self.work.due_in("gifts") {
            ui.ctx().request_repaint_after(pause);
        }
        let first = !self.peer_gifts_loaded && self.work.may_load("gifts");
        if first || std::mem::take(&mut self.is_stale) {
            return self.load_page(backend);
        }
        None
    }

    /// Changes something with `act` and reads the gifts again; `done` gets the view when the
    /// server agreed, and whether the box that asked is still open.
    fn change(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        key: &str,
        act: impl FnOnce(&mut dyn StarGiftsMarketplaceBackend) -> Result<String, String>
        + Send
        + 'static,
        done: impl FnOnce(&mut Self, bool, &str) + Send + 'static,
    ) -> Option<String> {
        let number = self.box_number;
        ask_payments(
            self,
            backend,
            Asks::Change,
            key,
            move |backend| {
                let mp = backend.as_marketplace_backend();
                mp.map_or_else(|| Err(NO_GIFTS.to_owned()), act)
            },
            move |view, told| {
                let is_open = view.box_number == number;
                // Also after an error: without an answer it may have been done.
                view.is_stale = true;
                match told {
                    Ok(told) => {
                        done(view, is_open, &told);
                        Some(told)
                    }
                    Err(raw) if is_open && view.set_box_error(&raw) => None,
                    Err(raw) => toast_error(&raw),
                }
            },
        )
    }

    /// Shows `raw` in the open box; `false` when the box has no place for it.
    fn set_box_error(&mut self, raw: &str) -> bool {
        match &mut self.modal {
            Some(
                StarGiftModal::TransferGift { error, .. }
                | StarGiftModal::WithdrawToTon { error, .. }
                | StarGiftModal::ConfirmDeleteGift { error, .. },
            ) => {
                *error = Some(user_error::box_error("star gifts", raw));
                true
            }
            _ => false,
        }
    }

    /// The box of the gift shows what the list has now.
    fn refresh_detail(&mut self, gift_id: u64, is_open: bool) {
        let gift = self.received.iter().find(|g| g.saved.copy_key() == gift_id);
        if is_open && let Some(gift) = gift.cloned() {
            self.modal = Some(StarGiftModal::ReceivedDetail(gift));
        }
    }

    fn send_gift(&mut self, backend: &mut dyn PaymentsBackend, order: GiftOrder) -> Option<String> {
        if order.recipient_id.is_none() && order.recipient.trim().is_empty() {
            return Some("Write who gets the gift.".to_owned());
        }
        let number = self.box_number;
        ask_payments(
            self,
            backend,
            Asks::Payment,
            "send",
            move |backend| backend.send_star_gift(&order),
            move |view, sent| match sent {
                Ok(told) => {
                    if view.box_number == number {
                        view.show_box(None);
                    }
                    Some(told)
                }
                Err(raw) => toast_error(&raw),
            },
        )
    }

    /// Returns catalog gifts matching the active catalog filter tab.
    #[must_use]
    pub fn filtered_catalog(&self) -> Vec<&CatalogGiftItem> {
        self.catalog
            .iter()
            .filter(|item| match self.active_tab {
                StarGiftsTab::AllCatalog => true,
                StarGiftsTab::Limited => item.gift.limited_count > 0,
                StarGiftsTab::Upgradable => item.gift.upgradable,
                StarGiftsTab::Received
                | StarGiftsTab::Resale
                | StarGiftsTab::Auctions
                | StarGiftsTab::Craft => false,
            })
            .collect()
    }

    /// Reloads the peer's filtered saved gifts and collections from `mp`.
    pub fn reload_peer_gifts(
        &mut self,
        mp: &dyn StarGiftsMarketplaceBackend,
    ) -> Result<(), String> {
        let page = load_gifts(mp, &self.peer_filter)?;
        self.show_page(page);
        Ok(())
    }

    /// Opens the Send Gift modal for `item`.
    pub fn open_send_gift(&mut self, item: CatalogGiftItem) {
        let recipient = self.default_recipient.clone();
        self.show_box(Some(StarGiftModal::SendGift {
            item,
            recipient,
            message: String::new(),
            hide_name: false,
            include_upgrade: false,
        }));
    }

    /// Opens the Received Gift detail box for `item`.
    pub fn open_received_detail(&mut self, item: ReceivedGiftItem) {
        if let Some(ref u) = item.saved.info.unique
            && u.stars_for_resale > 0
        {
            self.resale_price_input = u.stars_for_resale.to_string();
        } else {
            self.resale_price_input.clear();
        }
        self.transfer_recipient_input.clear();
        self.show_box(Some(StarGiftModal::ReceivedDetail(item)));
    }

    /// Opens the Transfer Gift recipient picker modal (`boxes/transfer_gift_box.cpp`).
    pub fn open_transfer_gift(&mut self, item: ReceivedGiftItem, candidates: Vec<String>) {
        self.show_box(Some(StarGiftModal::TransferGift {
            item,
            recipient: String::new(),
            candidates,
            error: None,
        }));
    }

    /// Opens the TON blockchain / Fragment withdrawal confirmation modal
    /// (`boxes/transfer_gift_box.cpp`).
    pub fn open_withdraw_to_ton(&mut self, item: ReceivedGiftItem) {
        self.show_box(Some(StarGiftModal::WithdrawToTon {
            item,
            mode: TonWithdrawalMode::FragmentUrl,
            password: String::new(),
            keep_on_profile: true,
            error: None,
            result_url: None,
            result_notice: None,
        }));
    }

    /// Opens the permanent gift deletion confirmation modal (`payments.deleteStarGift`).
    pub fn open_delete_gift_confirm(&mut self, item: ReceivedGiftItem) {
        self.show_box(Some(StarGiftModal::ConfirmDeleteGift { item, error: None }));
    }

    /// Computes total Stars cost for sending `item` with optional pre-paid upgrade.
    #[must_use]
    pub const fn compute_send_cost(item: &CatalogGiftItem, include_upgrade: bool) -> i64 {
        if include_upgrade && item.gift.upgradable {
            item.gift.stars.saturating_add(item.gift.stars_to_upgrade)
        } else {
            item.gift.stars
        }
    }

    /// Renders the Star Gifts screen (header, filter/marketplace tabs, active body, and modals).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn PaymentsBackend,
        palette: &Palette,
    ) -> Option<String> {
        let mut toast = self.settle().pop();
        toast = self.load_if_due(ui, backend).or(toast);

        Frame::NONE
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Star Gifts & Marketplace")
                                .size(16.5)
                                .strong()
                                .color(palette.window_bold_fg),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "Recipient: {}  •  Balance: {} Stars{}",
                                self.default_recipient,
                                format_stars_count(self.balance.whole()),
                                self.worn_collectible_id
                                    .map(|id| format!("  •  Wearing #{}", id.raw()))
                                    .unwrap_or_default()
                            ))
                            .size(12.0)
                            .color(palette.window_sub_text_fg),
                        );
                    });
                });

                ui.add_space(10.0);

                // Category & marketplace tabs
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    let tabs = [
                        (StarGiftsTab::AllCatalog, "All Gifts"),
                        (StarGiftsTab::Limited, "Limited"),
                        (StarGiftsTab::Upgradable, "Upgradable"),
                        (StarGiftsTab::Received, "My Gifts & Collections"),
                        (StarGiftsTab::Resale, "Resale"),
                        (StarGiftsTab::Auctions, "Auctions"),
                        (StarGiftsTab::Craft, "Craft"),
                    ];
                    for (tab, label) in tabs {
                        let active = self.active_tab == tab;
                        let bg = if active {
                            palette.window_bg_active
                        } else {
                            palette.window_bg_over
                        };
                        let fg = if active {
                            palette.window_fg_active
                        } else {
                            palette.window_fg
                        };
                        if pill_button(ui, label, bg, fg, None).clicked() {
                            self.active_tab = tab;
                            self.show_box(None);
                        }
                    }
                });
            });

        // Show active Send Gift or Received/Unique Gift detail box above the content.
        if let Some(modal_toast) = self.show_modal_if_any(ui, backend, palette) {
            toast = Some(modal_toast);
        }

        match self.active_tab {
            StarGiftsTab::Received => {
                if let Some(msg) = self.show_peer_gifts_controls(ui, backend, palette) {
                    toast = Some(msg);
                }
                self.show_received_grid(ui, palette);
            }
            StarGiftsTab::Resale => {
                if let Some(mp) = backend.as_marketplace_backend()
                    && let Some(msg) = self.resale_view.show(ui, mp, palette)
                {
                    toast = Some(msg);
                }
            }
            StarGiftsTab::Auctions => {
                if let Some(mp) = backend.as_marketplace_backend()
                    && let Some(msg) = self.auctions_view.show(ui, mp, palette)
                {
                    toast = Some(msg);
                }
            }
            StarGiftsTab::Craft => {
                if let Some(mp) = backend.as_marketplace_backend()
                    && let Some(msg) = self.craft_view.show(ui, mp, palette)
                {
                    toast = Some(msg);
                }
            }
            StarGiftsTab::AllCatalog | StarGiftsTab::Limited | StarGiftsTab::Upgradable => {
                self.show_catalog_grid(ui, palette);
                section_divider(ui, palette);
                Frame::NONE
                    .inner_margin(Margin::symmetric(18, 4))
                    .show(ui, |ui| {
                        subsection_title(
                            ui,
                            "Recently Received Gifts (Click to Inspect Actions)",
                            palette,
                        );
                    });
                self.show_received_grid(ui, palette);
            }
        }

        toast
    }

    /// Renders tdesktop's "Send a Gift" box (`GiftBox`) filling `ui`; a clicked gift opens the
    /// send box over it. Returns a toast and whether "Back" was pressed.
    pub fn show_gift_box(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn PaymentsBackend,
        palette: &Palette,
        now_unix: i64,
    ) -> (Option<String>, bool) {
        // A gift of a link is the first of the boxes over the gifts.
        if let Some(StarGiftModal::UniqueSlugDetail(detail)) = &self.modal {
            let page = UniquePage::of_link(detail.clone());
            self.modal = None;
            self.flow.open_unique(page);
        }
        if self.flow.is_open() {
            let note = self.flow.show(ui, backend, palette, now_unix);
            let is_over = !self.flow.is_open() && !self.has_catalog;
            return (note, is_over);
        }
        if self.modal.is_some() {
            let rect = ui.max_rect();
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, palette.window_bg);
            let mut toast = None;
            egui::ScrollArea::vertical()
                .id_salt("tg_gift_box_modal_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    toast = self.show_modal_if_any(ui, backend, palette);
                });
            return (toast, false);
        }
        if !self.has_catalog || self.is_opening_slug() {
            let top = ui.max_rect().top() + 120.0;
            let center = Pos2::new(ui.max_rect().center().x, top);
            let layer = ui.layer_id();
            let above = ui.ctx().layer_painter(layer);
            ui.scope(|ui| {
                ui.set_clip_rect(above.clip_rect());
                paint_turning(ui, center, palette.window_active_text_fg);
            });
        }
        let outcome = show_gift_box(
            ui,
            &mut self.gift_box,
            &self.catalog,
            &self.flow.to,
            now_unix,
            palette,
        );
        let mut note = None;
        if let Some(entry) = outcome.clicked
            && let Some(item) = self.catalog.get(entry.catalog_index).cloned()
        {
            note = self.flow.open_gift(item, entry.resale, now_unix, backend);
        }
        if let Some(at) = outcome.clicked_mine {
            note = self.flow.open_own_gift(at, now_unix);
        }
        if let Some(at) = outcome.clicked_premium
            && let Some(gift) = self.flow.to.facts.premium.get(at).cloned()
        {
            self.flow.open_premium(gift);
        }
        if outcome.wants_features {
            self.flow.ends(FlowEnd::Premium);
        }
        (note, outcome.back)
    }

    fn show_peer_gifts_controls(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn PaymentsBackend,
        palette: &Palette,
    ) -> Option<String> {
        let mut toast = None;
        let mut changed = false;
        let mut click: Option<Click> = None;

        Frame::NONE
            .inner_margin(Margin::symmetric(18, 4))
            .show(ui, |ui| {
                // Collections strip (`info_peer_gifts_widget.cpp`)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    let all_active = self.peer_filter.collection_id.is_none();
                    if pill_button(
                        ui,
                        "All Collections",
                        if all_active {
                            PREMIUM_PURPLE
                        } else {
                            palette.window_bg_over
                        },
                        if all_active {
                            Color32::WHITE
                        } else {
                            palette.window_fg
                        },
                        None,
                    )
                    .clicked()
                        && !all_active
                    {
                        self.peer_filter.collection_id = None;
                        changed = true;
                    }
                    for col in self.collections.clone() {
                        let active = self.peer_filter.collection_id == Some(col.id);
                        let lbl = format!("{} ({})", col.title, col.count);
                        if pill_button(
                            ui,
                            &lbl,
                            if active {
                                PREMIUM_PURPLE
                            } else {
                                palette.window_bg_over
                            },
                            if active {
                                Color32::WHITE
                            } else {
                                palette.window_fg
                            },
                            None,
                        )
                        .clicked()
                        {
                            self.peer_filter.collection_id = Some(col.id);
                            changed = true;
                        }
                    }
                });

                ui.add_space(6.0);

                // Create / Delete collection bar
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.new_collection_title)
                            .desired_width(130.0)
                            .hint_text(format!("New folder (≤{COLLECTION_NAME_LIMIT})")),
                    );
                    if asking_pill(
                        ui,
                        &self.work,
                        "create",
                        "+ Create Collection",
                        (palette.window_bg_over, palette.window_active_text_fg),
                        Some(palette.divider),
                    )
                    .clicked()
                    {
                        let title = self.new_collection_title.clone();
                        click = Some(Box::new(move |view, backend| {
                            let asked = title.clone();
                            view.change(
                                backend,
                                "create",
                                move |mp| {
                                    let made = mp.create_star_gift_collection("", &title, &[])?;
                                    Ok(format!("Created collection \"{}\".", made.title))
                                },
                                move |view, _, _| {
                                    if view.new_collection_title == asked {
                                        view.new_collection_title.clear();
                                    }
                                },
                            )
                        }));
                    }
                    if let Some(cid) = self.peer_filter.collection_id
                        && asking_pill(
                            ui,
                            &self.work,
                            "delete collection",
                            "Delete Selected",
                            (with_alpha(palette.attention_fg, 0.14), palette.attention_fg),
                            None,
                        )
                        .clicked()
                    {
                        click = Some(Box::new(move |view, backend| {
                            view.delete_collection(backend, cid)
                        }));
                    }
                });

                ui.add_space(6.0);

                // PeerGiftsFilter checkboxes & sort (`Info::PeerGifts::Filter`)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                    if ui
                        .checkbox(&mut self.peer_filter.sort_by_value, "Sort by Value")
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .checkbox(&mut self.peer_filter.skip_unlimited, "Hide Unlimited")
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .checkbox(&mut self.peer_filter.skip_unique, "Hide Unique")
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .checkbox(&mut self.peer_filter.skip_unsaved, "Hide Unsaved")
                        .changed()
                    {
                        changed = true;
                    }
                    let notify_label = tg_lang::tr::lng_peer_gifts_notify();
                    let mut enabled = self.chat_notifications_enabled;
                    if ui.checkbox(&mut enabled, notify_label).changed() {
                        click = Some(Box::new(move |view, backend| {
                            view.switch_notifications(backend, enabled)
                        }));
                    }
                });

                ui.add_space(6.0);

                // Slug lookup (`payments.getUniqueStarGift`)
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.slug_lookup_input)
                            .desired_width(180.0)
                            .hint_text("Lookup slug (e.g. CrystalPrism-42)"),
                    );
                    if asking_pill(
                        ui,
                        &self.work,
                        "slug",
                        "Inspect Slug",
                        (palette.window_bg_over, palette.window_fg),
                        Some(palette.divider),
                    )
                    .clicked()
                    {
                        let slug = self.slug_lookup_input.clone();
                        click = Some(Box::new(move |view, backend| {
                            view.open_slug(backend, slug, |_, raw| toast_error(raw))
                        }));
                    }
                });
            });

        if let Some(click) = click {
            toast = click(self, backend);
        }
        if (changed || std::mem::take(&mut self.is_stale))
            && let Some(note) = self.load_page(backend)
        {
            toast = Some(note);
        }

        toast
    }

    fn delete_collection(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        collection: i32,
    ) -> Option<String> {
        self.change(
            backend,
            "delete collection",
            move |mp| mp.delete_star_gift_collection("", collection),
            move |view, _, _| {
                if view.peer_filter.collection_id == Some(collection) {
                    view.peer_filter.collection_id = None;
                }
            },
        )
    }

    /// The switch shows its new state at once and goes back when the server refuses.
    fn switch_notifications(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        enabled: bool,
    ) -> Option<String> {
        if self.work.is_busy() {
            return None;
        }
        self.chat_notifications_enabled = enabled;
        ask_payments(
            self,
            backend,
            Asks::Change,
            "notify",
            move |backend| {
                let mp = backend.as_marketplace_backend();
                mp.map_or_else(
                    || Err(NO_GIFTS.to_owned()),
                    |mp| mp.toggle_chat_star_gift_notifications("", enabled),
                )
            },
            move |view, answer| match answer {
                Ok(enabled) => {
                    view.chat_notifications_enabled = enabled;
                    Some(if enabled {
                        tg_lang::tr::lng_peer_gifts_notify_enabled().to_owned()
                    } else {
                        "Gift notifications disabled.".to_owned()
                    })
                }
                Err(raw) => {
                    view.chat_notifications_enabled = !enabled;
                    Some(user_error::box_error("star gifts", &raw))
                }
            },
        )
    }

    /// Looks a unique gift up and opens its box. The last question counts; `failed` tells why
    /// there is none.
    pub(super) fn open_slug(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        slug: String,
        failed: impl FnOnce(&mut Self, &str) -> Option<String> + Send + 'static,
    ) -> Option<String> {
        let number = self.box_number;
        ask_payments(
            self,
            backend,
            Asks::List,
            "slug",
            move |backend| {
                let mp = backend.as_marketplace_backend();
                mp.map_or_else(
                    || Err(NO_GIFTS.to_owned()),
                    |mp| mp.get_unique_star_gift(&slug),
                )
            },
            move |view, answer| match answer {
                Ok(detail) => {
                    // Not over a box that was opened meanwhile.
                    if view.box_number == number {
                        view.show_box(Some(StarGiftModal::UniqueSlugDetail(detail)));
                    }
                    None
                }
                Err(raw) => failed(view, &raw),
            },
        )
    }

    /// Whether a gift link is still being looked up.
    #[must_use]
    pub fn is_opening_slug(&self) -> bool {
        self.work.is_running("slug")
    }

    fn show_catalog_grid(&mut self, ui: &mut Ui, palette: &Palette) {
        let items: Vec<CatalogGiftItem> = self.filtered_catalog().into_iter().cloned().collect();
        Frame::NONE
            .inner_margin(Margin::symmetric(18, 4))
            .show(ui, |ui| {
                let cols = 3usize;
                let gap = 10.0;
                let avail = ui.available_width().max(300.0);
                let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                let card_h = 152.0;

                for chunk in items.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for item in chunk {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                            if resp.hovered() && !item.gift.sold_out {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }

                            let accent = item
                                .gift
                                .background
                                .map(|b| rgb_to_color32(b.center))
                                .unwrap_or(palette.window_bg_active);
                            let edge = item
                                .gift
                                .background
                                .map(|b| rgb_to_color32(b.edge))
                                .unwrap_or(palette.window_bg_active);

                            let card_bg = if resp.hovered() {
                                palette.window_bg_over
                            } else {
                                palette.window_bg
                            };
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(12), card_bg);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(12),
                                Stroke::new(1.0, palette.divider),
                                egui::StrokeKind::Inside,
                            );

                            let art_rect = Rect::from_min_size(
                                Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
                                Vec2::new(card_w - 16.0, 82.0),
                            );
                            ui.painter()
                                .rect_filled(art_rect, CornerRadius::same(10), edge);
                            ui.painter().circle_filled(
                                art_rect.center(),
                                34.0,
                                with_alpha(accent, 0.85),
                            );
                            paint_gift_artwork(ui.painter(), art_rect, &item.artwork_kind, edge);

                            if item.gift.sold_out {
                                paint_ribbon(
                                    ui.painter(),
                                    art_rect,
                                    "SOLD OUT",
                                    palette.attention_fg,
                                );
                            } else if item.gift.is_auction() {
                                paint_ribbon(ui.painter(), art_rect, "AUCTION", PREMIUM_PURPLE);
                            } else if item.gift.limited_count > 0 {
                                paint_ribbon(
                                    ui.painter(),
                                    art_rect,
                                    &format!("{} left", item.gift.limited_left),
                                    Color32::from_rgb(0x1D, 0x26, 0x33),
                                );
                            } else if item.gift.upgradable {
                                paint_ribbon(ui.painter(), art_rect, "UPGRADABLE", PREMIUM_PURPLE);
                            }

                            ui.painter().text(
                                Pos2::new(rect.center().x, art_rect.bottom() + 14.0),
                                Align2::CENTER_CENTER,
                                &item.title,
                                FontId::proportional(12.5),
                                palette.window_bold_fg,
                            );

                            let pill_rect = Rect::from_center_size(
                                Pos2::new(rect.center().x, rect.bottom() - 18.0),
                                Vec2::new(82.0, 22.0),
                            );
                            ui.painter().rect_filled(
                                pill_rect,
                                CornerRadius::same(11),
                                STAR_SURFACE,
                            );
                            paint_star_emblem(
                                ui.painter(),
                                Pos2::new(pill_rect.center().x - 16.0, pill_rect.center().y),
                                6.5,
                                STAR_GOLD,
                            );
                            ui.painter().text(
                                Pos2::new(pill_rect.center().x - 4.0, pill_rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{}", item.gift.stars),
                                FontId::proportional(12.0),
                                STAR_GOLD,
                            );

                            if resp.clicked() && !item.gift.sold_out {
                                self.open_send_gift(item.clone());
                            }
                        }
                    });
                    ui.add_space(gap);
                }
            });
    }

    fn show_received_grid(&mut self, ui: &mut Ui, palette: &Palette) {
        if self.work.is_running("gifts") {
            show_turning(ui, palette);
        }
        let items = self.received.clone();
        Frame::NONE
            .inner_margin(Margin::symmetric(18, 6))
            .show(ui, |ui| {
                for item in items {
                    let width = ui.available_width().max(220.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(width, 66.0), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(10),
                        if resp.hovered() {
                            palette.window_bg_over
                        } else {
                            palette.window_bg
                        },
                    );
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(10),
                        Stroke::new(1.0, palette.divider),
                        egui::StrokeKind::Inside,
                    );

                    let art_bg = if let Some(ref u) = item.saved.info.unique {
                        rgb_to_color32(u.backdrop.center_color)
                    } else if let Some(bg) = item.saved.info.background {
                        rgb_to_color32(bg.center)
                    } else {
                        palette.window_bg_active
                    };
                    let art_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
                        Vec2::splat(50.0),
                    );
                    ui.painter()
                        .rect_filled(art_rect, CornerRadius::same(8), art_bg);
                    paint_gift_artwork(ui.painter(), art_rect, &item.artwork_kind, art_bg);

                    let worn = item
                        .saved
                        .info
                        .unique
                        .as_ref()
                        .is_some_and(|u| self.worn_collectible_id == Some(u.id));
                    let state_label = lifecycle_badge(item.saved.lifecycle_state());
                    let suffix = if worn { "  •  WEARING" } else { "" };
                    ui.painter().text(
                        Pos2::new(art_rect.right() + 12.0, rect.top() + 21.0),
                        Align2::LEFT_CENTER,
                        format!("{}  •  {}{suffix}", item.title, state_label),
                        FontId::proportional(13.5),
                        palette.window_bold_fg,
                    );
                    ui.painter().text(
                        Pos2::new(art_rect.right() + 12.0, rect.top() + 43.0),
                        Align2::LEFT_CENTER,
                        format!("From {}  •  \"{}\"", item.sender_name, item.saved.message),
                        FontId::proportional(11.5),
                        palette.window_sub_text_fg,
                    );
                    ui.painter().text(
                        Pos2::new(rect.right() - 12.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        if item.saved.pinned {
                            "Pinned  >"
                        } else if item.saved.hidden {
                            "Hidden  >"
                        } else {
                            "Inspect  >"
                        },
                        FontId::proportional(12.0),
                        palette.window_active_text_fg,
                    );

                    if resp.clicked() {
                        self.open_received_detail(item);
                    }
                    ui.add_space(6.0);
                }
            });
    }

    fn show_modal_if_any(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn PaymentsBackend,
        palette: &Palette,
    ) -> Option<String> {
        let modal = self.modal.clone()?;
        let mut toast = None;
        let mut close = false;
        let mut click: Option<Click> = None;

        Frame::NONE
            .inner_margin(Margin::symmetric(18, 6))
            .show(ui, |ui| {
                Frame::NONE
                    .fill(palette.window_bg)
                    .stroke(Stroke::new(1.5, palette.window_bg_active))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| match modal {
                        StarGiftModal::SendGift {
                            item,
                            mut recipient,
                            mut message,
                            mut hide_name,
                            mut include_upgrade,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(tg_lang::tr::lng_gift_send_title())
                                        .size(15.0)
                                        .strong()
                                        .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Cancel",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("To:")
                                        .size(12.0)
                                        .color(palette.window_sub_text_fg),
                                );
                                ui.add(TextEdit::singleline(&mut recipient).desired_width(200.0));
                            });
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "Gift Message ({}/255)",
                                    message.chars().count()
                                ))
                                .size(11.5)
                                .color(palette.window_sub_text_fg),
                            );
                            ui.add(
                                TextEdit::multiline(&mut message)
                                    .desired_rows(2)
                                    .desired_width(ui.available_width())
                                    .hint_text("Write an optional greeting..."),
                            );
                            if message.chars().count() > 255 {
                                message = message.chars().take(255).collect();
                            }
                            ui.add_space(6.0);
                            ui.checkbox(&mut hide_name, "Hide my name (send anonymously)");
                            if item.gift.upgradable {
                                ui.checkbox(
                                    &mut include_upgrade,
                                    format!(
                                        "Make it unique — pre-pay collectible upgrade (+{} Stars)",
                                        item.gift.stars_to_upgrade
                                    ),
                                );
                            }
                            ui.add_space(8.0);
                            let total_cost = Self::compute_send_cost(&item, include_upgrade);
                            if asking_button(
                                ui,
                                &self.work,
                                "send",
                                &format!("Send Gift for {total_cost} Stars"),
                                palette.window_bg_active,
                                palette.window_fg_active,
                                38.0,
                            )
                            .clicked()
                            {
                                let is_default = recipient.trim() == self.default_recipient.trim()
                                    && self.recipient_peer_id != 0;
                                let order = GiftOrder {
                                    gift_id: item.gift.id,
                                    recipient: recipient.clone(),
                                    recipient_id: is_default
                                        .then_some(PeerId(self.recipient_peer_id)),
                                    message: message.clone(),
                                    entities: Vec::new(),
                                    hide_name,
                                    include_upgrade,
                                    price: total_cost,
                                };
                                click = Some(Box::new(move |view, backend| {
                                    view.send_gift(backend, order)
                                }));
                            }

                            if !close {
                                self.modal = Some(StarGiftModal::SendGift {
                                    item,
                                    recipient,
                                    message,
                                    hide_name,
                                    include_upgrade,
                                });
                            }
                        }
                        StarGiftModal::ReceivedDetail(item) => {
                            let state = item.saved.lifecycle_state();
                            let gift_id = item.saved.copy_key();
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(&item.title)
                                        .size(15.5)
                                        .strong()
                                        .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Close",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "From {}  •  {}  •  Status: {}",
                                    item.sender_name,
                                    format_unix_datetime(item.saved.date),
                                    lifecycle_badge(state)
                                ))
                                .size(12.0)
                                .color(palette.window_sub_text_fg),
                            );
                            if !item.saved.message.is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(format!("\"{}\"", item.saved.message))
                                        .size(12.5)
                                        .italics()
                                        .color(palette.window_fg),
                                );
                            }

                            if let Some(ref unique) = item.saved.info.unique {
                                ui.add_space(8.0);
                                Frame::NONE
                                    .fill(palette.window_bg_over)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(10))
                                    .show(ui, |ui| {
                                        attr_row(
                                            ui,
                                            "Model",
                                            &unique.model.attribute.name,
                                            &unique.model.attribute.rarity_text(),
                                            unique
                                                .model
                                                .attribute
                                                .rarity_type()
                                                .badge_color()
                                                .map(rgb_to_color32),
                                            palette,
                                        );
                                        attr_row(
                                            ui,
                                            "Backdrop",
                                            &unique.backdrop.attribute.name,
                                            &unique.backdrop.attribute.rarity_text(),
                                            None,
                                            palette,
                                        );
                                        attr_row(
                                            ui,
                                            "Pattern",
                                            &unique.pattern.attribute.name,
                                            &unique.pattern.attribute.rarity_text(),
                                            None,
                                            palette,
                                        );
                                    });

                                // Transfer & Resale controls for unique collectibles
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut self.transfer_recipient_input)
                                            .desired_width(150.0)
                                            .hint_text("Transfer to @user"),
                                    );
                                    if asking_pill(
                                        ui,
                                        &self.work,
                                        "transfer",
                                        "Transfer Gift",
                                        (palette.window_bg_active, palette.window_fg_active),
                                        None,
                                    )
                                    .clicked()
                                    {
                                        let to = self.transfer_recipient_input.clone();
                                        click = Some(Box::new(move |view, backend| {
                                            view.change(
                                                backend,
                                                "transfer",
                                                move |mp| mp.transfer_star_gift(gift_id, &to),
                                                |view, is_open, _| view.close_when_open(is_open),
                                            )
                                        }));
                                    }
                                });

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut self.resale_price_input)
                                            .desired_width(90.0)
                                            .hint_text("Stars price"),
                                    );
                                    let label = if unique.is_for_resale() {
                                        "Update Resale Price"
                                    } else {
                                        "List for Resale"
                                    };
                                    let colors = (STAR_GOLD, Color32::WHITE);
                                    if asking_pill(ui, &self.work, "price", label, colors, None)
                                        .clicked()
                                    {
                                        match self.resale_price_input.trim().parse::<i64>() {
                                            Ok(stars) if stars > 0 => {
                                                let price = CreditsAmount::stars(stars);
                                                click = Some(set_price("price", gift_id, price));
                                            }
                                            _ => {
                                                toast = Some(
                                                    "Enter a positive Stars resale price."
                                                        .to_owned(),
                                                );
                                            }
                                        }
                                    }
                                    let colors = (palette.window_bg_over, palette.attention_fg);
                                    let border = Some(palette.divider);
                                    if unique.is_for_resale()
                                        && asking_pill(
                                            ui, &self.work, "unlist", "Unlist", colors, border,
                                        )
                                        .clicked()
                                    {
                                        let none = CreditsAmount::ZERO_STARS;
                                        click = Some(set_price("unlist", gift_id, none));
                                    }
                                });
                            }

                            ui.add_space(10.0);
                            if state == StarGiftLifecycleState::Upgradable {
                                ui.checkbox(
                                    &mut self.upgrade_keep_details,
                                    "Keep original gift sender & message inscription",
                                );
                                ui.add_space(4.0);
                            }

                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                if state == StarGiftLifecycleState::Upgradable
                                    && asking_pill(
                                        ui,
                                        &self.work,
                                        "upgrade",
                                        &format!(
                                            "Upgrade ({} Stars)",
                                            item.saved.info.stars_to_upgrade
                                        ),
                                        (PREMIUM_PURPLE, Color32::WHITE),
                                        None,
                                    )
                                    .clicked()
                                {
                                    let keep = self.upgrade_keep_details;
                                    click = Some(gift_click("upgrade", gift_id, move |mp| {
                                        mp.upgrade_star_gift(gift_id, keep)
                                    }));
                                }

                                if let Some(ref unique) = item.saved.info.unique {
                                    let is_worn = self.worn_collectible_id == Some(unique.id);
                                    let (label, colors) = if is_worn {
                                        let colors = (palette.window_bg_over, palette.window_fg);
                                        ("Take Off (Unwear)", colors)
                                    } else {
                                        ("Wear as Emoji Status", (SUCCESS_GREEN, Color32::WHITE))
                                    };
                                    let border = Some(palette.divider);
                                    if asking_pill(ui, &self.work, "wear", label, colors, border)
                                        .clicked()
                                    {
                                        let target = (!is_worn).then_some(unique.id);
                                        click = Some(gift_click("wear", gift_id, move |mp| {
                                            mp.wear_unique_gift(target, None)
                                        }));
                                    }
                                }

                                if matches!(
                                    state,
                                    StarGiftLifecycleState::Regular
                                        | StarGiftLifecycleState::Upgradable
                                ) && asking_pill(
                                    ui,
                                    &self.work,
                                    "convert",
                                    &format!("Convert to {} Stars", item.saved.stars_converted),
                                    (STAR_GOLD, Color32::WHITE),
                                    None,
                                )
                                .clicked()
                                {
                                    click = Some(Box::new(move |view, backend| {
                                        view.change(
                                            backend,
                                            "convert",
                                            move |mp| mp.convert_star_gift(gift_id),
                                            |view, is_open, _| view.close_when_open(is_open),
                                        )
                                    }));
                                }
                                if state == StarGiftLifecycleState::UniqueOwned
                                    && pill_button(
                                        ui,
                                        "Transfer Gift...",
                                        palette.window_bg_active,
                                        palette.window_fg_active,
                                        None,
                                    )
                                    .clicked()
                                {
                                    let candidates = backend.transfer_recipient_candidates();
                                    self.open_transfer_gift(item.clone(), candidates);
                                }
                                if state == StarGiftLifecycleState::UniqueOwned
                                    && pill_button(
                                        ui,
                                        &tg_lang::tr::lng_gift_transfer_via_blockchain(),
                                        Color32::from_rgb(0x00, 0x88, 0xCC),
                                        Color32::WHITE,
                                        None,
                                    )
                                    .clicked()
                                {
                                    self.open_withdraw_to_ton(item.clone());
                                }

                                let pin_lbl = if item.saved.pinned {
                                    "Unpin from Profile"
                                } else {
                                    "Pin to Profile"
                                };
                                let colors = (palette.window_bg_over, palette.window_fg);
                                let border = Some(palette.divider);
                                if asking_pill(ui, &self.work, "pin", pin_lbl, colors, border)
                                    .clicked()
                                {
                                    click = Some(gift_click("pin", gift_id, move |mp| {
                                        mp.toggle_star_gifts_pinned_to_top(&[gift_id])
                                    }));
                                }

                                let vis_lbl = if item.saved.hidden {
                                    "Show on Profile"
                                } else {
                                    "Hide from Profile"
                                };
                                if asking_pill(ui, &self.work, "hide", vis_lbl, colors, border)
                                    .clicked()
                                {
                                    let hide = !item.saved.hidden;
                                    click = Some(gift_click("hide", gift_id, move |mp| {
                                        mp.save_star_gift(gift_id, hide)
                                    }));
                                }

                                if item.saved.mine
                                    && pill_button(
                                        ui,
                                        "Delete Gift",
                                        with_alpha(palette.attention_fg, 0.12),
                                        palette.attention_fg,
                                        Some(with_alpha(palette.attention_fg, 0.35)),
                                    )
                                    .clicked()
                                {
                                    self.open_delete_gift_confirm(item.clone());
                                }
                            });
                        }
                        StarGiftModal::UniqueSlugDetail(detail) => {
                            ui.horizontal(|ui| {
                                let heading = detail
                                    .gift
                                    .unique
                                    .as_ref()
                                    .map(|u| u.display_name())
                                    .unwrap_or_else(|| format!("Gift #{}", detail.gift.id));
                                ui.label(
                                    egui::RichText::new(heading)
                                        .size(15.5)
                                        .strong()
                                        .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Close",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "Owner: {}{}",
                                    detail.owner_name,
                                    if detail.is_worn {
                                        "  •  Currently Worn"
                                    } else {
                                        ""
                                    }
                                ))
                                .size(12.0)
                                .color(palette.window_sub_text_fg),
                            );
                            if let Some(ref val) = detail.value_info {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Est. Value: {} {}  •  Floor: {}  •  Listings: {} TG / {} Fragment",
                                        val.value_price,
                                        val.currency,
                                        val.minimum_price,
                                        val.for_sale_on_telegram,
                                        val.for_sale_on_fragment
                                    ))
                                    .size(11.5)
                                    .color(STAR_GOLD),
                                );
                            }
                        }
                        StarGiftModal::TransferGift {
                            item,
                            mut recipient,
                            candidates,
                            mut error,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("Transfer Gift: {}", item.title))
                                        .size(15.0)
                                        .strong()
                                        .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Cancel",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(
                                    "Choose a recipient from your contacts or enter a @username:",
                                )
                                .size(12.0)
                                .color(palette.window_sub_text_fg),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                TextEdit::singleline(&mut recipient)
                                    .desired_width(ui.available_width())
                                    .hint_text("@username or contact name"),
                            );
                            if !candidates.is_empty() {
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    for cand in &candidates {
                                        let selected = recipient.eq_ignore_ascii_case(cand);
                                        if pill_button(
                                            ui,
                                            cand,
                                            if selected {
                                                palette.window_bg_active
                                            } else {
                                                palette.window_bg_over
                                            },
                                            if selected {
                                                palette.window_fg_active
                                            } else {
                                                palette.window_fg
                                            },
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            recipient = cand.clone();
                                            error = None;
                                        }
                                    }
                                });
                            }
                            if let Some(ref err) = error {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(err)
                                        .size(11.5)
                                        .color(palette.attention_fg),
                                );
                            }
                            ui.add_space(10.0);
                            if asking_button(
                                ui,
                                &self.work,
                                "transfer",
                                "Confirm Transfer",
                                palette.window_bg_active,
                                palette.window_fg_active,
                                36.0,
                            )
                            .clicked()
                            {
                                let gift_id = item.saved.copy_key();
                                let to = recipient.clone();
                                error = None;
                                click = Some(Box::new(move |view, backend| {
                                    view.transfer(backend, gift_id, to)
                                }));
                            }
                            if !close {
                                self.modal = Some(StarGiftModal::TransferGift {
                                    item,
                                    recipient,
                                    candidates,
                                    error,
                                });
                            }
                        }
                        StarGiftModal::WithdrawToTon {
                            item,
                            mut mode,
                            mut password,
                            mut keep_on_profile,
                            mut error,
                            result_url,
                            result_notice,
                        } => {
                            let ton_blue = Color32::from_rgb(0x00, 0x88, 0xCC);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(
                                        tg_lang::tr::lng_gift_transfer_confirm_title(),
                                    )
                                    .size(14.5)
                                    .strong()
                                    .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Cancel",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);

                            // Collectible summary banner
                            let serial_summary = item
                                .saved
                                .info
                                .unique
                                .as_ref()
                                .map(|u| {
                                    format!(
                                        "{}  •  Model: {}  •  Slug: {}",
                                        u.display_name(),
                                        u.model.attribute.name,
                                        u.slug
                                    )
                                })
                                .unwrap_or_else(|| item.title.clone());
                            Frame::NONE
                                .fill(palette.window_bg_over)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(serial_summary)
                                            .size(12.0)
                                            .strong()
                                            .color(palette.window_bold_fg),
                                    );
                                    ui.add_space(2.0);
                                    ui.label(
                                        egui::RichText::new(
                                            "Exporting converts this collectible into an on-chain TON NFT. Review all details and verify your Two-Step Verification password before confirming.",
                                        )
                                        .size(11.0)
                                        .color(palette.window_sub_text_fg),
                                    );
                                });

                            ui.add_space(6.0);
                            // Mode selector: Fragment URL vs Direct TON Wallet
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                let modes = [
                                    (TonWithdrawalMode::FragmentUrl, "Fragment Withdrawal URL"),
                                    (TonWithdrawalMode::TonWallet, "Withdraw to TON Wallet"),
                                ];
                                for (m, lbl) in modes {
                                    let active = mode == m;
                                    if pill_button(
                                        ui,
                                        lbl,
                                        if active {
                                            ton_blue
                                        } else {
                                            palette.window_bg_over
                                        },
                                        if active {
                                            Color32::WHITE
                                        } else {
                                            palette.window_fg
                                        },
                                        Some(palette.divider),
                                    )
                                    .clicked()
                                    {
                                        mode = m;
                                        error = None;
                                    }
                                }
                            });

                            if mode == TonWithdrawalMode::TonWallet {
                                ui.add_space(4.0);
                                ui.checkbox(
                                    &mut keep_on_profile,
                                    "Keep collectible visible on my Telegram profile",
                                );
                            }

                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(tg_lang::tr::lng_gift_transfer_password_title())
                                    .size(12.0)
                                    .strong()
                                    .color(palette.window_bold_fg),
                            );
                            ui.label(
                                egui::RichText::new(
                                    tg_lang::tr::lng_gift_transfer_password_description(),
                                )
                                .size(11.0)
                                .color(palette.window_sub_text_fg),
                            );
                            ui.add_space(3.0);
                            ui.add(
                                TextEdit::singleline(&mut password)
                                    .password(true)
                                    .desired_width(ui.available_width())
                                    .hint_text("Enter 2FA cloud password"),
                            );

                            if let Some(ref err) = error {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(err)
                                        .size(11.5)
                                        .color(palette.attention_fg),
                                );
                            }

                            if let Some(ref url) = result_url {
                                ui.add_space(6.0);
                                Frame::NONE
                                    .fill(with_alpha(ton_blue, 0.12))
                                    .stroke(Stroke::new(1.0, with_alpha(ton_blue, 0.45)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(8))
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new("Fragment Withdrawal Link Ready")
                                                .size(11.5)
                                                .strong()
                                                .color(ton_blue),
                                        );
                                        ui.add_space(2.0);
                                        ui.label(
                                            egui::RichText::new(url)
                                                .size(11.0)
                                                .monospace()
                                                .color(palette.window_bold_fg),
                                        );
                                        ui.add_space(4.0);
                                        if pill_button(
                                            ui,
                                            "Copy Withdrawal URL",
                                            ton_blue,
                                            Color32::WHITE,
                                            None,
                                        )
                                        .clicked()
                                        {
                                            ui.ctx().copy_text(url.clone());
                                            toast =
                                                Some("Withdrawal URL copied to clipboard.".to_owned());
                                        }
                                    });
                            }

                            if let Some(ref notice) = result_notice {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(notice)
                                        .size(12.0)
                                        .strong()
                                        .color(SUCCESS_GREEN),
                                );
                            }

                            ui.add_space(6.0);
                            let confirm_label = match mode {
                                TonWithdrawalMode::FragmentUrl => {
                                    "Get Fragment Withdrawal Link".to_owned()
                                }
                                TonWithdrawalMode::TonWallet => {
                                    tg_lang::tr::lng_gift_transfer_confirm_button()
                                }
                            };
                            if asking_button(
                                ui,
                                &self.work,
                                "withdraw",
                                &confirm_label,
                                ton_blue,
                                Color32::WHITE,
                                36.0,
                            )
                            .clicked()
                            {
                                let gift_id = item.saved.copy_key();
                                let password = password.clone();
                                error = None;
                                click = Some(Box::new(move |view, backend| match mode {
                                    TonWithdrawalMode::FragmentUrl => {
                                        view.ask_withdrawal_url(backend, gift_id, password)
                                    }
                                    TonWithdrawalMode::TonWallet => {
                                        view.withdraw(backend, gift_id, password, keep_on_profile)
                                    }
                                }));
                            }

                            if !close {
                                self.modal = Some(StarGiftModal::WithdrawToTon {
                                    item,
                                    mode,
                                    password,
                                    keep_on_profile,
                                    error,
                                    result_url,
                                    result_notice,
                                });
                            }
                        }
                        StarGiftModal::ConfirmDeleteGift { item, mut error } => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("Delete Gift: {}", item.title))
                                        .size(15.0)
                                        .strong()
                                        .color(palette.attention_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if pill_button(
                                            ui,
                                            "Cancel",
                                            palette.window_bg_over,
                                            palette.window_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "Are you sure you want to permanently delete \"{}\"? This action cannot be undone.",
                                    item.title
                                ))
                                .size(12.5)
                                .color(palette.window_fg),
                            );
                            if let Some(ref err) = error {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(err)
                                        .size(11.5)
                                        .color(palette.attention_fg),
                                );
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if asking_pill(
                                    ui,
                                    &self.work,
                                    "delete",
                                    "Confirm Delete Gift",
                                    (palette.attention_fg, Color32::WHITE),
                                    None,
                                )
                                .clicked()
                                {
                                    let gift_id = item.saved.copy_key();
                                    error = None;
                                    click = Some(Box::new(move |view, backend| {
                                        view.change(
                                            backend,
                                            "delete",
                                            move |mp| mp.delete_star_gift(gift_id),
                                            |view, is_open, _| view.close_when_open(is_open),
                                        )
                                    }));
                                }
                                if pill_button(
                                    ui,
                                    "Keep Gift",
                                    palette.window_bg_over,
                                    palette.window_fg,
                                    Some(palette.divider),
                                )
                                .clicked()
                                {
                                    close = true;
                                }
                            });
                            if !close {
                                self.modal = Some(StarGiftModal::ConfirmDeleteGift { item, error });
                            }
                        }
                    });
            });

        if close {
            self.show_box(None);
        } else if let Some(click) = click {
            toast = click(self, backend).or(toast);
        }
        if self.is_stale {
            toast = toast.or(self.load_if_due(ui, backend));
        }
        toast
    }

    /// The box that asked closes; one that was opened meanwhile stays.
    fn close_when_open(&mut self, is_open: bool) {
        if is_open {
            self.show_box(None);
        }
    }

    fn transfer(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        gift_id: u64,
        to: String,
    ) -> Option<String> {
        let number = self.box_number;
        ask_payments(
            self,
            backend,
            Asks::Change,
            "transfer",
            move |backend| backend.transfer_received_gift(gift_id, &to),
            move |view, told| {
                view.is_stale = true;
                let is_open = view.box_number == number;
                match told {
                    Ok(told) => {
                        view.close_when_open(is_open);
                        Some(told)
                    }
                    Err(raw) if is_open && view.set_box_error(&raw) => None,
                    Err(raw) => toast_error(&raw),
                }
            },
        )
    }

    fn ask_withdrawal_url(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        gift_id: u64,
        password: String,
    ) -> Option<String> {
        let number = self.box_number;
        ask_payments(
            self,
            backend,
            Asks::Change,
            "withdraw",
            move |backend| {
                let mp = backend.as_marketplace_backend();
                mp.map_or_else(
                    || Err(NO_GIFTS.to_owned()),
                    |mp| mp.get_star_gift_withdrawal_url(gift_id, &password),
                )
            },
            move |view, answer| {
                let is_open = view.box_number == number;
                match answer {
                    Ok(url) => {
                        if is_open
                            && let Some(StarGiftModal::WithdrawToTon {
                                result_url, error, ..
                            }) = &mut view.modal
                        {
                            *result_url = Some(url);
                            *error = None;
                        }
                        Some("Generated Fragment withdrawal URL.".to_owned())
                    }
                    Err(raw) if is_open && view.set_box_error(&raw) => None,
                    Err(raw) => toast_error(&raw),
                }
            },
        )
    }

    fn withdraw(
        &mut self,
        backend: &mut dyn PaymentsBackend,
        gift_id: u64,
        password: String,
        keep_on_profile: bool,
    ) -> Option<String> {
        self.change(
            backend,
            "withdraw",
            move |mp| mp.withdraw_star_gift(gift_id, &password, keep_on_profile),
            |view, is_open, told| {
                if is_open
                    && let Some(StarGiftModal::WithdrawToTon {
                        result_notice,
                        error,
                        ..
                    }) = &mut view.modal
                {
                    *result_notice = Some(told.to_owned());
                    *error = None;
                }
            },
        )
    }
}

/// Changes a gift and shows it as it is then.
fn gift_click(
    key: &'static str,
    gift_id: u64,
    act: impl FnOnce(&mut dyn StarGiftsMarketplaceBackend) -> Result<String, String> + Send + 'static,
) -> Click {
    Box::new(move |view, backend| {
        view.change(backend, key, act, move |view, is_open, _| {
            view.detail_due = is_open.then_some((gift_id, view.box_number));
        })
    })
}

fn set_price(key: &'static str, gift_id: u64, price: CreditsAmount) -> Click {
    gift_click(key, gift_id, move |mp| {
        mp.update_star_gift_price(gift_id, price)
    })
}

fn paint_ribbon(painter: &egui::Painter, art_rect: Rect, text: &str, bg: Color32) {
    let badge = Rect::from_min_size(
        Pos2::new(art_rect.right() - 72.0, art_rect.top() + 5.0),
        Vec2::new(67.0, 17.0),
    );
    painter.rect_filled(badge, CornerRadius::same(8), with_alpha(bg, 0.9));
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(9.0),
        Color32::WHITE,
    );
}

fn attr_row(
    ui: &mut Ui,
    label: &str,
    value: &str,
    rarity: &str,
    badge_color: Option<Color32>,
    palette: &Palette,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(12.0)
                .color(palette.window_sub_text_fg),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let col = badge_color.unwrap_or(palette.window_active_text_fg);
            ui.label(egui::RichText::new(rarity).size(11.0).strong().color(col));
            ui.label(
                egui::RichText::new(value)
                    .size(12.0)
                    .strong()
                    .color(palette.window_bold_fg),
            );
        });
    });
}

fn lifecycle_badge(state: StarGiftLifecycleState) -> &'static str {
    match state {
        StarGiftLifecycleState::Regular => "Regular Gift",
        StarGiftLifecycleState::Upgradable => "Upgradable",
        StarGiftLifecycleState::UniqueOwned => "Unique Collectible",
        StarGiftLifecycleState::ListedForResale => "Listed for Resale",
        StarGiftLifecycleState::ExportedOnChain => "On-Chain NFT",
        StarGiftLifecycleState::Burned => "Burned",
        StarGiftLifecycleState::Refunded => "Refunded",
    }
}

/// Returns whether `state` represents a unique collectible (helper for tests & UI).
#[must_use]
pub const fn is_collectible_state(state: StarGiftLifecycleState) -> bool {
    matches!(
        state,
        StarGiftLifecycleState::UniqueOwned
            | StarGiftLifecycleState::ListedForResale
            | StarGiftLifecycleState::ExportedOnChain
    )
}
