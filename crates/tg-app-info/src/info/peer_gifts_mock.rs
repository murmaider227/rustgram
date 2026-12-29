//! Gifts of profiles without a server, for the demo and for tests.

use tg_app_core::info::backend::PeerProfile;
use tg_app_core::info::peer_gifts::{
    GiftCost, GiftLimits, GiftPinned, GiftRights, GiftsSlice, ProfileGifts, UpgradeTerms,
};
use tg_app_core::payments::backend::ReceivedGiftItem;
use tg_app_core::stand_in::types::PeerId;
use tg_data::CollectibleId;
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{
    GiftCollection, PeerGiftsFilter, SavedStarGift, UniqueGift, validate_collection_title,
};

use crate::info::profile_extras_mock::ProfileExtrasMockStore;

/// How the server treats gifts.
#[derive(Debug, Clone)]
pub struct GiftServer {
    self_id: PeerId,
    channel: PeerId,
    /// The own account has Premium.
    pub premium: bool,
    worn: Option<CollectibleId>,
    /// The limits of the app config.
    pub limits: GiftLimits,
    /// So many gifts come at once.
    pub page: usize,
    /// What a transfer costs.
    pub transfer: GiftCost,
    /// What an upgrade costs when the sender has not paid it.
    pub upgrade: GiftCost,
    /// Who is found in the search of all people.
    pub strangers: Vec<PeerProfile>,
    /// The error of everything that is asked.
    pub refusal: Option<String>,
    /// What was asked for, in order.
    pub asked: Vec<String>,
}

impl GiftServer {
    /// The own account and a channel that is managed.
    #[must_use]
    pub fn of(self_id: PeerId, channel: PeerId) -> Self {
        Self {
            self_id,
            channel,
            premium: true,
            worn: None,
            limits: GiftLimits::default(),
            page: 50,
            transfer: GiftCost::Stars(25),
            upgrade: GiftCost::Stars(1_000),
            strangers: Vec::new(),
            refusal: None,
            asked: Vec::new(),
        }
    }

    fn ask(&mut self, what: String) -> Result<(), String> {
        self.asked.push(what);
        self.refusal.clone().map_or(Ok(()), Err)
    }
}

impl ProfileExtrasMockStore {
    /// Puts `gifts` into the profile of `owner`.
    pub fn set_gifts(&mut self, owner: PeerId, gifts: Vec<ReceivedGiftItem>) {
        self.peer_gifts.insert(owner, gifts);
    }

    /// The gifts in the profile of `owner`.
    #[must_use]
    pub fn gifts_of(&self, owner: PeerId) -> &[ReceivedGiftItem] {
        self.peer_gifts.get(&owner).map_or(&[], Vec::as_slice)
    }

    fn gift_mut(&mut self, gift: &SavedStarGift) -> Result<&mut SavedStarGift, String> {
        let key = gift.copy_key();
        let mut all = self.peer_gifts.values_mut().flatten();
        all.find(|item| item.saved.copy_key() == key)
            .map(|item| &mut item.saved)
            .ok_or_else(|| "RPC error 400: STARGIFT_INVALID".to_owned())
    }

    fn take_gift(&mut self, gift: &SavedStarGift) {
        let key = gift.copy_key();
        for list in self.peer_gifts.values_mut() {
            list.retain(|item| item.saved.copy_key() != key);
        }
    }

    fn collection(&mut self, owner: PeerId, id: i32) -> Result<GiftCollection, String> {
        let gifts = self.peer_gifts.get(&owner).into_iter().flatten();
        let count = gifts
            .filter(|item| item.saved.collection_ids.contains(&id))
            .count();
        let all = self.gift_collections.entry(owner).or_default();
        let found = all.iter_mut().find(|collection| collection.id == id);
        let found = found.ok_or_else(|| "RPC error 400: COLLECTION_ID_INVALID".to_owned())?;
        found.count = i32::try_from(count).unwrap_or(i32::MAX);
        Ok(found.clone())
    }
}

impl ProfileGifts for ProfileExtrasMockStore {
    fn gift_rights(&self, owner: PeerId) -> GiftRights {
        let server = &self.gift_server;
        let is_self = owner == server.self_id;
        let is_channel = owner == server.channel;
        GiftRights {
            owner,
            is_self,
            is_channel,
            manage: is_self || is_channel,
            transfer: is_self || is_channel,
            wear: is_self || is_channel,
            premium: server.premium,
            worn: server.worn,
            limits: server.limits,
        }
    }

