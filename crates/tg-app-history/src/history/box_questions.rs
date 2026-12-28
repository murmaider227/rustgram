//! Boxes of the chat that ask the server: the translation of a message, "Compose with AI", the
//! sticker creator, reports, fact checks, the statistics of a poll and open widgets. The box stays
//! open and shows that it works.

use tg_app_core::core_types::dto::compose_ai::{ComposeAiBackend, MockComposeAiStore};
use tg_app_core::core_types::dto::sticker_creator::{
    MockStickerCreatorStore, StickerCreatorBackend,
};
use tg_app_core::user_error;
use tg_app_info::boxes::sticker_creator::CreatorQuestion;

use super::chat_work::about;
use super::*;
use tg_app_core::core_types::dto::sponsored::SponsoredReportOutcome;
use tg_app_core::history::sections_model::MessageReportReason;
use tg_tgw::{HostToRendererMsg, PublicDataPollResult};

/// What an open widget asks.
pub(super) enum WidgetAsk {
    /// A question for its bot.
    Query {
        /// The number the widget gave it.
        request_id: u64,
        data: Vec<u8>,
        /// Whether the bot sees the wallet.
        with_wallet: bool,
    },
    /// Its public data.
    PublicData,
}

/// The line under an open widget, and what the widget itself is told.
type WidgetAnswer = (String, Option<HostToRendererMsg>);

fn ask_for_widget(
    backend: &mut dyn HistoryBackend,
    (peer_id, msg_id): (PeerId, MsgId),
    ask: WidgetAsk,
) -> Result<WidgetAnswer, String> {
    Ok(match ask {
        WidgetAsk::Query {
            request_id,
            data,
            with_wallet,
        } => {
            let outcome = backend.widget_query(peer_id, msg_id, &data, with_wallet)?;
            let failure = || format!("{:?}", outcome.failure);
            let status = outcome.answer.result.clone().unwrap_or_else(failure);
            let message = HostToRendererMsg::QueryAnswer {
                request_id,
                outcome,
            };
            (status, Some(message))
        }
        WidgetAsk::PublicData => match backend.widget_poll_public_data(peer_id, msg_id, 0)? {
            PublicDataPollResult::Updated { data, .. } => {
                let status = format!("Public data: {data}");
                let message = HostToRendererMsg::Data {
                    chat_data: None,
                    public_data: Some(data),
                };
                (status, Some(message))
            }
            PublicDataPollResult::NotModified { period_ms } => (
                format!("Not modified (next poll {}s)", period_ms / 1000),
                None,
            ),
        },
    })
}

/// Runs `ask` with what asks the server for texts; a session without one has samples.
fn with_ai(backend: &mut dyn HistoryBackend, ask: impl FnOnce(&mut dyn ComposeAiBackend)) {
    match backend.as_compose_ai_backend() {
        Some(ai) => ask(ai),
        None => ask(&mut MockComposeAiStore::new()),
    }
}

fn with_creator<T>(
    backend: &mut dyn HistoryBackend,
    ask: impl FnOnce(&mut dyn StickerCreatorBackend) -> T,
) -> T {
    match backend.as_sticker_creator_backend() {
        Some(creator) => ask(creator),
        None => ask(&mut MockStickerCreatorStore::new()),
    }
}

impl HistoryWidget {
    /// Asks the server for what was clicked in the open boxes.
    pub(super) fn ask_for_boxes(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        self.ask_translate_box(backend, now_secs);
        self.ask_compose_ai(backend, now_secs);
        self.ask_sticker_creator(backend, now_secs);
    }

    fn ask_translate_box(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        let Some(modal) = &mut self.translate_box else {
            return;
        };
        if !modal.take_question() {
            return;
        }
        let of = (
            modal.peer_id.unwrap_or_default(),
            modal.msg_id.unwrap_or(MsgId(0)),
        );
        let what = format!("translate box {} {}", modal.target_lang, modal.tone);
        let mut copy = modal.clone();
        let _ = self.ask_later(
            backend,
            about(what, of.0, of.1),
            None,
            now_secs,
            move |b| {
                with_ai(b, |ai| copy.run_translation(ai));
                copy
            },
            |view, _, copy, _| {
                if let Some(modal) = &mut view.translate_box
                    && (modal.peer_id, modal.msg_id) == (copy.peer_id, copy.msg_id)
                    && modal.original == copy.original
                {
                    modal.answered(copy);
                }
            },
        );
    }

