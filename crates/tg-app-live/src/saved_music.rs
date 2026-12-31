//! What a profile shows that only the server knows: the saved music, which can be played, and the
//! numbers of the shared media.
//!
//! Port origin: `data/data_saved_music.cpp` (each track is a message of its own, made by the
//! program, so the player takes it like any other) and `SharedMediaCountValue`
//! (`info/profile/info_profile_values.cpp`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_api::search::{SharedMediaFilter, get_search_counters};
use tg_app_core::info::backend::{SavedMusicTrack, SharedMediaCounts};
use tg_app_core::stand_in::types::PeerId;
use tg_audio::AudioMsgId;
use tg_data::{
    FakeChatId, FullMsgId, Message, MessageContent, MessageMedia, MsgId, PeerId as DataPeerId,
    TextWithEntities,
};
use tg_tl::enums as tl_enums;

use crate::convert::{message_to_audio_track_metadata, to_data_peer};
use crate::session::LiveSession;

/// How long an answer counts while the profile stays open.
const MUSIC_COUNTS: Duration = Duration::from_secs(10 * 60);
const COUNTS_COUNT: Duration = Duration::from_secs(60);
/// After a refused request.
const AGAIN: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Read {
    Music(PeerId),
    Counts(PeerId),
}

#[derive(Debug, Default)]
struct State {
    running: HashSet<Read>,
    /// When it is asked again, and the newest message of the chat at that time.
    next: HashMap<Read, (Instant, Option<MsgId>)>,
    music: HashMap<PeerId, Vec<SavedMusicTrack>>,
    counts: HashMap<PeerId, SharedMediaCounts>,
}

/// The answers so far, shared by the handles of a session.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProfileReads(Arc<Mutex<State>>);

impl ProfileReads {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `read` has to be asked now.
    fn begin(&self, read: Read, newest: Option<MsgId>) -> bool {
        let mut state = self.lock();
        let fresh = state
            .next
            .get(&read)
            .is_some_and(|(next, at)| Instant::now() < *next && *at == newest);
        !fresh && state.running.insert(read)
    }

    fn end(&self, read: Read, wait: Duration, newest: Option<MsgId>) {
        let mut state = self.lock();
        state.running.remove(&read);
        state.next.insert(read, (Instant::now() + wait, newest));
    }
}

/// The chat the tracks of `peer`'s profile are messages of. It is in no list of chats.
fn music_chat(peer: DataPeerId) -> DataPeerId {
    DataPeerId::from_fake(FakeChatId(peer.bare()))
}

impl LiveSession {
    /// Makes a message of each track, in the order of the profile, so the player goes on with the
    /// next one.
    pub(crate) fn keep_saved_music(&self, peer_id: PeerId, documents: &[tl_enums::Document]) {
        let chat = music_chat(to_data_peer(peer_id));
        let documents: Vec<_> = documents
            .iter()
            .filter_map(tg_api::convert::document_from_tl)
            .collect();
        self.write_session(move |session| {
            let old: Vec<MsgId> = session.stored_message_ids(chat).collect();
            session.delete_messages(chat, &old);
            for (index, document) in documents.into_iter().enumerate() {
                let Some(id) = i32::try_from(index).ok().and_then(MsgId::client_by_index) else {
                    break;
                };
                let text = TextWithEntities::plain("");
                let mut message = Message::new_text(chat, id, Some(chat), 0, text.clone());
                message.content = MessageContent::Regular {
                    text,
                    media: MessageMedia::Document(Box::new(document)),
                };
                session.insert_message(message);
            }
        });
    }

    /// The loaded tracks; the first call and those after a while ask for them in the background.
    pub(crate) fn saved_music_live(&self, peer_id: PeerId) -> Vec<SavedMusicTrack> {
        let read = Read::Music(peer_id);
        if self.profile_reads.begin(read, None) {
            let live = self.clone();
            let spawned = std::thread::Builder::new()
                .name("saved music".to_owned())
                .spawn(move || {
                    let loaded = crate::profile_extras::peer_saved_music(&live, peer_id, 0, 50);
                    let wait = match loaded {
                        Ok(tracks) => {
                            live.profile_reads.lock().music.insert(peer_id, tracks);
                            MUSIC_COUNTS
                        }
                        Err(err) => {
                            tracing::warn!(%err, "the saved music of a profile");
                            AGAIN
                        }
                    };
                    live.profile_reads.end(read, wait, None);
                    live.bridge_state().notify_ui();
                });
            if spawned.is_err() {
                self.profile_reads.end(read, AGAIN, None);
            }
        }
        let state = self.profile_reads.lock();
        state.music.get(&peer_id).cloned().unwrap_or_default()
    }

