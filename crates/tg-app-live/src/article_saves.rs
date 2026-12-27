//! Saves unsent Articles on the server and keeps each one in the drafts file until the server has
//! it, so an Article written without a connection survives a restart.
//!
//! `messages.saveDraft` runs in the session's queue of drafts, sends run in another one. A save
//! whose Article was sent or discarded meanwhile is skipped; if it was already on its way, the
//! text of the field is saved after it, so a sent Article never stays behind as a draft.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tg_api::RpcClient;
use tg_api::convert::{draft_from_tl, input_peer_for};
use tg_data::{Draft, DraftKey, MsgId as DataMsgId, PeerId as DataPeerId, Session};
use tg_storage::account::StoredArticle;
use tg_tl::{
    Deserializable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};
use tokio::sync::RwLock;
use tracing::debug;

use tg_app_core::core_types::erased_rpc::ErasedRpcClient;

use crate::bridge::LiveBridgeState;
use crate::convert::now_unix_i32;
use crate::local_drafts::{LocalDrafts, SavedDraft};
use crate::media::with_rpc_timeout;
use crate::session::{LIVE_RPC_TIMEOUT, LiveSession};
use crate::ui_rpc_queue::UiRpcQueue;

const LOCAL_KEY: DraftKey = DraftKey::local(DataMsgId::ZERO, DataPeerId::ZERO);
const CLOUD_KEY: DraftKey = DraftKey::cloud(DataMsgId::ZERO, DataPeerId::ZERO);
/// Pauses between two attempts while the server cannot be reached.
const FIRST_PAUSE: Duration = Duration::from_secs(2);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// An Article as TL objects: how it looks and how it is sent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Article {
    pub message: tl_types::RichMessage,
    pub input: tl_types::InputRichMessage,
}

impl Article {
    /// This Article followed by `next`: two texts for one place, and none may be lost.
    pub(crate) fn followed_by(mut self, next: Self) -> Self {
        fn join<T>(first: Option<Vec<T>>, next: Option<Vec<T>>) -> Option<Vec<T>> {
            match (first, next) {
                (Some(mut first), Some(next)) => {
                    first.extend(next);
                    Some(first)
                }
                (first, next) => first.or(next),
            }
        }
        self.message.blocks.extend(next.message.blocks);
        self.message.photos.extend(next.message.photos);
        self.message.documents.extend(next.message.documents);
        self.input.blocks.extend(next.input.blocks);
        self.input.photos = join(self.input.photos, next.input.photos);
        self.input.documents = join(self.input.documents, next.input.documents);
        self.input.users = join(self.input.users, next.input.users);
        self
    }

    /// An Article the server returned, ready to be saved again.
    pub(crate) fn from_message(message: tl_types::RichMessage) -> Self {
        let photos: Vec<_> = message.photos.iter().filter_map(input_photo).collect();
        let documents: Vec<_> = message
            .documents
            .iter()
            .filter_map(input_document)
            .collect();
        Self {
            input: tl_types::InputRichMessage {
                rtl: message.rtl,
                noautolink: false,
                blocks: message.blocks.clone(),
                photos: (!photos.is_empty()).then_some(photos),
                documents: (!documents.is_empty()).then_some(documents),
                users: None,
            },
            message,
        }
    }

    fn message_bytes(&self) -> Vec<u8> {
        tl_enums::RichMessage::RichMessage(self.message.clone()).to_bytes()
    }

    fn stored(&self) -> StoredArticle {
        StoredArticle {
            message: self.message_bytes(),
            input: tl_enums::InputRichMessage::InputRichMessage(self.input.clone()).to_bytes(),
        }
    }

    fn from_stored(stored: &StoredArticle) -> Option<Self> {
        let tl_enums::RichMessage::RichMessage(message) =
            tl_enums::RichMessage::from_bytes(&stored.message).ok()?;
        match tl_enums::InputRichMessage::from_bytes(&stored.input).ok()? {
            tl_enums::InputRichMessage::InputRichMessage(input) => Some(Self { message, input }),
            _ => None,
        }
    }
}

