//! What the screens for gifts and statistics look like while the server is slow, refuses or does
//! not answer: they open at once, a button turns and works once, and typed text stays.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app::live::LiveSession;
use tg_app::payments::backend::PaymentsBackend;
use tg_app::payments::star_gifts::StarGiftModal;
use tg_app::payments::{PaymentsScreen, PaymentsScreenHost};
use tg_app::session_api::AppSession;
use tg_app::stand_in::theme::{Palette, ThemeMode};
use tg_app::statistics::earn::WithdrawalPromptState;
use tg_app::statistics::{StatisticsScreen, StatisticsScreenHost};
use tg_app::window::controller::WebViewHostRequest;
use tg_app_core::view_work::HasWork;
use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::live_tests_window_wiring::{LiveTestEnv, WiringFakeRpc};
use crate::send_wait::{wait_asked, wait_for, wait_screen};

type Status = tl_fns::premium::GetBoostsStatus;
type BoostList = tl_fns::premium::GetBoostsList;
type Link = tl_fns::payments::GetStarsRevenueWithdrawalUrl;
type SendForm = tl_fns::payments::SendStarsForm;
type GetForm = tl_fns::payments::GetPaymentForm;

fn boosts(level: i32) -> tl_enums::premium::BoostsStatus {
    tl_enums::premium::BoostsStatus::BoostsStatus(tl_types::premium::BoostsStatus {
        my_boost: false,
        level,
        current_level_boosts: 1,
        boosts: 3,
        gift_boosts: None,
        next_level_boosts: Some(9),
        premium_audience: None,
        boost_url: "https://t.me/boost/live_news_chan".to_owned(),
        prepaid_giveaways: None,
        my_boost_slots: None,
    })
}

fn enqueue_boosts(fake: &WiringFakeRpc, level: i32) {
    fake.enqueue_ok(Status::CONSTRUCTOR_ID, &boosts(level));
    for _ in 0..2 {
        fake.enqueue_ok(
            BoostList::CONSTRUCTOR_ID,
            &tl_enums::premium::BoostsList::BoostsList(tl_types::premium::BoostsList {
                count: 0,
                boosts: Vec::new(),
                next_offset: None,
                users: Vec::new(),
            }),
        );
    }
}

fn statistics(live: &LiveSession) -> Harness<'static, StatisticsScreenHost> {
    let mut host = StatisticsScreenHost::new(live.create_stats_backend(), ThemeMode::Day);
    host.open_screen_fresh(StatisticsScreen::Boosts);
    Harness::builder()
        .with_size(Vec2::new(700.0, 700.0))
        .build_ui_state(
            |ui, host: &mut StatisticsScreenHost| {
                let _ = host.show(ui, true);
            },
            host,
        )
}

#[test]
fn statistics_open_at_once_tell_a_failure_and_load_by_themselves() {
    let env = LiveTestEnv::boot(9_801, 9_802, 9_803);
    let live = env.workspace.live_session();
    let fake = env.fake.clone();
    live.set_stats_target_peer(env.channel_peer);
    fake.hold(Status::CONSTRUCTOR_ID, true);
    let mut harness = statistics(live);
    harness.run_steps(3);
    assert!(harness.state().boosts_view().is_none());
    let failed = tg_lang::hardcoded::server_error();
    assert!(harness.query_by_label(failed).is_none());

    // The server is gone: the page says so, and asks again without a click.
    fake.hold(Status::CONSTRUCTOR_ID, false);
    wait_screen(&mut harness, "the failure", |h| {
        h.query_by_label(failed).is_some()
    });
    enqueue_boosts(&fake, 4);
    wait_screen(&mut harness, "the page", |h| {
        h.state().boosts_view().is_some()
    });
    assert_eq!(fake.invoked_count(Status::CONSTRUCTOR_ID), 2);
    let view = harness.state().boosts_view().expect("page");
    assert_eq!(view.bundle.status.overview.level, 4);
}

