//! Unsent text on disk: a draft stays in the account's drafts file until the server has it, so it
//! survives a restart without a connection and a crash.
//!
//! Port of `Storage::Account::writeDrafts` / `readDraftsWithCursors` and `EnumerateDrafts`
//! (`storage/storage_account.cpp`): a draft equal to the cloud one is not kept in the file. The
//! writes run on their own thread; the caller only queues them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tg_data::{
    Draft, DraftKey, DraftSuggest, MsgId as DataMsgId, PeerId as DataPeerId, ReplyInfo, Session,
    StarsAmount, WebPageDraft,
};
use tg_storage::account::{
    StoredArticle, StoredDraft, StoredReplyDetails, SuggestOptions as StoredSuggest,
    WebPageDraft as StoredWebPageDraft,
};
use tg_storage::serialize::TextTag as StoredTag;
use tg_storage::{DraftKey as StoredKey, DraftsStore, PeerId as StoredPeerId};
use tg_text::{TextTag, convert_entities_to_text_tags, convert_text_tags_to_entities};
use tg_tl::{Deserializable, Serializable, enums as tl_enums};
use tracing::warn;

use crate::article_saves::RestoredArticle;
use crate::convert::{
    data_text_to_ui_text, from_data_msg, now_unix_i32, to_data_msg, to_data_peer,
    ui_text_to_data_text,
};
use crate::kept_sends::KeptSends;
use crate::paid_reactions::PaidReactions;
use crate::session::LiveSession;
use tg_app_core::history::pending_sends::{EditDraft, SendPlace};
use tg_app_core::stand_in::types::PeerId;

/// Least time between two writes: some fields save on every key press.
const WRITE_GAP: Duration = Duration::from_secs(1);
/// How long a quit waits for the server to take the drafts (`kQuitPreventTimeoutMs`).
pub(crate) const QUIT_WAIT: Duration = Duration::from_millis(1500);

/// The slot of an unfinished edit (`Data::DraftKey::LocalEdit`).
const EDIT_KEY: DraftKey = DraftKey::local_edit(DataMsgId::ZERO, DataPeerId::ZERO);

/// Whether `key` is the slot of an unfinished edit, of a chat or of a place in it.
fn is_edit(key: DraftKey) -> bool {
    let value = key.serialize();
    let place = value & ((1_i64 << 60) - 1);
    let edits = tg_data::SERVER_MAX_MSG_ID.0;
    value > 0 && (edits - 1..2 * edits).contains(&place)
}

/// The slot of an unsent Article: the one draft of the chat the server keeps.
const ARTICLE_KEY: DraftKey = DraftKey::cloud(DataMsgId::ZERO, DataPeerId::ZERO);

type SlotKey = (StoredPeerId, StoredKey);

enum Command {
    /// The draft of a chat changed (`None`: it is empty now).
    Set {
        slot: SlotKey,
        draft: Option<Box<StoredDraft>>,
        revision: u64,
    },
    /// The server has the draft saved as `revision`.
    InCloud { slot: SlotKey, revision: u64 },
    /// Write what is waiting and answer.
    Flush(Sender<()>),
}

struct Writer {
    store: DraftsStore,
    commands: Sender<Command>,
}

/// Handle to the drafts file of one session. Does nothing until a store is attached (demo mode,
/// tests).
#[derive(Clone, Default)]
pub(crate) struct LocalDrafts {
    writer: Arc<Mutex<Option<Writer>>>,
    revision: Arc<AtomicU64>,
    /// Drafts on their way to the server.
    in_flight: Arc<AtomicUsize>,
}

/// One saved state of a draft on its way to the server; dropped when the answer is there.
pub(crate) struct SavedDraft {
    drafts: LocalDrafts,
    slot: SlotKey,
    revision: u64,
}

impl SavedDraft {
    /// The server has it: the file does not need it any more.
    pub(crate) fn in_cloud(self) {
        self.drafts.send(Command::InCloud {
            slot: self.slot,
            revision: self.revision,
        });
    }
}

