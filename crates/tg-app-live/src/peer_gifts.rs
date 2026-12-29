//! The gifts of a profile on the server (`info/peer_gifts/*`, `boxes/transfer_gift_box.cpp`,
//! `boxes/star_gift_box.cpp`, `data/components/recent_shared_media_gifts.cpp`).
//!
//! A transfer and an upgrade can cost Stars: they go through [`crate::money`], for the price the
//! person saw. What is free now goes there too, so that a gift whose transfer has no answer is not
//! given to somebody else by the next click.

use tg_api::convert::input_peer_for;
use tg_data::{EmojiStatus, PeerUpdateFlags};
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{
    GiftCollection, PeerGiftsFilter, SavedStarGift, SavedStarGiftId, UniqueGift,
    build_channel_wear_unique_gift, build_convert_star_gift, build_create_star_gift_collection,
    build_delete_star_gift, build_delete_star_gift_collection, build_get_star_gift_upgrade_preview,
    build_get_star_gifts, build_reorder_star_gift_collections, build_save_star_gift,
    build_toggle_star_gifts_pinned_to_top, build_transfer_invoice, build_transfer_star_gift,
    build_unwear_emoji_status, build_update_star_gift_collection, build_update_star_gift_price,
    build_upgrade_invoice, build_upgrade_star_gift, build_wear_unique_gift,
    gift_collection_from_tl, star_gift_from_tl, star_gift_upgrade_preview_from_tl,
    star_gifts_from_tl, validate_collection_title,
};
use tg_tl::{RemoteCall, enums as tl_enums, types as tl_types};

use tg_app_core::dialogs::backend::SearchTab;
use tg_app_core::info::backend::PeerProfile;
use tg_app_core::info::peer_gifts::{
    GiftCost, GiftPinned, GiftRights, GiftsSlice, ProfileGifts, UpgradeTerms,
};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::themes::backend::{ChatThemeChoice, ThemesBackend as _};

use crate::convert::{now_unix_i32, peer_to_info_profile, to_data_peer};
use crate::money::{
    ASK_WITHIN, KeptGift, Shown, Trace, ask, before_paying, pay_for_answer, stars_asked,
    take_for_free,
};
use crate::payments::remove_cached_received_gift;
use crate::profile_extras::{gift_collections, saved_gifts_slice};
use crate::session::LiveSession;
use crate::star_gifts::saved_gift_to_input;

/// A gift without a number of the server cannot be changed.
const NO_NUMBER: &str = "This gift can't be changed from here.";

fn invoke<R>(live: &LiveSession, request: R) -> Result<R::Return, String>
where
    R: RemoteCall + Send + Sync + 'static,
    R::Return: Send + 'static,
{
    ask(live, request, ASK_WITHIN)
}

/// The server agreed.
fn agreed(answer: bool) -> Result<(), String> {
    answer
        .then_some(())
        .ok_or_else(tg_app_core::user_error::no_answer_text)
}

fn input_gift(
    live: &LiveSession,
    gift: &SavedStarGift,
) -> Result<tl_enums::InputSavedStarGift, String> {
    saved_gift_to_input(live, gift).ok_or_else(|| NO_NUMBER.to_owned())
}

fn input_gifts(
    live: &LiveSession,
    gifts: &[SavedStarGift],
) -> Result<Vec<tl_enums::InputSavedStarGift>, String> {
    gifts.iter().map(|gift| input_gift(live, gift)).collect()
}

fn input_peer(live: &LiveSession, peer: PeerId) -> Result<tl_enums::InputPeer, String> {
    let input = live.read_session(|s| input_peer_for(s, to_data_peer(peer)));
    match input {
        tl_enums::InputPeer::Empty => Err(tg_app_core::user_error::no_answer_text()),
        input => Ok(input),
    }
}

fn kept(gift: &SavedStarGift) -> Result<KeptGift, String> {
    match gift.manage_id {
        Some(SavedStarGiftId::User(msg)) => msg
            .as_i32()
            .map(KeptGift::Own)
            .ok_or_else(|| NO_NUMBER.to_owned()),
        Some(SavedStarGiftId::Chat { peer_id, saved_id }) => {
            Ok(KeptGift::Channel(peer_id.0, saved_id as i64))
        }
        Some(SavedStarGiftId::Slug) | None => Err(NO_NUMBER.to_owned()),
    }
}

