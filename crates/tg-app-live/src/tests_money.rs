//! What costs money is paid once and for the price that was shown, also with a slow server, a
//! refusal, no answer, a second click and "Try again".

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tg_api::{DcId, InvocationError, RpcClient, RpcError};
use tg_data::{
    Channel, ChannelFlags, ChannelId, LoadedStatus, PeerId as DataPeerId, PeerUpdateFlags, Session,
    User, UserId as DataUserId,
};
use tg_payments::credits::CreditsAmount;
use tg_session::SessionRuntime;
use tg_tl::{
    Deserializable, Identifiable, RemoteCall, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use crate::LiveSession;
use crate::convert::from_data_peer;
use crate::window_waits::{as_background, while_drawing};
use tg_app_core::payments::backend::{GiftOrder, PaymentsBackend, ask_payments};
use tg_app_core::payments::marketplace_backend::StarGiftsMarketplaceBackend;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::payment_unknown_text;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};

pub(super) const FRIEND: u64 = 5_001;
const SHOP: u64 = 600;
const SOON: Duration = Duration::from_secs(10);

type Answer = Result<Vec<u8>, InvocationError>;
type Asked = Vec<(u32, Vec<u8>)>;

/// Answers every request of a kind the same way.
#[derive(Clone, Default)]
pub(super) struct Server {
    answers: Arc<Mutex<HashMap<u32, Answer>>>,
    asked: Arc<Mutex<Asked>>,
    /// Kinds that are never answered.
    silent: Arc<Mutex<Vec<u32>>>,
    /// Once a request of the first kind came, the second kind is answered so.
    then: Arc<Mutex<Vec<(u32, u32, Answer)>>>,
    /// Requests wait for their answers while this is set.
    slow: Arc<AtomicBool>,
    /// By so many seconds its clock is ahead of the one here.
    ahead: Arc<std::sync::atomic::AtomicI64>,
}

impl Server {
    pub(super) fn answers<F: Identifiable>(&self, answer: &impl Serializable) {
        let answer = Ok(answer.to_bytes());
        self.silent
            .lock()
            .unwrap()
            .retain(|c| *c != F::CONSTRUCTOR_ID);
        let mut answers = self.answers.lock().unwrap();
        answers.insert(F::CONSTRUCTOR_ID, answer);
    }

    /// From the first request of the kind `A` on, `B` is answered so.
    pub(super) fn answers_after<A: Identifiable, B: Identifiable>(
        &self,
        answer: &impl Serializable,
    ) {
        let then = (A::CONSTRUCTOR_ID, B::CONSTRUCTOR_ID, Ok(answer.to_bytes()));
        self.then.lock().unwrap().push(then);
    }

    pub(super) fn refuses<F: Identifiable>(&self, code: i32, name: &str) {
        let error = InvocationError::Rpc(RpcError::new(code, name));
        let mut answers = self.answers.lock().unwrap();
        answers.insert(F::CONSTRUCTOR_ID, Err(error));
    }

    /// Requests of this kind end without an answer.
    pub(super) fn drops<F: Identifiable>(&self) {
        self.answers.lock().unwrap().remove(&F::CONSTRUCTOR_ID);
    }

    pub(super) fn is_silent_to<F: Identifiable>(&self) {
        self.silent.lock().unwrap().push(F::CONSTRUCTOR_ID);
    }

    pub(super) fn is_slow(&self, slow: bool) {
        self.slow.store(slow, Ordering::Release);
    }

    pub(super) fn is_ahead_by(&self, seconds: i64) {
        self.ahead.store(seconds, Ordering::Release);
    }

    pub(super) fn times<F: Identifiable>(&self) -> usize {
        self.requests::<F>().len()
    }

    pub(super) fn requests<F: Identifiable>(&self) -> Vec<Vec<u8>> {
        let asked = self.asked.lock().unwrap();
        let of_kind = asked.iter().filter(|(c, _)| *c == F::CONSTRUCTOR_ID);
        of_kind.map(|(_, bytes)| bytes.clone()).collect()
    }
}

impl RpcClient for Server {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        let bytes = req.to_bytes();
        let ctor = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        self.asked.lock().unwrap().push((ctor, bytes));
        for (_, kind, answer) in self.then.lock().unwrap().extract_if(.., |t| t.0 == ctor) {
            self.answers.lock().unwrap().insert(kind, answer);
        }
        if self.silent.lock().unwrap().contains(&ctor) {
            std::future::pending::<()>().await;
        }
        while self.slow.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let answer = self.answers.lock().unwrap().get(&ctor).cloned();
        let raw = answer.unwrap_or(Err(InvocationError::Dropped))?;
        R::Return::from_bytes(&raw).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _dc: DcId,
        req: &R,
    ) -> Result<R::Return, Self::Error> {
        self.invoke(req).await
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _dc_id: DcId) {}

    fn server_time_shift(&self) -> i64 {
        self.ahead.load(Ordering::Acquire)
    }
}

pub(super) fn add_person(session: &mut Session, id: u64, name: &str) {
    let mut user = User::new(DataUserId(id), id == 1);
    user.first_name = name.to_owned();
    user.common.name = name.to_owned();
    user.common.loaded_status = LoadedStatus::Full;
    user.access_hash = id * 1_000 + 7;
    session.upsert_user(user, PeerUpdateFlags::NAME);
}

/// A session with a friend and a channel, on `server`.
pub(super) fn session(server: &Server) -> LiveSession {
    let rpc = crate::ErasedRpcClient::new(server.clone());
    let config = crate::tests_reply_targets::test_runtime_config();
    let runtime = SessionRuntime::start(DataUserId(1), rpc, config).expect("runtime");
    let live = LiveSession::new(Arc::new(runtime), 1);
    live.write_session(|s| {
        add_person(s, 1, "Me");
        add_person(s, FRIEND, "Ann");
        let mut shop = Channel::new(ChannelId(SHOP));
        shop.common.name = "Shop".to_owned();
        shop.common.loaded_status = LoadedStatus::Full;
        shop.access_hash = 22;
        shop.flags = ChannelFlags::BROADCAST;
        s.upsert_channel(shop, PeerUpdateFlags::NAME);
    });
    // Tests of a server that does not answer do not wait for the real time limit.
    let _ = live
        .chat_actions
        .answer_within
        .set(Duration::from_millis(300));
    live
}

pub(super) fn updates() -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_765_000_000,
        seq: 0,
    })
}

pub(super) fn paid() -> tl_enums::payments::PaymentResult {
    tl_enums::payments::PaymentResult::PaymentResult(tl_types::payments::PaymentResult {
        updates: updates(),
    })
}

