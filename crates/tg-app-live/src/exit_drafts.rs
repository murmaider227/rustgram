//! What happens to unsent texts and Articles when the application closes: everything the server
//! does not have becomes a draft of its chat, so it is there after the next start.
//!
//! Sends get a moment to finish. Those that did not start by then are taken out of the queue and
//! can only come back as drafts. One request may be on its way without an answer: its text is kept
//! too, marked, and the user is told that the message may have been sent already. Messages without
//! typed text are kept by [`crate::kept_sends`].

use std::time::{Duration, Instant};

use tg_data::{FullMsgId as DataFullMsgId, Message, MessageFlags, PeerId as DataPeerId, Session};
use tg_text::TextWithEntities;
use tracing::warn;

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::sections_model::{ReplyQuote, ThreadKey};

use crate::convert::{data_text_to_ui_text, from_data_peer};
use crate::kept_sends::UnsentNote;
use crate::local_drafts::QUIT_WAIT;
use crate::media::block_on_runtime;
use crate::session::LiveSession;

/// How long the answers to refused sends may take to be recorded.
const REFUSE_WAIT: Duration = Duration::from_millis(300);

/// How long Stars for posts may take. They cost money, so they do not share the time of the texts.
const STARS_WAIT: Duration = Duration::from_secs(3);

/// One unsent text on its way into a draft.
pub(crate) struct Unsent {
    pub thread: ThreadKey,
    pub draft: RichThreadDraft,
    /// The server may have it.
    pub maybe_sent: bool,
}

/// The text of an unsent message with what it answers.
pub(crate) fn draft_of(session: &Session, message: &Message) -> Option<RichThreadDraft> {
    let reply = message.reply_to.as_ref();
    Some(RichThreadDraft {
        text: data_text_to_ui_text(message.text()?),
        reply_to: reply
            .and_then(|r| crate::old_part::answered_in_view(session, message.peer_id, r)),
        reply_quote: reply.and_then(|r| {
            let quote = data_text_to_ui_text(r.quote_text.as_ref()?);
            Some(ReplyQuote {
                text: quote.text,
                entities: quote.entities,
                offset_utf16: r.quote_offset.unwrap_or(0),
            })
        }),
        no_webpage: message.preview_removed,
        ..RichThreadDraft::default()
    })
}

impl LiveSession {
    /// Makes everything unsent a draft, gives the server a moment to take the last drafts, as
    /// `ApiWrap::isQuitPrevent` does, and writes the ones it did not take.
    pub fn finish_drafts(&mut self) {
        let live = self.clone();
        // Stars that could still be undone are sent, beside everything else.
        self.hurry_paid_reactions();
        // Chats that could still come back stay (`CommitLater` does nothing while quitting).
        self.finish_held_removal(true);
        let mut started = Instant::now();
        let idle = || live.sends_in_flight() == 0 && !live.submits.are_waiting();
        if !wait_until(idle, QUIT_WAIT) {
            self.submits.turns.close();
            let refused = self.runtime().refuse_waiting_sends();
            let under_way = block_on_runtime(self.runtime().tokio_handle(), async move {
                tokio::time::timeout(REFUSE_WAIT, refused).await
            })
            .unwrap_or(1);
            wait_until(|| live.sends_in_flight() <= under_way, REFUSE_WAIT);
        }
        // A vote or a mute clicked just before: nothing of it is kept for the next start.
        self.wait_chat_actions(QUIT_WAIT.saturating_sub(started.elapsed()));
        // The same for a box that was saved.
        self.wait_box_work(QUIT_WAIT.saturating_sub(started.elapsed()));
        let mut note = UnsentNote::default();
        let asked = Instant::now();
        self.finish_paid_reactions(STARS_WAIT.saturating_sub(started.elapsed()), &mut note);
        // The others do not lose the time the Stars took.
        started += asked.elapsed();
        self.unsent_messages_to_drafts();
        self.unsent_sections_to_drafts(&mut note);
        self.unsaved_fields_to_drafts();
        self.keep_unsent_in_chats(&mut note);
        self.save_unsent_note(note);
        self.save_text_after_late_articles();
        // The last drafts, and switches of the settings that were clicked just before.
        let wait = if self.local_drafts.on_the_way() > 0 {
            QUIT_WAIT
        } else {
            QUIT_WAIT.saturating_sub(started.elapsed())
        };
        self.flush_background_rpcs(wait);
        if !self.flush_drafts(QUIT_WAIT) {
            warn!("unsent text is still being written at exit");
        }
    }

