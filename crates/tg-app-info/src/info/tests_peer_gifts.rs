//! The gifts of a profile on the screen: the whole list comes while somebody scrolls, the filter
//! never excludes everything, and every action asks first, shows its price, happens once and says
//! how it ended.

use egui::{Key, Modifiers, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::info::peer_gifts::{GiftCost, GiftLimits, GiftRights};
use tg_app_core::payments::backend::ReceivedGiftItem;
use tg_app_core::stand_in::theme::ThemeMode;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_data::{CollectibleId, MsgId};
use tg_lang::tr;
use tg_payments::star_gifts::{PeerGiftsFilter, SavedStarGiftId};

use crate::info::colors::InfoColors;
use crate::info::mock::{MockBackend, mock_peers};
use crate::info::peer_gift_box::{
    GiftBoxKind, Question, SellBox, convert_days, grams, parse_grams,
};
use crate::info::peer_gifts::{filter_after, now_unix};
use crate::info::wrap_widget::{InfoSection, InfoWrapEvent, InfoWrapWidget};

const OWN: PeerId = mock_peers::SAVED_MESSAGES;
const MIRA: PeerId = mock_peers::USER_MIRA;

struct State {
    wrap: InfoWrapWidget,
    backend: MockBackend,
    events: Vec<InfoWrapEvent>,
}

type Page = Harness<'static, State>;

/// `count` gifts of one kind, each with its own message.
fn gifts(count: i64) -> Vec<ReceivedGiftItem> {
    let sample = sample(1);
    let gift = |number: i64| {
        let mut item = sample.clone();
        item.title = format!("Gift {number}");
        item.saved.manage_id = Some(SavedStarGiftId::User(MsgId(number)));
        item.saved.date = i32::try_from(now_unix() - 60 * number).expect("a date");
        item.saved.collection_ids.clear();
        item.saved.from_id = tg_data::PeerId(MIRA.0);
        item
    };
    (1..=count).map(gift).collect()
}

/// The sample gifts of the demo: a unique one, one that can be upgraded, a hidden one.
fn sample(index: usize) -> ReceivedGiftItem {
    MockBackend::new().profile_extras.gifts_of(OWN)[index].clone()
}

fn unique(number: i32) -> ReceivedGiftItem {
    let mut item = sample(0);
    let id = 5_000 + number;
    item.title = format!("Star #{number}");
    item.saved.info.id = u64::try_from(id).expect("an id");
    item.saved.pinned = false;
    item.saved.collection_ids.clear();
    item.saved.manage_id = Some(SavedStarGiftId::User(MsgId(i64::from(id))));
    item.saved.date = 1_790_000_000 - number;
    let unique = item.saved.info.unique.as_mut().expect("unique");
    unique.id = CollectibleId(id.unsigned_abs().into());
    unique.title = "Star".to_owned();
    unique.number = number;
    unique.slug = format!("Star-{number}");
    unique.stars_for_resale = 0;
    item
}

fn page_of(owner: PeerId, change: impl FnOnce(&mut MockBackend)) -> Page {
    let colors = InfoColors::for_mode(ThemeMode::Day);
    let mut backend = MockBackend::new();
    change(&mut backend);
    let mut wrap = InfoWrapWidget::for_peer(owner);
    wrap.open_peer_gifts();
    let state = State {
        wrap,
        backend,
        events: Vec::new(),
    };
    let mut page = Harness::builder()
        .with_size(Vec2::new(420.0, 760.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, st: &mut State| {
                let events = st.wrap.show(ui, &mut st.backend, false, &colors);
                st.events.extend(events);
            },
            state,
        );
    page.run_steps(6);
    page
}

fn own_page(list: Vec<ReceivedGiftItem>) -> Page {
    page_of(OWN, |backend| backend.profile_extras.set_gifts(OWN, list))
}

fn click(page: &mut Page, label: &str) {
    page.get_by_label(label).click();
    page.run_steps(5);
}

fn menu(page: &mut Page, gift: &str) {
    page.get_by_label(gift).click_secondary();
    page.run_steps(20);
}

fn has(page: &Page, label: &str) -> bool {
    page.query_all_by_label_contains(label).next().is_some()
}

fn asked(page: &Page) -> &[String] {
    &page.state().backend.profile_extras.gift_server.asked
}

fn times(page: &Page, what: &str) -> usize {
    asked(page).iter().filter(|a| a.starts_with(what)).count()
}

fn shown(page: &Page) -> usize {
    page.state().wrap.gifts.pager.gifts.len()
}

fn refuse(page: &mut Page, why: Option<&str>) {
    page.state_mut().backend.profile_extras.gift_server.refusal = why.map(str::to_owned);
}

fn told(page: &mut Page) -> Vec<String> {
    let events = std::mem::take(&mut page.state_mut().events);
    let texts = events.into_iter().filter_map(|event| match event {
        InfoWrapEvent::Toast(text) => Some(text),
        _ => None,
    });
    texts.collect()
}

fn scroll_down(page: &mut Page) {
    page.hover_at(Pos2::new(210.0, 400.0));
    page.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -3_000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    page.run_steps(40);
}

#[test]
fn scrolling_down_brings_all_gifts() {
    let mut page = own_page(gifts(120));
    assert_eq!(shown(&page), 50, "one part first");
    assert_eq!(times(&page, "gifts from"), 1);
    for _ in 0..4 {
        scroll_down(&mut page);
    }
    assert_eq!(shown(&page), 120);
    let parts: Vec<_> = asked(&page)
        .iter()
        .filter(|a| a.starts_with("gifts from"))
        .collect();
    assert_eq!(
        parts,
        ["gifts from \"\"", "gifts from \"50\"", "gifts from \"100\""]
    );
    let keys = page.state().wrap.gifts.pager.gifts.iter();
    let keys: std::collections::HashSet<_> = keys.map(|g| g.saved.copy_key()).collect();
    assert_eq!(keys.len(), 120, "none twice");
}

#[test]
fn a_part_that_did_not_come_is_asked_for_again_after_a_pause() {
    let mut page = own_page(gifts(120));
    refuse(&mut page, Some("request timed out"));
    scroll_down(&mut page);
    let tries = times(&page, "gifts from");
    assert_eq!(tries, 2, "not in every frame");
    assert_eq!(shown(&page), 50, "the others stay");
    refuse(&mut page, None);
    page.state_mut().wrap.gifts.retry_now();
    page.run_steps(4);
    assert!(shown(&page) >= 100);
}

#[test]
fn a_refused_list_says_why_and_is_not_asked_for_again() {
    let page = page_of(OWN, |backend| {
        let server = &mut backend.profile_extras.gift_server;
        server.refusal = Some("RPC error 400: PEER_ID_INVALID".to_owned());
    });
    assert_eq!(times(&page, "gifts from"), 1);
    // In words, and not with the name the server gives it.
    let told = user_error::gift_refused("RPC error 400: PEER_ID_INVALID");
    assert!(!told.contains("PEER_ID") && has(&page, &told), "{told}");
}

#[test]
fn another_filter_starts_again_and_the_old_answer_is_not_shown() {
    let mut list = gifts(3);
    list.push(unique(1));
    let mut page = own_page(list);
    assert_eq!(shown(&page), 4);
    page.state_mut().backend.server.hold();
    page.state_mut().wrap.gifts.top_command("gifts:unique");
    page.run_steps(2);
    assert_eq!(shown(&page), 4, "the old ones stay until the answer");
    page.state_mut().wrap.gifts.top_command("gifts:limited");
    page.run_steps(2);
    // Limited ones are excluded too now: nothing is left of these four.
    let answered = page.state_mut().backend.answer_next();
    assert!(answered);
    page.run_steps(2);
    assert_eq!(shown(&page), 4, "that was the answer to the older question");
    while page.state_mut().backend.answer_next() {}
    page.run_steps(2);
    assert_eq!(shown(&page), 0);
    assert!(has(&page, &tr::lng_peer_gifts_empty_search()));
    let all = tr::lng_peer_gifts_view_all();
    page.get_by_label(&all).click();
    page.run_steps(2);
    while page.state_mut().backend.answer_next() {}
    page.run_steps(2);
    assert_eq!(shown(&page), 4);
}

#[test]
fn the_filter_never_excludes_everything() {
    let after = |lines: &[&str]| {
        let start = PeerGiftsFilter::default();
        lines.iter().fold(start, |filter, line| {
            filter_after(filter, line).expect("a line of the menu")
        })
    };
    // `InnerWidget::fillMenu`.
    let f = after(&["gifts:limited", "gifts:unique", "gifts:unlimited"]);
    assert!(f.skip_unlimited && f.skip_unique && !f.skip_limited);
    let f = after(&[
        "gifts:unlimited",
        "gifts:upgradable",
        "gifts:limited",
        "gifts:unique",
    ]);
    assert!(!f.skip_unlimited && f.skip_upgradable && f.skip_limited && f.skip_unique);
    let f = after(&["gifts:saved", "gifts:unsaved"]);
    assert!(f.skip_unsaved && !f.skip_saved);
    let f = after(&["gifts:unsaved", "gifts:saved"]);
    assert!(f.skip_saved && !f.skip_unsaved);
    assert!(after(&["gifts:by_value"]).sort_by_value);
    assert_eq!(filter_after(PeerGiftsFilter::default(), "own:edit"), None);
}

#[test]
fn a_click_opens_the_gift_and_escape_closes_it() {
    let mut page = own_page(vec![unique(7), sample(1)]);
    click(&mut page, "Golden Trophy");
    let about = "Availability: ";
    assert!(has(&page, about));
    assert!(has(&page, "Great presentation!"));
    page.key_press(Key::Escape);
    page.run_steps(4);
    assert!(!has(&page, about));
    let section = page.state().wrap.current_section();
    assert_eq!(section, InfoSection::PeerGifts { peer_id: OWN });
    click(&mut page, "Star #7");
    for text in ["Nebula Brass  ·  1.5%", "Midnight Indigo", "Star Chart"] {
        assert!(has(&page, text), "{text}");
    }
}

#[test]
fn a_gift_is_turned_into_stars_after_the_question() {
    let mut page = own_page(gifts(2));
    click(&mut page, "Gift 1");
    click(&mut page, &tr::lng_gift_sell_small(85));
    assert_eq!(times(&page, "convert"), 0);
    assert!(has(&page, "85 Stars"));
    assert!(has(&page, "90 days"), "the days that are left");
    refuse(&mut page, Some("request timed out"));
    click(&mut page, &tr::lng_gift_convert_sure());
    assert!(has(&page, &user_error::no_answer_text()), "it stays open");
    refuse(&mut page, None);
    click(&mut page, &tr::lng_gift_convert_sure());
    assert_eq!(times(&page, "convert"), 2);
    assert_eq!(told(&mut page), ["You got 85 Stars for this gift."]);
    assert_eq!(shown(&page), 1);
    assert!(page.state().wrap.gifts.boxes.is_empty());
}

#[test]
fn the_time_to_convert_ends() {
    let rights = GiftRights {
        owner: OWN,
        transfer: true,
        ..GiftRights::default()
    };
    let item = &gifts(1)[0];
    let sent = i64::from(item.saved.date);
    let period = i64::from(GiftLimits::default().convert_period);
    assert_eq!(convert_days(item, &rights, sent + period - 1), Some(1));
    assert_eq!(convert_days(item, &rights, sent + period - 86_401), Some(2));
    assert_eq!(convert_days(item, &rights, sent + period), None);
    let others = GiftRights::default();
    assert_eq!(convert_days(item, &others, sent), None);
}

/// The box that asks whether the gift goes to Mira.
fn transfer_to_mira(page: &mut Page) {
    menu(page, "Star #1");
    click(page, &tr::lng_gift_transfer_button());
    click(page, "Mira Vance");
}

#[test]
fn a_transfer_shows_the_person_and_the_price_and_happens_once() {
    let mut page = own_page(vec![unique(1), unique(2)]);
    transfer_to_mira(&mut page);
    let to = format!("transfer cost {}", MIRA.0);
    assert_eq!(times(&page, &to), 1, "the server says the price first");
    assert!(has(
        &page,
        "transfer ownership of Star #1 to Mira for 25 Stars"
    ));
    assert_eq!(times(&page, "transfer 1"), 0);
    page.state_mut().backend.server.hold();
    let button = tr::lng_gift_transfer_button_for("⭐ 25");
    click(&mut page, &button);
    // It turns: a second click and Enter do nothing.
    click(&mut page, &button);
    page.key_press(Key::Enter);
    page.run_steps(3);
    assert_eq!(page.state().backend.server.waiting(), 1);
    assert!(page.state_mut().backend.answer_next());
    page.run_steps(3);
    let sent = format!("transfer {} for Stars(25)", MIRA.0);
    assert_eq!(times(&page, &sent), 1);
    let events = &page.state().events;
    assert!(events.contains(&InfoWrapEvent::OpenHistory(MIRA)));
    assert_eq!(shown(&page), 1, "it is not here any more");
    assert_eq!(told(&mut page).len(), 1);
}

#[test]
fn without_a_price_nothing_can_be_transferred() {
    let mut page = own_page(vec![unique(1)]);
    page.state_mut().backend.server.hold();
    transfer_to_mira(&mut page);
    // The price is on its way.
    page.key_press(Key::Enter);
    page.run_steps(3);
    assert_eq!(page.state().backend.server.waiting(), 1);
    let why = "RPC error 400: USER_DISALLOWED_STARGIFTS";
    refuse(&mut page, Some(why));
    assert!(page.state_mut().backend.answer_next());
    page.run_steps(3);
    assert!(has(&page, &tr::lng_edit_privacy_gifts_restricted()));
    page.key_press(Key::Enter);
    page.run_steps(3);
    assert_eq!(page.state().backend.server.waiting(), 0);
}

#[test]
fn a_new_price_is_shown_before_it_can_be_paid() {
    let mut page = own_page(vec![unique(1)]);
    transfer_to_mira(&mut page);
    let changed = "The price has changed: it is 30 Stars now. Nothing was paid.";
    page.state_mut().backend.server.hold();
    click(&mut page, &tr::lng_gift_transfer_button_for("⭐ 25"));
    refuse(&mut page, Some(changed));
    page.state_mut().backend.answer_next();
    page.run_steps(2);
    refuse(&mut page, None);
    let server = &mut page.state_mut().backend.profile_extras.gift_server;
    server.transfer = GiftCost::Stars(30);
    assert!(
        page.query_by_label(&tr::lng_gift_transfer_button_for("⭐ 25"))
            .is_none()
    );
    while page.state_mut().backend.answer_next() {}
    page.run_steps(2);
    assert!(has(&page, changed));
    click(&mut page, &tr::lng_gift_transfer_button_for("⭐ 30"));
    while page.state_mut().backend.answer_next() {}
    page.run_steps(2);
    assert_eq!(
        times(&page, &format!("transfer {} for Stars(30)", MIRA.0)),
        1
    );
}

#[test]
fn a_transfer_without_an_answer_says_so_and_the_next_click_asks() {
    let mut page = own_page(vec![unique(1)]);
    transfer_to_mira(&mut page);
    let unknown = user_error::payment_unknown_text();
    page.state_mut().backend.server.hold();
    let button = tr::lng_gift_transfer_button_for("⭐ 25");
    click(&mut page, &button);
    refuse(&mut page, Some(&unknown));
    page.state_mut().backend.answer_next();
    refuse(&mut page, None);
    page.run_steps(3);
    assert!(has(&page, &unknown));
    // The button is there still, with the same price.
    click(&mut page, &button);
    while page.state_mut().backend.answer_next() {}
    page.run_steps(3);
    assert_eq!(told(&mut page).len(), 1);
}

#[test]
fn a_closed_box_still_tells_how_the_payment_ended() {
    let mut page = own_page(vec![unique(1)]);
    transfer_to_mira(&mut page);
    page.state_mut().backend.server.hold();
    click(&mut page, &tr::lng_gift_transfer_button_for("⭐ 25"));
    page.key_press(Key::Escape);
    page.run_steps(3);
    assert!(page.state().wrap.gifts.is_waiting());
    // The profile shows something else by then.
    page.state_mut().wrap.set_peer(MIRA);
    page.state_mut().backend.answer_next();
    page.run_steps(3);
    let told = told(&mut page);
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("Star #1"), "{told:?}");
    let opened = |e: &InfoWrapEvent| matches!(e, InfoWrapEvent::OpenHistory(_));
    assert!(!page.state().events.iter().any(opened));
}

#[test]
fn a_gift_that_cannot_be_transferred_yet_says_when() {
    let mut item = unique(1);
    let later = i32::try_from(now_unix() + 3 * 86_400 + 60).expect("a date");
    let gift = item.saved.info.unique.as_mut().expect("unique");
    gift.can_transfer_at = later;
    gift.can_resell_at = later;
    let mut page = own_page(vec![item]);
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_transfer_button());
    assert!(told(&mut page)[0].contains(&tr::lng_gift_transfer_early("3 days")));
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_transfer_sell());
    assert!(told(&mut page)[0].contains(&tr::lng_gift_resale_early("3 days")));
    assert!(page.state().wrap.gifts.boxes.is_empty());
}

