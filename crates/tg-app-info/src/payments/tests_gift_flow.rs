//! Sending a gift: whom it is for, its text, what costs what, gifts of others and auctions.

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::payments::backend::{GiftBoxFacts, PaymentsBackend};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;

use crate::payments::PaymentsScreen;
use crate::payments::gift_flow::{FlowEnd, GiftFlow, GiftFor};
use crate::payments::mock::MockPaymentsBackend;
use crate::payments::mock_marketplace::with_mock_marketplace;

const NOW: i64 = 1_763_760_100;

/// The boxes over the gifts, and the server.
struct Desk {
    flow: GiftFlow,
    server: Box<MockPaymentsBackend>,
    notes: Vec<String>,
}

impl Desk {
    fn deals(&self) -> Vec<String> {
        let key = std::ptr::from_ref::<MockPaymentsBackend>(&self.server) as usize;
        with_mock_marketplace(key, |state| state.deals.clone())
    }
}

fn sam() -> GiftFor {
    GiftFor {
        peer: PeerId(1_000_007),
        name: "Sam Taylor".to_owned(),
        is_self: false,
        facts: GiftBoxFacts {
            short_name: "Sam".to_owned(),
            own_name: "Alex".to_owned(),
            ..GiftBoxFacts::default()
        },
    }
}

fn desk(to: GiftFor) -> Desk {
    let desk = Desk {
        flow: GiftFlow::for_recipient(to),
        server: Box::new(MockPaymentsBackend::new()),
        notes: Vec::new(),
    };
    // The demo shop is kept by the address of its server, which can be that of an earlier test.
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&desk.server) as usize;
    with_mock_marketplace(key, |state| *state = Default::default());
    desk
}

fn window<'a>(desk: Desk) -> Harness<'a, Desk> {
    window_with_step(desk, 0.25)
}