    /// Sends and forwards without an answer.
    fn sends_in_flight(&self) -> usize {
        self.sends.texts_in_flight() + self.section_sends.in_flight()
    }

    /// Messages and Articles of the plain chats, also those refused earlier that found no free
    /// field.
    fn unsent_messages_to_drafts(&mut self) {
        let sends = self.sends.clone();
        let forwards = self.kept_sends.clone();
        let _ = sends.take_resolved();
        let (texts, articles) = self.write_session(|s| {
            let mut texts = Vec::new();
            let mut articles: Vec<(DataFullMsgId, bool)> = Vec::new();
            for id in s.unsent_message_ids() {
                let Some(message) = s.message(id) else {
                    continue;
                };
                let maybe_sent = message.flags.contains(MessageFlags::BEING_SENT);
                if sends.is_article(id) {
                    articles.push((id, maybe_sent));
                } else if !sends.is_local_media(id)
                    && !forwards.is_forward_copy(id)
                    && let Some(draft) = draft_of(s, message)
                    && !draft.text.text.is_empty()
                {
                    texts.push(Unsent {
                        thread: ThreadKey::Main(from_data_peer(id.peer)),
                        draft,
                        maybe_sent,
                    });
                } else {
                    continue;
                }
                s.delete_messages(id.peer, &[id.msg]);
            }
            (texts, articles)
        });
        // The oldest one ends up first: each is put before the others.
        for (id, maybe_sent) in articles.into_iter().rev() {
            if let Some(article) = sends.take_article(id) {
                self.article_before_draft(id.peer, article, maybe_sent);
            }
        }
        self.texts_before_drafts(texts);
    }

    fn article_before_draft(
        &self,
        peer: DataPeerId,
        article: crate::article_saves::Article,
        maybe_sent: bool,
    ) {
        let there = self.article_on_top(peer);
        let maybe_sent = maybe_sent || self.article_saves.maybe_sent(peer);
        let article = match there {
            Some(there) => article.followed_by(there),
            None => article,
        };
        self.keep_article(peer, article, maybe_sent);
        self.keep_local_text(from_data_peer(peer));
    }

    /// Puts unsent texts before what their fields hold: they were written earlier.
    pub(crate) fn texts_before_drafts(&mut self, texts: Vec<Unsent>) {
        for unsent in texts.into_iter().rev() {
            let Unsent {
                thread,
                mut draft,
                maybe_sent,
            } = unsent;
            let maybe_sent = maybe_sent || self.draft_may_be_sent_live(thread);
            if let Some(there) = self.load_rich_draft_live(thread) {
                draft.text = joined(draft.text, there.text);
                if there.reply_to.is_some() {
                    draft.reply_to = there.reply_to;
                    draft.reply_quote = there.reply_quote;
                }
                draft.no_webpage |= there.no_webpage;
                draft.suggest = there.suggest.or(draft.suggest);
            }
            self.save_unsent_draft(thread, draft, maybe_sent);
        }
    }
}

fn wait_until(done: impl Fn() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn joined(mut first: TextWithEntities, next: TextWithEntities) -> TextWithEntities {
    if !first.text.is_empty() && !next.text.is_empty() {
        first.append_str("\n");
    }
    first.append(next);
    first
}