    fn gifts_slice(
        &mut self,
        owner: PeerId,
        filter: &PeerGiftsFilter,
        offset: &str,
    ) -> Result<GiftsSlice, String> {
        self.gift_server.ask(format!("gifts from {offset:?}"))?;
        let is_self = owner == self.gift_server.self_id;
        let start = offset.parse().unwrap_or(0);
        let mut gifts = self.peer_saved_gifts(owner, filter).gifts;
        let total = gifts.len();
        let end = total.min(start + self.gift_server.page);
        gifts = gifts.drain(start.min(end)..end).collect();
        for item in &mut gifts {
            item.saved.mine = is_self;
            if let Some(unique) = &mut item.saved.info.unique {
                unique.owner_id = tg_data::PeerId(owner.0);
            }
        }
        Ok(GiftsSlice {
            gifts,
            next: (end < total).then(|| end.to_string()),
            total: i32::try_from(total).unwrap_or(i32::MAX),
        })
    }

    fn gift_collections(&mut self, owner: PeerId) -> Result<Vec<GiftCollection>, String> {
        self.gift_server.ask("collections".to_owned())?;
        let known = self.gift_collections.get(&owner);
        Ok(known.cloned().unwrap_or_default())
    }

    fn set_gift_hidden(&mut self, gift: &SavedStarGift, hidden: bool) -> Result<(), String> {
        self.gift_server.ask(format!("hide {hidden}"))?;
        let gift = self.gift_mut(gift)?;
        gift.hidden = hidden;
        gift.pinned &= !hidden;
        Ok(())
    }

    fn pin_gift(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        instead_of: Option<&SavedStarGift>,
    ) -> Result<GiftPinned, String> {
        self.gift_server.ask("pin".to_owned())?;
        let old = instead_of.map(SavedStarGift::copy_key);
        let mut pinned = self.gifts_of(owner).to_vec();
        pinned.retain(|g| g.saved.pinned && Some(g.saved.copy_key()) != old);
        if pinned.len() >= self.gift_server.limits.pinned {
            return Ok(GiftPinned::TooMany(pinned));
        }
        if let Some(old) = instead_of {
            self.gift_mut(old)?.pinned = false;
        }
        self.gift_mut(gift)?.pinned = true;
        Ok(GiftPinned::Done)
    }

    fn unpin_gift(&mut self, _owner: PeerId, gift: &SavedStarGift) -> Result<(), String> {
        self.gift_server.ask("unpin".to_owned())?;
        self.gift_mut(gift)?.pinned = false;
        Ok(())
    }

    fn reorder_pinned_gifts(
        &mut self,
        owner: PeerId,
        order: &[SavedStarGift],
    ) -> Result<(), String> {
        let keys: Vec<u64> = order.iter().map(SavedStarGift::copy_key).collect();
        self.gift_server.ask(format!("order pins {keys:?}"))?;
        let list = self.peer_gifts.entry(owner).or_default();
        list.sort_by_key(|item| {
            let key = item.saved.copy_key();
            keys.iter()
                .position(|known| *known == key)
                .unwrap_or(keys.len())
        });
        Ok(())
    }

    fn reorder_collection_gifts(
        &mut self,
        owner: PeerId,
        collection: i32,
        order: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        let keys: Vec<u64> = order.iter().map(SavedStarGift::copy_key).collect();
        self.gift_server
            .ask(format!("order collection {collection} {keys:?}"))?;
        self.collection(owner, collection)
    }

    fn reorder_gift_collections(&mut self, owner: PeerId, order: &[i32]) -> Result<(), String> {
        self.gift_server
            .ask(format!("order collections {order:?}"))?;
        let all = self.gift_collections.entry(owner).or_default();
        all.sort_by_key(|known| order.iter().position(|id| *id == known.id));
        Ok(())
    }

    fn wear_gift(&mut self, _owner: PeerId, gift: Option<&UniqueGift>) -> Result<(), String> {
        self.gift_server.ask(format!("wear {}", gift.is_some()))?;
        self.gift_server.worn = gift.map(|gift| gift.id);
        Ok(())
    }

    fn convert_gift(&mut self, gift: &SavedStarGift) -> Result<(), String> {
        self.gift_server.ask("convert".to_owned())?;
        self.take_gift(gift);
        Ok(())
    }

    fn delete_gift(&mut self, gift: &SavedStarGift) -> Result<(), String> {
        self.gift_server.ask("delete".to_owned())?;
        self.take_gift(gift);
        Ok(())
    }

    fn find_people(&mut self, query: &str) -> Result<Vec<PeerProfile>, String> {
        self.gift_server.ask(format!("find {query}"))?;
        Ok(self.gift_server.strangers.clone())
    }

    fn transfer_cost(&mut self, _gift: &SavedStarGift, to: PeerId) -> Result<GiftCost, String> {
        self.gift_server.ask(format!("transfer cost {}", to.0))?;
        Ok(self.gift_server.transfer)
    }