fn invoice(price: i64) -> tl_enums::Invoice {
    tl_enums::Invoice::Invoice(tl_types::Invoice {
        test: false,
        name_requested: false,
        phone_requested: false,
        email_requested: false,
        shipping_address_requested: false,
        flexible: false,
        phone_to_provider: false,
        email_to_provider: false,
        recurring: false,
        currency: "XTR".to_owned(),
        prices: vec![tl_enums::LabeledPrice::LabeledPrice(
            tl_types::LabeledPrice {
                label: "Price".to_owned(),
                amount: price,
            },
        )],
        max_tip_amount: None,
        suggested_tip_amounts: None,
        terms_url: None,
        subscription_period: None,
    })
}

pub(super) fn form(price: i64) -> tl_enums::payments::PaymentForm {
    tl_enums::payments::PaymentForm::StarGift(tl_types::payments::PaymentFormStarGift {
        form_id: 77,
        invoice: invoice(price),
    })
}

pub(super) fn post_form(price: i64) -> tl_enums::payments::PaymentForm {
    tl_enums::payments::PaymentForm::Stars(tl_types::payments::PaymentFormStars {
        form_id: 78,
        bot_id: 1,
        title: "Post".to_owned(),
        description: String::new(),
        photo: None,
        invoice: invoice(price),
        users: Vec::new(),
    })
}

/// The transactions: gifts for 50 Stars with these ids.
pub(super) fn spent(gifts: &[&str]) -> tl_enums::payments::StarsStatus {
    let stars =
        |amount| tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount { amount, nanos: 0 });
    let gift = tl_enums::StarGift::StarGift(gift_tl());
    let entry = |id: &&str| {
        tl_enums::StarsTransaction::StarsTransaction(tl_types::StarsTransaction {
            refund: false,
            pending: false,
            failed: false,
            gift: false,
            reaction: false,
            stargift_upgrade: false,
            business_transfer: false,
            stargift_resale: false,
            posts_search: false,
            stargift_prepaid_upgrade: false,
            stargift_drop_original_details: false,
            phonegroup_message: false,
            stargift_auction_bid: false,
            offer: false,
            id: (*id).to_owned(),
            amount: stars(-50),
            date: 1_765_000_000,
            peer: tl_enums::StarsTransactionPeer::Fragment,
            title: None,
            description: None,
            photo: None,
            transaction_date: None,
            transaction_url: None,
            bot_payload: None,
            msg_id: None,
            extended_media: None,
            subscription_period: None,
            giveaway_post_id: None,
            stargift: Some(gift.clone()),
            floodskip_number: None,
            starref_commission_permille: None,
            starref_peer: None,
            starref_amount: None,
            paid_messages: None,
            premium_gift_months: None,
            ads_proceeds_from_date: None,
            ads_proceeds_to_date: None,
        })
    };
    tl_enums::payments::StarsStatus::StarsStatus(tl_types::payments::StarsStatus {
        balance: stars(1_000),
        subscriptions: None,
        subscriptions_next_offset: None,
        subscriptions_missing_balance: None,
        history: Some(gifts.iter().map(entry).collect()),
        next_offset: None,
        chats: Vec::new(),
        users: Vec::new(),
    })
}

pub(super) fn gift_tl() -> tl_types::StarGift {
    tl_types::StarGift {
        limited: false,
        sold_out: false,
        birthday: false,
        require_premium: false,
        limited_per_user: false,
        peer_color_available: false,
        auction: false,
        new: false,
        id: 9,
        sticker: tl_enums::Document::Empty(tl_types::DocumentEmpty { id: 1 }),
        stars: 50,
        availability_remains: None,
        availability_total: None,
        availability_resale: None,
        convert_stars: 40,
        first_sale_date: None,
        last_sale_date: None,
        upgrade_stars: None,
        resell_min_stars: None,
        title: None,
        released_by: None,
        per_user_total: None,
        per_user_remains: None,
        locked_until_date: None,
        auction_slug: None,
        gifts_per_round: None,
        auction_start_date: None,
        upgrade_variants: None,
        background: None,
    }
}

fn friend() -> PeerId {
    from_data_peer(DataPeerId::from_user(DataUserId(FRIEND)))
}

fn order() -> GiftOrder {
    GiftOrder {
        gift_id: 9,
        recipient: "Ann".to_owned(),
        recipient_id: Some(friend()),
        message: "For you".to_owned(),
        entities: Vec::new(),
        hide_name: false,
        include_upgrade: false,
        price: 50,
    }
}

type SendForm = tl_fns::payments::SendStarsForm;
type GetForm = tl_fns::payments::GetPaymentForm;
type Spent = tl_fns::payments::GetStarsTransactions;

fn gift_shop() -> Server {
    let server = Server::default();
    server.answers::<GetForm>(&form(50));
    server.answers::<Spent>(&spent(&["old"]));
    server.answers::<SendForm>(&paid());
    server
}

#[test]
fn a_gift_is_sent_for_the_price_of_the_button_only() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    for other in [51, 49] {
        server.answers::<GetForm>(&form(other));
        let error = live.send_star_gift(&order()).expect_err("another price");
        assert!(error.contains(&other.to_string()), "{error}");
    }
    assert_eq!(server.times::<SendForm>(), 0, "nothing was paid");
    server.answers::<GetForm>(&form(50));
    live.send_star_gift(&order()).expect("sent");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_gift_goes_to_the_person_of_the_box_and_not_to_a_namesake() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    live.write_session(|s| {
        for namesake in [4_000, 6_000] {
            add_person(s, namesake, "Ann");
        }
    });
    live.send_star_gift(&order()).expect("sent");
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("decode");
    let tl_enums::InputInvoice::StarGift(gift) = sent.invoice else {
        panic!("{:?}", sent.invoice);
    };
    let tl_enums::InputPeer::User(to) = gift.peer else {
        panic!("{:?}", gift.peer);
    };
    assert_eq!(to.user_id, FRIEND as i64);
}

#[test]
fn a_refused_gift_can_be_sent_again() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.refuses::<SendForm>(400, "BALANCE_TOO_LOW");
    let error = live.send_star_gift(&order()).expect_err("refused");
    assert!(error.contains("BALANCE_TOO_LOW"), "{error}");
    server.answers::<SendForm>(&paid());
    live.send_star_gift(&order()).expect("sent");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[test]
fn a_gift_without_an_answer_is_never_sent_by_the_next_click() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    let told = live.send_star_gift(&order()).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());

    // It is not in the transactions: maybe it is still on its way.
    let told = live.send_star_gift(&order()).expect_err("not known yet");
    assert_eq!(told, payment_unknown_text());
    // The server does not tell either.
    server.refuses::<Spent>(500, "RPC_CALL_FAIL");
    let told = live.send_star_gift(&order()).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
    assert_eq!(server.times::<SendForm>(), 1, "it was sent once");

    // It went through after all.
    server.answers::<Spent>(&spent(&["new", "old"]));
    live.send_star_gift(&order())
        .expect("it was sent the first time");
    assert_eq!(server.times::<SendForm>(), 1, "and not once more");

    // The next one is another gift.
    server.answers::<SendForm>(&paid());
    live.send_star_gift(&order()).expect("sent");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[test]