fn input_photo(photo: &tl_enums::Photo) -> Option<tl_enums::InputPhoto> {
    let tl_enums::Photo::Photo(photo) = photo else {
        return None;
    };
    Some(tl_enums::InputPhoto::InputPhoto(tl_types::InputPhoto {
        id: photo.id,
        access_hash: photo.access_hash,
        file_reference: photo.file_reference.clone(),
    }))
}

fn input_document(document: &tl_enums::Document) -> Option<tl_enums::InputDocument> {
    let tl_enums::Document::Document(document) = document else {
        return None;
    };
    Some(tl_enums::InputDocument::InputDocument(
        tl_types::InputDocument {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
        },
    ))
}

/// The Article under the cloud key of a draft.
pub(crate) fn article_in(draft: &Draft) -> Option<tl_types::RichMessage> {
    let tl_enums::RichMessage::RichMessage(message) =
        tl_enums::RichMessage::from_bytes(draft.article.as_deref()?).ok()?;
    Some(message)
}

/// An Article from the drafts file.
pub(crate) struct RestoredArticle {
    pub peer: DataPeerId,
    pub article: StoredArticle,
    pub date: i32,
    pub maybe_sent: bool,
}

#[derive(Clone)]
struct Kept {
    revision: u64,
    article: Article,
    date: i32,
    /// It was being sent when the application closed.
    maybe_sent: bool,
    /// The server has it; it is kept only because of `maybe_sent`.
    saved: bool,
    pause: Duration,
}

#[derive(Default)]
struct State {
    kept: HashMap<DataPeerId, Kept>,
    revision: u64,
    /// Chats whose Article is gone, but whose late save made it the server's draft again.
    text_wanted: Vec<DataPeerId>,
}

/// The Articles of one session the server does not have yet.
#[derive(Clone, Default)]
pub(crate) struct ArticleSaves(Arc<Mutex<State>>);

/// What a finished save means for the Article it saved.
enum Taken {
    Now,
    /// It was sent or discarded meanwhile.
    Gone,
    /// It was changed meanwhile, or is kept with a doubt.
    Keep,
}

impl ArticleSaves {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, peer: DataPeerId) -> Option<Article> {
        self.lock().kept.get(&peer).map(|k| k.article.clone())
    }

    pub(crate) fn has(&self, peer: DataPeerId) -> bool {
        self.lock().kept.contains_key(&peer)
    }

    pub(crate) fn maybe_sent(&self, peer: DataPeerId) -> bool {
        self.lock().kept.get(&peer).is_some_and(|k| k.maybe_sent)
    }

    fn put(&self, peer: DataPeerId, article: Article, date: i32, maybe_sent: bool) -> u64 {
        let mut state = self.lock();
        state.revision += 1;
        let revision = state.revision;
        state.kept.insert(
            peer,
            Kept {
                revision,
                article,
                date,
                maybe_sent,
                saved: false,
                pause: FIRST_PAUSE,
            },
        );
        revision
    }

    pub(crate) fn forget(&self, peer: DataPeerId) {
        self.lock().kept.remove(&peer);
    }

    /// Stops every later save: the account logs out.
    pub(crate) fn clear(&self) {
        self.lock().kept.clear();
    }

    fn current(&self, peer: DataPeerId, revision: u64) -> Option<Kept> {
        let state = self.lock();
        let kept = state.kept.get(&peer)?;
        (kept.revision == revision && !kept.saved).then(|| kept.clone())
    }

    fn taken(&self, peer: DataPeerId, revision: u64) -> Taken {
        let mut state = self.lock();
        match state.kept.get_mut(&peer) {
            None => {
                if !state.text_wanted.contains(&peer) {
                    state.text_wanted.push(peer);
                }
                Taken::Gone
            }
            Some(kept) if kept.revision != revision => Taken::Keep,
            Some(kept) if kept.maybe_sent => {
                kept.saved = true;
                Taken::Keep
            }
            Some(_) => {
                state.kept.remove(&peer);
                Taken::Now
            }
        }
    }

    fn next_pause(&self, peer: DataPeerId, revision: u64) -> Option<Duration> {
        let mut state = self.lock();
        let kept = state.kept.get_mut(&peer)?;
        if kept.revision != revision {
            return None;
        }
        let pause = kept.pause;
        kept.pause = (pause * 2).min(LONGEST_PAUSE);
        Some(pause)
    }

    pub(crate) fn take_text_wanted(&self) -> Vec<DataPeerId> {
        std::mem::take(&mut self.lock().text_wanted)
    }
}

