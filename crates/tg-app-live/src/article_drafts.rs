//! An unsent Article is the draft of its chat on the server (`ArticleSession::saveRichDraftNow`,
//! `messages.saveDraft` with `rich_message`), so it opens again after a restart and on other
//! devices.
//!
//! The server keeps one draft per chat. While it is an Article, text typed in the chat stays on
//! this device only (`HistoryWidget::bypassNormalDraftHandling`, `localDraftHeld`).

use tg_data::{Draft, DraftKey, MsgId as DataMsgId, PeerId as DataPeerId, Session};
use tg_iv::rich_page::RichPage;
use tg_tl::types as tl_types;

use tg_app_core::core_types::dto::rich_message::RichMessagePayload;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::PeerId;

use crate::article_saves::{Article, article_in};
use crate::convert::{from_data_peer, to_data_peer};
use crate::session::LiveSession;

const LOCAL_KEY: DraftKey = DraftKey::local(DataMsgId::ZERO, DataPeerId::ZERO);
const CLOUD_KEY: DraftKey = DraftKey::cloud(DataMsgId::ZERO, DataPeerId::ZERO);

/// The Article a stored draft holds.
pub(crate) fn article_of(draft: &Draft) -> Option<RichMessagePayload> {
    article_in(draft).map(RichMessagePayload::from_tl)
}

/// Whether the draft under `key` is an Article.
fn is_article(session: &Session, peer: DataPeerId, key: DraftKey) -> bool {
    session
        .history(peer)
        .and_then(|h| h.draft(key))
        .is_some_and(|d| d.article.is_some())
}

impl LiveSession {
    /// Whether the draft of `thread` is an Article.
    pub(crate) fn has_article_draft(&self, thread: ThreadKey) -> bool {
        let ThreadKey::Main(peer_id) = thread else {
            return false;
        };
        let peer = to_data_peer(peer_id);
        self.article_saves.has(peer) || self.read_session(|s| is_article(s, peer, CLOUD_KEY))
    }

    /// The Article that is the draft of `peer` now, ready to be saved or sent.
    pub(crate) fn article_on_top(&self, peer: DataPeerId) -> Option<Article> {
        self.article_saves.get(peer).or_else(|| {
            self.read_session(|s| article_in(s.history(peer)?.draft(CLOUD_KEY)?))
                .map(Article::from_message)
        })
    }

    pub(crate) fn article_draft(&self, peer_id: PeerId) -> Option<RichMessagePayload> {
        let peer = to_data_peer(peer_id);
        if let Some(kept) = self.article_saves.get(peer) {
            return Some(RichMessagePayload::from_tl(kept.message));
        }
        self.read_session(|s| article_of(s.history(peer)?.draft(CLOUD_KEY)?))
    }

    /// Makes `article` the draft of the chat; `None` discards it and gives the server the text of
    /// the field again.
    pub(crate) fn save_article_draft_live(
        &mut self,
        peer_id: PeerId,
        article: Option<(tl_types::InputRichMessage, RichPage)>,
    ) {
        let Some((input, page)) = article else {
            if self.has_article_draft(ThreadKey::Main(peer_id)) {
                self.drop_article_draft(peer_id);
                let text = self.load_rich_draft_live(ThreadKey::Main(peer_id));
                self.save_rich_draft_live(ThreadKey::Main(peer_id), text);
            }
            return;
        };
        let Some(message) = RichMessagePayload::from_page_and_input(page, &input).tl_rich_message
        else {
            return;
        };
        self.keep_article(to_data_peer(peer_id), Article { message, input }, false);
        // The server forgets the text for the Article: from now on only the file has it.
        self.keep_local_text(peer_id);
    }

    /// The Article went out or was discarded: the chat has only the text of its field again.
    pub(crate) fn drop_article_draft(&self, peer_id: PeerId) {
        let peer = to_data_peer(peer_id);
        let drafts = self.local_drafts.clone();
        self.write_session(|s| {
            if self.article_saves.has(peer) {
                self.article_saves.forget(peer);
                drop(drafts.set_article(peer, None, 0, false));
            }
            if is_article(s, peer, CLOUD_KEY) {
                s.clear_draft(peer, CLOUD_KEY);
            }
        });
        self.bridge_state().notify_ui();
    }

    /// A save finished after its Article was sent: the server gets the text of the field back.
    pub(crate) fn save_text_after_late_articles(&mut self) {
        for peer in self.article_saves.take_text_wanted() {
            let thread = ThreadKey::Main(from_data_peer(peer));
            if !self.has_article_draft(thread) {
                let text = self.load_rich_draft_live(thread);
                self.save_rich_draft_live(thread, text);
            }
        }
    }

    /// Writes the text draft of the chat to its file, also when the server had it already.
    pub(crate) fn keep_local_text(&self, peer_id: PeerId) {
        let peer = to_data_peer(peer_id);
        let drafts = self.local_drafts.clone();
        self.read_session(|s| {
            if let Some(draft) = s.history(peer).and_then(|h| h.draft(LOCAL_KEY)) {
                drop(drafts.set(s, peer, LOCAL_KEY, Some(draft)));
            }
        });
    }
}