impl Drop for SavedDraft {
    fn drop(&mut self) {
        self.drafts.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

impl LocalDrafts {
    fn send(&self, command: Command) {
        let writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(writer) = writer.as_ref() {
            let _ = writer.commands.send(command);
        }
    }

    /// Queues the draft of `key` in `peer` for the disk.
    pub(crate) fn set(
        &self,
        session: &Session,
        peer: DataPeerId,
        key: DraftKey,
        draft: Option<&Draft>,
    ) -> SavedDraft {
        let slot = (stored_peer(peer), stored_key(key));
        let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        self.send(Command::Set {
            slot,
            draft: draft.map(|d| Box::new(to_stored(session, peer, key, d))),
            revision,
        });
        self.track(slot, revision)
    }

    /// Queues an unsent Article of `peer` for the disk (`None`: the server has it, or it is gone).
    pub(crate) fn set_article(
        &self,
        peer: DataPeerId,
        article: Option<StoredArticle>,
        date: i32,
        maybe_sent: bool,
    ) -> SavedDraft {
        let draft = article.map(|article| StoredDraft {
            date,
            article: Some(article),
            maybe_sent,
            ..StoredDraft::default()
        });
        let key = stored_key(ARTICLE_KEY);
        let revision = self.set_stored(peer, key, draft);
        self.track((stored_peer(peer), key), revision)
    }

    /// Queues what the server never sees for the disk; returns its revision.
    pub(crate) fn set_stored(
        &self,
        peer: DataPeerId,
        key: StoredKey,
        draft: Option<StoredDraft>,
    ) -> u64 {
        let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        self.send(Command::Set {
            slot: (stored_peer(peer), key),
            draft: draft.map(|draft| Box::new(StoredDraft { key, ..draft })),
            revision,
        });
        revision
    }

    /// A draft that has no place in the file.
    pub(crate) fn untracked(&self) -> SavedDraft {
        self.track((StoredPeerId::ZERO, StoredKey::none()), 0)
    }

    fn track(&self, slot: SlotKey, revision: u64) -> SavedDraft {
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        SavedDraft {
            drafts: self.clone(),
            slot,
            revision,
        }
    }

    /// Drafts on their way to the server.
    pub(crate) fn on_the_way(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    fn flush(&self, limit: Duration) -> bool {
        let (done, wait) = mpsc::channel();
        self.send(Command::Flush(done));
        // Without a writer the sender is gone at once: there is nothing to wait for.
        !matches!(wait.recv_timeout(limit), Err(RecvTimeoutError::Timeout))
    }

    fn close(&self) {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer {
            writer.store.close();
        }
    }
}

impl LiveSession {
    /// Keeps unsent text in `store` from now on, and brings back what it holds: the reading runs
    /// in the background too, an open chat takes the text over when it arrives.
    pub fn attach_drafts_store(&self, store: DraftsStore) {
        self.attach_view_reports(store.viewed_media());
        let (commands, queue) = mpsc::channel();
        let worker_store = store.clone();
        let session = Arc::clone(self.runtime().session());
        let bridge = Arc::clone(self.bridge_state());
        let saver = self.article_saver();
        let kept_sends = self.kept_sends.clone();
        let paid_reactions = self.paid_reactions.clone();
        let spawned = std::thread::Builder::new()
            .name("drafts-writer".to_owned())
            .spawn(move || {
                let mut files = DraftFiles::read(worker_store);
                {
                    let mut session = session.blocking_write();
                    let articles = files.articles();
                    let restored = files.restore_into(&mut session)
                        | files.restore_kept(&kept_sends)
                        | files.restore_paid_names(&paid_reactions)
                        | !articles.is_empty();
                    saver.restore(&mut session, articles);
                    if restored {
                        bridge.mark_views_changed();
                        bridge.notify_ui();
                    }
                }
                drop((session, bridge, saver, kept_sends, paid_reactions));
                files.run(&queue);
            });
        if let Err(err) = spawned {
            warn!(error = %err, "unsent text will not be kept on disk");
            return;
        }
        *self
            .local_drafts
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Writer { store, commands });
    }

    /// Keeps the unfinished edit of a chat in the session and on disk; the server never sees it.
    pub(crate) fn save_edit_draft_live(&self, peer_id: PeerId, draft: Option<EditDraft>) {
        self.save_edit_in(to_data_peer(peer_id), EDIT_KEY, draft);
    }

    pub(crate) fn load_edit_draft_live(&self, peer_id: PeerId) -> Option<EditDraft> {
        self.load_edit_from(to_data_peer(peer_id), EDIT_KEY)
    }

    /// The slot of the unfinished edit of a place. Direct messages of a channel or a group have
    /// none, and scheduled messages cannot be edited.
    fn edit_slot(&self, place: SendPlace) -> Option<(DataPeerId, DraftKey)> {
        if place.scheduled {
            return None;
        }
        let (peer, top, person) = self.draft_target(place.thread);
        let top = top.map_or(DataMsgId::ZERO, to_data_msg);
        let person = person.map_or(DataPeerId::ZERO, to_data_peer);
        let key = DraftKey::local_edit(top, person);
        (key != DraftKey::NONE).then(|| (to_data_peer(peer), key))
    }

    pub(crate) fn save_place_edit_live(&self, place: SendPlace, draft: Option<EditDraft>) {
        if let Some((peer, key)) = self.edit_slot(place) {
            self.save_edit_in(peer, key, draft);
        }
    }

    pub(crate) fn load_place_edit_live(&self, place: SendPlace) -> Option<EditDraft> {
        let (peer, key) = self.edit_slot(place)?;
        self.load_edit_from(peer, key)
    }

    fn save_edit_in(&self, peer: DataPeerId, key: DraftKey, draft: Option<EditDraft>) {
        let drafts = self.local_drafts.clone();
        self.write_session(|session| match draft {
            Some(draft) => {
                let draft = Draft {
                    date: now_unix_i32(),
                    text: ui_text_to_data_text(&draft.text),
                    reply: Some(ReplyInfo {
                        reply_to_msg_id: Some(to_data_msg(draft.msg_id)),
                        ..ReplyInfo::default()
                    }),
                    ..Draft::default()
                };
                drop(drafts.set(session, peer, key, Some(&draft)));
                session.set_draft(peer, key, draft);
            }
            None => {
                if session.clear_draft(peer, key).is_some() {
                    drop(drafts.set(session, peer, key, None));
                }
            }
        });
    }

    fn load_edit_from(&self, peer: DataPeerId, key: DraftKey) -> Option<EditDraft> {
        self.read_session(|session| {
            let draft = session.history(peer)?.draft(key)?;
            Some(EditDraft {
                msg_id: from_data_msg(draft.reply.as_ref()?.reply_to_msg_id?),
                text: data_text_to_ui_text(&draft.text),
            })
        })
    }

    /// Waits until the drafts queued so far are on disk. For the exit path and tests.
    pub fn flush_drafts(&self, limit: Duration) -> bool {
        self.local_drafts.flush(limit)
    }

    /// Stops writing drafts: the account logs out and its files are removed.
    pub fn close_drafts_store(&self) {
        self.article_saves.clear();
        self.local_drafts.close();
    }
}

/// The worker's side: every draft of the account, as it is or will be in the files.
struct DraftFiles {
    store: DraftsStore,
    drafts: BTreeMap<StoredPeerId, Vec<StoredDraft>>,
    revisions: HashMap<SlotKey, u64>,
    waiting: BTreeSet<StoredPeerId>,
    last_write: Option<Instant>,
}

impl DraftFiles {
    fn read(store: DraftsStore) -> Self {
        let mut drafts = BTreeMap::new();
        for peer in store.peers() {
            match store.read(peer) {
                Ok(list) => {
                    drafts.insert(peer, list);
                }
                Err(err) => warn!(error = %err, "a drafts file could not be read"),
            }
        }
        Self {
            store,
            drafts,
            revisions: HashMap::new(),
            waiting: BTreeSet::new(),
            last_write: None,
        }
    }

    /// The Articles the server did not take before the last exit.
    fn articles(&self) -> Vec<RestoredArticle> {
        let mut articles = Vec::new();
        for (&peer, drafts) in &self.drafts {
            articles.extend(drafts.iter().filter_map(|draft| {
                Some(RestoredArticle {
                    peer: DataPeerId(peer.0 as i64),
                    article: draft.article.clone()?,
                    date: draft.date,
                    maybe_sent: draft.maybe_sent,
                })
            }));
        }
        articles
    }

    /// Brings back forward bars and the note about messages that were not sent.
    fn restore_kept(&self, kept: &KeptSends) -> bool {
        let mut restored = false;
        for (&peer, drafts) in &self.drafts {
            for draft in drafts {
                restored |= kept.restore(DataPeerId(peer.0 as i64), draft);
            }
        }
        restored
    }

    /// Brings back as whom Stars are to be seen.
    fn restore_paid_names(&self, paid: &PaidReactions) -> bool {
        let mut drafts = self.drafts.values().flatten();
        let names = drafts.find(|draft| draft.key == StoredKey::paid_names());
        names.is_some_and(|names| paid.restore_names(&names.text))
    }

    /// Puts the drafts into the session where it has none yet (`History::setDraftsMap`).
    fn restore_into(&self, session: &mut Session) -> bool {
        let mut restored = false;
        for (&peer, drafts) in &self.drafts {
            let peer = DataPeerId(peer.0 as i64);
            for draft in drafts {
                let key = DraftKey::from_serialized(draft.key.serialize());
                let taken = session
                    .history(peer)
                    .is_some_and(|h| h.draft(key).is_some());
                let field = key.is_local() || is_edit(key) || key == DraftKey::scheduled();
                if field && !taken {
                    session.set_draft(peer, key, from_stored(session, peer, draft));
                    restored = true;
                }
            }
        }
        restored
    }

    fn run(&mut self, queue: &Receiver<Command>) {
        loop {
            let command = if self.waiting.is_empty() {
                queue.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                let wait = self
                    .last_write
                    .map_or(Duration::ZERO, |t| WRITE_GAP.saturating_sub(t.elapsed()));
                queue.recv_timeout(wait)
            };
            match command {
                Ok(Command::Set {
                    slot,
                    draft,
                    revision,
                }) => {
                    self.revisions.insert(slot, revision);
                    self.replace(slot, draft.map(|d| *d));
                }
                Ok(Command::InCloud { slot, revision }) => {
                    if self.revisions.get(&slot) == Some(&revision) {
                        self.replace(slot, None);
                    }
                }
                Ok(Command::Flush(done)) => {
                    self.write_waiting();
                    let _ = done.send(());
                }
                Err(RecvTimeoutError::Timeout) => self.write_waiting(),
                Err(RecvTimeoutError::Disconnected) => {
                    self.write_waiting();
                    return;
                }
            }
        }
    }

    fn replace(&mut self, (peer, key): SlotKey, draft: Option<StoredDraft>) {
        let list = self.drafts.entry(peer).or_default();
        let before = list.len();
        list.retain(|d| d.key != key);
        if list.len() == before && draft.is_none() {
            return;
        }
        list.extend(draft);
        self.waiting.insert(peer);
    }

    fn write_waiting(&mut self) {
        for peer in std::mem::take(&mut self.waiting) {
            let list = self.drafts.get(&peer).map_or(&[][..], Vec::as_slice);
            if let Err(err) = self.store.write(peer, list) {
                warn!(error = %err, "unsent text could not be written to disk");
            }
        }
        self.last_write = Some(Instant::now());
    }
}

pub(crate) fn stored_peer(peer: DataPeerId) -> StoredPeerId {
    StoredPeerId(peer.0 as u64)
}

pub(crate) fn ui_peer(peer: StoredPeerId) -> PeerId {
    PeerId(peer.0 as i64)
}

fn stored_key(key: DraftKey) -> StoredKey {
    StoredKey::from_serialized(key.serialize())
}

fn to_stored(session: &Session, peer: DataPeerId, key: DraftKey, draft: &Draft) -> StoredDraft {
    let text = data_text_to_ui_text(&draft.text);
    // A message that is still being sent has another id after a restart.
    let reply = draft
        .reply
        .as_ref()
        .filter(|r| r.reply_to_msg_id.is_some_and(|id| !id.is_client()));
    StoredDraft {
        key: stored_key(key),
        tags: convert_entities_to_text_tags(&text.entities)
            .into_iter()
            .map(|t| StoredTag {
                offset: t.offset,
                length: t.length,
                id: t.id,
            })
            .collect(),
        text: text.text,
        reply_peer_id: reply.map_or(StoredPeerId::ZERO, |r| {
            stored_peer(r.reply_to_peer_id.unwrap_or(peer))
        }),
        reply_msg_id: reply.and_then(|r| r.reply_to_msg_id).map_or(0, |id| id.0),
        webpage: StoredWebPageDraft {
            url: draft.webpage.url.clone(),
            force_large_media: draft.webpage.force_large_media,
            force_small_media: draft.webpage.force_small_media,
            invert: draft.webpage.invert,
            manual: draft.webpage.manual,
            removed: draft.webpage.removed,
        },
        reply_details: reply
            .and_then(|r| {
                let quote = r.quote_text.as_ref()?;
                let entities = tg_api::convert::entities_to_tl(&quote.entities, session);
                Some(StoredReplyDetails {
                    quote: quote.text.clone(),
                    quote_entities: if entities.is_empty() {
                        Vec::new()
                    } else {
                        entities.to_bytes()
                    },
                    quote_offset: r.quote_offset.unwrap_or(0),
                    ..StoredReplyDetails::default()
                })
            })
            .unwrap_or_default(),
        suggest: draft
            .suggest
            .map(|s| StoredSuggest {
                exists: true,
                price_whole: s
                    .price
                    .map_or(0, |p| u32::try_from(p.amount).unwrap_or_default()),
                price_nano: s
                    .price
                    .map_or(0, |p| u32::try_from(p.nanos).unwrap_or_default()),
                ton: s.price.is_some_and(|p| p.is_ton),
                date: s.date.map_or(0, |d| u32::try_from(d).unwrap_or_default()),
            })
            .unwrap_or_default(),
        date: draft.date,
        maybe_sent: draft.maybe_sent,
        ..StoredDraft::default()
    }
}

fn from_stored(session: &Session, peer: DataPeerId, stored: &StoredDraft) -> Draft {
    let tags: Vec<TextTag> = stored
        .tags
        .iter()
        .map(|t| TextTag::new(t.offset, t.length, t.id.clone()))
        .collect();
    let text = tg_text::TextWithEntities {
        text: stored.text.clone(),
        entities: convert_text_tags_to_entities(&tags),
    };
    let topic = stored.key.topic_root_id();
    let details = &stored.reply_details;
    let quote = (!details.quote.is_empty()).then(|| {
        let entities = Vec::<tl_enums::MessageEntity>::from_bytes(&details.quote_entities)
            .map(|entities| {
                tg_api::convert::entities_from_tl_for_text(
                    &details.quote,
                    &entities,
                    session.self_user_id(),
                )
            })
            .unwrap_or_default();
        tg_data::TextWithEntities::new(details.quote.clone(), entities)
    });
    Draft {
        date: stored.date,
        text: ui_text_to_data_text(&text),
        reply: (stored.reply_msg_id != 0 || topic != 0).then(|| ReplyInfo {
            reply_to_msg_id: (stored.reply_msg_id != 0).then_some(DataMsgId(stored.reply_msg_id)),
            // An answer to a message of the group this one was before.
            reply_to_peer_id: Some(ui_peer(stored.reply_peer_id))
                .filter(|other| stored.reply_msg_id != 0 && other.0 != 0)
                .map(to_data_peer)
                .filter(|other| *other != peer),
            top_msg_id: (topic != 0).then_some(DataMsgId(topic)),
            quote_offset: quote.as_ref().map(|_| details.quote_offset),
            quote_text: quote,
            ..ReplyInfo::default()
        }),
        webpage: WebPageDraft {
            url: stored.webpage.url.clone(),
            force_large_media: stored.webpage.force_large_media,
            force_small_media: stored.webpage.force_small_media,
            invert: stored.webpage.invert,
            manual: stored.webpage.manual,
            removed: stored.webpage.removed,
            ..WebPageDraft::default()
        },
        cursor_position: 0,
        cursor_anchor: 0,
        effect_id: None,
        article: None,
        maybe_sent: stored.maybe_sent,
        suggest: stored.suggest.exists.then(|| {
            let s = stored.suggest;
            DraftSuggest {
                price: (s.price_whole != 0 || s.price_nano != 0).then(|| StarsAmount {
                    amount: i64::from(s.price_whole),
                    nanos: i32::try_from(s.price_nano).unwrap_or_default(),
                    is_ton: s.ton,
                }),
                date: i32::try_from(s.date).ok().filter(|&d| d != 0),
            }
        }),
    }
}