/// The window with so many seconds between two frames.
fn window_with_step<'a>(desk: Desk, step: f32) -> Harness<'a, Desk> {
    let palette = Palette::day();
    let mut window = Harness::builder()
        .with_step_dt(step)
        .with_size(egui::Vec2::new(364.0, 760.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, desk: &mut Desk| {
                let note = desk.flow.show(ui, desk.server.as_mut(), &palette, NOW);
                desk.notes.extend(note);
            },
            desk,
        );
    window.run_steps(3);
    window
}

/// The window with the gift `id` of the catalog clicked.
fn with_gift<'a>(to: GiftFor, id: u64, resale: bool) -> Harness<'a, Desk> {
    let mut desk = desk(to);
    let gifts = desk.server.load_star_gifts().expect("gifts").catalog;
    let gift = gifts.into_iter().find(|item| item.gift.id == id);
    let gift = gift.expect("the gift");
    let note = desk.flow.open_gift(gift, resale, NOW, desk.server.as_mut());
    desk.notes.extend(note);
    window(desk)
}

fn click(window: &mut Harness<'_, Desk>, label: &str) {
    window.get_by_label(label).click();
    window.run_steps(3);
}

#[test]
fn a_gift_is_sent_with_its_text_and_for_what_the_button_says() {
    let mut window = with_gift(sam(), 1001, false);
    assert!(
        window
            .query_by_label(&tr::lng_gift_send_button("⭐ 25"))
            .is_some()
    );
    // The upgrade is paid for too: the button says so before the click.
    let upgrade = tr::lng_gift_send_unique("⭐ 25");
    click(&mut window, &upgrade);
    click(&mut window, &tr::lng_gift_send_anonymous());
    window.state_mut().flow.insert_emoji("🎂");
    window.run_steps(2);
    click(&mut window, &tr::lng_gift_send_button("⭐ 50"));

    let orders = &window.state().server.gift_orders;
    let [order] = &orders[..] else {
        panic!("one gift: {orders:?}");
    };
    assert_eq!(order.recipient_id, Some(PeerId(1_000_007)));
    assert_eq!((order.price, order.include_upgrade), (50, true));
    assert_eq!((order.message.as_str(), order.hide_name), ("🎂", true));
    // Its box is gone, and its chat opens.
    let end = window.state_mut().flow.take_end();
    assert!(matches!(end, Some(FlowEnd::Sent(PeerId(1_000_007), _))));
    assert!(!window.state().flow.is_open());
}

#[test]
fn who_takes_no_text_gets_none_and_sees_no_field() {
    let mut to = sam();
    to.facts.takes_text = false;
    let mut window = with_gift(to, 1001, false);
    assert!(window.state().flow.emoji_button().is_none());
    window.state_mut().flow.insert_emoji("🎂");
    click(&mut window, &tr::lng_gift_send_button("⭐ 25"));
    assert_eq!(window.state().server.gift_orders[0].message, "");
}

#[test]
fn a_text_is_no_longer_than_the_server_takes() {
    let mut to = sam();
    to.facts.text_limit = 3;
    let mut window = with_gift(to, 1001, false);
    for _ in 0..5 {
        window.state_mut().flow.insert_emoji("🎂");
    }
    window.run_steps(2);
    click(&mut window, &tr::lng_gift_send_button("⭐ 25"));
    assert_eq!(window.state().server.gift_orders[0].message, "🎂🎂🎂");
}

#[test]
fn a_gift_for_premium_only_opens_premium() {
    let mut window = with_gift(sam(), 1003, false);
    let end = window.state_mut().flow.take_end();
    assert_eq!(end, Some(FlowEnd::Premium));
    assert!(!window.state().flow.is_open());
}

#[test]
fn a_gift_that_was_sold_out_or_sent_too_often_cannot_be_paid() {
    let mut desk = desk(sam());
    let mut gift = desk.server.load_star_gifts().expect("gifts").catalog[1].clone();
    gift.gift.per_user_total = 2;
    gift.gift.per_user_remains = 0;
    let note = desk
        .flow
        .open_gift(gift.clone(), false, NOW, desk.server.as_mut());
    assert!(note.is_some_and(|note| note.contains('2')));
    assert!(!desk.flow.is_open());
    gift.gift.limited_left = 0;
    desk.flow.open_gift(gift, false, NOW, desk.server.as_mut());
    let window = window(desk);
    assert!(
        window
            .query_by_label(&tr::lng_gift_availability())
            .is_some()
            || window.state().flow.is_open()
    );
    assert!(window.state().server.gift_orders.is_empty());
}

#[test]
fn the_list_of_recipients_finds_people_and_channels() {
    let mut desk = desk(GiftFor::default());
    desk.flow.choose_recipient(desk.server.as_mut());
    let mut window = window(desk);
    for name in ["Alex River", "Jordan Lee", "Design Notes"] {
        assert!(window.query_by_label(name).is_some(), "{name}");
    }
    window.event(egui::Event::Text("not".to_owned()));
    window.run_steps(3);
    assert!(window.query_by_label("Jordan Lee").is_none());
    click(&mut window, "Design Notes");
    let end = window.state_mut().flow.take_end();
    assert_eq!(end, Some(FlowEnd::GiftsFor(PeerId(-1_000_000_000_600))));
}

#[test]
fn a_gift_of_somebody_else_is_bought_after_a_question() {
    let mut window = with_gift(sam(), 1002, true);
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&window.state().server) as usize;
    let on_sale = with_mock_marketplace(key, |state| state.resale_listings.clone());
    let gift = on_sale
        .iter()
        .find(|gift| {
            let unique = gift.unique.as_ref();
            unique.is_some_and(|u| !u.only_accept_ton && u.stars_for_resale > 0)
        })
        .expect("a gift on sale");
    let unique = gift.unique.clone().expect("a unique gift");
    click(&mut window, &unique.display_name());
    let price = crate::payments::gift_flow::stars_text(unique.stars_for_resale);
    let buy = tr::lng_gift_buy_resale_button(&price);
    click(&mut window, &buy);
    // `ShowResaleGiftComposer`: what goes with it, and whose name is shown.
    window.state_mut().flow.insert_emoji("🎂");
    window.run_steps(2);
    click(&mut window, &tr::lng_gift_send_anonymous());
    click(&mut window, &buy);
    assert!(window.state().deals().is_empty(), "asked first");
    // Back from the question to the text, which is still there, and to the question again.
    assert!(window.state_mut().flow.go_back());
    window.run_steps(2);
    click(&mut window, &buy);
    click(&mut window, &tr::lng_payments_pay_amount(&price));
    let deals = window.state().deals();
    let bought = format!(
        "buy {} for 1000007 at {}, \"🎂\", hidden",
        unique.slug, unique.stars_for_resale
    );
    assert_eq!(deals, [bought]);
}

