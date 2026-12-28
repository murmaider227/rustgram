//! Opening a chat by a name or a link does not hold up the window: the server is asked in the
//! background, and the link is opened when the answer is there
//! (`Window::SessionNavigation::showPeerByLink`, `resolveUsername`, `Api::CheckChatInvite`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::bots::backend::BotsBackend;
use tg_app_core::core_types::dto::contacts_extras::NoPaidMessagesTokenImportResult;
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::session_api::{
    AppSession, ChatInvitePreview, ChatlistInvitePreview, CloudThemePreview, LinkQuestion,
    StickerSetPreview, WallPaperPreview,
};
use tg_app_core::stand_in::types::PeerId;
use tg_bots::callback::{UrlAuthResultInput, UrlAuthSource};

use crate::session::LiveSession;

/// An answer that came after the person clicked something else is not kept for long.
const FRESH: Duration = Duration::from_secs(5);
/// The same for the code of a phone number.
const PHONE_FRESH: Duration = Duration::from_secs(120);

/// What the server said to a [`LinkQuestion`].
#[derive(Debug, Clone)]
pub(crate) enum LinkAnswer {
    Peer(Result<PeerId, String>),
    Invite(Result<ChatInvitePreview, String>),
    BusinessChat(Result<(PeerId, String), String>),
    Login(Result<UrlAuthResultInput, String>),
    StickerSet(Box<Result<StickerSetPreview, String>>),
    Theme(Result<CloudThemePreview, String>),
    WallPaper(Result<WallPaperPreview, String>),
    Folder(Result<ChatlistInvitePreview, String>),
    PhoneCode(Result<String, String>),
    PhoneConfirmed(Result<bool, String>),
    FreeMessages(Result<NoPaidMessagesTokenImportResult, String>),
}

#[derive(Default)]
struct Asked {
    waiting: HashSet<LinkQuestion>,
    answers: HashMap<LinkQuestion, (Instant, LinkAnswer)>,
}

/// Whether the answer still counts. That a chat was joined does not get old: asking again would join
/// twice, and a window that is not drawn (minimized) looks late. A code
/// for a phone number is kept for some time: a second one makes the first worthless.
fn is_fresh(since: Instant, question: &LinkQuestion, answer: &LinkAnswer) -> bool {
    let joined =
        matches!(question, LinkQuestion::Join(_)) && matches!(answer, LinkAnswer::Peer(Ok(_)));
    let phone = matches!(
        answer,
        LinkAnswer::PhoneCode(Ok(_)) | LinkAnswer::PhoneConfirmed(Ok(_))
    );
    let time = if phone { PHONE_FRESH } else { FRESH };
    joined || since.elapsed() < time
}

/// Questions under way and answers nobody has used yet. An answer is good for one opening of the
/// link: the next click asks again.
#[derive(Clone, Default)]
pub(crate) struct LinkAnswers(Arc<Mutex<Asked>>);

impl LinkAnswers {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn take(&self, question: &LinkQuestion) -> Option<LinkAnswer> {
        let (since, answer) = self.lock().answers.remove(question)?;
        is_fresh(since, question, &answer).then_some(answer)
    }

    /// Whose contact the link with `token` is.
    pub(crate) fn take_contact(&self, token: &str) -> Option<LinkAnswer> {
        let question = {
            let asked = self.lock();
            let mut questions = asked.answers.keys();
            let about = |q: &&LinkQuestion| matches!(q, LinkQuestion::ContactToken(contact, _) if contact == token);
            questions.find(about).cloned()
        };
        self.take(&question?)
    }

    #[cfg(test)]
    pub(crate) fn is_answered(&self, question: &LinkQuestion) -> bool {
        self.lock().answers.contains_key(question)
    }

    #[cfg(test)]
    pub(crate) fn make_older(&self, by: Duration) {
        for (since, _) in self.lock().answers.values_mut() {
            *since -= by;
        }
    }
}

fn ask_and_wait(live: &mut LiveSession, question: &LinkQuestion) -> LinkAnswer {
    match question {
        LinkQuestion::Username(name, referral) => {
            LinkAnswer::Peer(live.resolve_username_remote(name, referral.as_deref()))
        }
        LinkQuestion::Phone(phone) => LinkAnswer::Peer(live.resolve_phone_remote(phone)),
        LinkQuestion::Invite(hash) => LinkAnswer::Invite(live.check_chat_invite(hash)),
        LinkQuestion::Join(hash) => LinkAnswer::Peer(live.import_chat_invite(hash)),
        LinkQuestion::BusinessChat(slug) => {
            LinkAnswer::BusinessChat(live.resolve_business_chat_link(slug))
        }
        LinkQuestion::Login(url) => {
            let source = UrlAuthSource::Url { url: url.clone() };
            LinkAnswer::Login(live.request_url_auth(&source))
        }
        LinkQuestion::StickerSet(name, is_emoji) => {
            LinkAnswer::StickerSet(Box::new(live.resolve_sticker_set(name, *is_emoji)))
        }
        LinkQuestion::Theme(slug) => LinkAnswer::Theme(live.resolve_cloud_theme(slug)),
        LinkQuestion::WallPaper(slug) => LinkAnswer::WallPaper(live.resolve_wallpaper(slug)),
        LinkQuestion::Folder(slug) => LinkAnswer::Folder(live.check_chatlist_invite(slug)),
        LinkQuestion::PhoneCode(hash) => {
            LinkAnswer::PhoneCode(live.deep_link_send_confirm_phone_code(hash))
        }
        LinkQuestion::ConfirmPhone(hash, code) => {
            LinkAnswer::PhoneConfirmed(live.deep_link_confirm_phone(hash, code))
        }
        LinkQuestion::ContactToken(token, free) => {
            let contact = InfoBackend::import_contact_token(live, token);
            if let (Ok(peer), Some(free)) = (&contact, free)
                && !free.is_empty()
            {
                let question = LinkQuestion::FreeMessages(*peer, free.clone());
                let answer = ask_and_wait(live, &question);
                let answer = (Instant::now(), answer);
                live.link_answers.lock().answers.insert(question, answer);
            }
            LinkAnswer::Peer(contact)
        }
        LinkQuestion::FreeMessages(peer, token) => LinkAnswer::FreeMessages(
            crate::contacts_extras::import_no_paid_messages_token(live, *peer, token),
        ),
    }
}

impl LiveSession {
    /// See [`AppSession::link_needs_time`].
    pub(crate) fn ask_about_link(&self, question: &LinkQuestion) -> bool {
        if let LinkQuestion::Username(name, _) = question
            && let name = name.trim().trim_start_matches('@')
            && (name.is_empty() || self.resolve_username(name).is_some())
        {
            return false;
        }
        {
            let mut asked = self.link_answers.lock();
            asked
                .answers
                .retain(|question, (since, answer)| is_fresh(*since, question, answer));
            if asked.answers.contains_key(question) {
                return false;
            }
            if !asked.waiting.insert(question.clone()) {
                return true;
            }
        }
        let mut live = self.clone();
        let question = question.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let answer = ask_and_wait(&mut live, &question);
            let mut asked = live.link_answers.lock();
            asked.waiting.remove(&question);
            asked.answers.insert(question, (Instant::now(), answer));
            drop(asked);
            live.bridge_state().notify_ui();
        });
        true
    }
}