/// The name of the unique gift a service message brought (`FindUniqueGift`).
fn unique_name_in(updates: &tl_enums::Updates) -> Option<String> {
    let list = match updates {
        tl_enums::Updates::Updates(u) => &u.updates,
        tl_enums::Updates::Combined(u) => &u.updates,
        _ => return None,
    };
    list.iter().find_map(|update| {
        let message = match update {
            tl_enums::Update::NewMessage(m) => &m.message,
            tl_enums::Update::NewChannelMessage(m) => &m.message,
            _ => return None,
        };
        let tl_enums::Message::Service(message) = message else {
            return None;
        };
        let tl_enums::MessageAction::StarGiftUnique(action) = &message.action else {
            return None;
        };
        Some(star_gift_from_tl(&action.gift).unique?.display_name())
    })
}

/// The pinned gifts but `gift`, in their order, as the server has them (`togglePinned`): what is on
/// screen can leave some out.
fn other_pins(
    live: &LiveSession,
    owner: PeerId,
    gift: &SavedStarGift,
) -> Result<Vec<tg_app_core::payments::backend::ReceivedGiftItem>, String> {
    let slice = saved_gifts_slice(live, owner, &PeerGiftsFilter::default(), "")?;
    let mut pins = slice.gifts;
    pins.retain(|item| item.saved.pinned && item.saved.copy_key() != gift.copy_key());
    Ok(pins)
}

fn set_pins(
    live: &LiveSession,
    owner: PeerId,
    pins: Vec<tl_enums::InputSavedStarGift>,
) -> Result<(), String> {
    let request = build_toggle_star_gifts_pinned_to_top(input_peer(live, owner)?, pins);
    invoke(live, request).and_then(agreed)
}

fn transfer_invoice(
    live: &LiveSession,
    gift: &SavedStarGift,
    to: PeerId,
) -> Result<(tl_enums::InputInvoice, tl_enums::InputSavedStarGift), String> {
    let input = input_gift(live, gift)?;
    let invoice = build_transfer_invoice(input.clone(), input_peer(live, to)?);
    Ok((invoice, input))
}

/// When the upgrade of `gift` gets cheaper.
fn cheaper_at(live: &LiveSession, gift: &SavedStarGift) -> Option<i32> {
    let preview = invoke(live, build_get_star_gift_upgrade_preview(gift.info.id)).ok()?;
    let preview = star_gift_upgrade_preview_from_tl(&preview);
    let now = now_unix_i32();
    let prices = preview.prices.iter().chain(&preview.next_prices);
    prices.map(|p| p.date).filter(|date| *date > now).min()
}

fn prepaid_upgrade_invoice(
    live: &LiveSession,
    owner: PeerId,
    gift: &SavedStarGift,
) -> Result<tl_enums::InputInvoice, String> {
    if gift.gift_prepay_upgrade_hash.is_empty() {
        return Err(NO_NUMBER.to_owned());
    }
    Ok(tl_enums::InputInvoice::StarGiftPrepaidUpgrade(
        tl_types::InputInvoiceStarGiftPrepaidUpgrade {
            peer: input_peer(live, owner)?,
            hash: gift.gift_prepay_upgrade_hash.clone(),
        },
    ))
}

/// The colours that `gift` gives a profile when it is worn (`Data::EmojiStatuses::fromUniqueGift`).
fn worn_colors(gift: &UniqueGift) -> tg_data::CollectibleColors {
    let rgb = |color: tg_payments::star_gifts::RgbColor| {
        u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
    };
    let backdrop = &gift.backdrop;
    tg_data::CollectibleColors {
        pattern_id: gift.pattern.document_id,
        center: rgb(backdrop.center_color),
        edge: rgb(backdrop.edge_color),
        pattern: rgb(backdrop.pattern_color),
        text: rgb(backdrop.text_color),
    }
}

impl ProfileGifts for LiveSession {
    fn gift_rights(&self, owner: PeerId) -> GiftRights {
        let peer = to_data_peer(owner);
        let limits = self.cache.lock().map(|c| c.gift_limits).unwrap_or_default();
        self.read_session(|s| {
            let own = s.self_peer_id();
            let is_self = peer == own;
            let shown = s.peer(peer);
            let channel = shown.and_then(|p| p.as_channel());
            let status = shown.map(|p| &p.common().emoji_status);
            let now = now_unix_i32();
            GiftRights {
                owner,
                is_self,
                is_channel: channel.is_some(),
                manage: is_self || channel.is_some_and(|c| c.can_post_messages()),
                transfer: is_self || channel.is_some_and(|c| c.am_creator()),
                wear: is_self
                    || channel.is_some_and(|c| {
                        let change_info = tg_data::ChatAdminRights::CHANGE_INFO;
                        c.am_creator() || c.admin_rights.contains(change_info)
                    }),
                premium: s.peer(own).is_some_and(|p| p.is_premium()),
                worn: status
                    .filter(|status| status.until == 0 || status.until > now)
                    .and_then(|status| status.collectible_id),
                limits,
            }
        })
    }

