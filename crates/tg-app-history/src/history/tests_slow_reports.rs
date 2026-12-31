//! Reports, fact checks, poll statistics and widgets with a server that is slow or refuses: a click
//! asks once, a box keeps what was typed, and an answer goes only to the box that asked.

use std::time::{Duration, Instant};

use tg_app_core::core_types::dto::sponsored::{SponsoredReportOption, SponsoredReportOutcome};
use tg_app_core::history::sections_model::MessageReportReason;
use tg_app_info::info::reactions_list::PollVotersWidget;
use tg_text::TextWithEntities;
use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use super::box_questions::WidgetAsk;
use super::tests_slow_server::{SOON, TARGET, View, open_chat};
use super::*;

type Report = tl_fns::messages::Report;
type WriteCheck = tl_fns::messages::EditFactCheck;
type RemoveCheck = tl_fns::messages::DeleteFactCheck;
type ReportAd = tl_fns::messages::ReportSponsoredMessage;
type Stats = tl_fns::stats::GetPollStats;
type Query = tl_fns::messages::GetBotWidgetQueryAnswer;

/// Takes answers until `done`.
fn wait_for(view: &mut View, what: &str, mut done: impl FnMut(&View) -> bool) {
    let deadline = Instant::now() + SOON;
    loop {
        view.widget.settle_chat_work(&mut view.live, view.now);
        if done(view) {
            return;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn is_answered(view: &View) -> bool {
    format!("{:?}", view.widget.chat_work) == "ChatWork([])"
}

fn report(view: &mut View) {
    let about = (view.group, vec![TARGET]);
    let (reason, comment) = (MessageReportReason::Spam, "It is a copy".to_owned());
    view.widget
        .report_shown(about, reason, comment, &mut view.live, view.now);
}

fn open_report(view: &mut View) {
    let mut shown = ReportMessageBoxState::new(view.group, vec![TARGET]);
    shown.comment = "It is a copy".to_owned();
    view.widget.report_box = Some(shown);
}

#[test]
fn a_report_is_open_until_the_server_agrees() {
    let mut view = open_chat();
    open_report(&mut view);
    view.rpc.hold(true);
    view.rpc
        .enqueue_ok(Report::CONSTRUCTOR_ID, &tl_enums::ReportResult::Reported);
    report(&mut view);
    for _ in 0..3 {
        view.frame();
    }
    let shown = view.widget.report_box.as_ref().expect("open");
    assert!(shown.asks.is_some(), "the button turns");
    view.rpc.hold(false);
    wait_for(&mut view, "the end", |view| {
        view.widget.report_box.is_none()
    });
    assert_eq!(view.rpc.recorded_of::<Report>().len(), 1);
    assert!(view.toast().is_some());
}

#[test]
fn a_refused_report_keeps_the_text_and_can_be_sent_again() {
    let mut view = open_chat();
    open_report(&mut view);
    view.rpc
        .enqueue_err(Report::CONSTRUCTOR_ID, "PEER_ID_INVALID");
    report(&mut view);
    wait_for(&mut view, "the answer", is_answered);
    let shown = view.widget.report_box.as_ref().expect("still open");
    assert_eq!(shown.comment, "It is a copy");
    assert!(shown.asks.is_none() && shown.error.is_some());
    view.rpc
        .enqueue_ok(Report::CONSTRUCTOR_ID, &tl_enums::ReportResult::Reported);
    report(&mut view);
    wait_for(&mut view, "the end", |view| {
        view.widget.report_box.is_none()
    });
}

#[test]
fn the_answer_to_a_closed_box_is_told_and_not_shown_in_the_next_one() {
    let mut view = open_chat();
    open_report(&mut view);
    view.rpc.hold(true);
    view.rpc
        .enqueue_err(Report::CONSTRUCTOR_ID, "PEER_ID_INVALID");
    report(&mut view);
    view.widget.report_box = None;
    open_report(&mut view);
    view.rpc.hold(false);
    wait_for(&mut view, "the answer", is_answered);
    let next = view.widget.report_box.as_ref().expect("the next box");
    assert!(next.error.is_none());
    assert!(view.toast().is_some(), "the failure is still told");
}

#[test]
fn two_changes_of_a_fact_check_are_made_in_the_order_of_the_clicks() {
    let mut view = open_chat();
    view.rpc.hold(true);
    for text in ["Not true", ""] {
        let (post, text) = ((view.group, TARGET), TextWithEntities::simple(text));
        view.widget
            .write_fact_check(post, text, &mut view.live, view.now);
    }
    wait_for(&mut view, "the first request", |view| {
        view.rpc.recorded_of::<WriteCheck>().len() == 1
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(view.rpc.recorded_of::<RemoveCheck>().is_empty());
    view.rpc.hold(false);
    wait_for(&mut view, "both answers", is_answered);
    assert_eq!(view.rpc.recorded_of::<RemoveCheck>().len(), 1);
}

#[test]
fn a_step_of_an_ad_report_that_fails_can_be_chosen_again() {
    let mut view = open_chat();
    let mut shown = sponsored::ReportSponsoredBoxState::asking(vec![1]);
    shown.apply_outcome(SponsoredReportOutcome::ChooseOption {
        title: "What is wrong?".to_owned(),
        options: vec![SponsoredReportOption {
            option: b"7".to_vec(),
            text: "Fraud".to_owned(),
        }],
    });
    view.widget.report_sponsored_box = Some(shown);
    view.rpc.enqueue_err(ReportAd::CONSTRUCTOR_ID, "AD_EXPIRED");
    view.widget
        .report_ad(vec![1], b"7".to_vec(), &mut view.live, view.now);
    wait_for(&mut view, "the answer", is_answered);
    let shown = view.widget.report_sponsored_box.as_ref().expect("open");
    assert_eq!(shown.options.len(), 1);
    assert!(shown.error.is_some() && shown.asks.is_none());
}

#[test]
fn the_statistics_of_a_poll_are_asked_for_once_and_a_failure_is_shown() {
    let mut view = open_chat();
    let mut modal = PollVotersWidget::new(
        view.group,
        TARGET,
        tg_app_core::history::backend::PollAttachment {
            question: "Lunch?".to_owned(),
            is_quiz: false,
            is_anonymous: true,
            multiple_choice: false,
            closed: false,
            options: Vec::new(),
            total_voters: 0,
            explanation: None,
            sending: Vec::new(),
            ..Default::default()
        },
        Default::default(),
    );
    modal.show_stats = true;
    view.widget.poll_voters_modal = Some(modal);
    view.rpc.hold(true);
    view.rpc
        .enqueue_err(Stats::CONSTRUCTOR_ID, "STATS_UNAVAILABLE");
    for _ in 0..3 {
        // The box asks in every frame.
        let of_poll = (view.group, TARGET);
        view.widget
            .ask_poll_stats(of_poll, false, &mut view.live, view.now);
    }
    view.rpc.hold(false);
    wait_for(&mut view, "the answer", is_answered);
    let modal = view.widget.poll_voters_modal.as_ref().expect("open");
    let told = modal.stats_error.as_deref();
    assert_eq!(told, Some("STATS_UNAVAILABLE"));
    assert_eq!(view.rpc.recorded_of::<Stats>().len(), 1);
}

#[test]
fn a_widget_hears_only_the_answers_to_its_own_questions() {
    let mut view = open_chat();
    let open = |view: &mut View| {
        let host =
            tg_app_media::webview::widget_host::LiveWidgetHost::new(view.group, TARGET, b"", false);
        view.widget.active_widget_host = Some(host);
        view.widget.active_widget_query_status = None;
        view.widget.widget_number += 1;
    };
    let ask = |view: &mut View| {
        let answer = tl_types::messages::BotWidgetQueryAnswer {
            result: Some("pong".to_owned()),
        };
        let answer = tl_enums::messages::BotWidgetQueryAnswer::BotWidgetQueryAnswer(answer);
        view.rpc.enqueue_ok(Query::CONSTRUCTOR_ID, &answer);
        let query = WidgetAsk::Query {
            request_id: 1,
            data: b"ping".to_vec(),
            with_wallet: false,
        };
        let of = (view.group, TARGET);
        view.widget
            .ask_for_widget(of, query, &mut view.live, view.now);
    };
    open(&mut view);
    ask(&mut view);
    wait_for(&mut view, "the answer", is_answered);
    let status = view.widget.active_widget_query_status.as_deref();
    assert_eq!(status, Some("pong"));

    view.rpc.hold(true);
    ask(&mut view);
    open(&mut view);
    view.rpc.hold(false);
    wait_for(&mut view, "the late answer", is_answered);
    assert_eq!(view.widget.active_widget_query_status, None);
    assert_eq!(view.rpc.recorded_of::<Query>().len(), 2);
}
