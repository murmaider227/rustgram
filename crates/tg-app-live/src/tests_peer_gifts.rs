//! The gifts of a profile on a server that is slow, refuses, does not answer or asks another price:
//! a gift goes to the person that was chosen, once, and for the price that was shown.

use std::time::Duration;

use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::info::peer_gifts::{GiftCost, GiftPinned, ProfileGifts, UpgradeTerms, with_gifts};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error::payment_unknown_text;
use tg_data::{CollectibleId, PeerId as DataPeerId, UserId as DataUserId};
use tg_payments::star_gifts::{PeerGiftsFilter, SavedStarGift, saved_star_gift_from_tl};
use tg_tl::{Deserializable, enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::LiveSession;
use crate::convert::from_data_peer;
use crate::tests_money::{
    FRIEND, Server, add_person, change_entry, form, my_gifts, paid, saved_gift, session, spent,
    updates,
};
use crate::tests_payments_passport::sample_saved_gift_tl;
use crate::window_waits::{as_background, while_drawing};

type SendForm = tl_fns::payments::SendStarsForm;
type GetForm = tl_fns::payments::GetPaymentForm;
type Spent = tl_fns::payments::GetStarsTransactions;
type Transfer = tl_fns::payments::TransferStarGift;
type Upgrade = tl_fns::payments::UpgradeStarGift;
type Unique = tl_fns::payments::GetUniqueStarGift;
type SavedOne = tl_fns::payments::GetSavedStarGift;
type Saved = tl_fns::payments::GetSavedStarGifts;
type Messages = tl_fns::messages::GetMessages;

const OTHER: u64 = 6_001;
const SETTLED: Duration = Duration::from_millis(320);

fn person(id: u64) -> PeerId {
    from_data_peer(DataPeerId::from_user(DataUserId(id)))
}

fn own() -> PeerId {
    person(1)
}

fn parsed(gift: &tl_enums::SavedStarGift) -> SavedStarGift {
    saved_star_gift_from_tl(gift, DataPeerId::from_user(DataUserId(1)), true)
}

/// A unique gift that can be transferred.
fn unique_gift() -> SavedStarGift {
    parsed(&sample_saved_gift_tl(900, 77, "Star-12"))
}

/// The server says who has the unique gift now.
fn owned_by(server: &Server, user: u64) {
    let tl_enums::SavedStarGift::SavedStarGift(saved) = sample_saved_gift_tl(900, 77, "Star-12");
    let tl_enums::StarGift::Unique(mut gift) = saved.gift else {
        unreachable!();
    };
    gift.owner_id = Some(tl_enums::Peer::User(tl_types::PeerUser {
        user_id: user as i64,
    }));
    server.answers::<Unique>(&tl_enums::payments::UniqueStarGift::UniqueStarGift(
        tl_types::payments::UniqueStarGift {
            gift: tl_enums::StarGift::Unique(gift),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
}

fn found(server: &Server, gifts: Vec<tl_enums::SavedStarGift>) {
    server.answers::<SavedOne>(&tl_enums::payments::SavedStarGifts::SavedStarGifts(
        tl_types::payments::SavedStarGifts {
            count: gifts.len() as i32,
            chat_notifications_enabled: None,
            gifts,
            next_offset: None,
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
}

/// A server that asks `price` Stars and is paid.
fn shop(price: i64) -> Server {
    let server = Server::default();
    server.answers::<GetForm>(&form(price));
    server.answers::<SendForm>(&paid());
    server.answers::<Spent>(&spent(&["old"]));
    owned_by(&server, 1);
    server
}

fn with_other(server: &Server) -> LiveSession {
    let live = session(server);
    live.write_session(|s| add_person(s, OTHER, "Bob"));
    live
}

fn give(live: &mut LiveSession, to: u64, cost: GiftCost) -> Result<(), String> {
    live.transfer_gift(&unique_gift(), person(to), cost)
}

#[test]
fn a_transfer_goes_to_the_chosen_person_for_the_price_that_was_shown() {
    let _background = as_background();
    let server = shop(25);
    let mut live = session(&server);
    // Two others have the same name.
    live.write_session(|s| {
        for namesake in [4_000, 6_000] {
            add_person(s, namesake, "Ann");
        }
    });
    let cost = live.transfer_cost(&unique_gift(), person(FRIEND));
    assert_eq!(cost, Ok(GiftCost::Stars(25)));
    assert_eq!(server.times::<SendForm>(), 0, "asking pays nothing");
    for other in [26, 24] {
        server.answers::<GetForm>(&form(other));
        let told = give(&mut live, FRIEND, GiftCost::Stars(25)).expect_err("another price");
        assert!(told.contains(&other.to_string()), "{told}");
    }
    assert_eq!(server.times::<SendForm>(), 0, "nothing was paid");
    server.answers::<GetForm>(&form(25));
    give(&mut live, FRIEND, GiftCost::Stars(25)).expect("transferred");
    let sent = server.requests::<SendForm>();
    assert_eq!(sent.len(), 1);
    let sent = SendForm::from_bytes(&sent[0]).expect("decode");
    let tl_enums::InputInvoice::StarGiftTransfer(sent) = sent.invoice else {
        panic!("{:?}", sent.invoice);
    };
    let tl_enums::InputPeer::User(to) = sent.to_id else {
        panic!("{:?}", sent.to_id);
    };
    assert_eq!(to.user_id, FRIEND as i64);
    let tl_enums::InputSavedStarGift::User(gift) = sent.stargift else {
        panic!("{:?}", sent.stargift);
    };
    assert_eq!(gift.msg_id, 77);
}

#[test]
fn a_transfer_without_an_answer_is_not_paid_again_also_not_to_somebody_else() {
    let _background = as_background();
    let server = shop(25);
    let mut live = with_other(&server);
    server.is_silent_to::<SendForm>();
    let cost = GiftCost::Stars(25);
    let told = give(&mut live, FRIEND, cost).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    // It is still the own one: maybe the transfer is on its way.
    let told = give(&mut live, FRIEND, cost).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    let told = give(&mut live, OTHER, cost).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    // It went to the friend: Bob gets nothing, and that is said.
    owned_by(&server, FRIEND);
    let told = give(&mut live, OTHER, cost).expect_err("it is gone");
    assert!(told.contains("Nothing was paid for this one"), "{told}");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_transfer_that_arrived_without_an_answer_is_told_as_done() {
    let _background = as_background();
    let server = shop(25);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    assert!(give(&mut live, FRIEND, GiftCost::Stars(25)).is_err());
    owned_by(&server, FRIEND);
    give(&mut live, FRIEND, GiftCost::Stars(25)).expect("it was done the first time");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_transfer_that_did_not_happen_can_be_made_when_the_server_said_so() {
    let _background = as_background();
    let server = shop(25);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    assert!(give(&mut live, FRIEND, GiftCost::Stars(25)).is_err());
    std::thread::sleep(SETTLED);
    let told = give(&mut live, FRIEND, GiftCost::Stars(25)).expect_err("this click only asks");
    assert!(told.contains("did not go through"), "{told}");
    assert_eq!(server.times::<SendForm>(), 1);
    server.answers::<SendForm>(&paid());
    give(&mut live, FRIEND, GiftCost::Stars(25)).expect("transferred");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[test]
fn a_refused_transfer_can_be_tried_again() {
    let _background = as_background();
    let server = shop(25);
    let mut live = session(&server);
    server.refuses::<SendForm>(400, "BALANCE_TOO_LOW");
    let told = give(&mut live, FRIEND, GiftCost::Stars(25)).expect_err("refused");
    assert!(told.contains("BALANCE_TOO_LOW"), "{told}");
    server.answers::<SendForm>(&paid());
    give(&mut live, FRIEND, GiftCost::Stars(25)).expect("transferred");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[test]
fn a_free_transfer_happens_once_and_pays_nothing() {
    let _background = as_background();
    let server = shop(25);
    let mut live = with_other(&server);
    server.refuses::<GetForm>(400, "NO_PAYMENT_NEEDED");
    let cost = live.transfer_cost(&unique_gift(), person(FRIEND));
    assert_eq!(cost, Ok(GiftCost::Free));
    server.is_silent_to::<Transfer>();
    let told = give(&mut live, FRIEND, GiftCost::Free).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    let told = give(&mut live, OTHER, GiftCost::Free).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    assert_eq!(server.times::<Transfer>(), 1);
    owned_by(&server, FRIEND);
    give(&mut live, FRIEND, GiftCost::Free).expect("it was done");
    server.answers::<Transfer>(&updates());
    assert_eq!(server.times::<Transfer>(), 1);
    assert_eq!(server.times::<SendForm>(), 0);
}

#[test]
fn two_transfers_of_one_gift_do_not_run_side_by_side() {
    let _background = as_background();
    let server = shop(25);
    let live = with_other(&server);
    server.is_slow(true);
    let start = |mut live: LiveSession, to| {
        std::thread::spawn(move || {
            let _background = as_background();
            give(&mut live, to, GiftCost::Stars(25))
        })
    };
    let first = start(live.clone(), FRIEND);
    while server.times::<GetForm>() == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let second = start(live.clone(), OTHER).join().expect("second");
    assert!(second.expect_err("refused").contains("on its way"));
    server.is_slow(false);
    first.join().expect("first").expect("transferred");
    assert_eq!(server.times::<SendForm>(), 1);
}

/// A gift for 50 Stars that can become unique.
fn plain_gift() -> SavedStarGift {
    parsed(&saved_gift(55))
}

fn make_unique(live: &mut LiveSession, price: i64) -> Result<Option<String>, String> {
    live.upgrade_gift(&plain_gift(), true, GiftCost::Stars(price))
}

#[test]
fn an_upgrade_costs_what_was_shown() {
    let _background = as_background();
    let server = shop(700);
    let mut live = session(&server);
    let terms = live.upgrade_terms(&plain_gift());
    let shown = UpgradeTerms {
        cost: GiftCost::Stars(700),
        cheaper_at: None,
    };
    assert_eq!(terms, Ok(shown));
    server.answers::<GetForm>(&form(690));
    let told = make_unique(&mut live, 700).expect_err("cheaper now");
    assert!(told.contains("690"), "{told}");
    assert_eq!(server.times::<SendForm>(), 0);
    make_unique(&mut live, 690).expect("upgraded");
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("decode");
    let tl_enums::InputInvoice::StarGiftUpgrade(sent) = sent.invoice else {
        panic!("{:?}", sent.invoice);
    };
    assert!(sent.keep_original_details);
    assert_eq!(server.times::<Upgrade>(), 0);
}

#[test]
fn an_upgrade_without_an_answer_is_looked_up_by_the_gift() {
    let _background = as_background();
    let server = shop(700);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    found(&server, vec![saved_gift(55)]);
    let told = make_unique(&mut live, 700).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    std::thread::sleep(SETTLED);
    // The server does not tell: nobody knows, however long ago it was.
    server.refuses::<SavedOne>(500, "RPC_CALL_FAIL");
    let told = make_unique(&mut live, 700).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    found(&server, vec![sample_saved_gift_tl(900, 55, "Star-12")]);
    make_unique(&mut live, 700).expect("it is unique");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_upgrade_that_was_not_made_can_be_tried_again() {
    let _background = as_background();
    let server = shop(700);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    found(&server, vec![saved_gift(55)]);
    assert!(make_unique(&mut live, 700).is_err());
    std::thread::sleep(SETTLED);
    let told = make_unique(&mut live, 700).expect_err("this click only asks");
    assert!(told.contains("did not go through"), "{told}");
    server.answers::<SendForm>(&paid());
    make_unique(&mut live, 700).expect("upgraded");
    assert_eq!(server.times::<SendForm>(), 2);
}

/// The message a gift came with.
fn gift_message(upgraded: bool) -> tl_enums::messages::Messages {
    let user = |user_id| tl_enums::Peer::User(tl_types::PeerUser { user_id });
    let tl_enums::SavedStarGift::SavedStarGift(gift) = saved_gift(55);
    let action = tl_enums::MessageAction::StarGift(tl_types::MessageActionStarGift {
        name_hidden: false,
        saved: true,
        converted: false,
        upgraded,
        refunded: false,
        can_upgrade: true,
        prepaid_upgrade: false,
        upgrade_separate: false,
        auction_acquired: false,
        gift: gift.gift,
        message: None,
        convert_stars: None,
        upgrade_msg_id: upgraded.then_some(56),
        upgrade_stars: None,
        from_id: None,
        peer: None,
        saved_id: None,
        prepaid_upgrade_hash: None,
        gift_msg_id: None,
        to_id: None,
        gift_num: None,
    });
    let message = tl_enums::Message::Service(tl_types::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id: 55,
        from_id: None,
        peer_id: user(FRIEND as i64),
        saved_peer_id: None,
        reply_to: None,
        date: 1_765_000_000,
        action,
        reactions: None,
        ttl_period: None,
    });
    tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
        messages: vec![message],
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

#[test]
fn a_gift_that_got_another_number_is_looked_up_by_its_message() {
    let _background = as_background();
    let server = shop(700);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    // The number of the message leads to no gift any more.
    server.refuses::<SavedOne>(400, "STARGIFT_NOT_FOUND");
    server.answers::<Messages>(&gift_message(false));
    let told = make_unique(&mut live, 700).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    server.answers::<Messages>(&gift_message(true));
    make_unique(&mut live, 700).expect("the message says so");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_upgrade_of_a_gift_that_is_gone_shows_in_the_transactions() {
    let _background = as_background();
    let server = shop(50);
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    found(&server, Vec::new());
    server.answers::<Messages>(&tl_enums::messages::Messages::Messages(
        tl_types::messages::Messages {
            messages: Vec::new(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    assert!(make_unique(&mut live, 50).is_err());
    // A gift that was sent for the same price is no upgrade.
    server.answers::<Spent>(&spent(&["new", "old"]));
    let told = make_unique(&mut live, 50).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    let upgrade = change_entry(spent(&["new", "old"]), |entry| {
        entry.stargift_upgrade = true;
    });
    server.answers::<Spent>(&upgrade);
    make_unique(&mut live, 50).expect("it was paid");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_upgrade_the_sender_has_paid_costs_nothing() {
    let _background = as_background();
    let server = shop(700);
    let mut live = session(&server);
    let gift = SavedStarGift {
        stars_upgraded_by_sender: 500,
        ..plain_gift()
    };
    let terms = live.upgrade_terms(&gift).expect("terms");
    assert_eq!(terms.cost, GiftCost::Free);
    assert_eq!(server.times::<GetForm>(), 0);
    server.answers::<Upgrade>(&updates());
    live.upgrade_gift(&gift, false, terms.cost)
        .expect("upgraded");
    assert_eq!(server.times::<Upgrade>(), 1);
    assert_eq!(server.times::<SendForm>(), 0);
}

#[test]
fn an_upgrade_without_an_answer_is_known_after_a_restart() {
    let _background = as_background();
    let folder = tempfile::tempdir().expect("folder");
    let key = tg_crypto::AuthKey::new([0x4D; 256]);
    let key = tg_storage::cache::media_cache::derive_media_cache_key(&key, "data");
    let server = shop(700);
    let start = || {
        let live = session(&server);
        live.media_cache()
            .reopen_at_with_key(folder.path().join("cache"), key.clone())
            .expect("cache");
        live.attach_webview_tdata_dir(folder.path().to_owned(), None);
        live
    };
    server.is_silent_to::<SendForm>();
    found(&server, vec![saved_gift(55)]);
    let mut live = start();
    assert!(make_unique(&mut live, 700).is_err());
    drop(live);
    server.answers::<SendForm>(&paid());
    found(&server, vec![sample_saved_gift_tl(900, 55, "Star-12")]);
    let mut live = start();
    make_unique(&mut live, 700).expect("it was made before");
    assert_eq!(server.times::<SendForm>(), 1);
}

fn pinned(id: i64, is_pinned: bool) -> tl_enums::SavedStarGift {
    let gift = sample_saved_gift_tl(id, id as i32, "Star-1");
    let tl_enums::SavedStarGift::SavedStarGift(mut gift) = gift;
    gift.pinned_to_top = is_pinned;
    tl_enums::SavedStarGift::SavedStarGift(gift)
}

#[test]
fn a_pin_keeps_the_others_and_one_too_many_replaces_the_chosen_one() {
    let _background = as_background();
    type Pin = tl_fns::payments::ToggleStarGiftsPinnedToTop;
    let server = Server::default();
    let six: Vec<_> = (101..=106).map(|id| pinned(id, true)).collect();
    let mut all = six[..5].to_vec();
    all.push(pinned(900, false));
    my_gifts(&server, all);
    server.answers::<Pin>(&true);
    let mut live = session(&server);
    let gift = parsed(&pinned(900, false));
    let sent = || {
        let sent = server.requests::<Pin>();
        let sent = Pin::from_bytes(sent.last().expect("sent")).expect("decode");
        let number = |gift: &tl_enums::InputSavedStarGift| match gift {
            tl_enums::InputSavedStarGift::User(gift) => gift.msg_id,
            other => panic!("{other:?}"),
        };
        sent.stargift.iter().map(number).collect::<Vec<_>>()
    };
    let done = live.pin_gift(own(), &gift, None).expect("pinned");
    assert!(matches!(done, GiftPinned::Done));
    assert_eq!(sent(), [101, 102, 103, 104, 105, 900]);
    // The server has six pins, whatever the page shows.
    let mut all = six.clone();
    all.push(pinned(900, false));
    my_gifts(&server, all);
    let many = live.pin_gift(own(), &gift, None).expect("asks which one");
    let GiftPinned::TooMany(shown) = many else {
        panic!("the server allows six");
    };
    assert_eq!(shown.len(), 6);
    assert_eq!(server.times::<Pin>(), 1, "nothing was replaced");
    let old = parsed(&six[2]);
    live.pin_gift(own(), &gift, Some(&old)).expect("pinned");
    assert_eq!(sent(), [101, 102, 104, 105, 106, 900]);
    live.unpin_gift(own(), &old).expect("unpinned");
    assert_eq!(sent(), [101, 102, 104, 105, 106]);
}

#[test]
fn the_next_part_of_the_gifts_starts_where_the_last_one_ended() {
    let _background = as_background();
    let server = Server::default();
    let part = |next: Option<&str>| {
        tl_enums::payments::SavedStarGifts::SavedStarGifts(tl_types::payments::SavedStarGifts {
            count: 120,
            chat_notifications_enabled: None,
            gifts: vec![saved_gift(1)],
            next_offset: next.map(str::to_owned),
            chats: Vec::new(),
            users: Vec::new(),
        })
    };
    server.answers::<Saved>(&part(Some("abc")));
    let mut live = session(&server);
    let filter = PeerGiftsFilter {
        skip_unique: true,
        collection_id: Some(4),
        ..PeerGiftsFilter::default()
    };
    let slice = live.gifts_slice(own(), &filter, "").expect("gifts");
    assert_eq!((slice.next.as_deref(), slice.total), (Some("abc"), 120));
    server.answers::<Saved>(&part(None));
    let slice = live.gifts_slice(own(), &filter, "abc").expect("gifts");
    assert_eq!(slice.next, None);
    let asked = Saved::from_bytes(&server.requests::<Saved>()[1]).expect("decode");
    assert_eq!(
        (asked.offset.as_str(), asked.collection_id),
        ("abc", Some(4))
    );
    assert!(asked.exclude_unique && !asked.exclude_unlimited);
}

#[test]
fn a_gift_that_is_worn_is_the_own_status_at_once() {
    let _background = as_background();
    type Status = tl_fns::account::UpdateEmojiStatus;
    let server = Server::default();
    server.answers::<Status>(&true);
    let mut live = session(&server);
    let gift = unique_gift().info.unique.expect("unique");
    live.wear_gift(own(), Some(&gift)).expect("worn");
    assert_eq!(live.gift_rights(own()).worn, Some(CollectibleId(900)));
    server.refuses::<Status>(400, "PREMIUM_ACCOUNT_REQUIRED");
    assert!(live.wear_gift(own(), None).is_err());
    assert_eq!(live.gift_rights(own()).worn, Some(CollectibleId(900)));
    server.answers::<Status>(&true);
    live.wear_gift(own(), None).expect("taken off");
    assert_eq!(live.gift_rights(own()).worn, None);
}

#[test]
fn only_the_own_profile_can_be_changed() {
    let live = session(&Server::default());
    let mine = live.gift_rights(own());
    assert!(mine.is_self && mine.manage && mine.transfer && mine.wear);
    let friend = live.gift_rights(person(FRIEND));
    assert!(!friend.manage && !friend.transfer && !friend.wear);
}

#[test]
fn the_window_goes_on_while_a_gift_is_transferred() {
    let server = shop(25);
    let mut live = session(&server);
    server.is_slow(true);
    let later = while_drawing(|| {
        let rights = with_gifts(&mut live, |gifts| gifts.gift_rights(own()));
        assert!(rights.is_some_and(|rights| rights.manage));
        let later = Later::ask(&mut live, None, |backend| {
            with_gifts(backend, |gifts| {
                gifts.transfer_gift(&unique_gift(), person(FRIEND), GiftCost::Stars(25))
            })
        });
        assert_eq!(later.poll(&live), Progress::Waiting);
        later
    });
    server.is_slow(false);
    assert!(live.wait_box_work(Duration::from_secs(10)));
    assert_eq!(later.poll(&live), Progress::Done(Some(Ok(()))));
    assert_eq!(server.times::<SendForm>(), 1);
    let _: &dyn InfoBackend = &live;
}

#[test]
fn dragged_pins_and_gifts_reach_the_server_in_their_new_order() {
    let _background = as_background();
    type Pin = tl_fns::payments::ToggleStarGiftsPinnedToTop;
    type Change = tl_fns::payments::UpdateStarGiftCollection;
    let server = Server::default();
    // One pin came from another device since the page was read.
    let all = (101..=104).map(|id| pinned(id, true)).collect();
    my_gifts(&server, all);
    server.answers::<Pin>(&true);
    let mut live = session(&server);
    let number = |gift: &tl_enums::InputSavedStarGift| match gift {
        tl_enums::InputSavedStarGift::User(gift) => gift.msg_id,
        other => panic!("{other:?}"),
    };
    let order = [103, 101, 102].map(|id| parsed(&pinned(id, true)));
    live.reorder_pinned_gifts(own(), &order).expect("done");
    let sent = Pin::from_bytes(&server.requests::<Pin>()[0]).expect("decode");
    let sent: Vec<i32> = sent.stargift.iter().map(number).collect();
    assert_eq!(sent, [103, 101, 102, 104], "no pin is lost");

    server.answers::<Change>(&tl_enums::StarGiftCollection::StarGiftCollection(
        tl_types::StarGiftCollection {
            collection_id: 4,
            title: "Red".to_owned(),
            icon: None,
            gifts_count: 3,
            hash: 0,
        },
    ));
    live.reorder_collection_gifts(own(), 4, &order)
        .expect("done");
    let sent = Change::from_bytes(&server.requests::<Change>()[0]).expect("decode");
    let sent: Vec<i32> = sent.order.iter().flatten().map(number).collect();
    assert_eq!(sent, [103, 101, 102]);
}

#[test]
fn an_upgrade_for_somebody_else_is_paid_once_for_the_price_that_was_shown() {
    let _background = as_background();
    let server = shop(50);
    let mut live = session(&server);
    let mut gift = plain_gift();
    let owner = person(FRIEND);
    assert!(live.gift_upgrade(owner, &gift, 50).is_err(), "no hash");
    gift.gift_prepay_upgrade_hash = "hash".to_owned();
    let terms = live.gifted_upgrade_terms(owner, &gift).expect("terms");
    assert_eq!(terms.cost, GiftCost::Stars(50));
    let told = live.gift_upgrade(owner, &gift, 40).expect_err("dearer");
    assert!(told.contains("Nothing was paid"), "{told}");
    assert_eq!(server.times::<SendForm>(), 0);
    server.is_silent_to::<SendForm>();
    assert!(live.gift_upgrade(owner, &gift, 50).is_err());
    // An upgrade of an own gift for the same price says nothing about this one.
    let own = change_entry(spent(&["new", "old"]), |entry| {
        entry.stargift_upgrade = true;
    });
    server.answers::<Spent>(&own);
    let told = live.gift_upgrade(owner, &gift, 50).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    let entry = change_entry(spent(&["new", "old"]), |entry| {
        entry.stargift_prepaid_upgrade = true;
    });
    server.answers::<Spent>(&entry);
    live.gift_upgrade(owner, &gift, 50).expect("it was paid");
    assert_eq!(server.times::<SendForm>(), 1);
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("a request");
    let tl_enums::InputInvoice::StarGiftPrepaidUpgrade(invoice) = sent.invoice else {
        panic!("an upgrade for somebody");
    };
    assert_eq!(invoice.hash, "hash");
    assert!(matches!(
        invoice.peer,
        tl_enums::InputPeer::User(to) if to.user_id == FRIEND as i64
    ));
}

#[test]
fn a_gift_theme_is_set_by_the_name_of_the_gift() {
    let _background = as_background();
    type Theme = tl_fns::messages::SetChatTheme;
    let server = Server::default();
    server.answers::<Theme>(&updates());
    let mut live = session(&server);
    live.set_gift_theme(person(FRIEND), "Star-12").expect("set");
    let sent = Theme::from_bytes(&server.requests::<Theme>()[0]).expect("decode");
    assert!(matches!(
        sent.theme,
        tl_enums::InputChatTheme::UniqueGift(gift) if gift.slug == "Star-12"
    ));
    let friend = DataPeerId::from_user(DataUserId(FRIEND));
    let token = live.read_session(|s| s.peer(friend).map(|p| p.common().theme_token.clone()));
    assert_eq!(token.as_deref(), Some("Star-12"));
}
