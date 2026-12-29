//! The gifts of a profile: what the page and its boxes ask a session for.
//!
//! Port origin: `info/peer_gifts/info_peer_gifts_widget.cpp`, `info_peer_gifts_collections.cpp`,
//! `boxes/transfer_gift_box.cpp`, `boxes/star_gift_box.cpp` and the gift part of
//! `settings/settings_credits_graphics.cpp`.
//!
//! A gift is named by its [`SavedStarGift`], a person by the [`PeerId`]: a name can belong to two.

use tg_data::{CollectibleId, TimeId};
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{GiftCollection, PeerGiftsFilter, SavedStarGift, UniqueGift};

use crate::info::backend::{InfoBackend, PeerProfile};
use crate::payments::backend::ReceivedGiftItem;
use crate::stand_in::types::PeerId;

/// A part of the list of gifts.
#[derive(Debug, Clone, Default)]
pub struct GiftsSlice {
    /// The gifts, in the order of the server.
    pub gifts: Vec<ReceivedGiftItem>,
    /// Where the next part starts; `None` after the last one.
    pub next: Option<String>,
    /// How many there are.
    pub total: i32,
}

/// What the person may do with the gifts of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GiftRights {
    /// Whose gifts these are.
    pub owner: PeerId,
    /// The own profile.
    pub is_self: bool,
    /// A channel.
    pub is_channel: bool,
    /// Show, hide, pin, collect (`PeerData::canManageGifts`).
    pub manage: bool,
    /// Transfer and convert (`PeerData::canTransferGifts`).
    pub transfer: bool,
    /// Set the emoji status (`ChannelData::canEditEmoji`).
    pub wear: bool,
    /// The own account has Premium.
    pub premium: bool,
    /// The collectible that is worn now.
    pub worn: Option<CollectibleId>,
    /// What the server allows.
    pub limits: GiftLimits,
}

/// The numbers of the app config (`Main::AppConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GiftLimits {
    /// `stargifts_pinned_to_top_limit`.
    pub pinned: usize,
    /// `stargifts_convert_period_max`, in seconds.
    pub convert_period: i32,
    /// `stars_stargift_resale_amount_min`.
    pub stars_min: i64,
    /// `stars_stargift_resale_amount_max`.
    pub stars_max: i64,
    /// `stars_stargift_resale_commission_permille`: what the seller gets of 1000.
    pub stars_permille: i64,
    /// `ton_stargift_resale_amount_min`.
    pub nano_ton_min: i64,
    /// `ton_stargift_resale_amount_max`.
    pub nano_ton_max: i64,
    /// `ton_stargift_resale_commission_permille`.
    pub nano_ton_permille: i64,
}

impl Default for GiftLimits {
    fn default() -> Self {
        Self {
            pinned: 6,
            convert_period: 90 * 86_400,
            stars_min: 125,
            stars_max: 35_000,
            stars_permille: 800,
            nano_ton_min: 250_000_000,
            nano_ton_max: 1_000_000_000_000_000,
            nano_ton_permille: 800,
        }
    }
}

/// What a transfer or an upgrade costs, as the server said it before the click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiftCost {
    /// Nothing, or the sender has paid.
    Free,
    /// So many Stars.
    Stars(i64),
}

/// The terms of an upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpgradeTerms {
    /// The price of the payment form.
    pub cost: GiftCost,
    /// When it gets cheaper.
    pub cheaper_at: Option<TimeId>,
}

/// How pinning a gift ended.
#[derive(Debug, Clone)]
pub enum GiftPinned {
    /// It is done.
    Done,
    /// So many are pinned already: one of these has to go first.
    TooMany(Vec<ReceivedGiftItem>),
}

/// The gifts of profiles. Everything but [`Self::gift_rights`] waits for the server and belongs into
/// [`crate::info::later::Later`].
pub trait ProfileGifts {
    /// What the person may do in the profile of `owner`. It asks no server.
    fn gift_rights(&self, owner: PeerId) -> GiftRights;

    /// A part of the gifts that fit `filter`, from `offset` on (`payments.getSavedStarGifts`).
    fn gifts_slice(
        &mut self,
        owner: PeerId,
        filter: &PeerGiftsFilter,
        offset: &str,
    ) -> Result<GiftsSlice, String>;

    /// The collections of a profile (`payments.getStarGiftCollections`).
    fn gift_collections(&mut self, owner: PeerId) -> Result<Vec<GiftCollection>, String>;

    /// Shows a gift on the profile or hides it (`payments.saveStarGift`).
    fn set_gift_hidden(&mut self, gift: &SavedStarGift, hidden: bool) -> Result<(), String>;

    /// Pins a gift, in the place of `instead_of` when that is given
    /// (`payments.toggleStarGiftsPinnedToTop`). The other pins stay.
    fn pin_gift(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        instead_of: Option<&SavedStarGift>,
    ) -> Result<GiftPinned, String>;

    /// Takes the pin of a gift away.
    fn unpin_gift(&mut self, owner: PeerId, gift: &SavedStarGift) -> Result<(), String>;

