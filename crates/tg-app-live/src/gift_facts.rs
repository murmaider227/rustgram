//! Whom a gift can go to, what the gift box says about them, and offers for unique gifts.
//!
//! Ports `ChooseStarGiftRecipient`, `CanSendStarGiftTo`, `ShowStarGiftBox` and `SendOfferBuyGift`
//! (`boxes/star_gift_box.cpp`).

use tg_api::convert::{
    apply_tl_users_and_chats, input_peer_for, input_user_for, text_with_entities_to_tl,
};
use tg_data::{ChannelFlags, Peer, PeerId as DataPeerId};
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{
    MyUniqueType, build_get_unique_saved_star_gifts, build_send_star_gift_offer,
    saved_star_gifts_from_tl,
};
use tg_text::{EntityInText, TextWithEntities};
use tg_tl::{enums as tl_enums, functions as tl_fns};

use tg_app_core::payments::backend::{GiftBoxFacts, GiftRecipient, GiftRecipientKind};
use tg_app_core::payments::marketplace_backend::GiftOffer;
use tg_app_core::stand_in::types::PeerId;

use crate::convert::{from_data_peer, to_data_peer, ui_text_to_data_text};
use crate::money::{Paid, Trace, before_paying, pay_order_once};
use crate::session::LiveSession;

/// Service accounts nobody gives anything to: the notifications of Telegram and the codes.
const SERVICE_USERS: [u64; 3] = [333_000, 777_000, 1_271_266_957];

/// The list of `ChooseStarGiftRecipient`: oneself, the contacts by name, the channels that take
/// gifts (`CanSendStarGiftTo`).
pub(crate) fn gift_recipients(live: &LiveSession) -> Vec<GiftRecipient> {
    let mut list = live.read_session(|session| {
        let own = session.self_peer_id();
        let mut list = Vec::new();
        let mut add = |peer: &Peer, kind| {
            let username = match peer {
                Peer::User(user) => user.usernames.username(),
                Peer::Channel(channel) => channel.usernames.username(),
                Peer::Chat(_) => "",
            };
            list.push(GiftRecipient {
                peer_id: from_data_peer(peer.id()),
                name: peer.name().to_owned(),
                username: username.to_owned(),
                kind,
            });
        };
        if let Some(peer) = session.peer(own) {
            add(peer, GiftRecipientKind::Own);
        }
        for user in session.contacts() {
            let id = user.common.id;
            let is_person = !user.is_bot()
                && !user.is_inaccessible()
                && !SERVICE_USERS.contains(&user.user_id().0);
            if id != own
                && is_person
                && let Some(peer) = session.peer(id)
            {
                add(peer, GiftRecipientKind::Contact);
            }
        }
        for key in session.main_dialogs().iter() {
            let tg_data::DialogKey::History(id) = key else {
                continue;
            };
            if let Some(peer) = session.peer(*id)
                && let Peer::Channel(channel) = peer
                && peer.is_broadcast()
                && channel.flags.contains(ChannelFlags::STARGIFTS_AVAILABLE)
                && !channel.am_creator()
                && !channel.is_forbidden()
            {
                add(peer, GiftRecipientKind::Channel);
            }
        }
        list
    });
    list.sort_by_cached_key(|to| (to.kind, to.name.to_lowercase()));
    list
}

/// What a message to `peer` costs the account.
pub(crate) fn message_fee(live: &LiveSession, peer: DataPeerId) -> i64 {
    live.read_session(|session| match session.peer(peer) {
        Some(Peer::User(user)) => i64::from(user.stars_per_message),
        Some(Peer::Channel(channel)) => i64::from(channel.stars_per_message),
        _ => 0,
    })
}