/// The button that pays stands where "Buy for …" was: a double click is no answer to the question.
#[test]
fn a_double_click_buys_nothing_without_the_question() {
    let desk = with_gift(sam(), 1002, true).into_state();
    let mut window = window_with_step(desk, 0.05);
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&window.state().server) as usize;
    let on_sale = with_mock_marketplace(key, |state| state.resale_listings.clone());
    let unique = on_sale.iter().filter_map(|gift| gift.unique.clone());
    let unique = unique
        .into_iter()
        .find(|u| !u.only_accept_ton && u.stars_for_resale > 0)
        .expect("a gift on sale");
    click(&mut window, &unique.display_name());
    let price = crate::payments::gift_flow::stars_text(unique.stars_for_resale);
    let buy = tr::lng_gift_buy_resale_button(&price);
    let pay = tr::lng_payments_pay_amount(&price);
    // First to the text, then to the question: never a step further.
    for is_asked in [false, true] {
        let at = window.get_by_label(&buy).rect().center();
        window.event(egui::Event::PointerMoved(at));
        for pressed in [true, false, true, false] {
            window.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            window.step();
        }
        window.run_steps(10);
        assert_eq!(window.query_by_label(&pay).is_some(), is_asked);
    }
    assert!(window.state().deals().is_empty(), "nobody read the price");
    assert!(window.query_by_label(&pay).is_some(), "it asks");
    window.run_steps(10);
    click(&mut window, &pay);
    assert_eq!(window.state().deals().len(), 1);
}

#[test]
fn an_offer_names_the_price_with_the_fee_and_is_made_once() {
    use tg_app_core::payments::marketplace_backend::StarGiftsMarketplaceBackend;
    let mut desk = desk(GiftFor::default());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&desk.server) as usize;
    let slug = with_mock_marketplace(key, |state| {
        let gift = state.resale_listings[0].unique.as_ref();
        gift.expect("a unique gift").slug.clone()
    });
    let mut detail = desk
        .server
        .get_unique_star_gift(&slug)
        .expect("a unique gift");
    let unique = detail.gift.unique.as_mut().expect("unique");
    (unique.stars_for_resale, unique.nano_ton_for_resale) = (0, 0);
    unique.stars_min_offer = 500;
    unique.owner_id = tg_data::PeerId(1_000_009);
    unique.burned = false;
    detail.owner_fee = 7;
    let page = crate::payments::gift_resale::UniquePage::of_link(detail);
    desk.flow.open_unique(page);
    let mut window = window(desk);
    click(&mut window, &tr::lng_gift_offer_button());
    // Less than the least the owner takes cannot be offered.
    window.event(egui::Event::Text("0".to_owned()));
    window.run_steps(2);
    click(&mut window, &tr::lng_suggest_options_offer("⭐ 5,000"));
    assert!(window.state().deals().is_empty(), "asked first");
    click(&mut window, &tr::lng_payments_pay_amount("⭐ 5,007"));
    let deals = window.state().deals();
    let [offer] = &deals[..] else {
        panic!("one offer: {deals:?}");
    };
    assert!(offer.contains("price: 5000, fee: 7"), "{offer}");
    assert!(offer.contains("PeerId(1000009)"), "{offer}");
    let end = window.state_mut().flow.take_end();
    assert!(matches!(end, Some(FlowEnd::Sent(PeerId(1_000_009), _))));
}