    fn ask_compose_ai(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        let Some(modal) = &mut self.compose_ai_box else {
            return;
        };
        let Some(question) = modal.take_question() else {
            return;
        };
        let number = modal.number;
        let mut copy = modal.clone();
        let _ = self.ask_later(
            backend,
            about(format!("compose with AI {number}"), PeerId(0), MsgId(0)),
            None,
            now_secs,
            move |b| {
                with_ai(b, |ai| copy.ask(question, ai));
                copy
            },
            move |view, _, copy, _| {
                // The field with the box may be behind a place that was opened meanwhile.
                let behind = view
                    .chat_field
                    .as_mut()
                    .and_then(|f| f.compose_ai_box_mut());
                let boxes = [view.compose_ai_box.as_mut(), behind];
                if let Some(modal) = boxes.into_iter().flatten().find(|b| b.number == number) {
                    let about_cocoon = modal.about_cocoon.take();
                    *modal = copy;
                    modal.about_cocoon = about_cocoon;
                }
            },
        );
    }

    fn ask_sticker_creator(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        let Some(modal) = &mut self.sticker_creator_box else {
            return;
        };
        let Some(question) = modal.question() else {
            return;
        };
        let (number, kind) = (modal.number, modal.kind);
        let typed = (modal.new_title.clone(), modal.new_short_name.clone());
        let mut copy = modal.clone();
        let what = format!("sticker creator {number} {question:?} {kind:?} {typed:?}");
        let _ = self.ask_later(
            backend,
            about(what, PeerId(0), MsgId(0)),
            None,
            now_secs,
            move |b| {
                let saved = with_creator(b, |creator| match question {
                    CreatorQuestion::Sets => {
                        copy.ensure_sets_loaded(creator);
                        None
                    }
                    CreatorQuestion::Save => Some(copy.submit(creator)),
                    CreatorQuestion::Suggest | CreatorQuestion::Check => {
                        copy.ask_name(question, creator);
                        None
                    }
                });
                copy.is_busy = false;
                (copy, saved)
            },
            move |view, _, (copy, saved), now_secs| {
                let open = view.sticker_creator_box.as_mut();
                let open = open.filter(|modal| modal.number == number);
                match (saved, open) {
                    (None, Some(modal)) if question == CreatorQuestion::Sets => {
                        modal.sets_came(copy);
                    }
                    (None, Some(modal)) => modal.name_came((&typed.0, &typed.1), copy),
                    (None, None) => {}
                    (Some(Ok(set)), open) => {
                        if open.is_some() {
                            view.sticker_creator_box = None;
                        }
                        let done = format!("Saved to sticker pack \"{}\"", set.title);
                        view.show_toast(done, now_secs);
                    }
                    (Some(Err(_)), Some(modal)) => *modal = copy,
                    (Some(Err(error)), None) => {
                        let told = user_error::toast_error("sticker creator", &error);
                        view.show_toast(told, now_secs);
                    }
                }
            },
        );
    }

    fn next_click(&mut self) -> u64 {
        self.box_clicks += 1;
        self.box_clicks
    }

    /// Asks what an open widget wants to know. A widget that was opened later does not hear it.
    pub(super) fn ask_for_widget(
        &mut self,
        of: (PeerId, MsgId),
        ask: WidgetAsk,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let (number, click) = (self.widget_number, self.next_click());
        let _ = self.ask_later(
            backend,
            about(format!("widget {click}"), of.0, of.1),
            None,
            now_secs,
            move |b| ask_for_widget(b, of, ask),
            move |view, _, answer, _| {
                let Some(widget) = &mut view.active_widget_host else {
                    return;
                };
                if view.widget_number != number {
                    return;
                }
                let (status, message) =
                    answer.unwrap_or_else(|raw| (user_error::box_error("history", &raw), None));
                view.active_widget_query_status = Some(status);
                if let Some(message) = message {
                    let _ = widget.send_host_message(&message);
                }
            },
        );
    }

    /// Asks for the statistics the open box of a poll shows.
    pub(super) fn ask_poll_stats(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        dark: bool,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let _ = self.ask_later(
            backend,
            about(format!("poll statistics {dark}"), peer_id, msg_id),
            None,
            now_secs,
            move |b| b.poll_stats(peer_id, msg_id, dark),
            move |view, _, answer, _| {
                let modal = view.poll_voters_modal.as_mut();
                let of_poll = modal.filter(|m| (m.peer_id, m.msg_id) == (peer_id, msg_id));
                match (of_poll, answer) {
                    (Some(modal), Ok(graph)) => {
                        // The list of voters may be open again.
                        let shows = modal.show_stats;
                        modal.apply_poll_stats(graph, dark);
                        modal.show_stats = shows;
                    }
                    (Some(modal), Err(raw)) => {
                        modal.stats_error = Some(user_error::poll_stats_label(&raw));
                    }
                    (None, _) => {}
                }
            },
        );
    }