fn a_gift_that_was_not_paid_can_be_sent_when_the_server_said_so() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    assert!(live.send_star_gift(&order()).is_err());
    std::thread::sleep(Duration::from_millis(320));
    let told = live
        .send_star_gift(&order())
        .expect_err("this click only asks");
    assert!(told.contains("did not go through"), "{told}");
    assert_eq!(server.times::<SendForm>(), 1);
    server.answers::<SendForm>(&paid());
    live.send_star_gift(&order()).expect("sent");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[test]
fn a_gift_that_arrived_without_an_answer_is_called_sent() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    // The connection breaks while the server sends the gift.
    server.refuses::<SendForm>(-503, "Timeout");
    let watched = server.clone();
    let helper = std::thread::spawn(move || {
        while watched.times::<SendForm>() == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        watched.answers::<Spent>(&spent(&["new", "old"]));
    });
    let first = live.send_star_gift(&order());
    helper.join().expect("helper");
    if first.is_err() {
        // The transactions were read a moment too early; the next click finds it.
        live.send_star_gift(&order()).expect("found");
    }
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_gift_is_not_sent_when_nobody_could_tell_later_whether_it_was() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.refuses::<Spent>(500, "RPC_CALL_FAIL");
    assert!(live.send_star_gift(&order()).is_err());
    assert_eq!(server.times::<SendForm>(), 0);
}

#[test]
fn two_payments_for_one_thing_do_not_run_side_by_side() {
    let _background = as_background();
    let server = gift_shop();
    let live = session(&server);
    server.is_slow(true);
    let send = |mut live: LiveSession| {
        std::thread::spawn(move || {
            let _background = as_background();
            live.send_star_gift(&order())
        })
    };
    let first = send(live.clone());
    while server.times::<GetForm>() == 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let second = send(live.clone()).join().expect("second");
    assert!(second.expect_err("refused").contains("on its way"));
    server.is_slow(false);
    first.join().expect("first").expect("sent");
    assert_eq!(server.times::<SendForm>(), 1);
}

fn message(media: tl_enums::MessageMedia) -> tl_enums::messages::Messages {
    let mut message = crate::tests_reply_targets::tl_message(
        5,
        tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: SHOP as i64,
        }),
        FRIEND as i64,
        "",
        None,
    );
    if let tl_enums::Message::Message(message) = &mut message {
        message.media = Some(media);
    }
    tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
        inexact: false,
        pts: 1,
        count: 1,
        offset_id_offset: None,
        messages: vec![message],
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

fn locked(is_locked: bool) -> tl_enums::MessageMedia {
    let part = if is_locked {
        tl_enums::MessageExtendedMedia::Preview(tl_types::MessageExtendedMediaPreview {
            w: None,
            h: None,
            thumb: None,
            video_duration: None,
        })
    } else {
        tl_enums::MessageExtendedMedia::MessageExtendedMedia(tl_types::MessageExtendedMedia {
            media: Box::new(tl_enums::MessageMedia::Empty),
        })
    };
    tl_enums::MessageMedia::PaidMedia(tl_types::MessageMediaPaidMedia {
        stars_amount: 50,
        extended_media: vec![part],
    })
}

#[test]
fn a_paid_post_without_an_answer_is_looked_at_and_not_paid_again() {
    let _background = as_background();
    type Look = tl_fns::channels::GetMessages;
    let server = Server::default();
    let mut live = session(&server);
    let shop = from_data_peer(DataPeerId::from_channel(ChannelId(SHOP)));
    live.set_paid_media_target(shop, MsgId(5));
    server.answers::<GetForm>(&post_form(50));
    server.is_silent_to::<SendForm>();
    server.answers::<Look>(&message(locked(true)));
    let told = live.confirm_paid_media(1, 50).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    server.answers::<Look>(&message(locked(false)));
    live.confirm_paid_media(1, 50).expect("it is open");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_invoice_link_without_an_answer_is_asked_about_and_not_paid_again() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<GetForm>(&post_form(50));
    live.load_checkout_form("slug").expect("form");
    server.is_silent_to::<SendForm>();
    let pay = |live: &mut LiveSession| live.submit_payment_form("slug", 78, None, 0, "", false);
    assert_eq!(
        pay(&mut live).expect_err("no answer"),
        payment_unknown_text()
    );
    assert_eq!(
        pay(&mut live).expect_err("not known"),
        payment_unknown_text()
    );
    server.refuses::<GetForm>(400, "INVOICE_ALREADY_PAID");
    pay(&mut live).expect("it was paid the first time");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_bid_and_a_resold_gift_have_the_price_of_the_button() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<SendForm>(&paid());
    server.answers::<GetForm>(&form(700));
    let buy = |live: &mut LiveSession, stars| {
        live.buy_resale_star_gift("Gem-1", "", CreditsAmount::stars(stars), "")
    };
    assert!(buy(&mut live, 650).is_err());
    assert!(buy(&mut live, 750).is_err());
    assert!(
        live.buy_resale_star_gift("Gem-1", "", CreditsAmount::ton(700), "")
            .is_err(),
        "Stars are not TON"
    );
    assert!(
        live.place_auction_bid(9, 650, false, false, "", "")
            .is_err()
    );
    assert_eq!(server.times::<SendForm>(), 0);
    buy(&mut live, 700).expect("bought");
    // Raising a bid costs the difference.
    live.place_auction_bid(9, 900, true, false, "", "")
        .expect("raised");
    assert_eq!(server.times::<SendForm>(), 2);
}

#[derive(Default)]
struct View {
    work: ViewWork<Self>,
    told: Vec<String>,
}

impl HasWork for View {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }
}

fn click(view: &mut View, live: &mut LiveSession) {
    let note = ask_payments(
        view,
        live,
        Asks::Payment,
        "send",
        |backend| backend.send_star_gift(&order()),
        |view, sent| {
            view.told.push(sent.unwrap_or_else(|raw| raw));
            None
        },
    );
    assert_eq!(note, None);
}