/// Everything a save needs; it runs without the session's owner.
#[derive(Clone)]
pub(crate) struct Saver {
    saves: ArticleSaves,
    session: Weak<RwLock<Session>>,
    rpc: ErasedRpcClient,
    queue: UiRpcQueue,
    drafts: LocalDrafts,
    bridge: Arc<LiveBridgeState>,
}

impl Saver {
    /// Makes `article` the draft of the chat: here, in the file and on the server.
    fn keep(&self, session: &mut Session, peer: DataPeerId, article: Article, maybe_sent: bool) {
        let date = now_unix_i32();
        let stored = article.stored();
        show(session, peer, &article, date);
        let revision = self.saves.put(peer, article, date, maybe_sent);
        let written = self
            .drafts
            .set_article(peer, Some(stored), date, maybe_sent);
        self.queue_save(peer, revision, false, Some(written));
    }

    /// Queues a save. `look_first`: the draft may have changed on the server since.
    fn queue_save(
        &self,
        peer: DataPeerId,
        revision: u64,
        look_first: bool,
        written: Option<SavedDraft>,
    ) {
        let saver = self.clone();
        self.queue.push(async move {
            saver.save(peer, revision, look_first).await;
            drop(written);
        });
    }

    async fn save(&self, peer: DataPeerId, revision: u64, look_first: bool) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let input_peer = input_peer_for(&*session.read().await, peer);
        if matches!(input_peer, tl_enums::InputPeer::Empty) {
            self.save_later(peer, revision);
            return;
        }
        if look_first {
            match self.draft_on_server(input_peer.clone()).await {
                Ok(Some(other)) => {
                    let mut session = session.write().await;
                    if self.meet(&mut session, peer, revision, other) {
                        return;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.failed(peer, revision, &error);
                    return;
                }
            }
        }
        // Sent, discarded or changed meanwhile: there is nothing to save any more.
        let Some(kept) = self.saves.current(peer, revision) else {
            return;
        };
        let request = tl_fns::messages::SaveDraft {
            no_webpage: false,
            invert_media: false,
            reply_to: None,
            peer: input_peer,
            message: String::new(),
            entities: None,
            media: None,
            effect: None,
            suggested_post: None,
            rich_message: Some(tl_enums::InputRichMessage::InputRichMessage(
                kept.article.input.clone(),
            )),
        };
        let rpc = self.rpc.clone();
        let answer =
            with_rpc_timeout(LIVE_RPC_TIMEOUT, async move { rpc.invoke(&request).await }).await;
        match answer {
            Ok(_) => self.saved(&mut *session.write().await, peer, revision, &kept),
            Err(error) => {
                if !self.saves.has(peer) {
                    // Sent or discarded meanwhile, and the server may still get this request.
                    let _ = self.saves.taken(peer, revision);
                }
                self.failed(peer, revision, &error);
            }
        }
    }

    fn saved(&self, session: &mut Session, peer: DataPeerId, revision: u64, kept: &Kept) {
        match self.saves.taken(peer, revision) {
            Taken::Now => {
                // Chats loaded meanwhile brought the older draft of the server.
                show(session, peer, &kept.article, kept.date);
                drop(self.drafts.set_article(peer, None, 0, false));
            }
            Taken::Gone => {
                self.bridge.mark_views_changed();
                self.bridge.notify_ui();
            }
            Taken::Keep => {}
        }
    }

    fn failed(&self, peer: DataPeerId, revision: u64, error: &str) {
        debug!(peer = peer.0, error, "messages.saveDraft (Article) failed");
        // A server that refuses the Article refuses it again; it stays in the file.
        let refused = tg_api::RpcError::find_in_text(error)
            .is_some_and(|rpc| (400..500).contains(&rpc.code) && rpc.code != 420);
        if !refused {
            self.save_later(peer, revision);
        }
    }