#[test]
fn hiding_and_showing_waits_for_the_server() {
    let mut page = own_page(vec![unique(1)]);
    refuse(&mut page, Some("RPC error 400: STARGIFT_INVALID"));
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_menu_hide());
    let hidden = |page: &Page| page.state().wrap.gifts.pager.gifts[0].saved.hidden;
    assert!(!hidden(&page));
    let why = user_error::gift_refused("RPC error 400: STARGIFT_INVALID");
    assert!(!why.contains("STARGIFT"), "{why}");
    assert_eq!(told(&mut page), [why]);
    refuse(&mut page, None);
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_menu_hide());
    assert!(hidden(&page));
    assert_eq!(told(&mut page), [tr::lng_gift_display_done_hide()]);
    menu(&mut page, "Star #1");
    assert!(
        !has(&page, &tr::lng_context_pin_to_top()),
        "hidden ones are not pinned"
    );
    click(&mut page, &tr::lng_gift_menu_show());
    assert!(!hidden(&page));
}

#[test]
fn one_pin_too_many_takes_the_place_of_another() {
    let mut list: Vec<_> = (1..=3).map(unique).collect();
    list[0].saved.pinned = true;
    list[1].saved.pinned = true;
    let mut page = page_of(OWN, |backend| {
        backend.profile_extras.gift_server.limits.pinned = 2;
        backend.profile_extras.set_gifts(OWN, list);
    });
    menu(&mut page, "Star #3");
    click(&mut page, &tr::lng_context_pin_to_top());
    assert!(has(&page, &tr::lng_gift_many_pinned_title()));
    let unpin = tr::lng_context_unpin_from_top();
    click(&mut page, &unpin);
    assert_eq!(times(&page, "pin"), 1, "none is chosen yet");
    let cards: Vec<_> = page.query_all_by_label("Star #1").collect();
    cards.last().expect("the card in the box").click();
    drop(cards);
    page.run_steps(3);
    click(&mut page, &unpin);
    assert_eq!(times(&page, "pin"), 2);
    let pinned = |page: &Page| {
        let gifts = page.state().wrap.gifts.pager.gifts.iter();
        let pinned = gifts.filter(|g| g.saved.pinned).map(|g| g.title.clone());
        pinned.collect::<Vec<_>>()
    };
    assert_eq!(pinned(&page), ["Star #2", "Star #3"]);
    let note = told(&mut page);
    assert!(
        note[0].contains("Star #3") && note[0].contains("Star #1"),
        "{note:?}"
    );
    menu(&mut page, "Star #2");
    click(&mut page, &unpin);
    assert_eq!(pinned(&page), ["Star #3"]);
}