#[test]
fn the_window_goes_on_while_a_gift_is_sent_and_two_clicks_send_one() {
    let server = gift_shop();
    let mut live = session(&server);
    let other = session(&Server::default());
    server.is_slow(true);
    let mut view = View::default();
    let mut elsewhere = View::default();
    while_drawing(|| {
        click(&mut view, &mut live);
        click(&mut view, &mut live);
        assert!(view.settle().is_empty());
        assert!(view.told.is_empty());
        // Another account is not told.
        assert!(elsewhere.settle().is_empty() && !elsewhere.work.is_busy());
        assert!(other.wait_box_work(Duration::ZERO));
    });
    server.is_slow(false);
    assert!(live.wait_box_work(SOON));
    view.settle();
    assert_eq!(view.told, ["Sent Star Gift #9."]);
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_box_that_waits_its_turn_pays_for_its_own_post() {
    let server = Server::default();
    let mut live = session(&server);
    let shop = from_data_peer(DataPeerId::from_channel(ChannelId(SHOP)));
    server.answers::<GetForm>(&post_form(50));
    server.answers::<SendForm>(&paid());
    let mut view = View::default();
    while_drawing(|| {
        live.set_paid_media_target(shop, MsgId(5));
        let unlock = |backend: &mut dyn PaymentsBackend| {
            // The next post is opened before this one is asked about.
            std::thread::sleep(Duration::from_millis(50));
            backend.confirm_paid_media(1, 50).map(|_| "open".to_owned())
        };
        let tell = |view: &mut View, open: Result<String, String>| {
            view.told.push(open.unwrap_or_else(|raw| raw));
            None
        };
        ask_payments(&mut view, &mut live, Asks::Payment, "post", unlock, tell);
        live.set_paid_media_target(shop, MsgId(6));
    });
    assert!(live.wait_box_work(SOON));
    view.settle();
    assert_eq!(view.told, ["open"]);
    let asked = server.requests::<GetForm>().remove(0);
    let form = GetForm::from_bytes(&asked).expect("form");
    let tl_enums::InputInvoice::Message(invoice) = form.invoice else {
        panic!("not a post");
    };
    assert_eq!(invoice.msg_id, 5);
}

/// Changes the first entry of the transactions.
pub(super) fn change_entry(
    mut status: tl_enums::payments::StarsStatus,
    change: impl FnOnce(&mut tl_types::StarsTransaction),
) -> tl_enums::payments::StarsStatus {
    let tl_enums::payments::StarsStatus::StarsStatus(list) = &mut status;
    let tl_enums::StarsTransaction::StarsTransaction(entry) =
        &mut list.history.as_mut().expect("entries")[0];
    change(entry);
    status
}

fn paid_to(user: u64) -> tl_enums::StarsTransactionPeer {
    let peer = tl_enums::Peer::User(tl_types::PeerUser {
        user_id: user as i64,
    });
    tl_enums::StarsTransactionPeer::StarsTransactionPeer(tl_types::StarsTransactionPeer { peer })
}

#[test]
fn a_gift_for_somebody_else_or_of_another_kind_is_not_taken_for_the_unknown_one() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    // Another gift for 50 Stars was sent meanwhile, from a phone.
    let to_another = change_entry(spent(&["new", "old"]), |entry| entry.peer = paid_to(4_000));
    let of_another_kind = change_entry(spent(&["new", "old"]), |entry| {
        let gift = tl_types::StarGift {
            id: 10,
            ..gift_tl()
        };
        entry.stargift = Some(tl_enums::StarGift::StarGift(gift));
        entry.peer = paid_to(FRIEND);
    });
    assert!(live.send_star_gift(&order()).is_err());
    for other in [to_another, of_another_kind] {
        server.answers::<Spent>(&other);
        let told = live.send_star_gift(&order()).expect_err("it was not sent");
        assert_eq!(told, payment_unknown_text());
    }
    let own = change_entry(spent(&["new", "old"]), |entry| entry.peer = paid_to(FRIEND));
    server.answers::<Spent>(&own);
    live.send_star_gift(&order()).expect("it was sent");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_gift_that_many_payments_followed_is_not_called_unpaid() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    assert!(live.send_star_gift(&order()).is_err());
    std::thread::sleep(Duration::from_millis(320));
    // Fifty newer entries hide the gift: the page holds none from before the payment.
    let mut page = change_entry(spent(&["other"]), |entry| entry.stargift = None);
    let tl_enums::payments::StarsStatus::StarsStatus(list) = &mut page;
    list.next_offset = Some("more".to_owned());
    server.answers::<Spent>(&page);
    let told = live.send_star_gift(&order()).expect_err("not known");
    assert_eq!(told, payment_unknown_text());
}

#[test]
fn an_older_gift_at_the_end_of_the_list_is_not_the_unknown_one() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    // An entry above it is gone, so that the list shows one more of the old ones.
    server.answers::<Spent>(&spent(&["old", "older"]));
    assert!(live.send_star_gift(&order()).is_err());
    server.answers::<Spent>(&spent(&["older", "oldest"]));
    let told = live.send_star_gift(&order()).expect_err("it was not sent");
    assert_eq!(told, payment_unknown_text());
}

#[test]
fn a_link_that_can_be_paid_again_is_not_called_unpaid() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    server.answers::<GetForm>(&post_form(50));
    server.answers::<Spent>(&spent(&["old"]));
    live.load_checkout_form("slug").expect("form");
    server.is_silent_to::<SendForm>();
    let pay = |live: &mut LiveSession| live.submit_payment_form("slug", 78, None, 0, "", false);
    assert!(pay(&mut live).is_err());
    std::thread::sleep(Duration::from_millis(320));
    // It was paid. The link still gives a form, as links of bots do.
    let bought = change_entry(spent(&["new", "old"]), |entry| {
        entry.stargift = None;
        entry.peer = paid_to(1);
    });
    server.answers::<Spent>(&bought);
    pay(&mut live).expect("it was paid the first time");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn a_bid_that_won_meanwhile_is_not_called_unpaid() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    let auction = |won| {
        tl_enums::payments::StarGiftAuctionState::StarGiftAuctionState(
            tl_types::payments::StarGiftAuctionState {
                gift: tl_enums::StarGift::StarGift(gift_tl()),
                state: tl_enums::StarGiftAuctionState::NotModified,
                user_state: tl_enums::StarGiftAuctionUserState::StarGiftAuctionUserState(
                    tl_types::StarGiftAuctionUserState {
                        returned: false,
                        bid_amount: None,
                        bid_date: None,
                        min_bid_amount: None,
                        bid_peer: None,
                        acquired_count: won,
                    },
                ),
                timeout: 5,
                users: Vec::new(),
                chats: Vec::new(),
            },
        )
    };
    type Auction = tl_fns::payments::GetStarGiftAuctionState;
    server.answers::<GetForm>(&form(900));
    server.answers::<Auction>(&auction(0));
    server.is_silent_to::<SendForm>();
    let bid = |live: &mut LiveSession| live.place_auction_bid(9, 900, false, false, "", "");
    assert_eq!(
        bid(&mut live).expect_err("no answer"),
        payment_unknown_text()
    );
    std::thread::sleep(Duration::from_millis(320));
    // The round is over and the bid has won: it is not shown any more.
    server.answers::<Auction>(&auction(1));
    bid(&mut live).expect("it was placed");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_invoice_in_another_currency_is_not_paid_with_as_many_stars() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    let tl_enums::Invoice::Invoice(mut dollars) = invoice(50);
    dollars.currency = "USD".to_owned();
    server.answers::<GetForm>(&tl_enums::payments::PaymentForm::StarGift(
        tl_types::payments::PaymentFormStarGift {
            form_id: 77,
            invoice: tl_enums::Invoice::Invoice(dollars),
        },
    ));
    assert!(live.send_star_gift(&order()).is_err());
    assert_eq!(server.times::<SendForm>(), 0);
}