/// Reads what the box needs to know. What is not known hides nothing: the server refuses then.
pub(crate) fn gift_box_facts(live: &LiveSession, recipient: DataPeerId) -> GiftBoxFacts {
    let own = live.read_session(tg_data::Session::self_peer_id);
    let mut facts = GiftBoxFacts {
        text_limit: live.config_number("stargifts_message_length_max", 255.0) as usize,
        ..GiftBoxFacts::default()
    };
    if recipient != own
        && let Some(user) = recipient.to_user()
    {
        let id = live.read_session(|s| input_user_for(s, user));
        let full = live.gift_request(tl_fns::users::GetFullUser { id });
        if let Ok(tl_enums::users::UserFull::UserFull(full)) = full {
            let tl_enums::UserFull::UserFull(info) = full.full_user;
            facts.takes_text = info.send_paid_messages_stars.unwrap_or(0) == 0;
            if let Some(tl_enums::DisallowedGiftsSettings::DisallowedGiftsSettings(no)) =
                info.disallowed_gifts
            {
                facts.no_unlimited = no.disallow_unlimited_stargifts;
                facts.no_limited = no.disallow_limited_stargifts;
                facts.no_unique = no.disallow_unique_stargifts;
            }
        }
    }
    if recipient != own {
        let request = build_get_unique_saved_star_gifts(
            tl_enums::InputPeer::Self_,
            MyUniqueType::OnlyOwned,
            "",
        );
        if let Ok(answer) = live.gift_request(request) {
            let tl_enums::payments::SavedStarGifts::SavedStarGifts(ref page) = answer;
            live.write_session(|s| apply_tl_users_and_chats(s, &page.users, &page.chats));
            crate::gift_stickers::register_saved_gift_stickers(live, &page.gifts);
            let page = saved_star_gifts_from_tl(&answer, own, true);
            crate::star_gifts::keep_saved_gifts(live, &page.list);
            facts.my_unique = page.list;
        }
    }
    live.read_session(|session| {
        let first_name = |id| match session.peer(id) {
            Some(Peer::User(user)) if !user.first_name.is_empty() => user.first_name.clone(),
            Some(peer) => peer.name().to_owned(),
            None => String::new(),
        };
        facts.short_name = first_name(recipient);
        facts.own_name = first_name(own);
        facts.is_channel = recipient.is_channel();
        facts.am_premium = session
            .peer(own)
            .and_then(Peer::as_user)
            .is_some_and(tg_data::User::is_premium);
    });
    facts
}

/// The text of a gift with its formatting; `None` without one.
pub(crate) fn text_of_gift(
    live: &LiveSession,
    text: &str,
    entities: &[EntityInText],
) -> Option<tl_enums::TextWithEntities> {
    if text.trim().is_empty() {
        return None;
    }
    let text = ui_text_to_data_text(&TextWithEntities {
        text: text.to_owned(),
        entities: entities.to_vec(),
    });
    Some(live.read_session(|session| text_with_entities_to_tl(&text, session)))
}

/// The peer the person chose: never looked up by its name.
pub(crate) fn known_input(live: &LiveSession, peer: PeerId) -> Result<tl_enums::InputPeer, String> {
    let id = to_data_peer(peer);
    live.read_session(|s| s.peer(id).map(|_| input_peer_for(s, id)))
        .filter(|input| !matches!(input, tl_enums::InputPeer::Empty))
        .ok_or_else(|| "The recipient of the gift is not known.".to_owned())
}

/// `SendOfferBuyGift`. The server takes the Stars at once and gives them back when the owner does
/// not agree, so it is kept like a payment.
pub(crate) fn offer_for_gift(live: &LiveSession, offer: &GiftOffer) -> Result<(), String> {
    let owner = to_data_peer(offer.owner);
    let peer = known_input(live, offer.owner)?;
    if message_fee(live, owner) != offer.fee {
        return Err("The price has changed. Nothing was paid.".to_owned());
    }
    let random_id = crate::payments::next_random_id(live);
    let made = pay_order_once(
        live,
        &format!("offer:{}", offer.slug),
        &format!("{offer:?}"),
        || {
            Ok(Trace::Offer {
                slug: offer.slug.clone(),
                owner: owner.0,
                spent: before_paying(live, offer.price)?,
            })
        },
        |limit| {
            let request = build_send_star_gift_offer(
                peer,
                offer.slug.as_str(),
                CreditsAmount::stars(offer.price),
                offer.duration,
                random_id,
                (offer.fee > 0).then_some(offer.fee),
            );
            crate::money::ask(live, request, limit)
        },
    )?;
    if let Paid::Now(updates) = made {
        let _ = live.apply_updates_to_session(&updates);
    }
    Ok(())
}

impl LiveSession {
    fn gift_request<R>(&self, request: R) -> Result<R::Return, String>
    where
        R: tg_tl::RemoteCall + Send + Sync + 'static,
        R::Return: Send + 'static,
    {
        crate::money::ask(self, request, crate::money::ASK_WITHIN)
    }
}