#[test]
fn statistics_the_server_refuses_are_not_asked_for_again() {
    let env = LiveTestEnv::boot(9_805, 9_806, 9_807);
    let live = env.workspace.live_session();
    live.set_stats_target_peer(env.channel_peer);
    env.fake
        .enqueue_error(Status::CONSTRUCTOR_ID, "CHAT_ADMIN_REQUIRED");
    let mut harness = statistics(live);
    let failed =
        tg_app_core::user_error::box_error("statistics", "RPC error 400: CHAT_ADMIN_REQUIRED");
    assert_ne!(
        failed,
        tg_lang::hardcoded::server_error(),
        "the reason is told"
    );
    wait_screen(&mut harness, "the failure", |h| {
        h.query_by_label(&failed).is_some()
    });
    std::thread::sleep(std::time::Duration::from_millis(2_200));
    harness.run_steps(3);
    assert_eq!(env.fake.invoked_count(Status::CONSTRUCTOR_ID), 1);
    type Page = tl_fns::stats::GetBroadcastStats;
    assert_eq!(
        env.fake.invoked_count(Page::CONSTRUCTOR_ID),
        0,
        "nobody opened the page of the channel"
    );
}

#[test]
fn statistics_of_another_chat_do_not_show_the_answer_about_the_last_one() {
    let env = LiveTestEnv::boot(9_811, 9_812, 9_813);
    let live = env.workspace.live_session();
    let fake = env.fake.clone();
    live.set_stats_target_peer(env.channel_peer);
    fake.hold(Status::CONSTRUCTOR_ID, true);
    let mut harness = statistics(live);
    wait_for("the question", || {
        (fake.invoked_count(Status::CONSTRUCTOR_ID) == 1).then_some(())
    });
    // A person has no boosts.
    live.set_stats_target_peer(env.alice_peer);
    harness
        .state_mut()
        .open_screen_fresh(StatisticsScreen::Boosts);
    enqueue_boosts(&fake, 4);
    fake.hold(Status::CONSTRUCTOR_ID, false);
    wait_asked(live);
    harness.run_steps(3);
    assert!(harness.state().boosts_view().is_none());
    assert_eq!(fake.invoked_count(Status::CONSTRUCTOR_ID), 1);
}

fn two_step_password() -> tl_enums::account::Password {
    tl_enums::account::Password::Password(tl_types::account::Password {
        has_recovery: false,
        has_secure_values: false,
        has_password: false,
        current_algo: None,
        srp_b: None,
        srp_id: None,
        hint: None,
        email_unconfirmed_pattern: None,
        new_algo: tl_enums::PasswordKdfAlgo::Unknown,
        new_secure_algo: tl_enums::SecurePasswordKdfAlgo::Unknown,
        secure_random: Vec::new(),
        pending_reset_date: None,
        login_email_pattern: None,
    })
}

#[test]
fn a_withdrawal_that_fails_keeps_the_password_and_two_clicks_ask_once() {
    type Password = tl_fns::account::GetPassword;
    let env = LiveTestEnv::boot(9_821, 9_822, 9_823);
    let live = env.workspace.live_session();
    let fake = env.fake.clone();
    live.set_stats_target_peer(env.channel_peer);
    fake.hold(Password::CONSTRUCTOR_ID, true);
    let mut prompt = WithdrawalPromptState::default();
    prompt.open_for(true, None);
    prompt.password = "test-pass".to_owned();
    assert_eq!(prompt.submit(live, false), None);
    assert_eq!(prompt.submit(live, false), None);
    assert!(prompt.settle().is_empty());
    fake.hold(Password::CONSTRUCTOR_ID, false);
    wait_asked(live);
    assert_eq!(prompt.settle().len(), 1, "the failure is told");
    assert!(prompt.error.is_some());
    assert_eq!(prompt.password, "test-pass");
    assert_eq!(fake.invoked_count(Password::CONSTRUCTOR_ID), 1);

    // The card is closed before the answer: it does not come into the next card.
    fake.enqueue_ok(Password::CONSTRUCTOR_ID, &two_step_password());
    fake.enqueue_error(Link::CONSTRUCTOR_ID, "PASSWORD_MISSING");
    prompt.submit(live, false);
    prompt.close();
    prompt.open_for(true, None);
    wait_asked(live);
    assert_eq!(prompt.settle().len(), 1, "the failure is told");
    assert!(prompt.error.is_none() && prompt.url_result.is_none());
}

