//! Drafts of one account on disk, usable from a background thread while the account's owner keeps
//! its [`AccountStorage`](crate::AccountStorage).
//!
//! Port of the drafts part of `Telegram/SourceFiles/storage/storage_account.cpp`
//! (`Account::writeDrafts`, `writeDraftCursors`, `readDraftsWithCursors`) and
//! `storage/serialize_draft_replies.cpp`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use tg_crypto::AuthKey;

use crate::account::{
    AccountMap, DRAFTS_TAG_2, DraftCursor, MULTI_DRAFT_CURSORS_TAG, MULTI_DRAFT_CURSORS_TAG_OLD,
    MULTI_DRAFT_TAG, MULTI_DRAFT_TAG_OLD, RICH_DRAFTS_TAG, SharedMap, StoredArticle, StoredDraft,
    StoredForward, StoredReplyDetails, SuggestOptions, WebPageDraft, map_descriptor,
};
use crate::error::{Result, StorageError};
use crate::peer_id::{DraftKey, PeerId, deserialize_peer_id, serialize_peer_id};
use crate::qdatastream::{QDataStreamReader, QDataStreamWriter};
use crate::serialize::{deserialize_tags, serialize_tags};
use crate::tdf::{
    FileKey, clear_key, generate_key, read_encrypted_file_by_key, write_encrypted_file_by_key,
};

/// Marks the dates after the replies. Telegram Desktop stops reading before them.
const DRAFT_DATES_TAG: u64 = 0x5275_7374_4472_4474;
/// Marks the unsent Articles, forward bars and the texts that may have been sent, after the dates.
const UNSENT_TAG: u64 = 0x5275_7374_4472_556E;

/// Draft files of one account. Clones share the account's file map.
#[derive(Debug, Clone)]
pub struct DraftsStore {
    base_path: PathBuf,
    local_key: AuthKey,
    shared_map: Arc<SharedMap>,
}

type KeyMap = BTreeMap<PeerId, FileKey>;

impl DraftsStore {
    pub(crate) fn new(base_path: PathBuf, local_key: AuthKey, shared_map: Arc<SharedMap>) -> Self {
        Self {
            base_path,
            local_key,
            shared_map,
        }
    }

    /// Stops every later write: the account logs out and its files go.
    pub fn close(&self) {
        self.shared_map.lock().closed = true;
    }

    /// The viewed media of the same account that the server has to hear of.
    #[must_use]
    pub fn viewed_media(&self) -> crate::ViewedMediaStore {
        crate::ViewedMediaStore::new(
            self.base_path.clone(),
            self.local_key.clone(),
            Arc::clone(&self.shared_map),
        )
    }

    /// Chats that have a drafts file.
    #[must_use]
    pub fn peers(&self) -> Vec<PeerId> {
        self.shared_map
            .lock()
            .map
            .drafts_map
            .keys()
            .copied()
            .collect()
    }

    /// Writes the drafts of `peer_id` in `kDraftsTag2` format (`Account::writeDrafts`); an empty
    /// list removes the file.
    pub fn write(&self, peer_id: PeerId, drafts: &[StoredDraft]) -> Result<()> {
        let payload = (!drafts.is_empty()).then(|| serialize_drafts(peer_id, drafts));
        self.write_file(peer_id, payload, |map| &mut map.drafts_map)
    }

    /// Writes the cursors of `drafts` in `kMultiDraftCursorsTag` format
    /// (`Account::writeDraftCursors`).
    pub fn write_cursors(&self, peer_id: PeerId, drafts: &[StoredDraft]) -> Result<()> {
        let payload = (!drafts.is_empty()).then(|| serialize_cursors(peer_id, drafts));
        self.write_file(peer_id, payload, |map| &mut map.draft_cursors_map)
    }