#[test]
fn wearing_needs_premium_and_can_be_ended() {
    let mut page = own_page(vec![unique(1)]);
    page.state_mut().backend.profile_extras.gift_server.premium = false;
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_transfer_wear());
    let start = tr::lng_gift_wear_start();
    click(&mut page, &start);
    assert_eq!(times(&page, "wear"), 0);
    assert!(told(&mut page)[0].contains("Telegram Premium"));
    page.state_mut().backend.profile_extras.gift_server.premium = true;
    click(&mut page, &start);
    assert_eq!(told(&mut page), ["You put on Star #1"]);
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_transfer_take_off());
    assert_eq!(told(&mut page), ["You took off Star #1"]);
}

#[test]
fn a_price_outside_of_the_limits_is_not_sent() {
    let limits = GiftLimits::default();
    let mut sell = SellBox::new(unique(1), &limits);
    assert_eq!(sell.note(), (tr::lng_gift_sell_amount(100), false));
    sell.stars = "1000".to_owned();
    assert_eq!(sell.note(), (tr::lng_gift_sell_amount(800), false));
    sell.stars = "124".to_owned();
    assert_eq!(sell.note(), (tr::lng_gift_sell_about("80%"), false));
    assert_eq!(sell.price(), None);
    sell.stars = "35001".to_owned();
    assert!(sell.note().1 && sell.price().is_none());
    for text in ["", "ten", "-5", "1.5", "99999999999999999999"] {
        sell.stars = text.to_owned();
        assert!(sell.price().is_none(), "{text}");
    }
    sell.only_ton = true;
    sell.grams = "2,5".to_owned();
    let price = sell.price().expect("a price");
    assert!(price.is_ton());
    assert_eq!((price.whole(), price.nano()), (2, 500_000_000));
    assert_eq!(sell.note(), (tr::lng_gift_sell_amount_ton(2.0), false));
    sell.grams = "0.2".to_owned();
    assert!(sell.price().is_none());
}

