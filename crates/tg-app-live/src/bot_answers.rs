//! Buttons of bots: the request goes out in the background and the view gets the answer later
//! (`Api::SendBotCallbackData`, `UrlAuthBox::Activate`, `api/api_bot.cpp`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tg_app_core::bots::backend::{BotAnswer, BotAsk, BotRequest, ask_bot_and_wait};

use crate::session::LiveSession;

/// Answers nobody took are of a window that was closed: only the last ones stay.
const KEPT: usize = 32;

/// No two accounts have the same number: a view that shows another account now gets nothing of
/// the one before.
static LAST_NUMBER: AtomicU64 = AtomicU64::new(0);

/// Answers the views have not taken yet.
#[derive(Clone, Default)]
pub(crate) struct BotAnswers(Arc<Mutex<BTreeMap<u64, BotAnswer>>>);

impl BotAnswers {
    fn put(&self, number: u64, answer: BotAnswer) {
        let mut answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        answers.insert(number, answer);
        while answers.len() > KEPT {
            answers.pop_first();
        }
    }

    pub(crate) fn take(&self, number: u64) -> Option<BotAnswer> {
        let mut answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        answers.remove(&number)
    }
}

impl LiveSession {
    pub(crate) fn ask_bot_later(&self, request: BotRequest) -> BotAsk {
        let number = LAST_NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
        let mut live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let answer = ask_bot_and_wait(&mut live, &request);
            live.bot_answers.put(number, answer);
            live.bridge_state().mark_views_changed();
            live.bridge_state().notify_ui();
        });
        BotAsk::Waiting(number)
    }
}