    fn write_file(
        &self,
        peer_id: PeerId,
        payload: Option<Vec<u8>>,
        keys: fn(&mut AccountMap) -> &mut KeyMap,
    ) -> Result<()> {
        let mut shared = self.shared_map.lock();
        if shared.closed {
            return Ok(());
        }
        let known = keys(&mut shared.map).get(&peer_id).copied();
        // The map never names a file that is not there: the file is written before it is added
        // to the map and removed after it left the map.
        match (payload, known) {
            (Some(payload), Some(key)) => {
                write_encrypted_file_by_key(key, &self.base_path, &payload, &self.local_key)
            }
            (Some(payload), None) => {
                let key = generate_key(&self.base_path);
                write_encrypted_file_by_key(key, &self.base_path, &payload, &self.local_key)?;
                keys(&mut shared.map).insert(peer_id, key);
                self.write_map(&shared.map)
            }
            (None, Some(key)) => {
                keys(&mut shared.map).remove(&peer_id);
                let written = self.write_map(&shared.map);
                clear_key(key, &self.base_path);
                written
            }
            (None, None) => Ok(()),
        }
    }

    fn write_map(&self, map: &AccountMap) -> Result<()> {
        map_descriptor(map, &self.base_path, &self.local_key)?.finish()
    }

    /// Reads the drafts of `peer_id` and their cursors (`Account::readDraftsWithCursors`).
    pub fn read(&self, peer_id: PeerId) -> Result<Vec<StoredDraft>> {
        let shared = self.shared_map.lock();
        let Some(&file_key) = shared.map.drafts_map.get(&peer_id) else {
            return Ok(Vec::new());
        };
        let file = read_encrypted_file_by_key(file_key, &self.base_path, &self.local_key)?;
        let mut r = file.stream();
        let tag = r.read_u64()?;
        let mut drafts = if matches!(
            tag,
            RICH_DRAFTS_TAG | DRAFTS_TAG_2 | MULTI_DRAFT_TAG | MULTI_DRAFT_TAG_OLD
        ) {
            read_drafts(peer_id, tag, &mut r)?
        } else {
            read_drafts_legacy(peer_id, tag, file.version, &mut r)?
        };

        if let Some(&cursor_key) = shared.map.draft_cursors_map.get(&peer_id)
            && let Ok(cfile) =
                read_encrypted_file_by_key(cursor_key, &self.base_path, &self.local_key)
        {
            let _ = apply_draft_cursors(peer_id, &cfile.data, &mut drafts);
        }
        Ok(drafts)
    }
}

fn read_drafts(
    peer_id: PeerId,
    tag: u64,
    r: &mut QDataStreamReader<'_>,
) -> Result<Vec<StoredDraft>> {
    let draft_peer_raw = r.read_u64()?;
    let count = r.read_u32()?;
    if count == 0 || count > 1000 || deserialize_peer_id(draft_peer_raw) != peer_id {
        return Err(StorageError::CorruptData("invalid drafts header".into()));
    }
    let with_suggest = tag == DRAFTS_TAG_2;
    let rich = tag == RICH_DRAFTS_TAG || with_suggest;

    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let key = if tag == MULTI_DRAFT_TAG_OLD {
            DraftKey::from_serialized_old(r.read_i32()?)
        } else {
            DraftKey::from_serialized(r.read_i64()?)
        };
        let text = r.read_qstring()?;
        let tags_bytes = r.read_byte_array()?;
        let mut suggest = SuggestOptions::default();
        let mut webpage = WebPageDraft::default();
        let (reply_peer_id, reply_msg_id);
        if rich {
            reply_peer_id = PeerId(r.read_i64()? as u64);
            reply_msg_id = r.read_i64()?;
            if with_suggest {
                suggest = SuggestOptions::deserialize(r.read_u64()?, r.read_u64()?);
            }
            webpage.url = r.read_qstring()?;
            webpage.force_large_media = r.read_i32()? == 1;
            webpage.force_small_media = r.read_i32()? == 1;
            webpage.invert = r.read_i32()? == 1;
            webpage.manual = r.read_i32()? == 1;
            webpage.removed = r.read_i32()? == 1;
        } else {
            reply_peer_id = peer_id;
            reply_msg_id = r.read_i64()?;
            webpage.removed = r.read_i32()? == 1;
        }
        let tags = deserialize_tags(&tags_bytes, text.encode_utf16().count());
        if key.is_valid() {
            out.push(StoredDraft {
                key,
                text,
                tags,
                reply_peer_id,
                reply_msg_id,
                suggest,
                webpage,
                ..StoredDraft::default()
            });
        }
    }
    // The text is read by now: a damaged tail costs the quotes and dates, not the drafts.
    let _ = read_draft_details(r, &mut out);
    // The server keeps the cloud drafts; the file has only what it did not take yet.
    out.retain(|d| {
        !d.key.is_cloud()
            || d.article.is_some()
            || d.forward.is_some()
            || d.key == DraftKey::unsent_note()
            || d.key == DraftKey::paid_names()
    });
    Ok(out)
}