#[test]
fn grams_are_read_as_they_are_written() {
    for (text, nanos) in [
        ("1", 1_000_000_000),
        ("0.25", 250_000_000),
        (".5", 500_000_000),
        ("12.000000001", 12_000_000_001),
    ] {
        assert_eq!(parse_grams(text), Some(nanos), "{text}");
        assert_eq!(parse_grams(&grams(nanos)), Some(nanos));
    }
    for text in [
        "",
        ".",
        "1.2.3",
        "1e3",
        "-1",
        "0.0000000001",
        "9999999999999",
    ] {
        assert_eq!(parse_grams(text), None, "{text}");
    }
}

#[test]
fn a_gift_is_offered_changed_and_taken_from_sale() {
    let mut page = own_page(vec![unique(1)]);
    menu(&mut page, "Star #1");
    click(&mut page, &tr::lng_gift_transfer_sell());
    // The price such gifts start with.
    assert!(has(&page, "You will receive 400 Stars."));
    click(&mut page, &tr::lng_gift_sell_put());
    assert_eq!(times(&page, "price 500.0"), 1);
    assert_eq!(told(&mut page), ["Star #1 is now for sale!"]);
    menu(&mut page, "Star #1");
    assert!(has(&page, &tr::lng_gift_transfer_update()));
    click(&mut page, &tr::lng_gift_transfer_unlist());
    assert!(has(&page, &tr::lng_gift_sell_unlist_sure()));
    assert_eq!(times(&page, "price 0.0"), 0);
    click(&mut page, &tr::lng_gift_transfer_unlist());
    assert_eq!(times(&page, "price 0.0"), 1);
    assert_eq!(told(&mut page), ["Star #1 is removed from sale."]);
}

