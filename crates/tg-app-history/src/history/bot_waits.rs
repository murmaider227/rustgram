//! What a button of a bot does once its answer is there: the window goes on while the server or
//! the bot thinks (`Api::SendBotCallbackData`, `api/api_bot.cpp`; `boxes/url_auth_box.cpp`).

use tg_app_core::bots::backend::{BotAnswer, BotAsk, BotRequest};
use tg_app_core::user_error;
use tg_bots::callback::{UrlAuthErrorAction, UrlAuthResultInput};

use super::*;

/// What is done with an answer.
#[derive(Debug, Clone)]
pub(super) enum WaitsFor {
    /// The button turns until then.
    Callback(PendingHistoryCallback),
    /// The refusal tells whether the password box may open.
    NeedsPassword(PendingHistoryCallback),
    /// The password was typed.
    Password {
        request: CallbackQueryRequest,
        peer_id: PeerId,
        title: String,
    },
    /// A login button was pressed.
    Login {
        source: UrlAuthSource,
        bot_name: String,
        account_name: String,
    },
    /// The person agreed to log in.
    LoginAccepted {
        source: UrlAuthSource,
        display_name: String,
        write_note: &'static str,
    },
    /// The phone number goes to this chat.
    PhoneShared(PeerId),
    ScoreShared,
}

/// A request without an answer.
#[derive(Debug, Clone)]
pub(super) struct BotWait {
    number: u64,
    waits_for: WaitsFor,
}

impl HistoryWidget {
    /// Asks the bot. An answer that is there already is handled at once.
    pub(super) fn ask_bot(
        &mut self,
        request: BotRequest,
        waits_for: WaitsFor,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        match backend.as_bots_backend_mut()?.ask_bot(request) {
            BotAsk::Answered(answer) => self.bot_answered(waits_for, *answer, backend, now_secs),
            BotAsk::Waiting(number) => {
                self.bot_waits.push(BotWait { number, waits_for });
                None
            }
        }
    }

    /// Handles the answers that came in, up to the first one the window has to do something for.
    pub(super) fn take_bot_answers(
        &mut self,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let mut at = 0;
        // Someone may be typing a password into the box that is open: no answer changes it.
        while self.bot_modal.is_none()
            && let Some(wait) = self.bot_waits.get(at)
        {
            let bots = backend.as_bots_backend_mut()?;
            let Some(answer) = bots.take_bot_answer(wait.number) else {
                at += 1;
                continue;
            };
            let wait = self.bot_waits.remove(at);
            let action = self.bot_answered(wait.waits_for, answer, backend, now_secs);
            if action.is_some() {
                return action;
            }
        }
        None
    }

    /// Whether this login was asked for and has no answer.
    pub(super) fn waits_for_login(&self, login: &UrlAuthSource) -> bool {
        self.bot_waits.iter().any(|wait| match &wait.waits_for {
            WaitsFor::Login { source, .. } | WaitsFor::LoginAccepted { source, .. } => {
                source == login
            }
            _ => false,
        })
    }

    /// Whether the chat with the button is still open: a box about it has no place over another one.
    fn is_open_chat(&self, peer: tg_bots::stand_in::PeerId) -> bool {
        self.active_peer == PeerId(peer.0)
    }

    fn button_done(&mut self, item: &PendingHistoryCallback) {
        // The chat can be behind a place that was opened meanwhile.
        let place = self.open_place.as_mut().map(|open| &mut open.list);
        for list in [Some(&mut self.inner), place].into_iter().flatten() {
            let buttons = list.inline_kb_state_mut();
            buttons.clear_loading(item.msg_id, item.row, item.col);
        }
    }