fn stars(amount: i64) -> tl_enums::StarsAmount {
    tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount { amount, nanos: 0 })
}

fn status() -> tl_enums::payments::StarsStatus {
    tl_enums::payments::StarsStatus::StarsStatus(tl_types::payments::StarsStatus {
        balance: stars(1_000),
        subscriptions: None,
        subscriptions_next_offset: None,
        subscriptions_missing_balance: None,
        history: Some(Vec::new()),
        next_offset: None,
        chats: Vec::new(),
        users: Vec::new(),
    })
}

fn gift() -> tl_enums::StarGift {
    tl_enums::StarGift::StarGift(tl_types::StarGift {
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
    })
}

fn gift_form() -> tl_enums::payments::PaymentForm {
    let price = tl_types::LabeledPrice {
        label: "Gift".to_owned(),
        amount: 50,
    };
    tl_enums::payments::PaymentForm::StarGift(tl_types::payments::PaymentFormStarGift {
        form_id: 77,
        invoice: tl_enums::Invoice::Invoice(tl_types::Invoice {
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
            prices: vec![tl_enums::LabeledPrice::LabeledPrice(price)],
            max_tip_amount: None,
            suggested_tip_amounts: None,
            terms_url: None,
            subscription_period: None,
        }),
    })
}

fn enqueue_shop(fake: &WiringFakeRpc) {
    fake.enqueue_ok(
        tl_fns::payments::GetStarGifts::CONSTRUCTOR_ID,
        &tl_enums::payments::StarGifts::StarGifts(tl_types::payments::StarGifts {
            hash: 0,
            gifts: vec![gift()],
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    fake.enqueue_ok(
        tl_fns::payments::GetSavedStarGifts::CONSTRUCTOR_ID,
        &tl_enums::payments::SavedStarGifts::SavedStarGifts(tl_types::payments::SavedStarGifts {
            count: 0,
            chat_notifications_enabled: None,
            gifts: Vec::new(),
            next_offset: None,
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    for _ in 0..4 {
        fake.enqueue_ok(tl_fns::payments::GetStarsStatus::CONSTRUCTOR_ID, &status());
        fake.enqueue_ok(
            tl_fns::payments::GetStarsTransactions::CONSTRUCTOR_ID,
            &status(),
        );
    }
}

/// The gift box for Alice, with a message typed.
fn gift_box(env: &mut LiveTestEnv) -> Harness<'static, PaymentsScreenHost> {
    let alice = env.alice_peer;
    let live = env.workspace.live_session_mut();
    live.set_gift_recipient(Some(alice));
    let mut host = PaymentsScreenHost::new(
        live.create_payments_backend(),
        live.create_passport_backend(),
    );
    host.select_screen(PaymentsScreen::StarGifts);
    let mut harness = Harness::builder()
        .with_size(Vec2::new(760.0, 900.0))
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
        })
        .build_ui_state(
            |ui, host: &mut PaymentsScreenHost| {
                let _ = host.show(ui, &Palette::day(), true);
            },
            host,
        );
    // The screen is open before anything has come.
    harness.run_steps(2);
    enqueue_shop(&env.fake);
    wait_screen(&mut harness, "the gifts", |h| {
        h.state_mut()
            .gifts_view_mut()
            .is_some_and(|view| !view.filtered_catalog().is_empty())
    });
    let view = harness.state_mut().gifts_view_mut().expect("gifts");
    let item = view.filtered_catalog()[0].clone();
    view.open_send_gift(item);
    if let Some(StarGiftModal::SendGift { message, .. }) = view.modal.as_mut() {
        *message = "For you".to_owned();
    }
    harness.run_steps(2);
    harness
}

/// The message in the gift box, when it is open.
fn typed(harness: &mut Harness<'static, PaymentsScreenHost>) -> Option<String> {
    let view = harness.state_mut().gifts_view_mut().expect("gifts");
    match view.modal.as_ref()? {
        StarGiftModal::SendGift { message, .. } => Some(message.clone()),
        _ => None,
    }
}

#[test]
fn the_gift_box_turns_sends_once_and_stays_when_the_server_refuses() {
    let mut env = LiveTestEnv::boot(9_831, 9_832, 9_833);
    let fake = env.fake.clone();
    let mut harness = gift_box(&mut env);
    let live = env.workspace.live_session();
    let send = "Send Gift for 50 Stars";
    fake.enqueue_ok(GetForm::CONSTRUCTOR_ID, &gift_form());
    fake.enqueue_error(SendForm::CONSTRUCTOR_ID, "STARGIFT_USAGE_LIMITED");
    fake.hold(SendForm::CONSTRUCTOR_ID, true);
    for _ in 0..2 {
        harness.get_by_label(send).click();
        harness.run_steps(2);
    }
    wait_for("the payment", || {
        (fake.invoked_count(SendForm::CONSTRUCTOR_ID) == 1).then_some(())
    });
    harness.get_by_label(send).click();
    harness.run_steps(2);
    assert_eq!(typed(&mut harness).as_deref(), Some("For you"));
    fake.hold(SendForm::CONSTRUCTOR_ID, false);
    wait_asked(live);
    harness.run_steps(2);
    assert_eq!(typed(&mut harness).as_deref(), Some("For you"));
    assert_eq!(fake.invoked_count(GetForm::CONSTRUCTOR_ID), 1);
    assert_eq!(fake.invoked_count(SendForm::CONSTRUCTOR_ID), 1);
}

#[test]
fn a_gift_that_fails_after_its_box_was_closed_is_still_told() {
    let mut env = LiveTestEnv::boot(9_841, 9_842, 9_843);
    let fake = env.fake.clone();
    let mut harness = gift_box(&mut env);
    let live = env.workspace.live_session();
    fake.enqueue_ok(GetForm::CONSTRUCTOR_ID, &gift_form());
    fake.enqueue_error(SendForm::CONSTRUCTOR_ID, "STARGIFT_USAGE_LIMITED");
    fake.hold(SendForm::CONSTRUCTOR_ID, true);
    harness.get_by_label("Send Gift for 50 Stars").click();
    harness.run_steps(2);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(2);
    let host = harness.state_mut();
    host.closed();
    assert!(host.is_waiting(), "it is still on its way");
    fake.hold(SendForm::CONSTRUCTOR_ID, false);
    wait_asked(live);
    assert_eq!(host.settle().len(), 1);
    assert!(!host.is_waiting());
}

/// The server says nothing about two links: both open in the browser, each once.
#[test]
fn web_links_do_not_wait_for_a_silent_server() {
    let mut env = LiveTestEnv::boot(9_851, 9_852, 9_853);
    let page = tl_fns::messages::GetWebPage::CONSTRUCTOR_ID;
    env.fake.hold(page, true);
    let window = env.workspace.controller_mut();
    let (first, second) = ("https://example.org/a", "https://example.org/b#part");
    let clicked = std::time::Instant::now();
    for link in [first, second, first] {
        window.open_link(link);
    }
    assert!(clicked.elapsed() < std::time::Duration::from_secs(1));
    assert!(window.take_webview_requests().is_empty());
    assert!(window.wait_link_answers(std::time::Duration::from_secs(10)));
    let opened = window.take_webview_requests();
    let is_browser = |link: &str| {
        let is_it = |request: &&WebViewHostRequest| matches!(request, WebViewHostRequest::OpenExternalUrl(url) if url == link);
        opened.iter().filter(is_it).count()
    };
    assert_eq!(
        (is_browser(first), is_browser(second)),
        (1, 1),
        "{opened:?}"
    );
    env.fake.hold(page, false);
}