#[test]
fn an_upgrade_shows_its_price_or_that_the_sender_has_paid() {
    let mut paid = gifts(2);
    paid[1].saved.stars_upgraded_by_sender = 500;
    let mut page = own_page(paid);
    click(&mut page, "Gift 1");
    click(&mut page, &tr::lng_gift_unique_upgrade());
    let button = tr::lng_gift_upgrade_button("⭐ 1,000");
    click(&mut page, &tr::lng_gift_upgrade_add_comment());
    click(&mut page, &button);
    assert_eq!(times(&page, "upgrade for Stars(1000), keep true"), 1);
    assert_eq!(told(&mut page), [tr::lng_gift_upgraded_title()]);
    click(&mut page, "Gift 2");
    click(&mut page, &tr::lng_gift_upgrade_free());
    click(&mut page, &tr::lng_gift_upgrade_confirm());
    assert_eq!(times(&page, "upgrade for Free, keep true"), 1);
}

#[test]
fn collections_are_made_renamed_filled_and_deleted() {
    let mut page = page_of(OWN, |backend| {
        backend.profile_extras.set_gifts(OWN, gifts(3));
    });
    let add = format!("+{}", tr::lng_gift_collection_add());
    click(&mut page, &add);
    let create = tr::lng_gift_collection_new_create();
    // Without a name nothing is asked.
    click(&mut page, &create);
    assert_eq!(times(&page, "new collection"), 0);
    page.event(egui::Event::Text("Best".to_owned()));
    page.run_steps(3);
    click(&mut page, &create);
    assert_eq!(times(&page, "new collection Best"), 1);
    assert!(
        has(&page, &tr::lng_gift_collection_empty_title()),
        "it is shown"
    );

    click(&mut page, &tr::lng_gift_collection_add_button());
    click(&mut page, "Gift 1");
    click(&mut page, "Gift 3");
    let save = tr::lng_gift_collection_add_button();
    let buttons = page.query_all_by_label(&save);
    buttons.last().expect("the button of the box").click();
    page.run_steps(6);
    assert_eq!(shown(&page), 2);
    assert!(has(&page, "Best (2)"));

    menu(&mut page, "Gift 1");
    click(&mut page, &tr::lng_gift_collection_remove_from());
    assert_eq!(shown(&page), 1);
    assert!(has(&page, "Best (1)"));

    page.state_mut()
        .wrap
        .gifts
        .top_command("gifts:delete_collection");
    page.run_steps(4);
    assert!(has(&page, &tr::lng_gift_collection_delete_sure()));
    click(&mut page, &tr::lng_gift_collection_delete_button());
    assert!(!has(&page, "Best"));
    assert_eq!(shown(&page), 3, "the gifts are still here");
}