    /// Reports an advertisement: first without an option, then with the chosen one.
    pub(super) fn report_ad(
        &mut self,
        random_id: Vec<u8>,
        option: Vec<u8>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let click = self.next_click();
        if let Some(shown) = &mut self.report_sponsored_box {
            shown.asks = Some(click);
            shown.error = None;
        }
        let _ = self.ask_later(
            backend,
            about(format!("report ad {click}"), PeerId(0), MsgId(0)),
            None,
            now_secs,
            move |b| {
                let Some(extras) = b.as_layer233_extras_mut() else {
                    return SponsoredReportOutcome::Silence;
                };
                extras
                    .report_sponsored_message(&random_id, &option)
                    .unwrap_or_else(SponsoredReportOutcome::Error)
            },
            move |view, _, outcome, now_secs| {
                let shown = view.report_sponsored_box.as_mut();
                match (shown.filter(|b| b.asks == Some(click)), outcome) {
                    (Some(_), SponsoredReportOutcome::PremiumRequired) => {
                        view.report_sponsored_box = None;
                        view.show_user_error(sponsored::premium_without_ads(), now_secs);
                    }
                    (Some(shown), outcome) => shown.apply_outcome(outcome),
                    // The box was closed: a failure is still told.
                    (None, SponsoredReportOutcome::Error(raw)) => {
                        let site = "messages.reportSponsoredMessage";
                        view.show_toast(user_error::toast_error(site, &raw), now_secs);
                    }
                    (None, _) => {}
                }
            },
        );
    }

    /// Reports messages. The box closes when the server agreed.
    pub(super) fn report_shown(
        &mut self,
        (peer_id, msg_ids): (PeerId, Vec<MsgId>),
        reason: MessageReportReason,
        comment: String,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let click = self.next_click();
        if let Some(shown) = &mut self.report_box {
            shown.asks = Some(click);
            shown.error = None;
        }
        let _ = self.ask_later(
            backend,
            about(format!("report {click}"), peer_id, MsgId(0)),
            None,
            now_secs,
            move |b| b.report_messages(peer_id, &msg_ids, reason, &comment),
            move |view, _, answer, now_secs| {
                let shown = view.report_box.as_mut();
                let shown = shown.filter(|b| b.asks == Some(click));
                let told = match answer {
                    Ok(()) => {
                        if shown.is_some() {
                            view.report_box = None;
                        }
                        format!("Reported ({})", reason.label())
                    }
                    Err(raw) => {
                        let site = "messages.report";
                        if let Some(shown) = shown {
                            shown.asks = None;
                            shown.error = Some(user_error::box_error(site, &raw));
                        }
                        user_error::toast_error(site, &raw)
                    }
                };
                view.show_toast(told, now_secs);
            },
        );
    }

    /// Writes the fact check of a post, or removes it when `text` is empty.
    pub(super) fn write_fact_check(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        text: tg_text::TextWithEntities,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let click = self.next_click();
        if let Some(shown) = &mut self.edit_factcheck_box {
            shown.asks = Some(click);
            shown.error = None;
        }
        let done = if text.text.is_empty() {
            "Fact-check removed"
        } else {
            "Fact-check saved"
        };
        // In the queue of the chat: two changes are made in the order of the clicks.
        let _ = self.ask_later(
            backend,
            about(format!("fact check {click}"), peer_id, msg_id),
            Some(peer_id),
            now_secs,
            move |b| {
                let extras = b.as_layer233_extras_mut();
                let extras = extras.ok_or("This session cannot do that.")?;
                extras.edit_factcheck(peer_id, msg_id, text).map(drop)
            },
            move |view, _, answer: Result<(), String>, now_secs| {
                let shown = view.edit_factcheck_box.as_mut();
                let shown = shown.filter(|b| b.asks == Some(click));
                let told = match answer {
                    Ok(()) => {
                        if shown.is_some() {
                            view.edit_factcheck_box = None;
                        }
                        done.to_owned()
                    }
                    Err(raw) => {
                        let site = "messages.editFactCheck";
                        if let Some(shown) = shown {
                            shown.asks = None;
                            shown.error = Some(user_error::box_error(site, &raw));
                        }
                        user_error::toast_error(site, &raw)
                    }
                };
                view.show_toast(told, now_secs);
            },
        );
    }
}
