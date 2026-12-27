//! What happens in the chat view when the server answers something it already showed as sent:
//! edits, Articles and messages of the sections ([`super::submitted`] has the rest). Nothing the
//! user wrote is lost: a refused text goes back into its field, a refused Article into the editor
//! (`ApiWrap::sendMessage`, `fail`; `ApiWrap::sendRichMessage`, `recoverRichFailure`).

use tg_app_core::history::backend::{
    BackgroundFailure, FinishedSubmit, HistoryBackend, LocalField, RefusedSend, SendPlace,
    SubmitKind,
};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::{self, UserFacingError};
use tg_app_media::webview::rich_editor::RichEditorWindow;

use super::HistoryWidget;
use super::compose::ComposeMode;
use super::sections_ui::HistorySectionKind;

/// An Article the server has not answered yet, with the editor it was written in.
pub(super) struct SubmittedArticle {
    pub peer_id: PeerId,
    /// The edited message, or the local id of the new one.
    pub msg_id: MsgId,
    pub is_edit: bool,
    pub reply_to: Option<MsgId>,
    pub editor: RichEditorWindow,
    /// Set when the server refused; the Article waits here while another one is open.
    pub refused: Option<String>,
}

impl HistorySectionKind {
    /// Where a message sent from this section is shown until the server has it.
    fn send_place(self) -> Option<SendPlace> {
        match self {
            Self::Scheduled {
                peer_id,
                topic_root_id,
            } => Some(SendPlace::scheduled(peer_id, topic_root_id)),
            Self::Replies {
                peer_id,
                root_msg_id,
            } => Some(SendPlace::thread(ThreadKey::Replies {
                peer_id,
                root_msg_id,
            })),
            Self::ForumTopicHistory {
                peer_id,
                topic_root_id,
            } => Some(SendPlace::thread(ThreadKey::Topic {
                peer_id,
                topic_root_id,
            })),
            Self::SavedSublistHistory {
                peer_id,
                sublist_peer_id,
            } => Some(SendPlace::thread(ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            })),
            Self::Main(_)
            | Self::Pinned { .. }
            | Self::ForumTopics { .. }
            | Self::SavedSublists { .. }
            | Self::AdminLog { .. } => None,
        }
    }
}

/// The draft on screen that was being sent when the application closed.
#[derive(Default)]
pub(super) struct SentOrNot {
    thread: Option<ThreadKey>,
    told: bool,
    next_check: f64,
}

/// How often a draft on screen is looked at: the stored ones are read after the start.
const DOUBT_CHECK_SECS: f64 = 0.5;
/// How long the note about it stays.
const DOUBT_SECS: f64 = 8.0;