/// Puts the chat with `peer` in the chat list.
fn list_chat(live: &LiveSession, peer: DataPeerId) {
    live.write_session(|s| s.ensure_history(peer).in_chat_list = true);
}

fn receiver(server: &Server) -> i64 {
    let sent = server.requests::<SendForm>();
    let sent = SendForm::from_bytes(sent.last().expect("sent")).expect("decode");
    let tl_enums::InputInvoice::StarGift(gift) = sent.invoice else {
        panic!("{:?}", sent.invoice);
    };
    match gift.peer {
        tl_enums::InputPeer::User(to) => to.user_id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_gift_for_a_user_name_does_not_go_to_a_person_who_is_called_so() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    live.write_session(|s| {
        add_person(s, 4_000, "alice");
        let mut alice = User::new(DataUserId(4_001), false);
        alice.first_name = "Alice".to_owned();
        alice.common.name = "Alice B.".to_owned();
        alice.common.loaded_status = LoadedStatus::Full;
        alice.access_hash = 5;
        alice.usernames.set_username("alice");
        s.upsert_user(alice, PeerUpdateFlags::NAME);
    });
    for id in [4_000, 4_001] {
        list_chat(&live, DataPeerId::from_user(DataUserId(id)));
    }
    let to = |name: &str| GiftOrder {
        recipient: name.to_owned(),
        recipient_id: None,
        ..order()
    };
    live.send_star_gift(&to("@alice")).expect("sent");
    assert_eq!(receiver(&server), 4_001);
    // The bare word can mean both.
    let told = live.send_star_gift(&to("alice")).expect_err("who?");
    assert!(told.contains("@username"), "{told}");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn an_earlier_gift_that_arrived_is_not_told_as_the_one_with_an_upgrade() {
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    server.is_silent_to::<SendForm>();
    assert!(live.send_star_gift(&order()).is_err());
    server.answers::<Spent>(&spent(&["new", "old"]));
    let upgraded = GiftOrder {
        include_upgrade: true,
        price: 75,
        ..order()
    };
    let told = live
        .send_star_gift(&upgraded)
        .expect_err("no upgrade was paid");
    assert!(told.contains("Nothing was paid"), "{told}");
    // Now it is free to be bought.
    server.answers::<SendForm>(&paid());
    server.answers::<GetForm>(&form(75));
    live.send_star_gift(&upgraded).expect("sent");
    assert_eq!(server.times::<SendForm>(), 2);
}

pub(super) fn saved_gift(msg_id: i32) -> tl_enums::SavedStarGift {
    tl_enums::SavedStarGift::SavedStarGift(tl_types::SavedStarGift {
        name_hidden: false,
        unsaved: false,
        refunded: false,
        can_upgrade: false,
        pinned_to_top: false,
        upgrade_separate: false,
        from_id: None,
        date: 1_763_700_000 + msg_id,
        gift: tl_enums::StarGift::StarGift(gift_tl()),
        message: None,
        msg_id: Some(msg_id),
        saved_id: None,
        convert_stars: Some(40),
        upgrade_stars: None,
        can_export_at: None,
        transfer_stars: None,
        can_transfer_at: None,
        can_resell_at: None,
        collection_id: None,
        prepaid_upgrade_hash: None,
        drop_original_details_stars: None,
        gift_num: None,
        can_craft_at: None,
    })
}

type Saved = tl_fns::payments::GetSavedStarGifts;

pub(super) fn my_gifts(server: &Server, gifts: Vec<tl_enums::SavedStarGift>) {
    server.answers::<Spent>(&spent(&[]));
    server.answers::<tl_fns::payments::GetStarsStatus>(&spent(&[]));
    server.answers::<tl_fns::payments::GetStarGifts>(&tl_enums::payments::StarGifts::NotModified);
    server.answers::<Saved>(&tl_enums::payments::SavedStarGifts::SavedStarGifts(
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

fn msg_of(gift: &tl_enums::InputSavedStarGift) -> i32 {
    let tl_enums::InputSavedStarGift::User(gift) = gift else {
        panic!("{gift:?}");
    };
    gift.msg_id
}

#[test]
fn a_gift_whose_kind_came_twice_is_not_converted_by_its_kind() {
    let _background = as_background();
    type Convert = tl_fns::payments::ConvertStarGift;
    let server = Server::default();
    my_gifts(&server, vec![saved_gift(900), saved_gift(100)]);
    server.answers::<Convert>(&true);
    let mut live = session(&server);
    let gifts = live.load_star_gifts().expect("gifts").received;
    assert_eq!(gifts[0].saved.info.id, gifts[1].saved.info.id);
    // The number of the kind names both.
    assert!(
        StarGiftsMarketplaceBackend::convert_star_gift(&mut live, gifts[0].saved.info.id).is_err()
    );
    assert_eq!(server.times::<Convert>(), 0);
}

#[test]
fn a_pin_leaves_the_other_pins_and_a_second_click_takes_it_away() {
    let _background = as_background();
    type Pin = tl_fns::payments::ToggleStarGiftsPinnedToTop;
    let server = Server::default();
    let gift = |id: i64, is_pinned| {
        let gift = super::tests_payments_passport::sample_saved_gift_tl(id, id as i32, "Star-1");
        let tl_enums::SavedStarGift::SavedStarGift(mut gift) = gift;
        gift.pinned_to_top = is_pinned;
        tl_enums::SavedStarGift::SavedStarGift(gift)
    };
    my_gifts(&server, vec![gift(900, false), gift(100, true)]);
    server.answers::<Pin>(&true);
    let mut live = session(&server);
    live.load_star_gifts().expect("gifts");
    let pin = |live: &mut LiveSession| {
        StarGiftsMarketplaceBackend::toggle_star_gifts_pinned_to_top(live, &[900]).expect("pinned");
        let sent = server.requests::<Pin>();
        let sent = Pin::from_bytes(sent.last().expect("sent")).expect("decode");
        sent.stargift.iter().map(msg_of).collect::<Vec<_>>()
    };
    assert_eq!(pin(&mut live), [900, 100]);
    assert_eq!(pin(&mut live), [100]);
}

#[test]
fn the_balance_the_server_sends_is_shown() {
    let _background = as_background();
    let server = Server::default();
    let live = session(&server);
    let mut news = updates();
    let tl_enums::Updates::Updates(list) = &mut news else {
        unreachable!();
    };
    let balance = tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount {
        amount: 950,
        nanos: 0,
    });
    list.updates = vec![tl_enums::Update::StarsBalance(
        tl_types::UpdateStarsBalance { balance },
    )];
    let _ = live.apply_updates_to_session(&news);
    let shown = crate::payments::cached_self_profile_balance(&live).expect("a balance");
    assert_eq!(shown.stars_balance, 950);
}

#[test]
fn what_a_box_says_it_is_about_holds_also_when_another_one_was_opened_before_the_click() {
    let server = Server::default();
    let mut live = session(&server);
    let shop = from_data_peer(DataPeerId::from_channel(ChannelId(SHOP)));
    server.answers::<GetForm>(&post_form(50));
    server.answers::<SendForm>(&paid());
    let mut view = View::default();
    while_drawing(|| {
        live.set_paid_media_target(shop, MsgId(6));
        // The box of post 5, as `StarsView::unlock` asks.
        let unlock = move |backend: &mut dyn PaymentsBackend| {
            backend.set_paid_media_target(shop, MsgId(5));
            backend.confirm_paid_media(1, 50).map(|_| ())
        };
        let tell = |_: &mut View, _: Result<(), String>| None;
        ask_payments(&mut view, &mut live, Asks::Payment, "post", unlock, tell);
    });
    assert!(live.wait_box_work(SOON));
    let form = GetForm::from_bytes(&server.requests::<GetForm>()[0]).expect("form");
    let tl_enums::InputInvoice::Message(invoice) = form.invoice else {
        panic!("not a post");
    };
    assert_eq!(invoice.msg_id, 5);
}

#[test]
fn a_payment_without_an_answer_is_known_after_a_restart() {
    let _background = as_background();
    let folder = tempfile::tempdir().expect("folder");
    let key = tg_crypto::AuthKey::new([0x4D; 256]);
    let key = tg_storage::cache::media_cache::derive_media_cache_key(&key, "data");
    let server = gift_shop();
    let start = || {
        let live = session(&server);
        live.media_cache()
            .reopen_at_with_key(folder.path().join("cache"), key.clone())
            .expect("cache");
        live.attach_webview_tdata_dir(folder.path().to_owned(), None);
        live
    };
    let mut live = start();
    server.is_silent_to::<SendForm>();
    assert!(live.send_star_gift(&order()).is_err());
    drop(live);

    // The program was started again; the gift had arrived.
    server.answers::<SendForm>(&paid());
    server.answers::<Spent>(&spent(&["new", "old"]));
    let mut live = start();
    live.send_star_gift(&order()).expect("it was sent before");
    assert_eq!(server.times::<SendForm>(), 1, "and is not sent again");
    drop(live);
    let mut live = start();
    live.send_star_gift(&order()).expect("the next one");
    assert_eq!(server.times::<SendForm>(), 2);
}

type SendOffer = tl_fns::payments::SendStarGiftOffer;

fn offer() -> tg_app_core::payments::marketplace_backend::GiftOffer {
    tg_app_core::payments::marketplace_backend::GiftOffer {
        slug: "Cat-1".to_owned(),
        owner: friend(),
        price: 50,
        fee: 0,
        duration: 86_400,
    }
}

/// The transactions with one offer of 50 Stars to the friend.
fn offered(id: &str) -> tl_enums::payments::StarsStatus {
    let tl_enums::payments::StarsStatus::StarsStatus(mut status) = spent(&[id, "old"]);
    let first = status.history.as_mut().and_then(|list| list.first_mut());
    let tl_enums::StarsTransaction::StarsTransaction(entry) = first.expect("an entry");
    entry.offer = true;
    entry.peer = paid_to(FRIEND);
    tl_enums::payments::StarsStatus::StarsStatus(status)
}

#[test]
fn an_offer_without_an_answer_is_looked_for_and_not_made_twice() {
    let _background = as_background();
    let server = Server::default();
    server.answers::<Spent>(&spent(&["old"]));
    server.answers::<SendOffer>(&updates());
    let mut live = session(&server);
    server.is_silent_to::<SendOffer>();
    let told = live.offer_for_gift(&offer()).expect_err("nobody knows");
    assert_eq!(told, payment_unknown_text());
    assert_eq!(live.offer_for_gift(&offer()), Err(payment_unknown_text()));
    assert_eq!(server.times::<SendOffer>(), 1, "it is only asked about");
    // It went through after all.
    server.answers::<SendOffer>(&updates());
    server.answers::<Spent>(&offered("new"));
    live.offer_for_gift(&offer()).expect("it was made");
    assert_eq!(server.times::<SendOffer>(), 1);
    // The next one is another offer.
    live.offer_for_gift(&offer()).expect("made");
    assert_eq!(server.times::<SendOffer>(), 2);
}

#[test]
fn an_offer_costs_what_the_box_said_with_the_message_to_the_owner() {
    let _background = as_background();
    let server = Server::default();
    server.answers::<Spent>(&spent(&["old"]));
    server.answers::<SendOffer>(&updates());
    let mut live = session(&server);
    live.write_session(|s| {
        let mut ann = s.user(DataUserId(FRIEND)).expect("Ann").clone();
        ann.stars_per_message = 7;
        s.upsert_user(ann, PeerUpdateFlags::NAME);
    });
    let told = live.offer_for_gift(&offer()).expect_err("it costs more");
    assert!(told.contains("Nothing was paid"), "{told}");
    assert_eq!(server.times::<SendOffer>(), 0);
    let mut right = offer();
    right.fee = 7;
    live.offer_for_gift(&right).expect("made");
    let sent = SendOffer::from_bytes(&server.requests::<SendOffer>()[0]).expect("a request");
    assert_eq!(sent.allow_paid_stars, Some(7));
    assert_eq!((sent.duration, sent.slug.as_str()), (86_400, "Cat-1"));
}

type GetUnique = tl_fns::payments::GetUniqueStarGift;

/// The unique gift `slug` of the person `owner`.
fn unique_tl(slug: &str, owner: u64) -> tl_enums::StarGift {
    tl_enums::StarGift::Unique(tl_types::StarGiftUnique {
        onchain_sale: false,
        fixed_sale: false,
        my_sale: false,
        offer_min_amount: None,
        fee_bps: None,
        require_premium: false,
        resale_ton_only: false,
        theme_available: false,
        burned: false,
        crafted: false,
        id: 71,
        gift_id: 9,
        title: "Cat".to_owned(),
        slug: slug.to_owned(),
        num: 1,
        owner_id: Some(tl_enums::Peer::User(tl_types::PeerUser {
            user_id: owner as i64,
        })),
        owner_name: None,
        owner_address: None,
        attributes: Vec::new(),
        availability_issued: 1,
        availability_total: 100,
        gift_address: None,
        resell_amount: None,
        released_by: None,
        value_amount: None,
        value_currency: None,
        value_usd_amount: None,
        theme_peer: None,
        peer_color: None,
        host_id: None,
        offer_min_stars: None,
        craft_chance_permille: None,
    })
}

fn owned_by(owner: u64) -> tl_enums::payments::UniqueStarGift {
    tl_enums::payments::UniqueStarGift::UniqueStarGift(tl_types::payments::UniqueStarGift {
        gift: unique_tl("Cat-1", owner),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

#[test]
fn an_offer_for_another_gift_of_the_same_owner_is_not_the_unknown_one() {
    let _background = as_background();
    let server = Server::default();
    server.answers::<Spent>(&spent(&["old"]));
    let mut live = session(&server);
    server.is_silent_to::<SendOffer>();
    live.offer_for_gift(&offer()).expect_err("nobody knows");
    std::thread::sleep(Duration::from_millis(320));
    let tl_enums::payments::StarsStatus::StarsStatus(mut status) = offered("new");
    let first = status.history.as_mut().and_then(|list| list.first_mut());
    let tl_enums::StarsTransaction::StarsTransaction(entry) = first.expect("an entry");
    entry.stargift = Some(unique_tl("Dog-7", FRIEND));
    server.answers::<Spent>(&tl_enums::payments::StarsStatus::StarsStatus(status));
    server.answers::<SendOffer>(&updates());
    let told = live.offer_for_gift(&offer()).expect_err("it was not made");
    assert!(told.contains("nothing was taken"), "{told}");
    assert_eq!(server.times::<SendOffer>(), 1);
    live.offer_for_gift(&offer()).expect("made now");
    assert_eq!(server.times::<SendOffer>(), 2);
}

#[test]
fn a_bid_is_raised_only_from_the_bid_the_button_counted_from() {
    let _background = as_background();
    let server = Server::default();
    let mut live = session(&server);
    let auction = |own: Option<i64>| {
        tl_enums::payments::StarGiftAuctionState::StarGiftAuctionState(
            tl_types::payments::StarGiftAuctionState {
                gift: tl_enums::StarGift::StarGift(gift_tl()),
                state: tl_enums::StarGiftAuctionState::NotModified,
                user_state: tl_enums::StarGiftAuctionUserState::StarGiftAuctionUserState(
                    tl_types::StarGiftAuctionUserState {
                        returned: false,
                        bid_amount: own,
                        bid_date: own.map(|_| 1),
                        min_bid_amount: own,
                        bid_peer: own.map(|_| {
                            tl_enums::Peer::User(tl_types::PeerUser {
                                user_id: SHOP as i64,
                            })
                        }),
                        acquired_count: 0,
                    },
                ),
                timeout: 5,
                users: Vec::new(),
                chats: Vec::new(),
            },
        )
    };
    type Auction = tl_fns::payments::GetStarGiftAuctionState;
    server.answers::<GetForm>(&form(10));
    server.answers::<SendForm>(&paid());
    // The bid was given back meanwhile: 1010 would be paid and not 10.
    server.answers::<Auction>(&auction(None));
    let mut bid = tg_app_core::payments::marketplace_backend::AuctionBid {
        gift_id: 9,
        amount: 1_010,
        raises: true,
        own: 1_000,
        recipient: PeerId::ZERO,
        hide_name: true,
        text: String::new(),
        entities: Vec::new(),
    };
    let told = live.place_bid(&bid).expect_err("another price");
    assert!(told.contains("Nothing was paid"), "{told}");
    assert_eq!(server.times::<SendForm>(), 0);
    server.answers::<Auction>(&auction(Some(1_000)));
    live.place_bid(&bid).expect("raised");
    let sent = |at: usize| {
        let sent = SendForm::from_bytes(&server.requests::<SendForm>()[at]).expect("a request");
        match sent.invoice {
            tl_enums::InputInvoice::StarGiftAuctionBid(bid) => bid,
            other => panic!("a bid: {other:?}"),
        }
    };
    assert!(sent(0).update_bid && sent(0).peer.is_none() && !sent(0).hide_name);
    // Somebody else was chosen: the bid goes to them with the new text.
    bid.recipient = friend();
    live.place_bid(&bid).expect("changed");
    assert!(sent(1).update_bid && sent(1).peer.is_some() && sent(1).hide_name);
}

fn cat_for(
    recipient: PeerId,
    price: i64,
) -> tg_app_core::payments::marketplace_backend::UniqueGiftOrder {
    tg_app_core::payments::marketplace_backend::UniqueGiftOrder {
        slug: "Cat-1".to_owned(),
        recipient,
        price: CreditsAmount::stars(price),
        message: "For you".to_owned(),
        entities: Vec::new(),
        hide_name: true,
    }
}

#[test]
fn a_gift_on_sale_goes_to_the_chosen_person_for_the_price_of_the_button() {
    let _background = as_background();
    let server = Server::default();
    server.answers::<GetForm>(&form(900));
    server.answers::<SendForm>(&paid());
    let mut live = session(&server);
    let told = live
        .buy_unique_gift(&cat_for(friend(), 800))
        .expect_err("it costs more now");
    assert!(told.contains("Nothing was paid"), "{told}");
    // Nobody could tell later whether the gift of its own owner was paid.
    server.answers::<GetUnique>(&owned_by(FRIEND));
    let told = live
        .buy_unique_gift(&cat_for(friend(), 900))
        .expect_err("it is theirs");
    assert!(told.contains("Nothing was paid"), "{told}");
    assert_eq!(server.times::<SendForm>(), 0);
    server.answers::<GetUnique>(&owned_by(SHOP));
    live.buy_unique_gift(&cat_for(friend(), 900))
        .expect("bought");
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("a request");
    let tl_enums::InputInvoice::StarGiftResale(invoice) = sent.invoice else {
        panic!("a gift on sale");
    };
    assert!(matches!(
        invoice.to_id,
        tl_enums::InputPeer::User(to) if to.user_id == FRIEND as i64
    ));
    assert!(!invoice.show_name, "the name was to be hidden");
    let Some(tl_enums::TextWithEntities::TextWithEntities(text)) = invoice.message else {
        panic!("a text");
    };
    assert_eq!(text.text, "For you");
    let nobody = PeerId::from_user(99);
    let told = live.buy_unique_gift(&cat_for(nobody, 900));
    assert!(told.is_err(), "nobody is guessed");
    assert_eq!(server.times::<SendForm>(), 1);
}

#[test]
fn the_text_of_a_gift_keeps_its_formatting() {
    use tg_text::{EntityInText, EntityType};
    let _background = as_background();
    let server = gift_shop();
    let mut live = session(&server);
    let entities = vec![
        EntityInText::new(EntityType::Bold, 0, 3),
        EntityInText::with_data(EntityType::CustomEmoji, 4, 2, "777"),
    ];
    let order = GiftOrder {
        message: "For 🎁".to_owned(),
        entities,
        ..order()
    };
    live.send_star_gift(&order).expect("sent");
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("a request");
    let tl_enums::InputInvoice::StarGift(invoice) = sent.invoice else {
        panic!("a gift");
    };
    let Some(tl_enums::TextWithEntities::TextWithEntities(text)) = invoice.message else {
        panic!("a text");
    };
    assert_eq!(text.text, "For 🎁");
    assert!(matches!(
        text.entities[..],
        [
            tl_enums::MessageEntity::Bold(_),
            tl_enums::MessageEntity::CustomEmoji(_)
        ]
    ));
}

type Options = tl_fns::payments::GetPremiumGiftCodeOptions;

fn premium_options() -> Vec<tl_enums::PremiumGiftCodeOption> {
    let option = |users, months, currency: &str, amount| {
        tl_enums::PremiumGiftCodeOption::PremiumGiftCodeOption(tl_types::PremiumGiftCodeOption {
            users,
            months,
            store_product: None,
            store_quantity: Some(1),
            currency: currency.to_owned(),
            amount,
        })
    };
    vec![
        option(1, 12, "USD", 3_600),
        option(1, 3, "USD", 1_200),
        option(1, 3, "XTR", 1_000),
        option(10, 3, "USD", 12_000),
    ]
}

/// A friend who does not take gifts of Premium when `refuses_premium`.
fn full_friend(refuses_premium: bool) -> tl_enums::users::UserFull {
    let mut full = crate::tests_profile_info_extras::make_user_full_with_personal_channel(
        FRIEND as i64,
        1,
        "",
        "",
        0,
    );
    let tl_enums::users::UserFull::UserFull(answer) = &mut full;
    (answer.users, answer.chats) = (Vec::new(), Vec::new());
    let tl_enums::UserFull::UserFull(info) = &mut answer.full_user;
    info.disallowed_gifts = Some(tl_enums::DisallowedGiftsSettings::DisallowedGiftsSettings(
        tl_types::DisallowedGiftsSettings {
            disallow_unlimited_stargifts: false,
            disallow_limited_stargifts: false,
            disallow_unique_stargifts: false,
            disallow_premium_gifts: refuses_premium,
            disallow_stargifts_from_channels: false,
        },
    ));
    full
}

#[test]
fn the_gift_box_has_the_subscriptions_the_person_takes() {
    let _background = as_background();
    let server = Server::default();
    server.answers::<Options>(&premium_options());
    let live = session(&server);
    type Full = tl_fns::users::GetFullUser;
    server.answers::<Full>(&full_friend(true));
    let (.., facts) = live.load_gift_facts(friend()).expect("facts");
    assert!(facts.premium.is_empty(), "they do not take them");
    server.answers::<Full>(&full_friend(false));
    let (.., facts) = live.load_gift_facts(friend()).expect("facts");
    let list = facts.premium.iter();
    let list: Vec<_> = list
        .map(|gift| (gift.months, gift.cost, gift.stars, gift.discount))
        .collect();
    // A quarter is saved by the month.
    assert_eq!(list, [(3, 1_200, Some(1_000), 0), (12, 3_600, None, 25)]);
}

#[test]
fn a_subscription_for_somebody_is_paid_once_for_the_price_of_the_button() {
    use tg_app_core::payments::backend::{PremiumGift, PremiumGiftOrder};
    let _background = as_background();
    let server = Server::default();
    server.answers::<Spent>(&spent(&["old"]));
    server.answers::<GetForm>(&form(1_100));
    server.answers::<SendForm>(&paid());
    let mut live = session(&server);
    let mut order = PremiumGiftOrder {
        recipient: friend(),
        gift: PremiumGift {
            months: 3,
            cost: 1_200,
            currency: "USD".to_owned(),
            stars: Some(1_000),
            discount: 0,
            sticker_document_id: 0,
            store: (String::new(), 1),
        },
        message: "For you".to_owned(),
        entities: Vec::new(),
    };
    let told = live.send_premium_gift(&order).expect_err("another price");
    assert!(told.contains("Nothing was paid"), "{told}");
    assert_eq!(server.times::<SendForm>(), 0);

    server.answers::<GetForm>(&form(1_000));
    server.is_silent_to::<SendForm>();
    let told = live.send_premium_gift(&order).expect_err("no answer");
    assert_eq!(told, payment_unknown_text());
    // The next click finds it in the transactions and pays nothing.
    let tl_enums::payments::StarsStatus::StarsStatus(mut status) = spent(&["new", "old"]);
    let entry = status.history.as_mut().and_then(|list| list.first_mut());
    let tl_enums::StarsTransaction::StarsTransaction(entry) = entry.expect("an entry");
    (entry.gift, entry.stargift, entry.premium_gift_months) = (false, None, Some(3));
    entry.amount = tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount {
        amount: -1_000,
        nanos: 0,
    });
    server.answers::<Spent>(&tl_enums::payments::StarsStatus::StarsStatus(status));
    live.send_premium_gift(&order).expect("it was paid");
    assert_eq!(server.times::<SendForm>(), 1);
    let sent = SendForm::from_bytes(&server.requests::<SendForm>()[0]).expect("a request");
    let tl_enums::InputInvoice::PremiumGiftStars(invoice) = sent.invoice else {
        panic!("Premium for Stars");
    };
    assert_eq!(invoice.months, 3);
    assert!(matches!(
        invoice.user_id,
        tl_enums::InputUser::InputUser(to) if to.user_id == FRIEND as i64
    ));

    // With money: only the form is asked for.
    order.gift.stars = None;
    let before = server.times::<GetForm>();
    let id = live.premium_gift_invoice(&order).expect("an invoice");
    let _ = live.load_checkout_form(&id);
    let asked = &server.requests::<GetForm>()[before..];
    let asked = GetForm::from_bytes(&asked[0]).expect("a request");
    let tl_enums::InputInvoice::PremiumGiftCode(invoice) = asked.invoice else {
        panic!("Premium for money");
    };
    let tl_enums::PremiumGiftCodeOption::PremiumGiftCodeOption(option) = invoice.option;
    assert_eq!((option.amount, option.currency.as_str()), (1_200, "USD"));
    assert_eq!(server.times::<SendForm>(), 1, "nothing was paid by that");
}
