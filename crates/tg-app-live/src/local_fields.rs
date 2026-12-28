//! Fields whose text stays on this device: the list of scheduled messages and the notes of a chat
//! inside Saved Messages. Each chat has its own text, so one written for a chat never shows in
//! another, and it is there after a restart (`Data::DraftKey::Scheduled`, `DraftKey::Local` with a
//! sublist).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_data::{DraftKey, MsgId as DataMsgId, PeerId as DataPeerId};

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::pending_sends::LocalField;
use tg_app_core::history::sections_model::ThreadKey;

use crate::convert::to_data_peer;
use crate::exit_drafts::Unsent;
use crate::history_sections::{draft_from_data, draft_to_data};
use crate::session::LiveSession;

/// Texts of fields the drafts file has no place for: scheduled messages of one topic, and notes of
/// channels and groups. When the application closes they go into the draft next to them.
#[derive(Clone, Default)]
pub(crate) struct LocalFields(Arc<Mutex<HashMap<LocalField, RichThreadDraft>>>);

impl LocalFields {
    fn lock(&self) -> MutexGuard<'_, HashMap<LocalField, RichThreadDraft>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where the drafts file keeps the text.
fn slot(field: LocalField) -> Option<(DataPeerId, DraftKey)> {
    match field {
        LocalField::Scheduled {
            peer_id,
            topic_root_id: None,
        } => Some((to_data_peer(peer_id), DraftKey::scheduled())),
        LocalField::Scheduled { .. } => None,
        LocalField::SavedNotes {
            peer_id,
            sublist_peer_id,
        } => {
            let key = DraftKey::local(DataMsgId::ZERO, to_data_peer(sublist_peer_id));
            (key != DraftKey::NONE).then(|| (to_data_peer(peer_id), key))
        }
    }
}

impl LiveSession {
    pub(crate) fn save_local_field_live(&self, field: LocalField, draft: Option<RichThreadDraft>) {
        let draft = draft.filter(|d| !d.text.text.trim().is_empty() || d.reply_to.is_some());
        let Some((peer, key)) = slot(field) else {
            let mut fields = self.local_fields.lock();
            match draft {
                Some(draft) => fields.insert(field, draft),
                None => fields.remove(&field),
            };
            return;
        };
        let drafts = self.local_drafts.clone();
        self.write_session(|session| match draft {
            Some(draft) => {
                let draft = draft_to_data(session, peer, &draft, None, false);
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

    pub(crate) fn load_local_field_live(&self, field: LocalField) -> Option<RichThreadDraft> {
        let Some((peer, key)) = slot(field) else {
            return self.local_fields.lock().get(&field).cloned();
        };
        self.read_session(|session| {
            let draft = session.history(peer)?.draft(key)?;
            Some(draft_from_data(session, peer, draft))
                .filter(|d| !d.text.text.is_empty() || d.reply_to.is_some())
        })
    }

    /// The application closes: texts without a place in the file go into the draft next to them.
    pub(crate) fn unsaved_fields_to_drafts(&mut self) {
        let fields = std::mem::take(&mut *self.local_fields.lock());
        let texts = fields
            .into_iter()
            .map(|(field, draft)| Unsent {
                thread: match field {
                    LocalField::Scheduled {
                        peer_id,
                        topic_root_id: Some(topic_root_id),
                    } => ThreadKey::Topic {
                        peer_id,
                        topic_root_id,
                    },
                    LocalField::Scheduled { peer_id, .. }
                    | LocalField::SavedNotes { peer_id, .. } => ThreadKey::Main(peer_id),
                },
                draft,
                maybe_sent: false,
            })
            .collect();
        self.texts_before_drafts(texts);
    }
}