#[test]
fn a_gift_is_put_into_a_collection_from_its_menu() {
    let mut page = own_page(gifts(2));
    menu(&mut page, "Gift 1");
    click(&mut page, &tr::lng_gift_collection_add_to());
    page.run_steps(20);
    click(&mut page, "Favorites");
    assert_eq!(times(&page, "collection 101 +1 -0"), 1);
    let gift = &page.state().wrap.gifts.pager.gifts[0];
    assert_eq!(gift.saved.collection_ids, [101]);
}

#[test]
fn the_gifts_of_others_are_only_looked_at() {
    let mut page = page_of(MIRA, |_| {});
    let page_menu = page.state().wrap.gifts.top_menu();
    // Sorting, a line, and four filters.
    assert_eq!(page_menu.len(), 6);
    menu(&mut page, "Astral Compass #42");
    assert!(has(&page, &tr::lng_context_copy_link()));
    for text in [
        tr::lng_gift_menu_hide(),
        tr::lng_gift_transfer_button(),
        tr::lng_gift_transfer_wear(),
        tr::lng_gift_transfer_sell(),
        tr::lng_gift_collection_add_to(),
        tr::lng_context_pin_to_top(),
    ] {
        assert!(page.query_by_label(&text).is_none(), "{text}");
    }
    click(&mut page, &tr::lng_context_copy_link());
    assert_eq!(told(&mut page), [tr::lng_channel_public_link_copied()]);
    click(&mut page, "Golden Trophy");
    assert!(
        page.query_by_label(&tr::lng_gift_unique_upgrade())
            .is_none()
    );
    click(&mut page, &tr::lng_box_ok());
    assert!(page.state().wrap.gifts.boxes.is_empty());
}