    fn gifts_slice(
        &mut self,
        owner: PeerId,
        filter: &PeerGiftsFilter,
        offset: &str,
    ) -> Result<GiftsSlice, String> {
        saved_gifts_slice(self, owner, filter, offset)
    }

    fn gift_collections(&mut self, owner: PeerId) -> Result<Vec<GiftCollection>, String> {
        gift_collections(self, owner)
    }

    fn set_gift_hidden(&mut self, gift: &SavedStarGift, hidden: bool) -> Result<(), String> {
        let request = build_save_star_gift(input_gift(self, gift)?, hidden);
        invoke(self, request).and_then(agreed)
    }

    fn pin_gift(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        instead_of: Option<&SavedStarGift>,
    ) -> Result<GiftPinned, String> {
        let mut pins = other_pins(self, owner, gift)?;
        if let Some(old) = instead_of {
            pins.retain(|item| item.saved.copy_key() != old.copy_key());
        }
        if pins.len() >= self.gift_rights(owner).limits.pinned {
            return Ok(GiftPinned::TooMany(pins));
        }
        let pins = pins.iter().map(|item| &item.saved).chain([gift]);
        let pins: Result<_, _> = pins.map(|gift| input_gift(self, gift)).collect();
        set_pins(self, owner, pins?)?;
        Ok(GiftPinned::Done)
    }

    fn unpin_gift(&mut self, owner: PeerId, gift: &SavedStarGift) -> Result<(), String> {
        let pins = other_pins(self, owner, gift)?;
        let pins: Result<_, _> = pins.iter().map(|i| input_gift(self, &i.saved)).collect();
        set_pins(self, owner, pins?)
    }

    fn reorder_pinned_gifts(
        &mut self,
        owner: PeerId,
        order: &[SavedStarGift],
    ) -> Result<(), String> {
        // As the server has them now: a pin that came from another device meanwhile is not lost.
        let slice = saved_gifts_slice(self, owner, &PeerGiftsFilter::default(), "")?;
        let mut pins = slice.gifts;
        pins.retain(|item| item.saved.pinned);
        let place = |item: &tg_app_core::payments::backend::ReceivedGiftItem| {
            let key = item.saved.copy_key();
            let found = order.iter().position(|gift| gift.copy_key() == key);
            found.unwrap_or(order.len())
        };
        pins.sort_by_key(place);
        let pins: Result<_, _> = pins.iter().map(|i| input_gift(self, &i.saved)).collect();
        set_pins(self, owner, pins?)
    }

    fn reorder_collection_gifts(
        &mut self,
        owner: PeerId,
        collection: i32,
        order: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        let order = Some(input_gifts(self, order)?);
        let peer = input_peer(self, owner)?;
        let request = build_update_star_gift_collection(peer, collection, None, None, None, order);
        Ok(gift_collection_from_tl(&invoke(self, request)?))
    }

    fn reorder_gift_collections(&mut self, owner: PeerId, order: &[i32]) -> Result<(), String> {
        let peer = input_peer(self, owner)?;
        let request = build_reorder_star_gift_collections(peer, order.to_vec());
        invoke(self, request).and_then(agreed)
    }

    fn wear_gift(&mut self, owner: PeerId, gift: Option<&UniqueGift>) -> Result<(), String> {
        let peer = to_data_peer(owner);
        let id = gift.map(|gift| gift.id);
        let answer = match input_peer(self, owner)? {
            tl_enums::InputPeer::Channel(channel) => {
                let channel = tl_enums::InputChannel::InputChannel(tl_types::InputChannel {
                    channel_id: channel.channel_id,
                    access_hash: channel.access_hash,
                });
                // The answer brings the channel with its new status.
                let updates = invoke(self, build_channel_wear_unique_gift(channel, id, None))?;
                let _ = self.apply_updates_to_session(&updates);
                Ok(())
            }
            _ => {
                let request = id.map_or_else(build_unwear_emoji_status, |id| {
                    build_wear_unique_gift(id, None)
                });
                invoke(self, request).and_then(agreed)
            }
        };
        answer?;
        // The server does not send the own status back (`EmojiStatuses::set`).
        let status = gift.map_or_else(EmojiStatus::default, |gift| EmojiStatus {
            document_id: gift.model.document_id,
            collectible_id: Some(gift.id),
            colors: Some(worn_colors(gift)),
            until: 0,
        });
        self.write_session(|s| {
            if let Some(mut user) = peer.to_user().and_then(|id| s.user(id)).cloned() {
                user.common.emoji_status = status;
                s.upsert_user(user, PeerUpdateFlags::EMOJI_STATUS);
            } else if let Some(shown) = s.peer_mut(peer) {
                shown.common_mut().emoji_status = status;
            }
        });
        self.bridge_state().mark_views_changed();
        Ok(())
    }