fn serialize_drafts(peer_id: PeerId, drafts: &[StoredDraft]) -> Vec<u8> {
    let mut w = QDataStreamWriter::new();
    w.write_u64(DRAFTS_TAG_2);
    w.write_u64(serialize_peer_id(peer_id));
    w.write_u32(drafts.len() as u32);
    for d in drafts {
        let (s1, s2) = d.suggest.serialize();
        w.write_i64(d.key.serialize());
        w.write_qstring(&d.text);
        w.write_byte_array(&serialize_tags(&d.tags));
        w.write_i64(d.reply_peer_id.0 as i64);
        w.write_i64(d.reply_msg_id);
        w.write_u64(s1);
        w.write_u64(s2);
        w.write_qstring(&d.webpage.url);
        w.write_i32(i32::from(d.webpage.force_large_media));
        w.write_i32(i32::from(d.webpage.force_small_media));
        w.write_i32(i32::from(d.webpage.invert));
        w.write_i32(i32::from(d.webpage.manual));
        w.write_i32(i32::from(d.webpage.removed));
    }

    let replies: Vec<&StoredDraft> = drafts
        .iter()
        .filter(|d| !d.reply_details.is_empty())
        .collect();
    let dated: Vec<&StoredDraft> = drafts.iter().filter(|d| d.date != 0).collect();
    let unsent: Vec<&StoredDraft> = drafts
        .iter()
        .filter(|d| d.article.is_some() || d.forward.is_some() || d.maybe_sent)
        .collect();
    if replies.is_empty() && dated.is_empty() && unsent.is_empty() {
        return w.into_bytes();
    }
    w.write_u32(replies.len() as u32);
    for d in replies {
        w.write_i64(d.key.serialize());
        w.write_qstring(&d.reply_details.quote);
        w.write_byte_array(&d.reply_details.quote_entities);
        w.write_i32(d.reply_details.quote_offset);
        w.write_i32(d.reply_details.todo_item_id);
        w.write_byte_array(&d.reply_details.poll_option);
    }
    if !dated.is_empty() || !unsent.is_empty() {
        w.write_u64(DRAFT_DATES_TAG);
        w.write_u32(dated.len() as u32);
        for d in dated {
            w.write_i64(d.key.serialize());
            w.write_i32(d.date);
        }
    }
    if !unsent.is_empty() {
        w.write_u64(UNSENT_TAG);
        w.write_u32(unsent.len() as u32);
        for d in unsent {
            w.write_i64(d.key.serialize());
            w.write_i32(i32::from(d.maybe_sent));
            let article = d.article.as_ref();
            w.write_byte_array(article.map_or(&[], |a| a.message.as_slice()));
            w.write_byte_array(article.map_or(&[], |a| a.input.as_slice()));
            let forward = d.forward.as_ref();
            w.write_u32(forward.map_or(0, |f| f.msg_ids.len() as u32));
            if let Some(forward) = forward.filter(|f| !f.msg_ids.is_empty()) {
                w.write_u64(serialize_peer_id(forward.from_peer_id));
                w.write_i32(i32::from(forward.drop_author));
                w.write_i32(i32::from(forward.drop_captions));
                for &id in &forward.msg_ids {
                    w.write_i64(id);
                }
            }
        }
    }
    w.into_bytes()
}