#[test]
fn the_list_of_gifts_on_sale_is_sorted_and_filtered() {
    let mut window = with_gift(sam(), 1002, true);
    click(&mut window, &tr::lng_gift_resale_price());
    click(&mut window, &tr::lng_gift_resale_sort_number());
    assert!(
        window
            .query_by_label(&tr::lng_gift_resale_number())
            .is_some()
    );
    click(&mut window, &tr::lng_gift_resale_model());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&window.state().server) as usize;
    let models = with_mock_marketplace(key, |state| {
        let uniques = state
            .resale_listings
            .iter()
            .filter_map(|g| g.unique.clone());
        uniques
            .map(|u| (u.model.attribute.name.clone(), u.display_name()))
            .collect::<Vec<_>>()
    });
    let (model, name) = models[0].clone();
    let row = format!("{model}  1");
    click(&mut window, &row);
    assert!(window.query_by_label(&name).is_some());
    let other = models.iter().find(|(other, _)| *other != model);
    if let Some((_, other)) = other {
        assert!(window.query_by_label(other).is_none(), "{other}");
    }
    assert!(
        window
            .query_by_label(&tr::lng_gift_resale_models(1))
            .is_some()
    );
}

#[test]
fn an_auction_of_a_link_asks_who_gets_the_gift_and_takes_a_bid_once() {
    let mut desk = desk(GiftFor::default());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&desk.server) as usize;
    let gift = with_mock_marketplace(key, |state| {
        let auction = &mut state.auctions[0];
        auction.my = Default::default();
        auction.start_date = i32::try_from(NOW).expect("a date") - 100;
        auction.end_date = auction.start_date + 100_000;
        auction.min_bid_amount = 950;
        auction.gift.clone().expect("a gift")
    });
    desk.flow.open_auction_link("rocket");
    let mut window = window(desk);
    click(&mut window, &tr::lng_auction_join_button());
    click(&mut window, "Jordan Lee");
    click(&mut window, &tr::lng_auction_join_bid());
    let place = tr::lng_auction_bid_place("⭐ 950");
    click(&mut window, &place);
    let deals = window.state().deals();
    let [bid] = &deals[..] else {
        panic!("one bid: {deals:?}");
    };
    assert!(bid.contains(&format!("gift_id: {}", gift.id)), "{bid}");
    assert!(bid.contains("amount: 950, raises: false"), "{bid}");
    assert!(bid.contains("PeerId(1000009)"), "{bid}");
    assert_eq!(window.state().notes.len(), 1);
}

#[test]
fn a_bid_for_somebody_else_changes_hands_only_after_a_question() {
    let mut desk = desk(sam());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&desk.server) as usize;
    with_mock_marketplace(key, |state| {
        let auction = &mut state.auctions[0];
        auction.start_date = i32::try_from(NOW).expect("a date") - 100;
        auction.end_date = auction.start_date + 100_000;
        auction.min_bid_amount = 950;
        auction.my.bid = 1_000;
        auction.my.min_bid_amount = 1_010;
        auction.my.to_peer_id = tg_data::PeerId(1_000_009);
    });
    desk.flow.open_auction_link("rocket");
    desk.flow.to = sam();
    let mut window = window(desk);
    click(&mut window, &tr::lng_auction_join_button());
    click(&mut window, &tr::lng_auction_change_button());
    click(&mut window, &tr::lng_auction_join_bid());
    click(&mut window, &tr::lng_auction_bid_increase("⭐ 10"));
    let deals = window.state().deals();
    let [bid] = &deals[..] else {
        panic!("one bid: {deals:?}");
    };
    assert!(bid.contains("raises: true, own: 1000"), "{bid}");
    assert!(bid.contains("PeerId(1000007)"), "{bid}");
}

#[test]
fn a_gift_of_a_link_is_for_oneself_whoever_was_chosen_before() {
    let mut host = crate::payments::PaymentsScreenHost::with_mock();
    host.set_dev_tabs(false);
    host.open_deep_link_request(PaymentsScreen::StarGifts, Some("peer:1000007"))
        .expect("opened");
    host.open_deep_link_request(PaymentsScreen::StarGifts, Some("auction:rocket"))
        .expect("opened");
    assert_eq!(host.gift_recipient, None);
}