    fn convert_gift(&mut self, gift: &SavedStarGift) -> Result<(), String> {
        let request = build_convert_star_gift(input_gift(self, gift)?);
        invoke(self, request).and_then(agreed)?;
        remove_cached_received_gift(self, gift.copy_key());
        Ok(())
    }

    fn delete_gift(&mut self, gift: &SavedStarGift) -> Result<(), String> {
        let request = build_delete_star_gift(input_gift(self, gift)?);
        invoke(self, request).and_then(agreed)?;
        remove_cached_received_gift(self, gift.copy_key());
        Ok(())
    }

    fn find_people(&mut self, query: &str) -> Result<Vec<PeerProfile>, String> {
        let found = self.search_peers(query, SearchTab::Chats, 0)?;
        let global = found.global_results.iter().map(|found| found.peer_id);
        let ids: Vec<PeerId> = found.my_results.iter().copied().chain(global).collect();
        let now = now_unix_i32();
        Ok(self.read_session(|s| {
            let people = ids.into_iter().filter(|id| to_data_peer(*id).is_user());
            people
                .filter_map(|id| peer_to_info_profile(s, to_data_peer(id), now))
                .collect()
        }))
    }

    fn transfer_cost(&mut self, gift: &SavedStarGift, to: PeerId) -> Result<GiftCost, String> {
        let (invoice, _) = transfer_invoice(self, gift, to)?;
        Ok(stars_asked(self, invoice)?.map_or(GiftCost::Free, GiftCost::Stars))
    }

    fn transfer_gift(
        &mut self,
        gift: &SavedStarGift,
        to: PeerId,
        cost: GiftCost,
    ) -> Result<(), String> {
        let Some(unique) = &gift.info.unique else {
            return Err(NO_NUMBER.to_owned());
        };
        let (invoice, input) = transfer_invoice(self, gift, to)?;
        // The gift is what is transferred: a second click is about the same also when it names
        // another person.
        let what = format!("transfer:{}", unique.slug);
        let trace = Trace::Resale {
            slug: unique.slug.clone(),
            to: to_data_peer(to).0,
        };
        match cost {
            GiftCost::Stars(price) => {
                let shown = Shown::Price(CreditsAmount::stars(price));
                pay_for_answer(self, &what, invoice, shown, || Ok(trace))?;
            }
            GiftCost::Free => {
                let request = build_transfer_star_gift(input, input_peer(self, to)?);
                take_for_free(self, &what, &invoice, trace, request)?;
            }
        }
        remove_cached_received_gift(self, gift.copy_key());
        Ok(())
    }

    fn set_gift_theme(&mut self, peer: PeerId, slug: &str) -> Result<(), String> {
        let choice = ChatThemeChoice::UniqueGift(slug.to_owned());
        self.set_chat_theme(peer.0, &choice)?;
        let has_wallpaper = self.read_session(|s| {
            let peer = s.peer(to_data_peer(peer));
            peer.is_some_and(|peer| peer.common().wallpaper.is_some())
        });
        if has_wallpaper {
            self.set_chat_wallpaper(peer.0, None, false, false, None)?;
        }
        Ok(())
    }

    fn gift_floor_price(&mut self, title: &str) -> Result<i64, String> {
        let answer = invoke(self, build_get_star_gifts(0))?;
        let (_, gifts) = star_gifts_from_tl(&answer).unwrap_or_default();
        let found = gifts.iter().find(|gift| gift.resell_title == title);
        Ok(found.map_or(0, |gift| gift.stars_resell_min))
    }

    fn set_gift_price(&mut self, gift: &SavedStarGift, price: CreditsAmount) -> Result<(), String> {
        let request = build_update_star_gift_price(input_gift(self, gift)?, price);
        let updates = invoke(self, request)?;
        let _ = self.apply_updates_to_session(&updates);
        Ok(())
    }