/// Reads what [`serialize_drafts`] writes after the drafts (`Serialize::readDraftReplies`).
fn read_draft_details(r: &mut QDataStreamReader<'_>, drafts: &mut [StoredDraft]) -> Result<()> {
    if r.at_end() {
        return Ok(());
    }
    for _ in 0..r.read_u32()? {
        let key = DraftKey::from_serialized(r.read_i64()?);
        let details = StoredReplyDetails {
            quote: r.read_qstring()?,
            quote_entities: r.read_byte_array()?,
            quote_offset: r.read_i32()?,
            todo_item_id: r.read_i32()?,
            poll_option: r.read_byte_array()?,
        };
        if let Some(draft) = drafts.iter_mut().find(|d| d.key == key) {
            draft.reply_details = details;
        }
    }
    if r.at_end() || r.read_u64()? != DRAFT_DATES_TAG {
        return Ok(());
    }
    for _ in 0..r.read_u32()? {
        let key = DraftKey::from_serialized(r.read_i64()?);
        let date = r.read_i32()?;
        if let Some(draft) = drafts.iter_mut().find(|d| d.key == key) {
            draft.date = date;
        }
    }
    if r.at_end() || r.read_u64()? != UNSENT_TAG {
        return Ok(());
    }
    for _ in 0..r.read_u32()? {
        let key = DraftKey::from_serialized(r.read_i64()?);
        let maybe_sent = r.read_i32()? == 1;
        let article = StoredArticle {
            message: r.read_byte_array()?,
            input: r.read_byte_array()?,
        };
        let forward = match r.read_u32()? {
            0 => None,
            count => Some(StoredForward {
                from_peer_id: deserialize_peer_id(r.read_u64()?),
                drop_author: r.read_i32()? == 1,
                drop_captions: r.read_i32()? == 1,
                msg_ids: (0..count)
                    .map(|_| Ok(r.read_i64()?))
                    .collect::<Result<_>>()?,
            }),
        };
        if let Some(draft) = drafts.iter_mut().find(|d| d.key == key) {
            draft.maybe_sent = maybe_sent;
            draft.article = (!article.input.is_empty()).then_some(article);
            draft.forward = forward;
        }
    }
    Ok(())
}

fn serialize_cursors(peer_id: PeerId, drafts: &[StoredDraft]) -> Vec<u8> {
    let mut w = QDataStreamWriter::new();
    w.write_u64(MULTI_DRAFT_CURSORS_TAG);
    w.write_u64(serialize_peer_id(peer_id));
    w.write_u32(drafts.len() as u32);
    for d in drafts {
        w.write_i64(d.key.serialize());
        w.write_i32(d.cursor.position);
        w.write_i32(d.cursor.anchor);
        w.write_i32(d.cursor.scroll);
    }
    w.into_bytes()
}

fn read_drafts_legacy(
    peer_id: PeerId,
    draft_peer_raw: u64,
    version: i32,
    r: &mut QDataStreamReader<'_>,
) -> Result<Vec<StoredDraft>> {
    let msg_text = r.read_qstring()?;
    let msg_tags_bytes = if version >= 9048 {
        r.read_byte_array()?
    } else {
        Vec::new()
    };
    let mut msg_reply_to = 0i32;
    let mut msg_preview_cancelled = 0i32;
    let mut edit_text = String::new();
    let mut edit_tags_bytes = Vec::new();
    let mut edit_msg_id = 0i32;
    let mut edit_preview_cancelled = 0i32;

    if version >= 7021 {
        msg_reply_to = r.read_i32()?;
        if version >= 8001 {
            msg_preview_cancelled = r.read_i32()?;
            if !r.at_end() {
                edit_text = r.read_qstring()?;
                if version >= 9048 {
                    edit_tags_bytes = r.read_byte_array()?;
                }
                edit_msg_id = r.read_i32()?;
                edit_preview_cancelled = r.read_i32()?;
            }
        }
    }

    if deserialize_peer_id(draft_peer_raw) != peer_id {
        return Err(StorageError::CorruptData(
            "legacy draft peer mismatch".into(),
        ));
    }

    let mut out = Vec::new();
    if !msg_text.is_empty() || msg_reply_to != 0 {
        let tags = deserialize_tags(&msg_tags_bytes, msg_text.encode_utf16().count());
        out.push(StoredDraft {
            key: DraftKey::local(0, PeerId::ZERO),
            text: msg_text,
            tags,
            reply_peer_id: peer_id,
            reply_msg_id: i64::from(msg_reply_to),
            suggest: SuggestOptions::default(),
            webpage: WebPageDraft {
                removed: msg_preview_cancelled == 1,
                ..Default::default()
            },
            ..StoredDraft::default()
        });
    }
    if edit_msg_id != 0 {
        let tags = deserialize_tags(&edit_tags_bytes, edit_text.encode_utf16().count());
        out.push(StoredDraft {
            key: DraftKey::local_edit(0, PeerId::ZERO),
            text: edit_text,
            tags,
            reply_peer_id: peer_id,
            reply_msg_id: i64::from(edit_msg_id),
            suggest: SuggestOptions::default(),
            webpage: WebPageDraft {
                removed: edit_preview_cancelled == 1,
                ..Default::default()
            },
            ..StoredDraft::default()
        });
    }
    Ok(out)
}