#[test]
fn a_payment_that_ends_after_the_panel_was_closed_is_told() {
    let mut window = with_gift(sam(), 1001, false);
    click(&mut window, &tr::lng_gift_send_button("⭐ 25"));
    let _ = window.state_mut().flow.take_end();
    // The answer to the next one comes when the box is gone.
    window.state_mut().flow.leave();
    assert!(!window.state().flow.is_open());
    let desk = window.state_mut();
    let order = tg_app_core::payments::backend::GiftOrder {
        gift_id: 1001,
        recipient_id: Some(PeerId(1_000_007)),
        price: 25,
        ..desk.server.gift_orders[0].clone()
    };
    let gifts = desk.server.load_star_gifts().expect("gifts").catalog;
    let gift = &gifts[0].gift;
    let note = desk.flow.send(1, order, gift, desk.server.as_mut());
    let note = note.or_else(|| {
        use tg_app_core::view_work::HasWork;
        desk.flow.settle().pop()
    });
    assert!(note.is_some_and(|note| note.contains(&tr::lng_gift_sent_title())));
    assert_eq!(desk.flow.take_end(), None);
}

#[test]
fn an_own_gift_goes_to_the_recipient_for_the_price_of_the_form() {
    use tg_app_core::info::peer_gifts::GiftCost;
    let mut desk = desk(sam());
    let received = desk.server.load_star_gifts().expect("gifts").received;
    let own = received.into_iter().map(|item| item.saved);
    let own = own.filter(|gift| gift.info.unique.is_some());
    desk.flow.to.facts.my_unique = own.collect();
    let key = desk.flow.to.facts.my_unique[0].copy_key();
    let later = |desk: &mut Desk, at| {
        let unique = desk.flow.to.facts.my_unique[0].info.unique.as_mut();
        unique.expect("a unique gift").can_transfer_at = at;
    };
    later(&mut desk, i32::MAX);
    assert!(desk.flow.open_own_gift(0, NOW).is_some(), "not yet");
    assert!(!desk.flow.is_open());
    later(&mut desk, 0);
    assert_eq!(desk.flow.open_own_gift(0, NOW), None);
    let mut window = window(desk);
    assert!(window.state().server.gave_away.is_empty(), "asked first");
    let button = tr::lng_gift_transfer_button_for("⭐ 25");
    click(&mut window, &button);
    let gave = &window.state().server.gave_away;
    assert_eq!(gave[..], [(key, PeerId(1_000_007), GiftCost::Stars(25))]);
    let end = window.state_mut().flow.take_end();
    assert!(matches!(end, Some(FlowEnd::Sent(PeerId(1_000_007), _))));
}

#[test]
fn a_link_to_an_auction_that_is_gone_says_so() {
    let mut desk = desk(GiftFor::default());
    desk.flow.open_auction_link("gone");
    let window = window(desk);
    assert!(!window.state().flow.is_open());
    assert_eq!(window.state().notes.len(), 1);
}