    /// Puts the pinned gifts in the order of `order`
    /// (`RecentSharedMediaGifts::reorderPinned`). A pin that is not in it stays, at the end.
    fn reorder_pinned_gifts(
        &mut self,
        owner: PeerId,
        order: &[SavedStarGift],
    ) -> Result<(), String>;

    /// Puts the gifts of a collection in the order of `order`
    /// (`payments.updateStarGiftCollection`).
    fn reorder_collection_gifts(
        &mut self,
        owner: PeerId,
        collection: i32,
        order: &[SavedStarGift],
    ) -> Result<GiftCollection, String>;

    /// Puts the collections of a profile in this order (`payments.reorderStarGiftCollections`).
    fn reorder_gift_collections(&mut self, owner: PeerId, order: &[i32]) -> Result<(), String>;

    /// Wears a collectible, or takes off what is worn (`account.updateEmojiStatus`).
    fn wear_gift(&mut self, owner: PeerId, gift: Option<&UniqueGift>) -> Result<(), String>;

    /// Turns a gift into Stars (`payments.convertStarGift`).
    fn convert_gift(&mut self, gift: &SavedStarGift) -> Result<(), String>;

    /// Deletes a gift for good (`payments.deleteStarGift`).
    fn delete_gift(&mut self, gift: &SavedStarGift) -> Result<(), String>;

    /// People whose name or user name fits `query`, also those the account does not know
    /// (`PeerListGlobalSearchController`). The own account and bots can be among them.
    fn find_people(&mut self, query: &str) -> Result<Vec<PeerProfile>, String>;

    /// What the transfer of `gift` to `to` costs (`payments.getPaymentForm`).
    fn transfer_cost(&mut self, gift: &SavedStarGift, to: PeerId) -> Result<GiftCost, String>;

    /// Gives `gift` to `to` for `cost`, which the person has seen, and for nothing else.
    fn transfer_gift(
        &mut self,
        gift: &SavedStarGift,
        to: PeerId,
        cost: GiftCost,
    ) -> Result<(), String>;

    /// Makes the unique gift with this name the look of the chat with `peer`, in the place of its
    /// own wallpaper (`SetThemeFromUniqueGift`).
    fn set_gift_theme(&mut self, peer: PeerId, slug: &str) -> Result<(), String>;

    /// The price a sale of gifts with this title starts with; 0 when it is not known
    /// (`InvokeWithUniqueGiftResellPrice`).
    fn gift_floor_price(&mut self, title: &str) -> Result<i64, String>;

    /// Offers a gift for `price`, or for sale no more when it is empty
    /// (`payments.updateStarGiftPrice`).
    fn set_gift_price(&mut self, gift: &SavedStarGift, price: CreditsAmount) -> Result<(), String>;

    /// What the upgrade of `gift` costs.
    fn upgrade_terms(&mut self, gift: &SavedStarGift) -> Result<UpgradeTerms, String>;

    /// Makes `gift` unique for `cost`, which the person has seen. Returns the name of the unique
    /// gift when the server tells it.
    fn upgrade_gift(
        &mut self,
        gift: &SavedStarGift,
        keep_details: bool,
        cost: GiftCost,
    ) -> Result<Option<String>, String>;

    /// What the upgrade of `gift` costs when somebody else pays it for `owner`
    /// (`inputInvoiceStarGiftPrepaidUpgrade`).
    fn gifted_upgrade_terms(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
    ) -> Result<UpgradeTerms, String>;

    /// Pays the upgrade of a gift of `owner` for `price`, which the person has seen
    /// (`GiftUpgrade`). The owner makes it unique then.
    fn gift_upgrade(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        price: i64,
    ) -> Result<(), String>;

    /// Makes a collection (`payments.createStarGiftCollection`).
    fn create_gift_collection(
        &mut self,
        owner: PeerId,
        title: &str,
        gifts: &[SavedStarGift],
    ) -> Result<GiftCollection, String>;

    /// Changes the name or the gifts of a collection (`payments.updateStarGiftCollection`).
    fn change_gift_collection(
        &mut self,
        owner: PeerId,
        collection: i32,
        title: Option<&str>,
        add: &[SavedStarGift],
        remove: &[SavedStarGift],
    ) -> Result<GiftCollection, String>;

    /// Deletes a collection; its gifts stay (`payments.deleteStarGiftCollection`).
    fn delete_gift_collection(&mut self, owner: PeerId, collection: i32) -> Result<(), String>;
}

/// Runs `ask` with the gifts of `backend`; `None` when it has none.
pub fn with_gifts<R>(
    backend: &mut dyn InfoBackend,
    ask: impl FnOnce(&mut dyn ProfileGifts) -> R,
) -> Option<R> {
    let mut ask = Some(ask);
    let mut answer = None;
    backend.with_profile_gifts(&mut |gifts| {
        if let Some(ask) = ask.take() {
            answer = Some(ask(gifts));
        }
    });
    answer
}