fn apply_draft_cursors(peer_id: PeerId, data: &[u8], drafts: &mut [StoredDraft]) -> Result<()> {
    let mut r = QDataStreamReader::new(data);
    let tag = r.read_u64()?;
    if tag != MULTI_DRAFT_CURSORS_TAG
        && tag != MULTI_DRAFT_CURSORS_TAG_OLD
        && tag != MULTI_DRAFT_TAG_OLD
    {
        // Legacy format: tag was serialized peer id
        let local_pos = r.read_i32()?;
        let local_anc = r.read_i32()?;
        let local_scr = r.read_i32()?;
        let edit_cursor = if !r.at_end() {
            Some(DraftCursor {
                position: r.read_i32()?,
                anchor: r.read_i32()?,
                scroll: r.read_i32()?,
            })
        } else {
            None
        };
        if deserialize_peer_id(tag) != peer_id {
            return Ok(());
        }
        for d in drafts.iter_mut() {
            if d.key == DraftKey::local(0, PeerId::ZERO) {
                d.cursor = DraftCursor {
                    position: local_pos,
                    anchor: local_anc,
                    scroll: local_scr,
                };
            } else if d.key == DraftKey::local_edit(0, PeerId::ZERO)
                && let Some(ec) = edit_cursor
            {
                d.cursor = ec;
            }
        }
        return Ok(());
    }

    let draft_peer_raw = r.read_u64()?;
    let count = r.read_u32()?;
    if count == 0 || count > 1000 || deserialize_peer_id(draft_peer_raw) != peer_id {
        return Ok(());
    }
    let keys_written = tag == MULTI_DRAFT_CURSORS_TAG;
    let keys_old = tag == MULTI_DRAFT_CURSORS_TAG_OLD;
    for _ in 0..count {
        let key = if keys_written {
            DraftKey::from_serialized(r.read_i64()?)
        } else if keys_old {
            DraftKey::from_serialized_old(r.read_i32()?)
        } else {
            DraftKey::local(0, PeerId::ZERO)
        };
        let cursor = DraftCursor {
            position: r.read_i32()?,
            anchor: r.read_i32()?,
            scroll: r.read_i32()?,
        };
        if let Some(d) = drafts.iter_mut().find(|d| d.key == key) {
            d.cursor = cursor;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AccountStorage;
    use crate::domain::DomainStorage;
    use tempfile::TempDir;

    fn draft(text: &str) -> StoredDraft {
        StoredDraft {
            key: DraftKey::local(0, PeerId::ZERO),
            text: text.into(),
            ..StoredDraft::default()
        }
    }

    struct Profile(TempDir, AuthKey);

    impl Profile {
        fn new() -> Self {
            let dir = TempDir::new().expect("tempdir");
            let domain = DomainStorage::create_fresh(dir.path(), "data").expect("domain");
            let key = domain.local_key().clone();
            Self(dir, key)
        }

        fn open(&self) -> AccountStorage {
            AccountStorage::open(self.0.path(), "data", 0, self.1.clone()).expect("open")
        }
    }

    #[test]
    fn the_owner_and_the_store_do_not_lose_each_others_keys() {
        let profile = Profile::new();
        let mut owner = profile.open();
        let store = owner.drafts_store();
        let (first, second) = (PeerId::from_user(1), PeerId::from_channel(2));

        store.write(first, &[draft("one")]).expect("write");
        owner.map_mut().self_serialized = b"me".to_vec();
        owner.write_map().expect("map");
        store.write(second, &[draft("two")]).expect("write");

        let reopened = profile.open();
        assert_eq!(reopened.map().self_serialized, b"me");
        let store_after = reopened.drafts_store();
        assert_eq!(store_after.peers(), [first, second]);
        assert_eq!(store_after.read(first).expect("read"), [draft("one")]);
        assert_eq!(store_after.read(second).expect("read"), [draft("two")]);

        store.write(first, &[]).expect("remove");
        assert_eq!(profile.open().drafts_store().peers(), [second]);
    }

    #[test]
    fn the_quote_and_the_date_come_back() {
        let store = Profile::new();
        let store = store.open().drafts_store();
        let peer = PeerId::from_user(1);
        let quoted = StoredDraft {
            reply_peer_id: peer,
            reply_msg_id: 7,
            reply_details: StoredReplyDetails {
                quote: "said".into(),
                quote_entities: vec![1, 2, 3, 4],
                quote_offset: 5,
                ..StoredReplyDetails::default()
            },
            date: 1_700_000_000,
            ..draft("answer")
        };
        let dated = StoredDraft {
            key: DraftKey::local(9, PeerId::ZERO),
            date: 1_700_000_001,
            ..draft("topic")
        };
        store
            .write(peer, &[quoted.clone(), dated.clone()])
            .expect("write");
        assert_eq!(store.read(peer).expect("read"), [quoted, dated]);
    }

    #[test]
    fn an_unsent_article_and_the_doubt_about_a_text_come_back() {
        let store = Profile::new();
        let store = store.open().drafts_store();
        let peer = PeerId::from_user(1);
        let doubtful = StoredDraft {
            maybe_sent: true,
            ..draft("sent or not")
        };
        let article = StoredDraft {
            key: DraftKey::cloud(0, PeerId::ZERO),
            article: Some(StoredArticle {
                message: vec![1, 2, 3],
                input: vec![4, 5],
            }),
            date: 1_700_000_000,
            ..StoredDraft::default()
        };
        store
            .write(peer, &[doubtful.clone(), article.clone()])
            .expect("write");
        assert_eq!(store.read(peer).expect("read"), [doubtful, article]);

        let cloud_text = StoredDraft {
            key: DraftKey::cloud(0, PeerId::ZERO),
            ..draft("the server has it")
        };
        store
            .write(peer, &[draft("here"), cloud_text])
            .expect("write");
        assert_eq!(store.read(peer).expect("read"), [draft("here")]);
    }

    #[test]
    fn a_forward_bar_and_the_note_about_unsent_messages_come_back() {
        let store = Profile::new();
        let store = store.open().drafts_store();
        let peer = PeerId::from_user(1);
        let forward = StoredDraft {
            key: DraftKey::forward_bar(),
            forward: Some(StoredForward {
                from_peer_id: PeerId::from_user(2),
                msg_ids: vec![7, 9],
                drop_author: true,
                drop_captions: false,
            }),
            ..StoredDraft::default()
        };
        let note = StoredDraft {
            key: DraftKey::unsent_note(),
            ..draft("a poll was not sent")
        };
        let names = StoredDraft {
            key: DraftKey::paid_names(),
            ..draft("[]")
        };
        let all = [forward, note, names, draft("typed")];
        assert!(all[..3].iter().all(|d| d.key.is_cloud()));
        store.write(peer, &all).expect("write");
        assert_eq!(store.read(peer).expect("read"), all);
    }

    #[test]
    fn a_closed_store_writes_nothing() {
        let profile = Profile::new();
        let account = profile.open();
        let store = account.drafts_store();
        store.close();
        store
            .write(PeerId::from_user(1), &[draft("late")])
            .expect("ignored");
        assert!(
            !account.base_path().exists(),
            "the removed folder must not come back"
        );
    }
}