    fn transfer_gift(
        &mut self,
        gift: &SavedStarGift,
        to: PeerId,
        cost: GiftCost,
    ) -> Result<(), String> {
        self.gift_server
            .ask(format!("transfer {} for {cost:?}", to.0))?;
        self.take_gift(gift);
        Ok(())
    }

    fn set_gift_theme(&mut self, peer: PeerId, slug: &str) -> Result<(), String> {
        self.gift_server.ask(format!("theme {slug} for {}", peer.0))
    }

    fn gift_floor_price(&mut self, _title: &str) -> Result<i64, String> {
        self.gift_server.ask("floor price".to_owned())?;
        Ok(500)
    }

    fn set_gift_price(&mut self, gift: &SavedStarGift, price: CreditsAmount) -> Result<(), String> {
        let (whole, nano) = (price.whole(), price.nano());
        self.gift_server.ask(format!("price {whole}.{nano}"))?;
        if let Some(unique) = &mut self.gift_mut(gift)?.info.unique {
            let nanos = whole * 1_000_000_000 + nano;
            unique.only_accept_ton = price.is_ton();
            unique.stars_for_resale = if price.is_ton() { 0 } else { whole };
            unique.nano_ton_for_resale = if price.is_ton() { nanos } else { 0 };
        }
        Ok(())
    }

    fn upgrade_terms(&mut self, gift: &SavedStarGift) -> Result<UpgradeTerms, String> {
        self.gift_server.ask("upgrade terms".to_owned())?;
        let by_sender = gift.stars_upgraded_by_sender > 0;
        Ok(UpgradeTerms {
            cost: if by_sender {
                GiftCost::Free
            } else {
                self.gift_server.upgrade
            },
            cheaper_at: None,
        })
    }

    fn upgrade_gift(
        &mut self,
        gift: &SavedStarGift,
        keep_details: bool,
        cost: GiftCost,
    ) -> Result<Option<String>, String> {
        let what = format!("upgrade for {cost:?}, keep {keep_details}");
        self.gift_server.ask(what)?;
        let gift = self.gift_mut(gift)?;
        gift.upgradable = false;
        Ok(None)
    }

    fn gifted_upgrade_terms(
        &mut self,
        _owner: PeerId,
        _gift: &SavedStarGift,
    ) -> Result<UpgradeTerms, String> {
        self.gift_server
            .ask("terms of a gifted upgrade".to_owned())?;
        Ok(UpgradeTerms {
            cost: self.gift_server.upgrade,
            cheaper_at: None,
        })
    }

    fn gift_upgrade(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        price: i64,
    ) -> Result<(), String> {
        self.gift_server
            .ask(format!("gift an upgrade to {} for {price}", owner.0))?;
        self.gift_mut(gift)?.gift_prepay_upgrade_hash.clear();
        Ok(())
    }

    fn create_gift_collection(
        &mut self,
        owner: PeerId,
        title: &str,
        gifts: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        self.gift_server.ask(format!("new collection {title}"))?;
        let title = validate_collection_title(title).map_err(str::to_owned)?;
        let all = self.gift_collections.entry(owner).or_default();
        let id = all.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        all.push(GiftCollection {
            id,
            title,
            ..GiftCollection::default()
        });
        for gift in gifts {
            self.gift_mut(gift)?.collection_ids.push(id);
        }
        self.collection(owner, id)
    }

    fn change_gift_collection(
        &mut self,
        owner: PeerId,
        collection: i32,
        title: Option<&str>,
        add: &[SavedStarGift],
        remove: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        let (adds, removes) = (add.len(), remove.len());
        self.gift_server
            .ask(format!("collection {collection} +{adds} -{removes}"))?;
        for gift in add {
            self.gift_mut(gift)?.collection_ids.push(collection);
        }
        for gift in remove {
            let ids = &mut self.gift_mut(gift)?.collection_ids;
            ids.retain(|id| *id != collection);
        }
        self.collection(owner, collection)?;
        let all = self.gift_collections.entry(owner).or_default();
        if let (Some(title), Some(known)) = (title, all.iter_mut().find(|c| c.id == collection)) {
            known.title = title.to_owned();
        }
        self.collection(owner, collection)
    }

    fn delete_gift_collection(&mut self, owner: PeerId, collection: i32) -> Result<(), String> {
        self.gift_server.ask("delete collection".to_owned())?;
        let all = self.gift_collections.entry(owner).or_default();
        all.retain(|known| known.id != collection);
        for item in self.peer_gifts.values_mut().flatten() {
            item.saved.collection_ids.retain(|id| *id != collection);
        }
        Ok(())
    }
}