#[test]
fn send_a_gift_without_a_recipient_begins_with_the_list() {
    let mut host = crate::payments::PaymentsScreenHost::with_mock();
    host.set_dev_tabs(false);
    host.open_deep_link_request(PaymentsScreen::StarGifts, None)
        .expect("opened");
    let host = Arc::new(Mutex::new(host));
    let shown = Arc::clone(&host);
    let palette = Palette::day();
    let mut window = Harness::builder()
        .with_size(egui::Vec2::new(364.0, 760.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui(move |ui| {
            let _ = shown
                .lock()
                .expect("host")
                .show_at(ui, &palette, true, 1_000);
        });
    window.run_steps(3);
    window.get_by_label("Sam Taylor").click();
    window.run_steps(4);
    assert!(
        window
            .query_by_label(&tr::lng_gift_stars_tabs_all())
            .is_some()
    );
    // One step back leads to the list, not out of the panel.
    assert!(host.lock().expect("host").go_back());
    window.run_steps(3);
    assert!(window.query_by_label("Jordan Lee").is_some());
}

/// A subscription of three months that Stars can pay, and one of a year for money only.
fn with_premium(mut to: GiftFor) -> GiftFor {
    use tg_app_core::payments::backend::PremiumGift;
    let gift = |months, cost, stars, discount| PremiumGift {
        months,
        cost,
        currency: "USD".to_owned(),
        stars,
        discount,
        sticker_document_id: 7,
        store: (String::new(), 1),
    };
    to.facts.premium = vec![
        gift(3, 1_199, Some(1_000), 0),
        gift(6, 1_599, Some(1_500), 33),
        gift(12, 2_899, None, 40),
    ];
    to.facts.balance = Some(tg_payments::credits::CreditsAmount::stars(2_500));
    to
}

#[test]
fn premium_is_a_block_of_the_gift_box_and_stars_pay_after_the_button_said_so() {
    let to = with_premium(sam());
    let gift = to.facts.premium[0].clone();
    let shown = Arc::new(Mutex::new(None));
    let told = Arc::clone(&shown);
    let box_of = to.clone();
    let mut state = crate::payments::gift_box::GiftBoxState::default();
    let palette = Palette::day();
    let mut window = Harness::builder()
        .with_size(egui::Vec2::new(364.0, 760.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui(move |ui| {
            let outcome = crate::payments::gift_box::show_gift_box(
                ui,
                &mut state,
                &[],
                &box_of,
                NOW,
                &palette,
            );
            if outcome.clicked_premium.is_some() {
                *told.lock().expect("the click") = outcome.clicked_premium;
            }
        });
    window.run_steps(2);
    let months = tr::lng_months(3_i64);
    window.get_by_label_contains(&months).click();
    window.run_steps(2);
    assert_eq!(*shown.lock().expect("the click"), Some(0));

    let mut desk = desk(to);
    desk.flow.open_premium(gift.clone());
    let mut window = self::window(desk);
    window.state_mut().flow.insert_custom_emoji("🎂", 777);
    window.run_steps(2);
    // For money the form opens, which asks for the rest.
    click(&mut window, &tr::lng_gift_send_button("$11.99"));
    let end = window.state_mut().flow.take_end();
    assert!(matches!(end, Some(FlowEnd::Invoice(_))), "{end:?}");
    click(&mut window, &tr::lng_gift_send_pay_with_stars("⭐ 1,000"));
    click(&mut window, &tr::lng_gift_send_button("⭐ 1,000"));
    let end = window.state_mut().flow.take_end();
    assert!(matches!(end, Some(FlowEnd::Sent(PeerId(1_000_007), _))));
    let orders = &window.state().server.premium_orders;
    let paid: Vec<bool> = orders.iter().map(|(_, by_stars)| *by_stars).collect();
    assert_eq!(paid, [false, true]);
    let (order, _) = &orders[1];
    assert_eq!((order.recipient, &order.gift), (PeerId(1_000_007), &gift));
    assert_eq!(order.message, "🎂");
    let emoji = &order.entities[0];
    assert_eq!(emoji.entity_type(), tg_text::EntityType::CustomEmoji);
    assert_eq!(emoji.data(), "777");
}

#[test]
fn a_bid_is_chosen_with_the_slider_and_never_below_the_least_one() {
    let mut desk = desk(sam());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&desk.server) as usize;
    with_mock_marketplace(key, |state| {
        let auction = &mut state.auctions[0];
        auction.my = Default::default();
        auction.start_date = i32::try_from(NOW).expect("a date") - 100;
        auction.end_date = auction.start_date + 100_000;
        auction.min_bid_amount = 950;
        auction.bid_levels.clear();
    });
    desk.flow.open_auction_link("rocket");
    let mut window = window(desk);
    click(&mut window, &tr::lng_auction_join_button());
    click(&mut window, "Sam Taylor");
    click(&mut window, &tr::lng_auction_join_bid());
    let track = window
        .get_by_role_and_label(egui::Role::Slider, &tr::lng_auction_bid_your_title())
        .rect();
    let go = |window: &mut Harness<'_, Desk>, x: f32| {
        let pos = egui::Pos2::new(x, track.center().y);
        window.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            window.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            window.step();
        }
        window.run_steps(3);
    };
    let says = |window: &Harness<'_, Desk>, bid: &str| {
        let label = tr::lng_auction_bid_place(&format!("⭐ {bid}"));
        window.query_by_label(&label).is_some()
    };
    go(&mut window, track.right() - 1.0);
    assert!(says(&window, "30,000"));
    go(&mut window, track.left() + 1.0);
    assert!(says(&window, "950"));
    assert!(window.state().deals().is_empty(), "nothing is paid by that");
}

