//! The photos of a profile in the media viewer.
//!
//! Port origin: `UserPhotosViewer` (`data/data_user_photos.cpp`) and `ApiWrap::requestUserPhotos`
//! (`apiwrap.cpp`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_api::convert::{input_user_for, photo_from_tl};
use tg_app_core::media::backend::{MediaItem, MediaItemId, MediaItemKind, MediaRef};
use tg_app_core::stand_in::types::PeerId;
use tg_data::{PeerId as DataPeerId, PhotoId, Session};
use tg_text::TextWithEntities;
use tg_tl::{enums as tl_enums, functions as tl_fns};

use crate::convert::{format_date_time_at, now_unix_i32, to_data_peer};
use crate::media::{ResolvedMediaLocation, photo_to_location};
use crate::session::LiveSession;

/// Photos asked for at once (`kSharedMediaLimit`).
const LIMIT: i32 = 100;

/// The photos of the profiles that were opened, newest first; shared by the session's handles.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProfilePhotos(Arc<Mutex<HashMap<i64, Vec<PhotoId>>>>);

impl ProfilePhotos {
    fn lock(&self) -> MutexGuard<'_, HashMap<i64, Vec<PhotoId>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owner_of(&self, id: MediaItemId) -> Option<DataPeerId> {
        self.lock()
            .iter()
            .find(|(_, photos)| photos.contains(&PhotoId(id.0)))
            .map(|(&peer, _)| DataPeerId(peer))
    }
}

/// A photo that belongs to a profile and not to a message.
fn viewer_item(session: &Session, peer: DataPeerId, id: PhotoId) -> Option<MediaItem> {
    let photo = session.photo(id)?;
    let peer_data = session.peer(peer)?;
    let best = photo
        .sizes
        .iter()
        .max_by_key(|size| size.width.saturating_mul(size.height));
    Some(MediaItem {
        id: MediaItemId(id.0),
        peer_id: peer.0,
        msg_id: 0,
        kind: MediaItemKind::Photo,
        width: best.map_or(640, |size| size.width.max(1) as u32),
        height: best.map_or(640, |size| size.height.max(1) as u32),
        duration_ms: 0,
        file_size: best.map_or(0, |size| size.size.max(0) as u64),
        file_name: format!("photo_{}.jpg", id.0),
        mime_type: "image/jpeg".to_owned(),
        sender_name: peer_data.name().to_owned(),
        date_text: format_date_time_at(photo.date, now_unix_i32()),
        caption: TextWithEntities::default(),
        rotation_degrees: 0,
        has_alpha: false,
        allows_forward: false,
        allows_delete: false,
        allows_save: true,
        local_path: None,
        attached_stickers_media: None,
        grouped_id: None,
    })
}

impl LiveSession {
    /// The item of a photo of a profile: [`MediaRef`]s without a message.
    pub(crate) fn profile_photo_item(&self, item: MediaRef) -> Option<MediaItem> {
        self.read_session(|s| viewer_item(s, DataPeerId(item.peer_id), PhotoId(item.id.0)))
    }

    /// All known photos of the profile, when `id` is one of them.
    pub(crate) fn profile_photo_siblings(&self, peer_id: i64, id: MediaItemId) -> Vec<MediaItem> {
        let photos = self
            .profile_photos
            .lock()
            .get(&peer_id)
            .filter(|photos| photos.contains(&PhotoId(id.0)))
            .cloned()
            .unwrap_or_default();
        self.read_session(|s| {
            // The viewer goes from old to new, as in a chat.
            photos
                .iter()
                .rev()
                .filter_map(|&photo| viewer_item(s, DataPeerId(peer_id), photo))
                .collect()
        })
    }

    /// Where the file of a photo of a profile is.
    pub(crate) fn profile_photo_location(
        &self,
        id: MediaItemId,
    ) -> Option<(DataPeerId, ResolvedMediaLocation)> {
        let owner = self.profile_photos.owner_of(id)?;
        self.read_session(|s| Some((owner, photo_to_location(s.photo(PhotoId(id.0))?))))
    }

    /// The photo the profile of `peer_id` shows, for the viewer; the older photos of a person are
    /// asked for in the background.
    pub(crate) fn open_profile_photo_live(&self, peer_id: PeerId) -> Option<MediaRef> {
        let peer = to_data_peer(peer_id);
        let current = self.read_session(|s| s.peer_active_photo(peer).map(|photo| photo.id))?;
        {
            let mut known = self.profile_photos.lock();
            let photos = known.entry(peer.0).or_default();
            if !photos.contains(&current) {
                photos.insert(0, current);
            }
        }
        if let Some(user) = peer.to_user() {
            let live = self.clone();
            std::thread::spawn(move || {
                let user_id = live.read_session(|s| input_user_for(s, user));
                match crate::profile_info_extras::invoke_rpc(
                    &live,
                    tl_fns::photos::GetUserPhotos {
                        user_id,
                        offset: 0,
                        max_id: 0,
                        limit: LIMIT,
                    },
                ) {
                    Ok(photos) => live.keep_profile_photos(peer, current, photos),
                    Err(err) => tracing::debug!("older profile photos: {err}"),
                }
            });
        }
        Some(MediaRef::new(peer.0, 0, MediaItemId(current.0)))
    }

    fn keep_profile_photos(
        &self,
        peer: DataPeerId,
        current: PhotoId,
        photos: tl_enums::photos::Photos,
    ) {
        let photos = match photos {
            tl_enums::photos::Photos::Photos(answer) => answer.photos,
            tl_enums::photos::Photos::Slice(answer) => answer.photos,
        };
        let photos: Vec<_> = photos.iter().filter_map(photo_from_tl).collect();
        let mut ids: Vec<PhotoId> = photos.iter().map(|photo| photo.id).collect();
        // A photo set only for you, or the public one, is not in the answer.
        if !ids.contains(&current) {
            ids.insert(0, current);
        }
        self.write_session(|s| {
            for photo in photos {
                s.cache_photo(photo);
            }
        });
        self.profile_photos.lock().insert(peer.0, ids);
        self.bridge_state().notify_ui();
    }
}