impl HistoryWidget {
    /// The list on screen, when it is one with a draft of its own.
    fn thread_on_screen(&self, peer_id: PeerId) -> Option<ThreadKey> {
        if let Some((peer_id, _, _)) = self.monoforum_active {
            let sublist_peer_id = self.monoforum_section.active_sublist?;
            return Some(ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            });
        }
        match self.active_section.filter(|s| s.peer_id() == peer_id) {
            None => Some(ThreadKey::Main(peer_id)),
            Some(section) => section
                .send_place()
                .filter(|place| !place.scheduled)
                .map(|place| place.thread),
        }
    }

    /// Topics and comments no longer on screen give their field up, so it is loaded again with
    /// whatever became the draft meanwhile. Call before anything is given back.
    pub(super) fn leave_closed_sections(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
    ) {
        let thread = self.thread_on_screen(peer_id);
        if !matches!(thread, Some(ThreadKey::Topic { .. })) {
            self.forum_topic_history.leave(backend);
        }
        if !matches!(thread, Some(ThreadKey::Replies { .. })) {
            self.replies_section.leave(backend);
        }
    }

    /// Tells once that the text on screen may have been sent already.
    pub(super) fn tell_of_doubt(
        &mut self,
        peer_id: PeerId,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        let thread = self.thread_on_screen(peer_id);
        if self.sent_or_not.thread != thread {
            self.sent_or_not = SentOrNot {
                thread,
                ..SentOrNot::default()
            };
        }
        let Some(thread) = thread else {
            return;
        };
        if self.sent_or_not.told || now_secs < self.sent_or_not.next_check {
            return;
        }
        self.sent_or_not.next_check = now_secs + DOUBT_CHECK_SECS;
        if backend.draft_may_be_sent(thread) {
            self.sent_or_not.told = true;
            self.status_toast = Some((
                user_error::DRAFT_MAY_BE_SENT.to_owned(),
                now_secs + DOUBT_SECS,
            ));
        }
    }

    /// Takes the server's answers to edits and Articles, whichever chat is open.
    pub(super) fn settle_submits(&mut self, backend: &mut dyn HistoryBackend, now_secs: f64) {
        for finished in backend.take_finished_submits() {
            let FinishedSubmit {
                peer_id,
                msg_id,
                kind,
                message,
                sent,
                error,
            } = finished;
            if let Some(message) = message
                && peer_id == self.active_peer
            {
                self.inner.update_message_in_place(*message);
            }
            if kind == SubmitKind::Article {
                self.article_answered(peer_id, msg_id, error, &*backend, now_secs);
                continue;
            }
            if kind != SubmitKind::Edit {
                self.settle_submit((peer_id, msg_id), kind, sent, error, &*backend, now_secs);
                continue;
            }
            let edited_again = self
                .edits
                .answered(peer_id, msg_id, error.is_none(), backend);
            if peer_id == self.active_peer && !edited_again {
                self.compose.edit_answered(msg_id, error.is_none());
            }
            match error {
                Some(error) => self.show_user_error(user_error::edit_message(&error), now_secs),
                None if peer_id == self.active_peer => {
                    self.show_toast("Message updated", now_secs);
                }
                None => {}
            }
        }
        for failure in backend.take_background_failures() {
            let error = match failure {
                BackgroundFailure::Send { error } => user_error::unsent_message(&error),
                BackgroundFailure::Delete {
                    scheduled,
                    count,
                    error,
                } => user_error::delete_messages(&error, count, scheduled),
            };
            self.show_user_error(error, now_secs);
        }
        self.give_back_submitted(backend);
        if self.rich_editor.is_none()
            && let Some(index) = self
                .submitted_articles
                .iter()
                .position(|a| a.refused.is_some())
        {
            let article = self.submitted_articles.remove(index);
            self.reopen_refused_article(article, backend, now_secs);
        }
    }

    /// The answers to several edits of one Article come in the order of the edits, so this one
    /// belongs to the oldest that waits.
    fn article_answered(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        error: Option<String>,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        let mut waiting = self
            .submitted_articles
            .iter()
            .enumerate()
            .filter(|(_, a)| a.peer_id == peer_id && a.msg_id == msg_id && a.refused.is_none())
            .map(|(index, _)| index);
        let first = waiting.next();
        let edited_again = waiting.next().is_some();
        match (first, error) {
            // A later edit has all of this one in it.
            (Some(index), Some(error)) if !edited_again => {
                self.submitted_articles[index].refused = Some(error);
            }
            (Some(index), _) => {
                self.submitted_articles.remove(index);
            }
            (None, Some(error)) => {
                self.show_article_failure(&error, peer_id, !msg_id.is_local(), backend, now_secs);
            }
            (None, None) => {}
        }
    }

    fn reopen_refused_article(
        &mut self,
        article: SubmittedArticle,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let SubmittedArticle {
            peer_id,
            msg_id,
            is_edit,
            reply_to,
            editor,
            refused,
        } = article;
        self.rich_editor = Some(editor);
        if !is_edit {
            self.refused_article_opened(backend);
            let _ = backend.delete_messages(peer_id, &[msg_id], false);
            if peer_id == self.active_peer {
                self.remove_local_messages(&[msg_id], backend);
                if let Some(reply_to) = reply_to
                    && matches!(self.compose.mode, ComposeMode::Normal)
                    && let Some(target) = self.find_loaded_message(reply_to).cloned()
                {
                    let preview = target.preview_snippet();
                    self.compose
                        .start_reply(reply_to, target.sender_name, preview);
                }
            }
        }
        let error = refused.unwrap_or_default();
        self.show_article_failure(&error, peer_id, is_edit, &*backend, now_secs);
    }

    /// The application exits: Articles the server refused become drafts instead of opening again.
    pub(super) fn save_refused_articles(&mut self, backend: &mut dyn HistoryBackend) {
        for article in std::mem::take(&mut self.submitted_articles)
            .into_iter()
            .rev()
        {
            if article.refused.is_some() && !article.is_edit {
                super::article_drafts::put_before_draft(article.editor, backend);
                let _ = backend.delete_messages(article.peer_id, &[article.msg_id], false);
            }
        }
    }

    pub(super) fn remove_local_messages(&mut self, ids: &[MsgId], backend: &dyn HistoryBackend) {
        if let Some(info) = backend.peer_info(self.active_peer) {
            self.inner.remove_messages(ids, info.summary.kind);
        }
    }

    /// Shows why an Article was refused, inside its editor when it is open.
    pub(super) fn show_article_failure(
        &mut self,
        error: &str,
        peer_id: PeerId,
        is_edit: bool,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        let failure = if is_edit {
            user_error::edit_rich_message(error)
        } else {
            let kind = backend
                .peer_info(peer_id)
                .map_or(super::PeerKind::User, |info| info.summary.kind);
            user_error::send_rich_message(error, super::user_errors::send_target(kind))
        };
        match (failure, self.rich_editor.as_mut()) {
            (UserFacingError::Toast(text), Some(editor)) => editor.show_toast(text, now_secs),
            (failure, _) => self.show_user_error(failure, now_secs),
        }
    }

    /// Gives refused texts of `place` back to `field`, which returns whether it had room; with no
    /// room the text stays in the list as not sent and is offered again later.
    fn give_back_refused(
        &mut self,
        place: Option<SendPlace>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        mut field: impl FnMut(&mut Self, &mut dyn HistoryBackend, &RefusedSend) -> bool,
    ) {
        for refused in backend.refused_sends(place) {
            if let (Some(error), Some(place)) = (&refused.error, place) {
                self.show_send_failure_to(error, place.thread.peer_id(), &*backend, now_secs);
            }
            if field(self, backend, &refused) {
                backend.discard_refused_send(&refused.local_ids);
            }
        }
    }

    /// The chat itself is on screen: a scheduled message it could not send goes back to its field.
    pub(super) fn give_back_to_chat(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let place = SendPlace::scheduled(peer_id, None);
        self.give_back_refused(Some(place), backend, now_secs, |this, _, refused| {
            let free = this.field_is_free();
            if free {
                this.compose.restore_refused(
                    refused.text.clone(),
                    refused.reply_to,
                    refused.reply_quote.clone(),
                );
            }
            free
        });
    }

    /// `section` is on screen: its refused messages go back to its field.
    pub(super) fn give_back_to_section(
        &mut self,
        section: HistorySectionKind,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        self.give_back_refused(
            section.send_place(),
            backend,
            now_secs,
            |this, backend, refused| match section {
                HistorySectionKind::Scheduled {
                    peer_id,
                    topic_root_id,
                } => this.scheduled_section.take_back(
                    LocalField::Scheduled {
                        peer_id,
                        topic_root_id,
                    },
                    &refused.text,
                    backend,
                ),
                HistorySectionKind::Replies {
                    peer_id,
                    root_msg_id,
                } => this
                    .replies_section
                    .take_back((peer_id, root_msg_id), refused, backend),
                HistorySectionKind::ForumTopicHistory {
                    peer_id,
                    topic_root_id,
                } => this.forum_topic_history.take_back(
                    (peer_id, topic_root_id),
                    &refused.text,
                    backend,
                ),
                HistorySectionKind::SavedSublistHistory {
                    peer_id,
                    sublist_peer_id,
                } => this.saved_sublists.take_back(
                    LocalField::SavedNotes {
                        peer_id,
                        sublist_peer_id,
                    },
                    &refused.text,
                    backend,
                ),
                _ => false,
            },
        );
    }

    /// Direct messages of a channel are on screen.
    pub(super) fn give_back_to_direct_messages(
        &mut self,
        monoforum_peer_id: PeerId,
        is_admin: bool,
        now_unix: i32,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let place = self
            .monoforum_section
            .active_sublist
            .map(|sublist_peer_id| {
                SendPlace::thread(ThreadKey::SavedSublist {
                    peer_id: monoforum_peer_id,
                    sublist_peer_id,
                })
            });
        self.give_back_refused(place, backend, now_secs, |this, _, refused| {
            this.monoforum_section
                .take_back(refused, is_admin, now_unix)
        });
    }
}