/// Saves what `desk` shows at twice the size.
fn capture(desk: Desk, name: &str, clicks: &[&str], emoji: &[&str]) {
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR").map_or_else(
        || std::env::temp_dir().join("rustgram-snap"),
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("a folder for the pictures");
    let palette = Palette::day();
    let mut window = Harness::builder()
        .with_size(egui::Vec2::new(364.0, 640.0))
        .with_pixels_per_point(2.0)
        .with_theme(egui::Theme::Light)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .build_ui_state(
            move |ui, desk: &mut Desk| {
                let whole = ui.max_rect();
                ui.painter().rect_filled(whole, 0.0, palette.window_bg);
                let _ = desk.flow.show(ui, desk.server.as_mut(), &palette, NOW);
            },
            desk,
        );
    window.run_steps(4);
    for label in clicks {
        window.get_by_label(label).click();
        window.run_steps(4);
    }
    for part in emoji {
        window.state_mut().flow.insert_emoji(part);
        window.run_steps(2);
    }
    window.run_steps(10);
    let picture = window.render().expect("a picture");
    picture
        .save(dir.join(format!("{name}.png")))
        .expect("saved");
}

#[test]
#[ignore = "saves pictures of the gift boxes under RUSTGRAM_SNAPSHOT_DIR (or the temp folder)"]
fn capture_the_gift_boxes() {
    tg_app_core::payments::gift_stickers::install_gift_sticker_source(Arc::new(
        crate::payments::tests_tgb2892::CakeStickers,
    ));
    let mut to = desk(GiftFor::default());
    to.flow.choose_recipient(to.server.as_mut());
    capture(to, "point2-1-recipient", &[], &[]);
    for (id, resale, name) in [
        (1001, false, "point2-2-send"),
        (1002, true, "point2-3-resale"),
    ] {
        let mut to = desk(sam());
        let gifts = to.server.load_star_gifts().expect("gifts").catalog;
        let gift = gifts.into_iter().find(|item| item.gift.id == id);
        let _ = to
            .flow
            .open_gift(gift.expect("the gift"), resale, NOW, to.server.as_mut());
        let text: &[&str] = if resale {
            &[]
        } else {
            &["Happy birthday, Sam! ", "🎂"]
        };
        capture(to, name, &[], text);
    }
    let mut to = desk(GiftFor::default());
    let key = std::ptr::from_ref::<MockPaymentsBackend>(&to.server) as usize;
    with_mock_marketplace(key, |state| {
        let auction = &mut state.auctions[0];
        auction.my = Default::default();
        auction.start_date = i32::try_from(NOW).expect("a date") - 100;
        auction.end_date = auction.start_date + 100_000;
    });
    to.flow.open_auction_link("rocket");
    let bid = [
        &tr::lng_auction_join_button(),
        "Sam Taylor",
        &tr::lng_auction_join_bid(),
    ];
    capture(to, "point2-4-auction", &bid, &[]);
    let to = with_premium(sam());
    let mut page = desk(to.clone());
    page.flow.open_premium(to.facts.premium[0].clone());
    capture(page, "point2-5-premium", &[], &["For you! "]);
    capture_the_premium_block(to);
}

fn capture_the_premium_block(to: GiftFor) {
    let mut state = crate::payments::gift_box::GiftBoxState::default();
    let palette = Palette::day();
    let mut window = Harness::builder()
        .with_size(egui::Vec2::new(364.0, 640.0))
        .with_pixels_per_point(2.0)
        .with_theme(egui::Theme::Light)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .build_ui(move |ui| {
            let whole = ui.max_rect();
            ui.painter().rect_filled(whole, 0.0, palette.window_bg);
            let gifts = [];
            crate::payments::gift_box::show_gift_box(ui, &mut state, &gifts, &to, NOW, &palette);
        });
    window.run_steps(6);
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR").map_or_else(
        || std::env::temp_dir().join("rustgram-snap"),
        std::path::PathBuf::from,
    );
    let picture = window.render().expect("a picture");
    picture.save(dir.join("point2-6-block.png")).expect("saved");
}