    fn save_later(&self, peer: DataPeerId, revision: u64) {
        if let Some(pause) = self.saves.next_pause(peer, revision) {
            let saver = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(pause).await;
                saver.queue_save(peer, revision, true, None);
            });
        }
    }

    async fn draft_on_server(&self, peer: tl_enums::InputPeer) -> Result<Option<Draft>, String> {
        let request = tl_fns::messages::GetPeerDialogs {
            peers: vec![tl_enums::InputDialogPeer::InputDialogPeer(
                tl_types::InputDialogPeer { peer },
            )],
        };
        let rpc = self.rpc.clone();
        let tl_enums::messages::PeerDialogs::PeerDialogs(answer) =
            with_rpc_timeout(LIVE_RPC_TIMEOUT, async move { rpc.invoke(&request).await }).await?;
        Ok(answer.dialogs.iter().find_map(|dialog| match dialog {
            tl_enums::Dialog::Dialog(d) => draft_from_tl(d.draft.as_ref()?),
            _ => None,
        }))
    }

    /// The server has `other` as the draft, maybe written on another device while this one had no
    /// connection. Nothing of it may be lost. Returns `true` when there is nothing left to save.
    fn meet(&self, session: &mut Session, peer: DataPeerId, revision: u64, other: Draft) -> bool {
        let Some(kept) = self.saves.current(peer, revision) else {
            return true;
        };
        let theirs = article_in(&other);
        if theirs
            .as_ref()
            .is_some_and(|theirs| theirs.blocks == kept.article.message.blocks)
        {
            // An earlier attempt arrived, only its answer did not.
            self.saved(session, peer, revision, &kept);
            return true;
        }
        if other.date <= kept.date {
            return false;
        }
        if let Some(theirs) = theirs {
            let both = Article::from_message(theirs).followed_by(kept.article);
            self.keep(session, peer, both, kept.maybe_sent);
            return true;
        }
        // The Article takes the place of a newer text on the server: the text stays here.
        let here = session.history(peer).and_then(|h| h.draft(LOCAL_KEY));
        if !other.is_empty() && here.is_none_or(|here| here.date < other.date) {
            drop(self.drafts.set(session, peer, LOCAL_KEY, Some(&other)));
            session.set_draft(peer, LOCAL_KEY, other);
        }
        false
    }

    /// Takes over the Articles of the drafts file after a start.
    pub(crate) fn restore(&self, session: &mut Session, articles: Vec<RestoredArticle>) {
        for restored in articles {
            let RestoredArticle {
                peer,
                article,
                date,
                maybe_sent,
            } = restored;
            let Some(article) = Article::from_stored(&article) else {
                continue;
            };
            if self.saves.has(peer) {
                continue;
            }
            show(session, peer, &article, date);
            let revision = self.saves.put(peer, article, date, maybe_sent);
            self.queue_save(peer, revision, true, None);
        }
    }
}

/// Makes the Article the cloud draft of the chat in the session.
fn show(session: &mut Session, peer: DataPeerId, article: &Article, date: i32) {
    session.set_draft(
        peer,
        CLOUD_KEY,
        Draft {
            date,
            article: Some(article.message_bytes()),
            ..Draft::default()
        },
    );
}

impl LiveSession {
    pub(crate) fn article_saver(&self) -> Saver {
        Saver {
            saves: self.article_saves.clone(),
            session: Arc::downgrade(self.runtime().session()),
            rpc: self.runtime().rpc().clone(),
            queue: self.ui_rpc.clone(),
            drafts: self.local_drafts.clone(),
            bridge: Arc::clone(self.bridge_state()),
        }
    }

    /// Makes `article` the draft of the chat. `maybe_sent`: it was being sent when the
    /// application closed.
    pub(crate) fn keep_article(&self, peer: DataPeerId, article: Article, maybe_sent: bool) {
        let saver = self.article_saver();
        self.write_session(|s| saver.keep(s, peer, article, maybe_sent));
        self.bridge_state().notify_ui();
    }
}