    fn bot_answered(
        &mut self,
        waits_for: WaitsFor,
        answer: BotAnswer,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        match (waits_for, answer) {
            (WaitsFor::Callback(item), BotAnswer::Callback(answer)) => {
                self.button_done(&item);
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(error) => {
                        self.show_user_error(user_error::bot_button(&error), now_secs);
                        return None;
                    }
                };
                let request = &item.request;
                let key = CallbackCacheKey {
                    item_id: tg_bots::stand_in::FullMsgId::new(request.peer_id, request.msg_id),
                    is_game: request.is_game,
                    data: request.data.clone().unwrap_or_default(),
                };
                self.callback_cache
                    .insert(key, answer.clone(), now_secs.max(0.0) as u64);
                self.pressed_button_answered(&item, &answer, now_secs)
            }
            (WaitsFor::NeedsPassword(item), BotAnswer::Callback(answer)) => {
                self.button_done(&item);
                let error = match answer {
                    Ok(answer) => return self.pressed_button_answered(&item, &answer, now_secs),
                    Err(error) => error,
                };
                if !self.is_open_chat(item.request.peer_id) {
                    return None;
                }
                self.bot_modal = Some(match user_error::bot_password_blocked(&error) {
                    Some((title, message)) => BotModalBox::CallbackAlert {
                        bot_name: title,
                        message,
                    },
                    None => BotModalBox::CallbackPassword {
                        request: item.request,
                        password_input: String::new(),
                        error: None,
                    },
                });
                None
            }
            (
                WaitsFor::Password {
                    request,
                    peer_id,
                    title,
                },
                BotAnswer::Callback(answer),
            ) => match answer {
                Ok(answer) => self.apply_bot_callback_answer(
                    &request, &answer, peer_id, &title, false, false, now_secs,
                ),
                Err(error) if !self.is_open_chat(request.peer_id) => {
                    self.show_toast(user_error::bot_password_failed(&error), now_secs);
                    None
                }
                Err(error) => {
                    // The box is back with the reason (`PasscodeBox::setPasswordFail`).
                    self.bot_modal = Some(BotModalBox::CallbackPassword {
                        request,
                        password_input: String::new(),
                        error: Some(user_error::bot_password_failed(&error)),
                    });
                    None
                }
            },
            (
                WaitsFor::Login {
                    source,
                    bot_name,
                    account_name,
                },
                BotAnswer::UrlAuth(answer),
            ) => self.login_answered(source, bot_name, account_name, answer, now_secs),
            (
                WaitsFor::LoginAccepted {
                    source,
                    display_name,
                    write_note,
                },
                BotAnswer::UrlAuth(answer),
            ) => {
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(error) => {
                        self.show_user_error(user_error::login_refused(&error), now_secs);
                        return None;
                    }
                };
                match handle_url_auth_accept_result(&source, answer) {
                    UrlAuthAcceptOutcome::OpenUrl { url, .. } => {
                        let done = format!("Logged in to {display_name}{write_note}");
                        self.show_toast(done, now_secs);
                        Some(HistoryAction::OpenLink(url))
                    }
                    UrlAuthAcceptOutcome::ShowSuccessToast => {
                        let done = format!("Authorization succeeded{write_note}");
                        self.show_toast(done, now_secs);
                        None
                    }
                    UrlAuthAcceptOutcome::DoneWithoutNavigation => {
                        self.show_toast("Login completed.", now_secs);
                        None
                    }
                }
            }
            (WaitsFor::PhoneShared(peer_id), BotAnswer::PhoneShared(answer)) => {
                match answer {
                    Ok(()) => {
                        if peer_id == self.active_peer {
                            self.reload_active_peer(backend);
                        }
                        self.show_toast("Phone number shared with bot", now_secs);
                    }
                    Err(error) => {
                        self.show_user_error(user_error::phone_not_shared(&error), now_secs);
                    }
                }
                None
            }
            (WaitsFor::ScoreShared, BotAnswer::ScoreShared(answer)) => {
                match answer {
                    Ok(summary) => self.show_toast(summary, now_secs),
                    Err(error) => {
                        self.show_user_error(user_error::forward_media(&error, ""), now_secs);
                    }
                }
                None
            }
            (waits_for, answer) => {
                tracing::warn!(?waits_for, ?answer, "an answer to something else");
                None
            }
        }
    }

    fn pressed_button_answered(
        &mut self,
        item: &PendingHistoryCallback,
        answer: &tg_bots::callback::CallbackAnswerInput,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        self.apply_bot_callback_answer(
            &item.request,
            answer,
            item.bot_id,
            &item.bot_name,
            item.bot_verified,
            item.bot_trusted_for_game,
            now_secs,
        )
    }

    fn login_answered(
        &mut self,
        source: UrlAuthSource,
        bot_name: String,
        account_name: String,
        answer: Result<UrlAuthResultInput, String>,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let ask_first = |url| Some(BotModalBox::UrlConfirm { url, bot_name });
        let left = matches!(&source, UrlAuthSource::Button { peer_id, .. }
            if !self.is_open_chat(*peer_id));
        match answer {
            Ok(result) => match handle_url_auth_request_result(source, result) {
                UrlAuthDecision::OpenAcceptedUrl { url, .. } => {
                    self.show_toast(format!("Authenticated redirect: {url}"), now_secs);
                    return Some(HistoryAction::OpenLink(url));
                }
                _ if left => {}
                UrlAuthDecision::OpenDefaultUrl { url, .. } => self.bot_modal = ask_first(url),
                UrlAuthDecision::ShowConfirmation(data) => {
                    self.bot_modal = Some(BotModalBox::url_auth(*data, account_name));
                }
                UrlAuthDecision::NoOp => {}
            },
            Err(error) => match handle_url_auth_request_error(&source, &error) {
                UrlAuthErrorAction::ShowExpiredToast => {
                    self.show_toast("Login link has expired.", now_secs);
                }
                _ if left => {}
                UrlAuthErrorAction::OpenDefaultUrl { url, .. } => self.bot_modal = ask_first(url),
            },
        }
        None
    }
}