#[test]
fn the_box_about_a_gift_that_is_gone_is_closed() {
    let mut page = own_page(gifts(2));
    let item = page.state().wrap.gifts.pager.gifts[0].clone();
    let key = item.saved.copy_key();
    let gifts = &mut page.state_mut().wrap.gifts;
    gifts.open(GiftBoxKind::Detail(item.clone()));
    gifts.open(GiftBoxKind::Ask(Question::Convert(item)));
    gifts.gone(key);
    assert!(gifts.boxes.is_empty());
    assert_eq!(shown(&page), 1);
}

/// Draws the page to a PNG with two pixels for each point.
#[test]
#[ignore = "saves pictures of the gifts of a profile under RUSTGRAM_SNAPSHOT_DIR"]
fn capture_the_gifts_of_a_profile() {
    let Ok(folder) = std::env::var("RUSTGRAM_SNAPSHOT_DIR") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    crate::payments::tests_tgb2892::install_cakes();
    let colors = InfoColors::for_mode(ThemeMode::Day);
    let mut backend = MockBackend::new();
    let mut list = vec![sample(0)];
    let looks = [
        (0x4f, 0xa3, 0x6b),
        (0xc0, 0x5a, 0x7a),
        (0xd0, 0x8a, 0x2e),
        (0x6a, 0x5a, 0xc8),
    ];
    for (number, (r, g, b)) in (1..).zip(looks) {
        let mut item = unique(number * 31);
        let gift = item.saved.info.unique.as_mut().expect("unique");
        gift.backdrop.center_color = tg_payments::star_gifts::RgbColor::new(r, g, b);
        gift.backdrop.edge_color = tg_payments::star_gifts::RgbColor::new(r / 2, g / 2, b / 2);
        item.saved.pinned = number == 1;
        item.saved.collection_ids = vec![101];
        list.push(item);
    }
    list.extend(gifts(9));
    list.push(sample(2));
    backend.profile_extras.set_gifts(OWN, list);
    let mut wrap = InfoWrapWidget::for_peer(OWN);
    wrap.open_peer_gifts();
    let state = State {
        wrap,
        backend,
        events: Vec::new(),
    };
    let mut page: Page = Harness::builder()
        .with_size(Vec2::new(420.0, 760.0))
        .with_pixels_per_point(2.0)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .build_ui_state(
            move |ui, st: &mut State| {
                let events = st.wrap.show(ui, &mut st.backend, false, &colors);
                st.events.extend(events);
            },
            state,
        );
    page.run_steps(12);
    let save = |page: &mut Page, name: &str| {
        page.run_steps(25);
        let picture = page.render().expect("a picture");
        picture.save(folder.join(name)).expect("saved");
    };
    save(&mut page, "list.png");
    page.get_by_label(crate::info::strings::TOOLTIP_MORE_ACTIONS)
        .click();
    save(&mut page, "menu.png");
    page.key_press(Key::Escape);
    page.run_steps(4);
    menu(&mut page, "Star #31");
    save(&mut page, "gift-menu.png");
    page.key_press(Key::Escape);
    page.run_steps(4);
    click(&mut page, "Star #31");
    save(&mut page, "detail.png");
    page.key_press(Key::Escape);
    page.run_steps(4);
    click(&mut page, "Gift 1");
    save(&mut page, "detail-plain.png");
    click(&mut page, &tr::lng_gift_unique_upgrade());
    save(&mut page, "upgrade.png");
    page.key_press(Key::Escape);
    page.run_steps(4);
    page.key_press(Key::Escape);
    page.run_steps(4);
    menu(&mut page, "Star #31");
    click(&mut page, &tr::lng_gift_transfer_button());
    save(&mut page, "recipient.png");
    click(&mut page, "Mira Vance");
    save(&mut page, "transfer.png");
    page.key_press(Key::Escape);
    page.run_steps(4);
    page.key_press(Key::Escape);
    page.run_steps(4);
    menu(&mut page, "Star #31");
    click(&mut page, &tr::lng_gift_transfer_sell());
    save(&mut page, "sell.png");
}