    fn upgrade_terms(&mut self, gift: &SavedStarGift) -> Result<UpgradeTerms, String> {
        if gift.stars_upgraded_by_sender > 0 {
            return Ok(UpgradeTerms {
                cost: GiftCost::Free,
                cheaper_at: None,
            });
        }
        let invoice = build_upgrade_invoice(input_gift(self, gift)?, false);
        let cost = stars_asked(self, invoice)?.map_or(GiftCost::Free, GiftCost::Stars);
        // Only the note under the button comes from the preview.
        let cheaper_at = cheaper_at(self, gift);
        Ok(UpgradeTerms { cost, cheaper_at })
    }

    fn upgrade_gift(
        &mut self,
        gift: &SavedStarGift,
        keep_details: bool,
        cost: GiftCost,
    ) -> Result<Option<String>, String> {
        let input = input_gift(self, gift)?;
        let named = kept(gift)?;
        let invoice = build_upgrade_invoice(input.clone(), keep_details);
        let what = format!("upgrade:{named:?}");
        let updates = match cost {
            GiftCost::Stars(price) => {
                let shown = Shown::Price(CreditsAmount::stars(price));
                pay_for_answer(self, &what, invoice, shown, || {
                    Ok(Trace::Upgrade {
                        gift: named,
                        spent: Some(before_paying(self, price)?),
                    })
                })?
            }
            GiftCost::Free => {
                let trace = Trace::Upgrade {
                    gift: named,
                    spent: None,
                };
                let request = build_upgrade_star_gift(input, keep_details);
                take_for_free(self, &what, &invoice, trace, request)?
            }
        };
        remove_cached_received_gift(self, gift.copy_key());
        Ok(updates.as_ref().and_then(unique_name_in))
    }

    fn gifted_upgrade_terms(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
    ) -> Result<UpgradeTerms, String> {
        let invoice = prepaid_upgrade_invoice(self, owner, gift)?;
        let price = stars_asked(self, invoice)?;
        // Nothing to pay means that it is paid already.
        let price = price.ok_or_else(|| "RPC error 400: STARGIFT_ALREADY_UPGRADED".to_owned())?;
        Ok(UpgradeTerms {
            cost: GiftCost::Stars(price),
            cheaper_at: cheaper_at(self, gift),
        })
    }

    fn gift_upgrade(
        &mut self,
        owner: PeerId,
        gift: &SavedStarGift,
        price: i64,
    ) -> Result<(), String> {
        let invoice = prepaid_upgrade_invoice(self, owner, gift)?;
        let what = format!("gift upgrade:{}", gift.gift_prepay_upgrade_hash);
        let shown = Shown::Price(CreditsAmount::stars(price));
        pay_for_answer(self, &what, invoice, shown, || {
            Ok(Trace::UpgradeForSomebody {
                to: to_data_peer(owner).0,
                spent: before_paying(self, price)?,
            })
        })?;
        Ok(())
    }

    fn create_gift_collection(
        &mut self,
        owner: PeerId,
        title: &str,
        gifts: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        let title = validate_collection_title(title).map_err(str::to_owned)?;
        let gifts = input_gifts(self, gifts)?;
        let request = build_create_star_gift_collection(input_peer(self, owner)?, title, gifts);
        Ok(gift_collection_from_tl(&invoke(self, request)?))
    }

    fn change_gift_collection(
        &mut self,
        owner: PeerId,
        collection: i32,
        title: Option<&str>,
        add: &[SavedStarGift],
        remove: &[SavedStarGift],
    ) -> Result<GiftCollection, String> {
        let title = title.map(validate_collection_title).transpose();
        let title = title.map_err(str::to_owned)?;
        let list = |gifts: &[SavedStarGift]| -> Result<_, String> {
            let gifts = input_gifts(self, gifts)?;
            Ok((!gifts.is_empty()).then_some(gifts))
        };
        let (add, remove) = (list(add)?, list(remove)?);
        let peer = input_peer(self, owner)?;
        let request = build_update_star_gift_collection(peer, collection, title, remove, add, None);
        Ok(gift_collection_from_tl(&invoke(self, request)?))
    }

    fn delete_gift_collection(&mut self, owner: PeerId, collection: i32) -> Result<(), String> {
        let request = build_delete_star_gift_collection(input_peer(self, owner)?, collection);
        invoke(self, request).and_then(agreed)
    }
}