    /// The list of saved tracks changed.
    pub(crate) fn forget_saved_music(&self) {
        let mut state = self.profile_reads.lock();
        state.next.retain(|read, _| !matches!(read, Read::Music(_)));
    }

    /// The track `document_id` of `peer_id`'s profile, for the player.
    pub(crate) fn saved_music_audio(
        &self,
        peer_id: PeerId,
        document_id: i64,
    ) -> Option<AudioMsgId> {
        let chat = music_chat(to_data_peer(peer_id));
        self.read_session(|session| {
            session.stored_message_ids(chat).find_map(|id| {
                let message = session.message(FullMsgId::new(chat, id))?;
                let track = message_to_audio_track_metadata(session, message)?;
                (track.id.document_id.0 == document_id as u64).then_some(track.id)
            })
        })
    }

    /// What the server says of the shared media of `peer_id`, once it said it.
    pub(crate) fn server_media_counts(&self, peer_id: PeerId) -> Option<SharedMediaCounts> {
        self.profile_reads.lock().counts.get(&peer_id).copied()
    }

    /// Asks for the numbers when they are not there, are old, or a message came.
    pub(crate) fn want_media_counts_live(&self, peer_id: PeerId) {
        const FILTERS: [SharedMediaFilter; 8] = [
            SharedMediaFilter::PhotoVideo,
            SharedMediaFilter::Video,
            SharedMediaFilter::File,
            SharedMediaFilter::MusicFile,
            SharedMediaFilter::Link,
            SharedMediaFilter::RoundVoiceFile,
            SharedMediaFilter::Gif,
            SharedMediaFilter::Poll,
        ];
        let read = Read::Counts(peer_id);
        let peer = to_data_peer(peer_id);
        let newest = self.read_session(|session| {
            let history = session.history(peer)?;
            let newest = history.loaded_ranges.slices().last()?;
            newest.messages.iter().next_back().copied()
        });
        if !self.profile_reads.begin(read, newest) {
            return;
        }
        let live = self.clone();
        self.runtime().tokio_handle().spawn(async move {
            let request = async {
                let session = live.runtime().session().read().await;
                get_search_counters(live.runtime().rpc(), &session, peer, None, None, &FILTERS)
                    .await
            };
            let answer = tokio::time::timeout(Duration::from_secs(20), request).await;
            let wait = match answer {
                Ok(Ok(counters)) => {
                    let of = |filter: SharedMediaFilter| {
                        let wanted = filter.to_tl();
                        let found = counters.iter().find(|counter| counter.filter == wanted);
                        found.map_or(0, |counter| u32::try_from(counter.count).unwrap_or(0))
                    };
                    let counts = SharedMediaCounts {
                        photos_videos: of(SharedMediaFilter::PhotoVideo),
                        videos: of(SharedMediaFilter::Video),
                        files: of(SharedMediaFilter::File),
                        music: of(SharedMediaFilter::MusicFile),
                        links: of(SharedMediaFilter::Link),
                        voice: of(SharedMediaFilter::RoundVoiceFile),
                        gifs: of(SharedMediaFilter::Gif),
                        polls: of(SharedMediaFilter::Poll),
                        common_groups: 0,
                    };
                    live.profile_reads.lock().counts.insert(peer_id, counts);
                    COUNTS_COUNT
                }
                Ok(Err(err)) => {
                    tracing::warn!("the numbers of the shared media: {err}");
                    AGAIN
                }
                Err(_) => AGAIN,
            };
            live.profile_reads.end(read, wait, newest);
            live.bridge_state().notify_ui();
        });
    }
}