#[test]
fn gifts_of_one_kind_from_many_people_are_all_shown() {
    let mut list = gifts(30);
    for (number, item) in (0_i64..).zip(&mut list) {
        // In the profile of somebody else the server tells no number.
        item.saved.manage_id = None;
        item.saved.from_id = tg_data::PeerId(MIRA.0 + number);
    }
    let page = page_of(MIRA, |backend| backend.profile_extras.set_gifts(MIRA, list));
    assert_eq!(shown(&page), 30);
}

#[test]
fn a_list_that_was_started_again_does_not_wait_for_a_scroll() {
    let mut page = own_page(gifts(200));
    scroll_down(&mut page);
    scroll_down(&mut page);
    page.hover_at(Pos2::new(210.0, 400.0));
    let before = times(&page, "gifts from \"\"");
    page.state_mut().wrap.gifts.reload();
    page.run_steps(5);
    assert_eq!(times(&page, "gifts from \"\""), before + 1);
}

#[test]
fn a_held_enter_pays_for_nothing() {
    let mut page = own_page(gifts(1));
    let enter = |pressed| egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    // It went down before the box was there, and egui calls all that follow repeats.
    page.event(enter(true));
    page.run_steps(1);
    click(&mut page, "Gift 1");
    click(&mut page, &tr::lng_gift_unique_upgrade());
    for _ in 0..5 {
        page.event(enter(true));
        page.run_steps(1);
    }
    assert_eq!(times(&page, "upgrade for"), 0);
    page.event(enter(false));
    page.event(enter(true));
    page.run_steps(3);
    assert_eq!(times(&page, "upgrade for"), 1);
}
