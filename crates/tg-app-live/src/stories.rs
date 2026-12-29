//! Live Telegram Stories backend (`StoriesBackend` for `LiveSession`).
//!
//! Port origin: `Telegram/SourceFiles/data/data_stories.cpp`,
//! `Telegram/SourceFiles/media/stories/media_stories_controller.cpp`,
//! `Telegram/SourceFiles/media/stories/media_stories_share.cpp`, and
//! `Telegram/SourceFiles/media/stories/media_stories_stealth.cpp`.
//!
//! Drives `tg-stories`'s [`StoriesStore`] and [`tg_stories::StoryViewerController`] over real
//! MTProto `stories.*` RPCs, consumes live `updateStory` / `updateReadStories` /
//! `updateStoriesStealthMode` updates from `tg-session`'s updates stream, and loads story
//! photos (`upload.getFile`) and videos ([`TelegramRangeLoader`] + `tg-video`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tg_api::RpcClient;
use tg_api::convert::{apply_tl_users_and_chats, input_peer_for, input_user_for};
use tg_data::{
    ChannelFlags, DialogKey, FullStoryId, Peer, PeerId as DataPeerId, Session, StoryId, TimeId,
    UserFlags,
};
use tg_media::transfer::download::CancelToken;
use tg_stories::{
    ParseSource, ParsedStoryItem, PeerStoryMeta, RecentStoryInfo, STORIES_ALBUM_ID_ARCHIVE,
    STORIES_ALBUM_ID_SAVED, StoriesAction, StoriesStore, Story, StoryMedia, StoryPrivacy,
    StorySourcesList, StoryUploadStatus, build_activate_stealth_mode, build_delete_stories,
    build_export_story_link, build_get_album_stories, build_get_albums,
    build_get_all_read_peer_stories, build_get_all_stories, build_get_peer_max_ids,
    build_get_peer_stories, build_get_pinned_stories, build_get_stories_archive,
    build_get_stories_by_id, build_get_stories_views, build_get_story_reactions_list,
    build_get_story_views_list, build_increment_story_views, build_read_stories,
    build_reorder_album, build_report_story, build_send_reaction, build_toggle_peer_stories_hidden,
    build_toggle_pinned, build_toggle_pinned_to_top, reaction_to_tl, recent_story_from_tl,
    stories_page_from_tl, story_area_to_tl, story_reactions_list_from_tl,
    story_views_counts_from_tl, story_views_list_from_tl,
};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tg_video::{FfmpegStreamDecoder, PlaybackOptions, RangeLoader, SliceConfig, StreamingPlayer};
use tokio::sync::RwLock;
use tracing::{debug, warn};

use tg_app_core::history::pending_sends::ChatAction;

use crate::convert::{
    avatar_rgb_for_color_index, from_data_peer, initials_from_name, known_peer_ids, now_unix_i32,
    peer_to_story_profile, ui_text_to_tl_entities,
};
use crate::media::{
    TelegramRangeLoader, block_on_runtime, document_to_location, download_file_bytes,
    photo_to_location, with_rpc_timeout,
};
use crate::session::LiveSession;
use crate::upload::{UploadedFileResult, invoke_with_upload_retry, upload_file_bytes_async};
pub use tg_app_core::stories::backend::{
    DEFAULT_STORY_PERIOD_SECS, EditStoryRequest, SendStoryRequest, StoryMediaAreasInput,
    StoryPrivacyInput, StoryUploadMedia,
};
use tg_app_core::stories::backend::{
    PeerProfile as StoryPeerProfile, ShareTarget, StoriesBackend, StoriesJob, StoriesPosting,
    StoryMediaAsset, StoryVideoStream, UPLOAD_CANCELLED, next_upload_id,
};

/// Default timeout for synchronous stories RPCs triggered from UI trait methods.
const STORIES_RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// Bytes of a video story read in the background before the viewer gets its loader, so the
/// decoder's header reads find them downloaded (a story MP4 keeps `moov` at the start).
const STORY_VIDEO_HEADER_BYTES: u64 = 512 * 1024;

/// Bytes of a video story a preload downloads, as tdesktop's `kDefaultPreloadPrefix`
/// (`data/data_media_preload.cpp`).
const STORY_VIDEO_PRELOAD_PREFIX: u64 = 4 * 1024 * 1024;

/// How long a failed story media load waits before a viewer frame may start it again.
const STORY_MEDIA_RETRY_AFTER: Duration = Duration::from_secs(5);

/// Where the media of one story is: being loaded in the background, ready, or failed.
enum StoryMediaLoad {
    /// The number tells the load of an edited story from the one before the edit.
    Loading(u64),
    Ready(StoryMediaAsset),
    Failed(Instant),
}

/// What a background story media load fetches.
enum StoryMediaJob {
    Photo(crate::media::ResolvedMediaLocation),
    Video(Box<TelegramRangeLoader<tg_app_core::core_types::erased_rpc::ErasedRpcClient>>),
}

/// What an upload was for: a failed one is tried again with it (`Api::Stories::retry`).
#[derive(Clone)]
enum StoryPost {
    New(Arc<SendStoryRequest>),
    Edit(Arc<EditStoryRequest>),
}

/// One try of an upload.
struct Try {
    upload: u64,
    /// "Try Again": it does nothing when the upload was taken away meanwhile.
    is_again: bool,
    cancel: CancelToken,
}

impl Try {
    fn first(cancel: CancelToken) -> Self {
        Self {
            upload: next_upload_id(),
            is_again: false,
            cancel,
        }
    }

    fn of(upload: u64) -> Self {
        Self {
            upload,
            ..Self::first(CancelToken::new())
        }
    }
}

struct PendingStoryUpload {
    status: StoryUploadStatus,
    cancel: CancelToken,
    post: StoryPost,
}

/// `kBlocklistPerPage`.
const BLOCKLIST_PER_PAGE: i32 = 100;
/// Before the list is asked for again after a failure.
const BLOCKLIST_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

/// How far the list of people our stories are hidden from is read.
enum Blocklist {
    Unknown,
    Loading,
    Failed(std::time::Instant),
    Loaded,
}

/// So many questions of the server are answered for one report.
const MAX_REPORT_STEPS: usize = 6;
/// So many stories without an answer are remembered.
const MAX_UNANSWERED: usize = 8;

/// A message about a story: which one, to whom, and the text.
type StoryMessage = (FullStoryId, DataPeerId, String);

/// Something that is switched on and off, while the server has not answered every click.
#[derive(Debug, Default)]
struct Switches(HashMap<DataPeerId, (u32, bool)>);

impl Switches {
    /// A click for `peer`; `before` is what was shown.
    fn clicked(&mut self, peer: DataPeerId, before: bool) {
        self.0.entry(peer).or_insert((0, before)).0 += 1;
    }

    /// The server answered one click, `now` when it agreed. The last answer gives what the server
    /// has.
    fn answered(&mut self, peer: DataPeerId, now: Option<bool>) -> Option<bool> {
        let (waiting, server) = self.0.get_mut(&peer)?;
        *server = now.unwrap_or(*server);
        *waiting -= 1;
        let last = (*waiting == 0).then_some(*server);
        if last.is_some() {
            self.0.remove(&peer);
        }
        last
    }
}

/// What an answer does to the store.
type StoriesEnd = Box<dyn FnOnce(&LiveSession, &mut StoriesStore, TimeId) + Send>;

/// Per-session mutable stories state kept synchronized across all clones of [`LiveSession`].
struct LiveStoriesState {
    account_premium_override: Option<bool>,
    blocked_viewers: HashSet<DataPeerId>,
    blocklist: Blocklist,
    /// Counts the changes made here: an answer from before one of them is out of date.
    blocklist_edits: u64,
    close_friends: HashSet<DataPeerId>,
    story_media: HashMap<FullStoryId, StoryMedia>,
    media_loads: HashMap<FullStoryId, StoryMediaLoad>,
    /// Preloads started by `StoriesAction::StartPreload` whose media is still loading.
    preloads_waiting: HashSet<FullStoryId>,
    /// Preloads whose load ended, for `StoriesStore::finish_preload` on the UI thread.
    finished_preloads: Vec<(FullStoryId, bool)>,
    pending_uploads: Vec<PendingStoryUpload>,
    queued_updates: VecDeque<tl_enums::Update>,
    /// Answers for the store: it belongs to the thread that draws.
    answers: Vec<StoriesEnd>,
    /// Questions without an answer, apart from those in the works of boxes.
    asking: usize,
    /// Reactions without an answer, by story.
    reactions: HashMap<FullStoryId, u32>,
    /// Clicks on who sees the own stories, by person.
    viewer_clicks: Switches,
    /// Clicks on whose stories are hidden.
    hide_clicks: Switches,
    /// What was refused, for the person.
    notes: Vec<String>,
    /// Stories the server did not answer for, and their numbers: they may be posted already.
    unanswered: Vec<(Arc<SendStoryRequest>, i64)>,
    /// The same for replies to stories and shared stories.
    unanswered_messages: HashMap<StoryMessage, i64>,
    next_random_id: u64,
    next_media_load: u64,
}

impl LiveStoriesState {
    fn new() -> Self {
        Self {
            account_premium_override: None,
            blocked_viewers: HashSet::new(),
            blocklist: Blocklist::Unknown,
            blocklist_edits: 0,
            close_friends: HashSet::new(),
            story_media: HashMap::new(),
            media_loads: HashMap::new(),
            preloads_waiting: HashSet::new(),
            finished_preloads: Vec::new(),
            pending_uploads: Vec::new(),
            queued_updates: VecDeque::new(),
            answers: Vec::new(),
            asking: 0,
            reactions: HashMap::new(),
            viewer_clicks: Switches::default(),
            hide_clicks: Switches::default(),
            notes: Vec::new(),
            unanswered: Vec::new(),
            unanswered_messages: HashMap::new(),
            next_random_id: 1,
            next_media_load: 1,
        }
    }

    fn next_random_id(&mut self) -> i64 {
        let now = now_unix_i32() as u64;
        self.next_random_id = self.next_random_id.wrapping_add(1);
        ((now << 24) ^ self.next_random_id ^ 0x5707_1E50_ABCD) as i64
    }

    /// Puts an upload in the list, in the place of its earlier try.
    fn begin_upload(&mut self, upload: PendingStoryUpload) {
        let id = upload.status.id;
        match self.pending_uploads.iter_mut().find(|u| u.status.id == id) {
            Some(before) => *before = upload,
            None => self.pending_uploads.push(upload),
        }
    }

    /// Whether the upload is there: the person may have taken it away since the click.
    fn has_upload(&self, id: u64) -> bool {
        self.pending_uploads.iter().any(|u| u.status.id == id)
    }

    /// Marks an upload as failed; `false` when it was taken away.
    fn upload_failed(&mut self, id: u64) -> bool {
        let upload = self.pending_uploads.iter_mut().find(|u| u.status.id == id);
        upload.is_some_and(|upload| {
            upload.status.failed = true;
            upload.status.progress = 0.0;
            true
        })
    }
}

struct RegistryEntry {
    session_weak: Weak<RwLock<Session>>,
    state: Arc<Mutex<LiveStoriesState>>,
}

fn stories_registry() -> &'static Mutex<HashMap<usize, RegistryEntry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<usize, RegistryEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn stories_state_for(live: &LiveSession) -> Arc<Mutex<LiveStoriesState>> {
    let session_arc = live.runtime().session();
    let key = Arc::as_ptr(session_arc) as usize;
    let session_weak = Arc::downgrade(session_arc);

    let mut map = stories_registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, entry| entry.session_weak.strong_count() > 0);
    if let Some(entry) = map.get(&key)
        && entry.session_weak.ptr_eq(&session_weak)
    {
        Arc::clone(&entry.state)
    } else {
        let created = Arc::new(Mutex::new(LiveStoriesState::new()));
        map.insert(
            key,
            RegistryEntry {
                session_weak,
                state: Arc::clone(&created),
            },
        );
        created
    }
}

fn is_story_update(update: &tl_enums::Update) -> bool {
    matches!(
        update,
        tl_enums::Update::Story(_)
            | tl_enums::Update::ReadStories(_)
            | tl_enums::Update::StoriesStealthMode(_)
            | tl_enums::Update::StoryID(_)
    )
}

fn extract_story_updates_from_tl(
    updates: &tl_enums::Updates,
) -> (
    Vec<tl_enums::User>,
    Vec<tl_enums::Chat>,
    Vec<tl_enums::Update>,
) {
    match updates {
        tl_enums::Updates::UpdateShort(short) => {
            if is_story_update(&short.update) {
                (Vec::new(), Vec::new(), vec![short.update.clone()])
            } else {
                (Vec::new(), Vec::new(), Vec::new())
            }
        }
        tl_enums::Updates::Updates(u) => {
            let story_updates: Vec<tl_enums::Update> = u
                .updates
                .iter()
                .filter(|upd| is_story_update(upd))
                .cloned()
                .collect();
            if story_updates.is_empty() {
                (Vec::new(), Vec::new(), Vec::new())
            } else {
                (u.users.clone(), u.chats.clone(), story_updates)
            }
        }
        tl_enums::Updates::Combined(c) => {
            let story_updates: Vec<tl_enums::Update> = c
                .updates
                .iter()
                .filter(|upd| is_story_update(upd))
                .cloned()
                .collect();
            if story_updates.is_empty() {
                (Vec::new(), Vec::new(), Vec::new())
            } else {
                (c.users.clone(), c.chats.clone(), story_updates)
            }
        }
        _ => (Vec::new(), Vec::new(), Vec::new()),
    }
}

/// Gives the store what the session knows of a peer. That somebody without a chat was among the
/// active stories (`UserDataFlag::StoriesCorrespondent`) is known to the store alone.
fn set_meta(store: &mut StoriesStore, peer: DataPeerId, mut meta: PeerStoryMeta) {
    meta.stories_correspondent |= store.peer_meta(peer).stories_correspondent;
    store.set_peer_meta(peer, meta);
}

impl LiveSession {
    /// Ensures per-session stories state is initialized.
    ///
    /// Live and `updates.getDifference` story updates are forwarded as
    /// [`tg_session::SessionEvent::StoryUpdate`] by `LiveRuntimeBridge` (started in
    /// [`LiveSession::new`]), avoiding duplicate raw `Updates` subscriptions.
    pub fn attach_stories_updates_listener(&self) {
        let _ = stories_state_for(self);
    }

    /// Bootstraps a [`StoriesStore`] with peer metadata from `tg_data::Session`, requests
    /// initial read-tills and main/hidden story strips, and executes the resulting RPC actions.
    pub fn bootstrap_stories_store(&mut self, store: &mut StoriesStore, now_secs: TimeId) {
        self.attach_stories_updates_listener();
        self.sync_known_peers_to_store(store);
        // This is the thread that starts the workspace: it may wait, and `store` ends with it.
        let runtime = self.runtime().tokio_handle().clone();
        let _may_wait = runtime.enter();
        store.request_read_tills();
        store.load_more(StorySourcesList::NotHidden);
        store.load_more(StorySourcesList::Hidden);
        let actions = store.take_actions();
        self.execute_actions(store, actions, now_secs);
    }

    /// Drains any queued `updateStory` / `updateReadStories` / `updateStoriesStealthMode` /
    /// `updateStoryID` updates delivered via [`tg_session::SessionEvent::StoryUpdate`] (both
    /// live updates and `updates.getDifference` / `updates.getChannelDifference`, matching
    /// `Updates::applyUpdate` in `api/api_updates.cpp:2947-2958`) plus any local RPC updates
    /// queued by `send_story` / `edit_story`, and applies them to `store`.
    ///
    /// Returns the number of story updates applied.
    pub fn drain_story_updates(&self, store: &mut StoriesStore, now_secs: TimeId) -> usize {
        let state = stories_state_for(self);
        let answers = state.lock().map(|mut g| std::mem::take(&mut g.answers));
        for end in answers.unwrap_or_default() {
            end(self, store, now_secs);
        }
        let mut pending = self.bridge_state().drain_story_updates();
        let mut finished_preloads = Vec::new();
        if let Ok(mut g) = state.lock() {
            pending.extend(g.queued_updates.drain(..));
            finished_preloads = std::mem::take(&mut g.finished_preloads);
        }
        for (story_id, ok) in finished_preloads {
            store.finish_preload(story_id, ok);
        }
        if pending.is_empty() {
            return 0;
        }
        self.sync_known_peers_to_store(store);
        let mut applied = 0usize;
        for upd in &pending {
            if store.apply_tl_update(upd, now_secs) {
                applied += 1;
                if let tl_enums::Update::Story(u) = upd {
                    let peer_id = tg_stories::peer_id_from_tl(&u.peer);
                    let sid = match &u.story {
                        tl_enums::StoryItem::StoryItem(s) => s.id,
                        tl_enums::StoryItem::Skipped(s) => s.id,
                        tl_enums::StoryItem::Deleted(d) => d.id,
                    };
                    self.index_story_from_store(store, FullStoryId::new(peer_id, sid));
                }
            }
        }
        applied
    }

    /// Registers a story's media metadata so [`StoriesBackend::load_story_media`] and
    /// [`Self::open_story_video_range_loader`] can download or stream it on demand.
    pub fn register_story_media(&self, story: &Story) {
        let state = stories_state_for(self);
        if let Ok(mut guard) = state.lock() {
            let id = story.full_id();
            let before = guard.story_media.insert(id, story.media.clone());
            // Another picture after an edit: what was loaded is the old one.
            if before.is_some_and(|before| before.file_id() != story.media.file_id()) {
                guard.media_loads.remove(&id);
            }
        }
    }

    /// Opens a progressive [`TelegramRangeLoader`] for a video story backed by `upload.getFile`.
    #[must_use]
    pub fn open_story_video_range_loader(
        &self,
        story_id: FullStoryId,
    ) -> Option<TelegramRangeLoader<tg_app_core::core_types::erased_rpc::ErasedRpcClient>> {
        let state = stories_state_for(self);
        let media = state.lock().ok()?.story_media.get(&story_id).cloned()?;
        let StoryMedia::Video { document, .. } = media else {
            return None;
        };
        let resolved = document_to_location(&document);
        Some(self.story_range_loader(resolved))
    }

    /// Builds a story video loader that streams into the account's encrypted `streamed` cache
    /// directory. Before an account folder exists the loader encrypts with an ephemeral key.
    fn story_range_loader(
        &self,
        resolved: crate::media::ResolvedMediaLocation,
    ) -> TelegramRangeLoader<tg_app_core::core_types::erased_rpc::ErasedRpcClient> {
        let loader = TelegramRangeLoader::new(
            self.runtime().rpc().clone(),
            self.runtime().tokio_handle().clone(),
            resolved,
        );
        match self.media_cache().streamed_dir() {
            Some(dir) => loader.with_storage_dir(dir),
            None => loader,
        }
    }

    /// Opens a streaming [`tg_video::StreamingPlayer`] over [`TelegramRangeLoader`] for a video story.
    pub fn open_story_video_player(
        &self,
        story_id: FullStoryId,
        options: PlaybackOptions,
    ) -> Result<StreamingPlayer<FfmpegStreamDecoder>, String> {
        let loader = self
            .open_story_video_range_loader(story_id)
            .ok_or_else(|| format!("Video story {} media is not loaded", story_id.story))?;
        let decoder = FfmpegStreamDecoder::from_range_loader(
            Arc::new(loader),
            None,
            SliceConfig::default(),
            options.clone(),
        )
        .map_err(|e| format!("tg-video streaming decoder open failed: {e}"))?;
        StreamingPlayer::new(decoder, options)
            .map_err(|e| format!("tg-video streaming player init failed: {e}"))
    }

    /// Uploads story media (photo or video + optional thumbnail) and publishes it via
    /// `stories.sendStory`, reporting real progress through [`StoriesBackend::pending_uploads`].
    ///
    /// Port of `Api::Stories::send` / `uploaded` / `sendRequest` (`api/api_stories.cpp`).
    pub fn send_story(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: SendStoryRequest,
        now_secs: TimeId,
    ) -> Result<StoryId, String> {
        self.send_story_with_cancel(store, request, now_secs, CancelToken::new())
    }

    /// Same as [`Self::send_story`], accepting a caller-controlled [`CancelToken`].
    pub fn send_story_with_cancel(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: SendStoryRequest,
        now_secs: TimeId,
        cancel: CancelToken,
    ) -> Result<StoryId, String> {
        self.post_new(Try::first(cancel), store, request, now_secs)
    }

    fn post_new(
        &mut self,
        attempt: Try,
        store: Option<&mut StoriesStore>,
        request: SendStoryRequest,
        now_secs: TimeId,
    ) -> Result<StoryId, String> {
        let input_peer = self
            .resolve_story_input_peer(request.peer_id)
            .ok_or_else(|| format!("Unknown story peer {}", request.peer_id.raw()))?;
        let peer_name = self.peer_profile(request.peer_id).short_name;

        self.read_session_stories(|s| knows_all_excluded(s, &request.privacy))?;
        let (entities, privacy_rules, media_areas) = self.read_session_stories(|s| {
            let entities = ui_text_to_tl_entities(&request.caption, s);
            let rules = story_privacy_to_tl(s, &request.privacy);
            let areas = story_media_areas_to_tl(s, &request);
            (entities, rules, areas)
        });

        let sent = Arc::new(request.clone());
        let state = stories_state_for(self);
        let Try {
            upload: upload_id,
            is_again,
            cancel,
        } = attempt;
        let random_id = {
            let mut guard = state
                .lock()
                .map_err(|_| "live stories state lock poisoned".to_owned())?;
            if is_again && !guard.has_upload(upload_id) {
                return Err(UPLOAD_CANCELLED.to_owned());
            }
            // A story that got no answer may be posted already: with the same number the server
            // does not post it twice.
            let mut unanswered = guard.unanswered.iter();
            let before = unanswered.position(|(before, _)| *before == sent);
            let before = before.map(|at| guard.unanswered.remove(at).1);
            let rid = before.unwrap_or_else(|| guard.next_random_id());
            guard.begin_upload(PendingStoryUpload {
                status: StoryUploadStatus {
                    id: upload_id,
                    peer_id: request.peer_id,
                    peer_name,
                    progress: 0.0,
                    failed: false,
                },
                cancel: cancel.clone(),
                post: StoryPost::New(Arc::clone(&sent)),
            });
            rid
        };
        self.bridge_state().notify_ui();

        let total_bytes = request.media.total_bytes().max(1);
        let base_cfg = self.upload_config();
        let rpc = self.runtime().rpc().clone();
        let bridge = Arc::clone(self.bridge_state());
        let state_for_progress = Arc::clone(&state);

        let caption_text = request.caption.text.clone();
        let pinned = request.pinned;
        let noforwards = request.noforwards;
        let period = Some(request.period.unwrap_or(DEFAULT_STORY_PERIOD_SECS));
        let albums = (!request.albums.is_empty()).then_some(request.albums);
        let media_payload = request.media;

        let send_res: Result<tl_enums::Updates, String> =
            block_on_runtime(self.runtime().tokio_handle(), async move {
                let mut uploaded_so_far = 0u64;
                let mut update_progress = |delta: u64| {
                    uploaded_so_far = uploaded_so_far.saturating_add(delta).min(total_bytes);
                    let frac = (uploaded_so_far as f64 / total_bytes as f64).clamp(0.0, 1.0);
                    if let Ok(mut guard) = state_for_progress.lock()
                        && let Some(entry) = guard
                            .pending_uploads
                            .iter_mut()
                            .find(|u| u.status.id == upload_id)
                    {
                        entry.status.progress = frac;
                    }
                    bridge.notify_ui();
                };

                let mut uploaded_files: Vec<UploadedFileResult> = Vec::new();
                let input_media = match media_payload {
                    StoryUploadMedia::Photo { bytes, file_name } => {
                        let mut cfg = base_cfg;
                        cfg.is_photo = true;
                        let mut prev = 0u64;
                        let res = upload_file_bytes_async(
                            &rpc,
                            if file_name.is_empty() {
                                "story.jpg".to_owned()
                            } else {
                                file_name
                            },
                            Arc::new(bytes),
                            cfg,
                            &cancel,
                            |p| {
                                if p.uploaded > prev {
                                    let d = p.uploaded - prev;
                                    prev = p.uploaded;
                                    update_progress(d);
                                }
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let file = res.input_file.clone();
                        uploaded_files.push(res);
                        tl_enums::InputMedia::UploadedPhoto(tl_types::InputMediaUploadedPhoto {
                            spoiler: false,
                            live_photo: false,
                            file,
                            stickers: None,
                            ttl_seconds: None,
                            video: None,
                        })
                    }
                    StoryUploadMedia::Video {
                        bytes,
                        file_name,
                        width,
                        height,
                        duration_secs,
                        has_audio,
                        thumb_bytes,
                    } => {
                        let thumb = if let Some(tb) = thumb_bytes
                            && !tb.is_empty()
                        {
                            let mut tcfg = base_cfg;
                            tcfg.is_photo = true;
                            tcfg.explicit_file_id = None;
                            let mut prev = 0u64;
                            let res = upload_file_bytes_async(
                                &rpc,
                                "story_thumb.jpg",
                                Arc::new(tb),
                                tcfg,
                                &cancel,
                                |p| {
                                    if p.uploaded > prev {
                                        let d = p.uploaded - prev;
                                        prev = p.uploaded;
                                        update_progress(d);
                                    }
                                },
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            let f = res.input_file.clone();
                            uploaded_files.push(res);
                            Some(f)
                        } else {
                            None
                        };
                        let effective_name = if file_name.is_empty() {
                            "story.mp4".to_owned()
                        } else {
                            file_name
                        };
                        let mut vcfg = base_cfg;
                        vcfg.is_photo = false;
                        let mut prev = 0u64;
                        let res = upload_file_bytes_async(
                            &rpc,
                            effective_name.clone(),
                            Arc::new(bytes),
                            vcfg,
                            &cancel,
                            |p| {
                                if p.uploaded > prev {
                                    let d = p.uploaded - prev;
                                    prev = p.uploaded;
                                    update_progress(d);
                                }
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let file = res.input_file.clone();
                        uploaded_files.push(res);
                        let attributes = vec![
                            tl_enums::DocumentAttribute::Filename(
                                tl_types::DocumentAttributeFilename {
                                    file_name: effective_name,
                                },
                            ),
                            tl_enums::DocumentAttribute::Video(tl_types::DocumentAttributeVideo {
                                round_message: false,
                                supports_streaming: true,
                                nosound: !has_audio,
                                duration: duration_secs.max(0.0),
                                w: width.max(1),
                                h: height.max(1),
                                preload_prefix_size: None,
                                video_start_ts: None,
                                video_codec: None,
                            }),
                        ];
                        tl_enums::InputMedia::UploadedDocument(
                            tl_types::InputMediaUploadedDocument {
                                nosound_video: !has_audio,
                                force_file: false,
                                spoiler: false,
                                file,
                                thumb,
                                mime_type: "video/mp4".to_owned(),
                                attributes,
                                stickers: None,
                                video_cover: None,
                                video_timestamp: None,
                                ttl_seconds: None,
                            },
                        )
                    }
                };

                if let Ok(mut guard) = state_for_progress.lock()
                    && let Some(entry) = guard
                        .pending_uploads
                        .iter_mut()
                        .find(|u| u.status.id == upload_id)
                {
                    entry.status.progress = 1.0;
                }
                bridge.notify_ui();

                let req = tl_fns::stories::SendStory {
                    pinned,
                    noforwards,
                    fwd_modified: false,
                    peer: input_peer,
                    media: input_media,
                    media_areas: (!media_areas.is_empty()).then_some(media_areas),
                    caption: (!caption_text.is_empty()).then_some(caption_text),
                    entities: (!entities.is_empty()).then_some(entities),
                    privacy_rules,
                    random_id,
                    period,
                    fwd_from_id: None,
                    fwd_from_story: None,
                    albums,
                    music: None,
                };
                let refs: Vec<&UploadedFileResult> = uploaded_files.iter().collect();
                invoke_with_upload_retry(&rpc, &req, &refs, base_cfg, &cancel).await
            });

        match send_res {
            Ok(updates) => {
                if let Ok(mut guard) = state.lock() {
                    guard.pending_uploads.retain(|u| u.status.id != upload_id);
                }
                let story_id = story_id_from_updates(&updates);
                if let Some(store) = store {
                    self.apply_tl_updates_to_store(store, &updates, now_secs);
                } else {
                    let (users, chats, story_updates) = extract_story_updates_from_tl(&updates);
                    if !users.is_empty() || !chats.is_empty() {
                        self.write_session_stories(|s| {
                            apply_tl_users_and_chats(s, &users, &chats);
                        });
                    }
                    if !story_updates.is_empty()
                        && let Ok(mut guard) = state.lock()
                    {
                        for upd in story_updates {
                            guard.queued_updates.push_back(upd);
                        }
                    }
                }
                self.bridge_state().notify_ui();
                Ok(story_id)
            }
            // The first try was posted after all; its story comes with the updates.
            Err(err) if err.contains("RANDOM_ID_DUPLICATE") => {
                if let Ok(mut guard) = state.lock() {
                    guard.pending_uploads.retain(|u| u.status.id != upload_id);
                }
                self.bridge_state().notify_ui();
                Ok(0)
            }
            Err(err) => {
                if tg_app_core::view_work::may_come_later(&err)
                    && let Ok(mut guard) = state.lock()
                {
                    guard.unanswered.push((sent, random_id));
                    // They hold the whole files.
                    if guard.unanswered.len() > MAX_UNANSWERED {
                        guard.unanswered.remove(0);
                    }
                }
                let is_there = lock_stories_state(&state).upload_failed(upload_id);
                self.bridge_state().notify_ui();
                Err(if is_there {
                    err
                } else {
                    UPLOAD_CANCELLED.to_owned()
                })
            }
        }
    }

    /// Cancels all active story uploads targeting `peer_id` (returning how many were cancelled).
    pub fn cancel_story_uploads(&self, peer_id: DataPeerId) -> usize {
        let state = stories_state_for(self);
        let mut count = 0usize;
        if let Ok(mut guard) = state.lock() {
            for entry in &mut guard.pending_uploads {
                if entry.status.peer_id == peer_id {
                    entry.cancel.cancel();
                    entry.status.failed = true;
                    count += 1;
                }
            }
        }
        if count > 0 {
            self.bridge_state().notify_ui();
        }
        count
    }

    /// Stops the upload and takes its mark away (`Api::Stories::remove`).
    fn remove_story_upload(&self, id: u64) {
        if let Ok(mut guard) = stories_state_for(self).lock() {
            guard.pending_uploads.retain(|upload| {
                let goes = upload.status.id == id;
                if goes {
                    upload.cancel.cancel();
                }
                !goes
            });
        }
        self.bridge_state().notify_ui();
    }

    /// Posts what failed again (`Api::Stories::retry`). The upload keeps its place in the list, also
    /// when this try ends before anything is sent.
    fn retry_story_upload(&mut self, id: u64, now_secs: TimeId) -> Result<(), String> {
        let post = {
            let state = stories_state_for(self);
            let guard = lock_stories_state(&state);
            let mut uploads = guard.pending_uploads.iter();
            let failed = uploads.find(|u| u.status.id == id && u.status.failed);
            failed.map(|upload| upload.post.clone())
        };
        let again = Try {
            upload: id,
            is_again: true,
            cancel: CancelToken::new(),
        };
        match post {
            Some(StoryPost::New(story)) => self
                .post_new(again, None, (*story).clone(), now_secs)
                .map(drop),
            Some(StoryPost::Edit(edit)) => {
                self.post_changes(again, None, (*edit).clone(), now_secs)
            }
            None => Err(UPLOAD_CANCELLED.to_owned()),
        }
    }

    /// Removes failed story upload indicators for `peer_id` from [`StoriesBackend::pending_uploads`].
    pub fn dismiss_failed_story_uploads(&self, peer_id: DataPeerId) {
        let state = stories_state_for(self);
        if let Ok(mut guard) = state.lock() {
            guard
                .pending_uploads
                .retain(|u| !(u.status.peer_id == peer_id && u.status.failed));
        }
        self.bridge_state().notify_ui();
    }

    /// Edits an existing story's media, media areas, caption/entities, or privacy rules via
    /// `stories.editStory` (`Api::Stories::sendRequest` with `editId != 0` in `api_stories.cpp`).
    pub fn edit_story(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: EditStoryRequest,
        now_secs: TimeId,
    ) -> Result<(), String> {
        self.edit_story_with_cancel(store, request, now_secs, CancelToken::new())
    }

    /// Same as [`Self::edit_story`], accepting a caller-controlled [`CancelToken`].
    pub fn edit_story_with_cancel(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: EditStoryRequest,
        now_secs: TimeId,
        cancel: CancelToken,
    ) -> Result<(), String> {
        self.post_changes(Try::first(cancel), store, request, now_secs)
    }

    fn post_changes(
        &mut self,
        attempt: Try,
        store: Option<&mut StoriesStore>,
        request: EditStoryRequest,
        now_secs: TimeId,
    ) -> Result<(), String> {
        let input_peer = self
            .resolve_story_input_peer(request.peer_id)
            .ok_or_else(|| format!("Unknown story peer {}", request.peer_id.raw()))?;
        let peer_name = self.peer_profile(request.peer_id).short_name;

        if let Some(privacy) = &request.privacy {
            self.read_session_stories(|s| knows_all_excluded(s, privacy))?;
        }
        let (caption_and_entities, privacy_rules, media_areas) = self.read_session_stories(|s| {
            // In TL Layer 233 `stories.editStory`, `caption` and `entities` share `flags.1`,
            // so both must be `Some` together when editing caption, or both `None` when not.
            let cap_ent = request.caption.as_ref().map(|cap| {
                let entities = ui_text_to_tl_entities(cap, s);
                (cap.text.clone(), entities)
            });
            let rules = request.privacy.as_ref().map(|p| story_privacy_to_tl(s, p));
            let areas = request
                .media_areas
                .as_ref()
                .map(|a| story_media_areas_input_to_tl(s, a));
            (cap_ent, rules, areas)
        });

        let (tl_caption, tl_entities) = match caption_and_entities {
            Some((text, entities)) => (Some(text), Some(entities)),
            None => (None, None),
        };

        let state = stories_state_for(self);
        let Try {
            upload,
            is_again,
            cancel,
        } = attempt;
        let story = (request.peer_id, request.story_id);
        {
            let mut guard = lock_stories_state(&state);
            if is_again && !guard.has_upload(upload) {
                return Err(UPLOAD_CANCELLED.to_owned());
            }
            // An older edit must not come after this one: it may show the story to more people.
            guard.pending_uploads.retain(|before| {
                let StoryPost::Edit(edit) = &before.post else {
                    return true;
                };
                let goes = before.status.id != upload && (edit.peer_id, edit.story_id) == story;
                if goes {
                    before.cancel.cancel();
                }
                !goes
            });
            if request.media.is_some() {
                guard.begin_upload(PendingStoryUpload {
                    status: StoryUploadStatus {
                        id: upload,
                        peer_id: request.peer_id,
                        peer_name,
                        progress: 0.0,
                        failed: false,
                    },
                    cancel: cancel.clone(),
                    post: StoryPost::Edit(Arc::new(request.clone())),
                });
            } else {
                guard.pending_uploads.retain(|u| u.status.id != upload);
            }
        }
        self.bridge_state().notify_ui();
        let upload_id = request.media.is_some().then_some(upload);

        let edit_res: Result<tl_enums::Updates, String> = if let Some(media_payload) = request.media
        {
            let total_bytes = media_payload.total_bytes().max(1);
            let base_cfg = self.upload_config();
            let rpc = self.runtime().rpc().clone();
            let bridge = Arc::clone(self.bridge_state());
            let state_for_progress = Arc::clone(&state);
            let uid = upload_id.unwrap_or(0);
            let story_id = request.story_id;

            block_on_runtime(self.runtime().tokio_handle(), async move {
                let mut uploaded_so_far = 0u64;
                let mut update_progress = |delta: u64| {
                    uploaded_so_far = uploaded_so_far.saturating_add(delta).min(total_bytes);
                    let frac = (uploaded_so_far as f64 / total_bytes as f64).clamp(0.0, 1.0);
                    if let Ok(mut guard) = state_for_progress.lock()
                        && let Some(entry) = guard
                            .pending_uploads
                            .iter_mut()
                            .find(|u| u.status.id == uid)
                    {
                        entry.status.progress = frac;
                    }
                    bridge.notify_ui();
                };

                let mut uploaded_files: Vec<UploadedFileResult> = Vec::new();
                let input_media = match media_payload {
                    StoryUploadMedia::Photo { bytes, file_name } => {
                        let mut cfg = base_cfg;
                        cfg.is_photo = true;
                        let mut prev = 0u64;
                        let res = upload_file_bytes_async(
                            &rpc,
                            if file_name.is_empty() {
                                "story.jpg".to_owned()
                            } else {
                                file_name
                            },
                            Arc::new(bytes),
                            cfg,
                            &cancel,
                            |p| {
                                if p.uploaded > prev {
                                    let d = p.uploaded - prev;
                                    prev = p.uploaded;
                                    update_progress(d);
                                }
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let file = res.input_file.clone();
                        uploaded_files.push(res);
                        tl_enums::InputMedia::UploadedPhoto(tl_types::InputMediaUploadedPhoto {
                            spoiler: false,
                            live_photo: false,
                            file,
                            stickers: None,
                            ttl_seconds: None,
                            video: None,
                        })
                    }
                    StoryUploadMedia::Video {
                        bytes,
                        file_name,
                        width,
                        height,
                        duration_secs,
                        has_audio,
                        thumb_bytes,
                    } => {
                        let thumb = if let Some(tb) = thumb_bytes
                            && !tb.is_empty()
                        {
                            let mut tcfg = base_cfg;
                            tcfg.is_photo = true;
                            tcfg.explicit_file_id = None;
                            let mut prev = 0u64;
                            let res = upload_file_bytes_async(
                                &rpc,
                                "story_thumb.jpg",
                                Arc::new(tb),
                                tcfg,
                                &cancel,
                                |p| {
                                    if p.uploaded > prev {
                                        let d = p.uploaded - prev;
                                        prev = p.uploaded;
                                        update_progress(d);
                                    }
                                },
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            let f = res.input_file.clone();
                            uploaded_files.push(res);
                            Some(f)
                        } else {
                            None
                        };
                        let effective_name = if file_name.is_empty() {
                            "story.mp4".to_owned()
                        } else {
                            file_name
                        };
                        let mut vcfg = base_cfg;
                        vcfg.is_photo = false;
                        let mut prev = 0u64;
                        let res = upload_file_bytes_async(
                            &rpc,
                            effective_name.clone(),
                            Arc::new(bytes),
                            vcfg,
                            &cancel,
                            |p| {
                                if p.uploaded > prev {
                                    let d = p.uploaded - prev;
                                    prev = p.uploaded;
                                    update_progress(d);
                                }
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let file = res.input_file.clone();
                        uploaded_files.push(res);
                        let attributes = vec![
                            tl_enums::DocumentAttribute::Filename(
                                tl_types::DocumentAttributeFilename {
                                    file_name: effective_name,
                                },
                            ),
                            tl_enums::DocumentAttribute::Video(tl_types::DocumentAttributeVideo {
                                round_message: false,
                                supports_streaming: true,
                                nosound: !has_audio,
                                duration: duration_secs.max(0.0),
                                w: width.max(1),
                                h: height.max(1),
                                preload_prefix_size: None,
                                video_start_ts: None,
                                video_codec: None,
                            }),
                        ];
                        tl_enums::InputMedia::UploadedDocument(
                            tl_types::InputMediaUploadedDocument {
                                nosound_video: !has_audio,
                                force_file: false,
                                spoiler: false,
                                file,
                                thumb,
                                mime_type: "video/mp4".to_owned(),
                                attributes,
                                stickers: None,
                                video_cover: None,
                                video_timestamp: None,
                                ttl_seconds: None,
                            },
                        )
                    }
                };

                if let Ok(mut guard) = state_for_progress.lock()
                    && let Some(entry) = guard
                        .pending_uploads
                        .iter_mut()
                        .find(|u| u.status.id == uid)
                {
                    entry.status.progress = 1.0;
                }
                bridge.notify_ui();

                let req = tl_fns::stories::EditStory {
                    peer: input_peer,
                    id: story_id,
                    media: Some(input_media),
                    media_areas,
                    caption: tl_caption,
                    entities: tl_entities,
                    privacy_rules,
                    music: None,
                };
                let refs: Vec<&UploadedFileResult> = uploaded_files.iter().collect();
                invoke_with_upload_retry(&rpc, &req, &refs, base_cfg, &cancel).await
            })
        } else {
            let req = tl_fns::stories::EditStory {
                peer: input_peer,
                id: request.story_id,
                media: None,
                media_areas,
                caption: tl_caption,
                entities: tl_entities,
                privacy_rules,
                music: None,
            };
            self.invoke_stories_rpc(req)
        };

        match edit_res {
            Ok(updates) => {
                if let Some(uid) = upload_id
                    && let Ok(mut guard) = state.lock()
                {
                    guard.pending_uploads.retain(|u| u.status.id != uid);
                }
                if let Some(store) = store {
                    self.apply_tl_updates_to_store(store, &updates, now_secs);
                } else {
                    let (users, chats, story_updates) = extract_story_updates_from_tl(&updates);
                    if !users.is_empty() || !chats.is_empty() {
                        self.write_session_stories(|s| {
                            apply_tl_users_and_chats(s, &users, &chats);
                        });
                    }
                    if !story_updates.is_empty()
                        && let Ok(mut guard) = state.lock()
                    {
                        for upd in story_updates {
                            guard.queued_updates.push_back(upd);
                        }
                    }
                }
                self.bridge_state().notify_ui();
                Ok(())
            }
            Err(err) => {
                let is_there =
                    upload_id.is_none_or(|id| lock_stories_state(&state).upload_failed(id));
                self.bridge_state().notify_ui();
                Err(if is_there {
                    err
                } else {
                    UPLOAD_CANCELLED.to_owned()
                })
            }
        }
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn read_session_stories<R: Send>(&self, f: impl FnOnce(&Session) -> R + Send) -> R {
        let session_lock = self.runtime().session();
        if let Ok(guard) = session_lock.try_read() {
            return f(&guard);
        }
        let session_arc = Arc::clone(session_lock);
        block_on_runtime(self.runtime().tokio_handle(), async move {
            let guard = session_arc.read().await;
            f(&guard)
        })
    }

    fn write_session_stories<R: Send>(&self, f: impl FnOnce(&mut Session) -> R + Send) -> R {
        let session_lock = self.runtime().session();
        if let Ok(mut guard) = session_lock.try_write() {
            return f(&mut guard);
        }
        let session_arc = Arc::clone(session_lock);
        block_on_runtime(self.runtime().tokio_handle(), async move {
            let mut guard = session_arc.write().await;
            f(&mut guard)
        })
    }

    fn invoke_stories_rpc<R>(&self, req: R) -> Result<R::Return, String>
    where
        R: tg_tl::RemoteCall + Send + Sync + 'static,
        R::Return: Send + 'static,
    {
        let rpc = self.runtime().rpc().clone();
        block_on_runtime(self.runtime().tokio_handle(), async move {
            with_rpc_timeout(STORIES_RPC_TIMEOUT, async move { rpc.invoke(&req).await }).await
        })
    }

    /// Everyone our stories are hidden from (`Stories::requestBlocklist`), page after page.
    /// Asks the server for the store; `end` gets the answer. The thread that draws goes on, and the
    /// answer waits for [`Self::drain_story_updates`]. Changes of one `chat` go out one after
    /// another.
    fn ask_stories<R>(
        &self,
        store: &mut StoriesStore,
        now_secs: TimeId,
        chat: Option<DataPeerId>,
        request: R,
        end: impl FnOnce(&Self, &mut StoriesStore, TimeId, Result<R::Return, String>) + Send + 'static,
    ) where
        R: tg_tl::RemoteCall + Send + Sync + 'static,
        R::Return: Send + 'static,
    {
        if crate::box_work::may_wait() {
            let answer = self.invoke_stories_rpc(request);
            end(self, store, now_secs, answer);
            return;
        }
        let live = self.clone();
        let keep = move |live: &Self, answer: Result<R::Return, String>| {
            if let Ok(mut state) = stories_state_for(live).lock() {
                state.answers.push(Box::new(move |live, store, now_secs| {
                    end(live, store, now_secs, answer);
                }));
            }
            live.bridge_state().notify_ui();
        };
        if let Some(chat) = chat {
            let work: crate::box_work::Job = Box::new(move |_| {
                let answer = live.invoke_stories_rpc(request);
                keep(&live, answer);
            });
            self.run_box_work(Some(from_data_peer(chat)), work);
            return;
        }
        if let Ok(mut state) = stories_state_for(self).lock() {
            state.asking += 1;
        }
        self.runtime().tokio_handle().spawn(async move {
            let rpc = live.runtime().rpc().clone();
            let answer = with_rpc_timeout(STORIES_RPC_TIMEOUT, rpc.invoke(&request)).await;
            keep(&live, answer);
            if let Ok(mut state) = stories_state_for(&live).lock() {
                state.asking -= 1;
            }
        });
    }

    /// Waits until the server has answered everything about stories (tests only).
    #[doc(hidden)]
    pub fn wait_stories(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let busy = || stories_state_for(self).lock().is_ok_and(|g| g.asking > 0);
        while busy() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.wait_box_work(deadline.saturating_duration_since(Instant::now()))
    }

    /// The number of a message about a story. One that got no answer may have been sent: with the
    /// same number the server does not send it twice.
    fn story_message_number(&self, sending: &StoryMessage) -> i64 {
        stories_state_for(self).lock().map_or(1, |mut state| {
            let before = state.unanswered_messages.get(sending).copied();
            before.unwrap_or_else(|| state.next_random_id())
        })
    }

    fn story_message_sent(
        &self,
        sending: StoryMessage,
        number: i64,
        answer: Result<tl_enums::Updates, String>,
    ) -> Result<(), String> {
        let answer = match answer {
            Err(err) if err.contains("RANDOM_ID_DUPLICATE") => Ok(None),
            answer => answer.map(Some),
        };
        if let Ok(mut state) = stories_state_for(self).lock() {
            match &answer {
                Err(err) if tg_app_core::view_work::may_come_later(err) => {
                    state.unanswered_messages.insert(sending, number);
                }
                _ => {
                    state.unanswered_messages.remove(&sending);
                }
            }
        }
        if let Some(updates) = answer? {
            let _ = self.apply_updates_to_session(&updates);
        }
        Ok(())
    }

    /// Tells the person that `action` was not done.
    fn story_note(&self, action: ChatAction, raw: &str) {
        let text = tg_app_core::user_error::chat_action(&action, raw).into_text();
        if let (Some(text), Ok(mut state)) = (text, stories_state_for(self).lock()) {
            state.notes.push(text);
        }
        self.bridge_state().notify_ui();
    }

    /// The reaction has its answer; returns whether it was the last one of the story.
    fn story_reaction_answered(&self, story: FullStoryId) -> bool {
        stories_state_for(self).lock().is_ok_and(|mut state| {
            let Some(waiting) = state.reactions.get_mut(&story) else {
                return true;
            };
            *waiting = waiting.saturating_sub(1);
            let last = *waiting == 0;
            if last {
                state.reactions.remove(&story);
            }
            last
        })
    }

    /// Counts the questions these actions are going to ask, before older answers are applied: those
    /// must not cover what was clicked since.
    fn note_clicks(&self, actions: &[StoriesAction]) {
        for action in actions {
            let peer = match action {
                StoriesAction::SendReaction { story_id, .. } => story_id.peer,
                StoriesAction::TogglePeerStoriesHidden { peer_id, .. } => *peer_id,
                _ => continue,
            };
            if self.resolve_story_input_peer(peer).is_none() {
                continue;
            }
            let state = stories_state_for(self);
            if let StoriesAction::SendReaction { story_id, .. } = action
                && let Ok(mut state) = state.lock()
            {
                *state.reactions.entry(*story_id).or_default() += 1;
            }
            if let StoriesAction::TogglePeerStoriesHidden { hidden, .. } = action {
                if let Ok(mut state) = state.lock() {
                    state.hide_clicks.clicked(peer, !hidden);
                }
                // At once: every update of stories reads it from the session.
                self.mark_stories_hidden(peer, *hidden);
            }
        }
    }

    /// A reaction that is on its way is newer than the story as it was read.
    fn keep_new_reactions(&self, store: &StoriesStore, items: &mut [ParsedStoryItem]) {
        let state = stories_state_for(self);
        let Ok(state) = state.lock() else {
            return;
        };
        for item in items {
            if let ParsedStoryItem::Full(story) = item
                && state.reactions.contains_key(&story.full_id())
                && let Ok(shown) = store.lookup(story.full_id())
            {
                story.sent_reaction = shown.sent_reaction.clone();
            }
        }
    }

    /// The reaction on screen is not the one of the server: the story is read again. A later
    /// reaction has its own answer.
    fn story_reaction_refused(&self, store: &mut StoriesStore, story: FullStoryId, raw: &str) {
        if !self.story_reaction_answered(story) {
            return;
        }
        store.resolve(story, true);
        store.flush_resolve_requests();
        self.story_note(ChatAction::Reaction, raw);
    }

    fn stories_hide_answered(&self, peer: DataPeerId, now: Option<bool>) -> Option<bool> {
        let state = stories_state_for(self);
        let mut state = state.lock().ok()?;
        state.hide_clicks.answered(peer, now)
    }

    fn mark_stories_hidden(&self, peer: DataPeerId, hidden: bool) {
        self.write_session_stories(|s| match s.peer_mut(peer) {
            Some(Peer::User(user)) => user.flags.set(UserFlags::STORIES_HIDDEN, hidden),
            Some(Peer::Channel(channel)) => {
                channel.flags.set(ChannelFlags::STORIES_HIDDEN, hidden);
            }
            Some(Peer::Chat(_)) | None => {}
        });
    }

    /// Puts the stories of `peer` back into the list they were moved out of.
    fn show_stories_as_before(
        &self,
        store: &mut StoriesStore,
        peer: DataPeerId,
        hidden: bool,
        now_secs: TimeId,
    ) {
        if store.peer_meta(peer).stories_hidden != hidden {
            // Clicked once more meanwhile, or somebody who was only suggested and is gone.
            if hidden && store.source(peer).is_none() {
                store.request_peer_stories(peer);
            }
            return;
        }
        let others = store.take_actions();
        store.toggle_hidden(peer, !hidden);
        let undo = |action: &StoriesAction| matches!(action, StoriesAction::TogglePeerStoriesHidden { peer_id, .. } if *peer_id == peer);
        let mut actions = store.take_actions();
        actions.retain(|action| !undo(action));
        actions.splice(0..0, others);
        if !actions.is_empty() {
            self.clone().execute_actions(store, actions, now_secs);
        }
    }

    async fn load_stories_blocklist(&self) -> Result<HashSet<DataPeerId>, String> {
        let rpc = self.runtime().rpc().clone();
        let mut list = HashSet::new();
        let mut offset = 0;
        loop {
            let request = tl_fns::contacts::GetBlocked {
                my_stories_from: true,
                offset,
                limit: BLOCKLIST_PER_PAGE,
            };
            let rpc = rpc.clone();
            let page = async move { rpc.invoke(&request).await };
            let page = with_rpc_timeout(STORIES_RPC_TIMEOUT, page).await?;
            let (blocked, users, chats, count) = match page {
                tl_enums::contacts::Blocked::Blocked(b) => (b.blocked, b.users, b.chats, 0),
                tl_enums::contacts::Blocked::Slice(b) => (b.blocked, b.users, b.chats, b.count),
            };
            {
                let session = self.runtime().session();
                let mut session = session.write().await;
                apply_tl_users_and_chats(&mut session, &users, &chats);
            }
            offset = offset.saturating_add(i32::try_from(blocked.len()).unwrap_or(i32::MAX));
            list.extend(blocked.iter().map(|peer| {
                let tl_enums::PeerBlocked::PeerBlocked(peer) = peer;
                tg_api::convert::peer_id_from_tl(&peer.peer_id)
            }));
            if blocked.is_empty() || offset >= count {
                return Ok(list);
            }
        }
    }

    fn resolve_story_input_peer(&self, peer_id: DataPeerId) -> Option<tl_enums::InputPeer> {
        let peer = self.read_session_stories(|s| input_peer_for(s, peer_id));
        if matches!(peer, tl_enums::InputPeer::Empty) {
            None
        } else {
            Some(peer)
        }
    }

    #[doc(hidden)]
    pub fn apply_users_chats_and_sync_store(
        &self,
        store: &mut StoriesStore,
        users: &[tl_enums::User],
        chats: &[tl_enums::Chat],
    ) {
        if users.is_empty() && chats.is_empty() {
            return;
        }
        let mut peer_ids = Vec::with_capacity(users.len() + chats.len());
        for u in users {
            match u {
                tl_enums::User::User(user) => {
                    let pid = DataPeerId::from_user(tg_data::UserId::from_tl(user.id));
                    peer_ids.push(pid);
                }
                tl_enums::User::Empty(e) => {
                    peer_ids.push(DataPeerId::from_user(tg_data::UserId::from_tl(e.id)));
                }
            }
        }
        for c in chats {
            match c {
                tl_enums::Chat::Channel(ch) => {
                    let pid = DataPeerId::from_channel(tg_data::ChannelId::from_tl(ch.id));
                    peer_ids.push(pid);
                }
                tl_enums::Chat::ChannelForbidden(ch) => {
                    peer_ids.push(DataPeerId::from_channel(tg_data::ChannelId::from_tl(ch.id)));
                }
                tl_enums::Chat::Chat(ch) => {
                    peer_ids.push(DataPeerId::from_chat(tg_data::ChatId::from_tl(ch.id)));
                }
                tl_enums::Chat::Forbidden(ch) => {
                    peer_ids.push(DataPeerId::from_chat(tg_data::ChatId::from_tl(ch.id)));
                }
                tl_enums::Chat::Empty(e) => {
                    peer_ids.push(DataPeerId::from_chat(tg_data::ChatId::from_tl(e.id)));
                }
                tl_enums::Chat::Community(_) | tl_enums::Chat::CommunityForbidden(_) => {}
            }
        }

        let metas: Vec<(DataPeerId, PeerStoryMeta)> = self.write_session_stories(|s| {
            apply_tl_users_and_chats(s, users, chats);
            let mut out = Vec::with_capacity(peer_ids.len());
            for pid in peer_ids {
                // `apply_tl_users_and_chats` took the "hidden" sign, and left it as it was for
                // those the server sent without it (`min`, `stories_hidden_min`).
                if let Some(peer) = s.peer(pid) {
                    out.push((pid, PeerStoryMeta::from_peer(peer)));
                }
            }
            out
        });

        for (pid, meta) in metas {
            set_meta(store, pid, meta);
        }
    }

    fn sync_known_peers_to_store(&self, store: &mut StoriesStore) {
        let metas: Vec<(DataPeerId, PeerStoryMeta)> = self.read_session_stories(|s| {
            known_peer_ids(s)
                .into_iter()
                .filter_map(|pid| s.peer(pid).map(|p| (pid, PeerStoryMeta::from_peer(p))))
                .collect()
        });
        for (pid, meta) in metas {
            set_meta(store, pid, meta);
        }
    }

    fn apply_tl_updates_to_store(
        &self,
        store: &mut StoriesStore,
        updates: &tl_enums::Updates,
        now_secs: TimeId,
    ) {
        let (users, chats, story_updates) = extract_story_updates_from_tl(updates);
        self.apply_users_chats_and_sync_store(store, &users, &chats);
        for upd in &story_updates {
            store.apply_tl_update(upd, now_secs);
            if let tl_enums::Update::Story(u) = upd {
                let peer_id = tg_stories::peer_id_from_tl(&u.peer);
                let sid = match &u.story {
                    tl_enums::StoryItem::StoryItem(s) => s.id,
                    tl_enums::StoryItem::Skipped(s) => s.id,
                    tl_enums::StoryItem::Deleted(d) => d.id,
                };
                self.index_story_from_store(store, FullStoryId::new(peer_id, sid));
            }
        }
    }

    #[doc(hidden)]
    pub fn index_story_from_store(&self, store: &StoriesStore, story_id: FullStoryId) {
        if let Ok(story) = store.lookup(story_id) {
            self.register_story_media(story);
        }
    }

    fn index_peer_stories_from_store(&self, store: &StoriesStore, peer_id: DataPeerId) {
        if let Some(src) = store.source(peer_id) {
            let ids: Vec<_> = src.ids.iter().map(|d| d.id).collect();
            for sid in ids {
                self.index_story_from_store(store, FullStoryId::new(peer_id, sid));
            }
        }
    }

    fn index_all_sources_from_store(&self, store: &StoriesStore, list: StorySourcesList) {
        let peer_ids: Vec<DataPeerId> = store.sources(list).iter().map(|s| s.id).collect();
        for pid in peer_ids {
            self.index_peer_stories_from_store(store, pid);
        }
    }
}

impl StoriesBackend for LiveSession {
    fn run_stories_later(&mut self, job: StoriesJob) -> Option<StoriesJob> {
        self.run_with_session(None, job, |job, live| job(live))
    }

    fn answers_later(&self) -> bool {
        !crate::box_work::may_wait()
    }

    fn can_send_story(&mut self, peer: DataPeerId) -> Result<(), String> {
        let peer = self
            .resolve_story_input_peer(peer)
            .ok_or_else(|| format!("Unknown story peer {}", peer.raw()))?;
        let tl_enums::stories::CanSendStoryCount::CanSendStoryCount(answer) =
            self.invoke_stories_rpc(tl_fns::stories::CanSendStory { peer })?;
        if answer.count_remains > 0 {
            Ok(())
        } else {
            // `CanSendStory::Type::CountLimit`.
            Err("RPC error 400: STORIES_TOO_MUCH".to_owned())
        }
    }

    fn take_notes(&mut self) -> Vec<String> {
        let state = stories_state_for(self);
        let notes = state.lock().map(|mut g| std::mem::take(&mut g.notes));
        notes.unwrap_or_default()
    }

    fn self_peer_id(&self) -> DataPeerId {
        self.read_session_stories(|s| s.self_peer_id())
    }

    fn account_premium(&self) -> bool {
        let state = stories_state_for(self);
        if let Ok(guard) = state.lock()
            && let Some(override_val) = guard.account_premium_override
        {
            return override_val;
        }
        self.read_session_stories(|s| {
            s.peer(s.self_peer_id())
                .and_then(|p| p.as_user())
                .is_some_and(tg_data::User::is_premium)
        })
    }

    fn set_account_premium(&mut self, premium: bool) {
        let state = stories_state_for(self);
        if let Ok(mut guard) = state.lock() {
            guard.account_premium_override = Some(premium);
        }
    }

    fn supports_mock_premium_toggle(&self) -> bool {
        false
    }

    fn server_now(&self) -> TimeId {
        TimeId::try_from(self.server_unix_now()).unwrap_or(TimeId::MAX)
    }

    fn is_premium_possible(&self) -> bool {
        self.read_session_stories(Session::premium_possible)
    }

    fn stories_posting(&self) -> StoriesPosting {
        StoriesPosting::from_config(self.config_text("stories_posting").as_deref())
    }

    fn can_post_stories_as(&self, peer_id: DataPeerId) -> bool {
        self.stories_posting() != StoriesPosting::Disabled
            && self.read_session_stories(|s| match s.peer(peer_id) {
                Some(Peer::User(user)) => user.is_self(),
                Some(Peer::Channel(channel)) => channel.can_post_stories(),
                Some(Peer::Chat(_)) | None => false,
            })
    }

    fn peer_profile(&self, peer_id: DataPeerId) -> StoryPeerProfile {
        self.read_session_stories(|s| {
            let mut profile = peer_to_story_profile(s, peer_id);
            if let Some(peer) = s.peer(peer_id)
                && let Some(ch) = peer.as_channel()
            {
                profile.can_view_channel_reactions = ch.am_creator() || ch.can_edit_stories();
            }
            profile
        })
    }

    fn share_targets(&self) -> Vec<ShareTarget> {
        self.read_session_stories(|s| {
            s.main_dialogs()
                .iter()
                .filter_map(|&k| {
                    let DialogKey::History(pid) = k else {
                        return None;
                    };
                    let peer = s.peer(pid)?;
                    let name = peer.name().to_owned();
                    let short_name = name.split_whitespace().next().unwrap_or(&name).to_owned();
                    Some(ShareTarget {
                        peer_id: pid,
                        initials: initials_from_name(&name),
                        name,
                        short_name,
                        avatar_rgb: avatar_rgb_for_color_index(peer.common().color_index % 7),
                        can_send: !peer.as_channel().is_some_and(|c| c.is_broadcast()),
                    })
                })
                .collect()
        })
    }

    fn execute_actions(
        &mut self,
        store: &mut StoriesStore,
        actions: Vec<StoriesAction>,
        now_secs: TimeId,
    ) {
        self.note_clicks(&actions);
        // First apply any story updates pushed asynchronously via tg-session's updates stream.
        let _ = self.drain_story_updates(store, now_secs);

        for action in actions {
            match action {
                StoriesAction::GetAllStories { list, state } => {
                    let hidden = list == StorySourcesList::Hidden;
                    let req = build_get_all_stories(hidden, state.as_deref());
                    self.ask_stories(
                        store,
                        now_secs,
                        None,
                        req,
                        move |live, store, now_secs, answer| match answer {
                            Ok(all) => {
                                if let tl_enums::stories::AllStories::AllStories(ref data) = all {
                                    live.apply_users_chats_and_sync_store(
                                        store,
                                        &data.users,
                                        &data.chats,
                                    );
                                }
                                store.apply_tl_all_stories(list, &all, now_secs);
                                live.index_all_sources_from_store(store, list);
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                warn!(?list, error = %err, "stories.getAllStories failed");
                                store.fail_load_more(list);
                            }
                        },
                    );
                }
                StoriesAction::GetPeerStories { peer_id } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        store.fail_peer_stories(peer_id);
                        continue;
                    };
                    self.ask_stories(store, now_secs, None, build_get_peer_stories(input_peer), move |live, store, now_secs, answer| match answer {
                        Ok(tl_enums::stories::PeerStories::PeerStories(resp)) => {
                            live.apply_users_chats_and_sync_store(
                                store,
                                &resp.users,
                                &resp.chats);
                            store.apply_tl_peer_stories(
                                &resp.stories,
                                ParseSource::DirectRequest,
                                now_secs,
                            );
                            live.index_peer_stories_from_store(store, peer_id);
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            warn!(peer = peer_id.raw(), error = %err, "stories.getPeerStories failed");
                            store.fail_peer_stories(peer_id);
                        }
                    });
                }
                StoriesAction::GetStoriesById { peer_id, ids } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        store.apply_resolved_stories(peer_id, Vec::new(), now_secs);
                        continue;
                    };
                    let req = build_get_stories_by_id(input_peer, ids.clone());
                    self.ask_stories(store, now_secs, None, req, move |live, store, now_secs, answer| match answer {
                        Ok(resp) => {
                            let tl_enums::stories::Stories::Stories(ref inner) = resp;
                            live.apply_users_chats_and_sync_store(
                                store,
                                &inner.users,
                                &inner.chats);
                            let ctx = store.peer_meta(peer_id).ctx;
                            let mut page = stories_page_from_tl(peer_id, ctx, &resp, now_secs);
                            live.keep_new_reactions(store, &mut page.items);
                            store.apply_resolved_stories(peer_id, page.items, now_secs);
                            for sid in ids {
                                live.index_story_from_store(store, FullStoryId::new(peer_id, sid));
                            }
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            warn!(peer = peer_id.raw(), error = %err, "stories.getStoriesByID failed");
                            store.apply_resolved_stories(peer_id, Vec::new(), now_secs);
                        }
                    });
                }
                StoriesAction::ReadStories { peer_id, max_id } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        store.finish_mark_as_read(peer_id);
                        continue;
                    };
                    let request = build_read_stories(input_peer, max_id);
                    self.ask_stories(store, now_secs, None, request, move |_, store, _, answer| {
                        if let Err(err) = answer {
                            debug!(peer = peer_id.raw(), max_id, error = %err, "stories.readStories failed");
                        }
                        store.finish_mark_as_read(peer_id);
                    });
                }
                StoriesAction::IncrementStoryViews { peer_id, ids } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        store.finish_increment_views(peer_id);
                        continue;
                    };
                    let request = build_increment_story_views(input_peer, ids);
                    self.ask_stories(store, now_secs, None, request, move |_, store, _, answer| {
                        if let Err(err) = answer {
                            debug!(peer = peer_id.raw(), error = %err, "stories.incrementStoryViews failed");
                        }
                        store.finish_increment_views(peer_id);
                    });
                }
                StoriesAction::GetAllReadPeerStories => {
                    let request = build_get_all_read_peer_stories();
                    self.ask_stories(
                        store,
                        now_secs,
                        None,
                        request,
                        |live, store, now, answer| {
                            match answer {
                                Ok(updates) => live.apply_tl_updates_to_store(store, &updates, now),
                                Err(err) => {
                                    debug!(error = %err, "stories.getAllReadPeerStories failed");
                                }
                            }
                            store.finish_read_tills();
                        },
                    );
                }
                StoriesAction::GetPeerMaxIds { peer_ids } => {
                    let mut queried_peers = Vec::with_capacity(peer_ids.len());
                    let mut input_peers = Vec::with_capacity(peer_ids.len());
                    for pid in peer_ids {
                        if let Some(ip) = self.resolve_story_input_peer(pid) {
                            queried_peers.push(pid);
                            input_peers.push(ip);
                        }
                    }
                    if input_peers.is_empty() {
                        continue;
                    }
                    self.ask_stories(
                        store,
                        now_secs,
                        None,
                        build_get_peer_max_ids(input_peers),
                        move |live, store, _, answer| match answer {
                            Ok(recent_list) => {
                                let pairs: Vec<(DataPeerId, RecentStoryInfo)> = queried_peers
                                    .into_iter()
                                    .zip(recent_list.iter().map(recent_story_from_tl))
                                    .collect();
                                store.apply_peer_max_ids(&pairs);
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                debug!(error = %err, "stories.getPeerMaxIDs failed");
                            }
                        },
                    );
                }
                StoriesAction::GetStoryViewsList {
                    peer_id,
                    story_id,
                    offset,
                    limit,
                } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    let req =
                        build_get_story_views_list(input_peer, story_id, offset.clone(), limit);
                    self.ask_stories(store, now_secs, None, req, move |live, store, now_secs, answer| match answer {
                        Ok(resp) => {
                            let tl_enums::stories::StoryViewsList::StoryViewsList(ref inner) = resp;
                            live.apply_users_chats_and_sync_store(
                                store,
                                &inner.users,
                                &inner.chats);
                            let parsed = story_views_list_from_tl(&resp, now_secs, |pid| {
                                store.peer_meta(pid).ctx
                            });
                            if let Ok(mut guard) = stories_state_for(live).lock() {
                                for v in &parsed.slice.list {
                                    if v.blocked_my_stories_from {
                                        guard.blocked_viewers.insert(v.peer_id);
                                    } else {
                                        guard.blocked_viewers.remove(&v.peer_id);
                                    }
                                }
                            }
                            for (_, repost_item) in parsed.repost_stories {
                                if let ParsedStoryItem::Full(story) = repost_item {
                                    live.register_story_media(&story);
                                    store.insert_story(*story, now_secs);
                                }
                            }
                            store.apply_views_slice(
                                FullStoryId::new(peer_id, story_id),
                                &offset,
                                parsed.slice,
                            );
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            warn!(peer = peer_id.raw(), story_id, error = %err, "stories.getStoryViewsList failed");
store.fail_views_request();
                        }
                    });
                }
                StoriesAction::GetStoryReactionsList {
                    peer_id,
                    story_id,
                    offset,
                    limit,
                } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    let req = build_get_story_reactions_list(
                        input_peer,
                        story_id,
                        (!offset.is_empty()).then(|| offset.clone()),
                        limit,
                    );
                    self.ask_stories(store, now_secs, None, req, move |live, store, now_secs, answer| match answer {
                        Ok(resp) => {
                            let tl_enums::stories::StoryReactionsList::StoryReactionsList(
                                ref inner,
                            ) = resp;
                            live.apply_users_chats_and_sync_store(
                                store,
                                &inner.users,
                                &inner.chats);
                            let parsed = story_reactions_list_from_tl(&resp, now_secs, |pid| {
                                store.peer_meta(pid).ctx
                            });
                            for (_, repost_item) in parsed.repost_stories {
                                if let ParsedStoryItem::Full(story) = repost_item {
                                    live.register_story_media(&story);
                                    store.insert_story(*story, now_secs);
                                }
                            }
                            store.apply_channel_reactions_slice(
                                FullStoryId::new(peer_id, story_id),
                                &offset,
                                parsed.slice,
                            );
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            warn!(peer = peer_id.raw(), story_id, error = %err, "stories.getStoryReactionsList failed");
store.fail_views_request();
                        }
                    });
                }
                StoriesAction::GetStoriesViews { peer_id, ids } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    self.ask_stories(store, now_secs, None, build_get_stories_views(input_peer, ids.clone()), move |live, store, _, answer| match answer {
                        Ok(tl_enums::stories::StoryViews::StoryViews(resp)) => {
                            live.apply_users_chats_and_sync_store(store, &resp.users, &[]);
                            let is_channel = store.peer_meta(peer_id).ctx.is_channel;
                            for (sid, tl_views) in ids.into_iter().zip(resp.views.iter()) {
                                let full_id = FullStoryId::new(peer_id, sid);
                                let mine = store
                                    .lookup(full_id)
                                    .ok()
                                    .and_then(|s| s.sent_reaction.clone());
                                let counts =
                                    story_views_counts_from_tl(tl_views, mine.as_ref(), is_channel);
                                store.apply_views_counts(full_id, counts);
                            }
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            debug!(peer = peer_id.raw(), error = %err, "stories.getStoriesViews failed");
store.fail_views_request();
                        }
                    });
                }
                StoriesAction::LoadAlbumStories {
                    peer_id,
                    album_id,
                    offset,
                    limit,
                } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        // Match `Stories::albumIdsLoadMore` `.fail` (`data/data_stories.cpp:1882-1891`).
                        store.fail_album_stories(peer_id, album_id);
                        continue;
                    };
                    let end = move |live: &Self,
                                    store: &mut StoriesStore,
                                    now_secs: TimeId,
                                    answer: Result<tl_enums::stories::Stories, String>| match answer {
                        Ok(resp) => {
                            let tl_enums::stories::Stories::Stories(ref inner) = resp;
                            live.apply_users_chats_and_sync_store(
                                store,
                                &inner.users,
                                &inner.chats);
                            store.apply_tl_album_stories(
                                peer_id,
                                album_id,
                                &resp,
                                offset == 0,
                                now_secs,
                            );
                            for sid in store.album_ids(peer_id, album_id).list {
                                live.index_story_from_store(store, FullStoryId::new(peer_id, sid));
                            }
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            warn!(peer = peer_id.raw(), album_id, error = %err, "load album stories failed");
                            // Match `Stories::albumIdsLoadMore` `.fail` (`data/data_stories.cpp:1882-1891`):
                            // clear in-flight state, mark loaded, and emit `AlbumIdsChanged`.
                            store.fail_album_stories(peer_id, album_id);
                            live.bridge_state().notify_ui();
                        }
                    };
                    if album_id == STORIES_ALBUM_ID_SAVED {
                        let request = build_get_pinned_stories(input_peer, offset, limit);
                        self.ask_stories(store, now_secs, None, request, end);
                    } else if album_id == STORIES_ALBUM_ID_ARCHIVE {
                        let request = build_get_stories_archive(input_peer, offset, limit);
                        self.ask_stories(store, now_secs, None, request, end);
                    } else {
                        let request = build_get_album_stories(input_peer, album_id, offset, limit);
                        self.ask_stories(store, now_secs, None, request, end);
                    }
                }
                StoriesAction::GetAlbums { peer_id, hash } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        // Match `Stories::loadAlbums` `.fail` (`data/data_stories.cpp:1958-1962`).
                        store.fail_albums(peer_id);
                        continue;
                    };
                    self.ask_stories(store, now_secs, None, build_get_albums(input_peer, hash), move |live, store, _, answer| match answer {
                        Ok(resp) => {
                            store.apply_tl_albums(peer_id, &resp);
                            live.bridge_state().notify_ui();
                        }
                        Err(err) => {
                            debug!(peer = peer_id.raw(), error = %err, "stories.getAlbums failed");
                            // Match `Stories::loadAlbums` `.fail` (`data/data_stories.cpp:1958-1962`):
                            // clear in-flight state and reset hash to 0 so retries succeed.
                            store.fail_albums(peer_id);
                        }
                    });
                }
                StoriesAction::ActivateStealthMode => {
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(self.self_peer_id()),
                        build_activate_stealth_mode(true, true),
                        move |live, store, now_secs, answer| match answer {
                            Ok(updates) => {
                                live.apply_tl_updates_to_store(store, &updates, now_secs);
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                live.story_note(ChatAction::StealthMode, &err);
                            }
                        },
                    );
                }
                StoriesAction::SendReaction { story_id, reaction } => {
                    let Some(input_peer) = self.resolve_story_input_peer(story_id.peer) else {
                        continue;
                    };
                    // Match `Stories::sendReaction` (`data/data_stories.cpp:1117-1130`):
                    // sends `stories.sendReaction` with `MTP_flags(0)` (`add_to_recent: false`).
                    let req =
                        build_send_reaction(input_peer, story_id.story, reaction.as_ref(), false);
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(story_id.peer),
                        req,
                        move |live, store, now_secs, answer| match answer {
                            Ok(updates) => {
                                live.story_reaction_answered(story_id);
                                live.apply_tl_updates_to_store(store, &updates, now_secs);
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                live.story_reaction_refused(store, story_id, &err);
                            }
                        },
                    );
                }
                StoriesAction::DeleteStories { peer_id, ids } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(peer_id),
                        build_delete_stories(input_peer, ids),
                        move |live, store, _, answer| match answer {
                            Ok(deleted_ids) => {
                                let state = stories_state_for(live);
                                for sid in deleted_ids {
                                    let full_id = FullStoryId::new(peer_id, sid);
                                    if let Ok(mut guard) = state.lock() {
                                        guard.story_media.remove(&full_id);
                                        guard.media_loads.remove(&full_id);
                                    }
                                    store.apply_deleted(peer_id, sid);
                                }
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                live.story_note(ChatAction::DeleteStory, &err);
                            }
                        },
                    );
                }
                StoriesAction::ToggleInProfile {
                    peer_id,
                    ids,
                    in_profile,
                } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(peer_id),
                        build_toggle_pinned(input_peer, ids, in_profile),
                        move |live, store, _, answer| match answer {
                            Ok(updated_ids) => {
                                store.apply_toggle_in_profile_done(
                                    peer_id,
                                    &updated_ids,
                                    in_profile,
                                );
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                live.story_note(ChatAction::StoryInProfile(in_profile), &err);
                            }
                        },
                    );
                }
                StoriesAction::TogglePinnedToTop { peer_id, ids } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(peer_id),
                        build_toggle_pinned_to_top(input_peer, ids.clone()),
                        move |live, store, _, answer| match answer {
                            Ok(true) => {
                                store.set_pinned_to_top(peer_id, ids);
                                live.bridge_state().notify_ui();
                            }
                            Ok(false) => {}
                            Err(err) => {
                                live.story_note(ChatAction::PinStory, &err);
                            }
                        },
                    );
                }
                StoriesAction::TogglePeerStoriesHidden { peer_id, hidden } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(peer_id),
                        build_toggle_peer_stories_hidden(input_peer, hidden),
                        move |live, store, now_secs, answer| match answer {
                            Ok(_) => {
                                live.stories_hide_answered(peer_id, Some(hidden));
                                live.bridge_state().notify_ui();
                            }
                            Err(err) => {
                                live.story_note(ChatAction::HideStories(hidden), &err);
                                // A later click has its own answer.
                                if let Some(server) = live.stories_hide_answered(peer_id, None) {
                                    live.mark_stories_hidden(peer_id, server);
                                    live.show_stories_as_before(store, peer_id, !server, now_secs);
                                }
                            }
                        },
                    );
                }
                StoriesAction::ReorderAlbumStories {
                    peer_id,
                    album_id,
                    order,
                } => {
                    let Some(input_peer) = self.resolve_story_input_peer(peer_id) else {
                        continue;
                    };
                    let request = build_reorder_album(input_peer, album_id, order);
                    self.ask_stories(
                        store,
                        now_secs,
                        Some(peer_id),
                        request,
                        move |live, _, _, answer| {
                            if let Err(err) = answer {
                                live.story_note(ChatAction::StoryOrder, &err);
                            }
                        },
                    );
                }
                StoriesAction::StartPreload { story_id } => {
                    self.index_story_from_store(store, story_id);
                    if let Some(ok) = self.start_story_preload(story_id) {
                        store.finish_preload(story_id, ok);
                    }
                }
                StoriesAction::CancelPreload { .. } => {}
            }
        }
    }

    fn load_story_media(&mut self, story_id: FullStoryId) -> Option<StoryMediaAsset> {
        self.request_story_media(story_id, false)
    }

    fn send_story_reply(
        &mut self,
        story_id: FullStoryId,
        text: &str,
        _now_secs: TimeId,
    ) -> Result<(), String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("Reply text cannot be empty".to_owned());
        }
        let input_peer = self
            .resolve_story_input_peer(story_id.peer)
            .ok_or_else(|| format!("Unknown story peer {}", story_id.peer.raw()))?;
        let sending = (story_id, story_id.peer, trimmed.to_owned());
        let random_id = self.story_message_number(&sending);

        let req = tl_fns::messages::SendMessage {
            no_webpage: false,
            silent: false,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: input_peer.clone(),
            reply_to: Some(tl_enums::InputReplyTo::Story(tl_types::InputReplyToStory {
                peer: input_peer,
                story_id: story_id.story,
            })),
            message: trimmed.to_owned(),
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        };
        let answer = self.invoke_stories_rpc(req);
        self.story_message_sent(sending, random_id, answer)
    }

    fn share_story(
        &mut self,
        story_id: FullStoryId,
        targets: &[DataPeerId],
        comment: &str,
    ) -> Result<(), String> {
        if targets.is_empty() {
            return Err("Select at least one recipient".to_owned());
        }
        let source_peer = self
            .resolve_story_input_peer(story_id.peer)
            .ok_or_else(|| format!("Unknown source story peer {}", story_id.peer.raw()))?;
        let trimmed_comment = comment.trim().to_owned();

        // Everyone is asked: one chat that refuses does not keep the story from the others.
        let mut refused = Vec::new();
        for &target_peer_id in targets {
            let Some(target_peer) = self.resolve_story_input_peer(target_peer_id) else {
                refused.push((target_peer_id, "unknown chat".to_owned()));
                continue;
            };
            let sending = (story_id, target_peer_id, trimmed_comment.clone());
            let random_id = self.story_message_number(&sending);
            let req = tl_fns::messages::SendMedia {
                silent: false,
                background: false,
                clear_draft: false,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                allow_paid_floodskip: false,
                peer: target_peer,
                reply_to: None,
                media: tl_enums::InputMedia::Story(tl_types::InputMediaStory {
                    peer: source_peer.clone(),
                    id: story_id.story,
                }),
                message: trimmed_comment.clone(),
                random_id,
                reply_markup: None,
                entities: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_stars: None,
                suggested_post: None,
            };
            let answer = self.invoke_stories_rpc(req);
            if let Err(err) = self.story_message_sent(sending, random_id, answer) {
                refused.push((target_peer_id, err));
            }
        }
        let Some((peer, err)) = refused.first() else {
            return Ok(());
        };
        if targets.len() == 1 {
            return Err(err.clone());
        }
        let reason = tg_app_core::user_error::box_error("stories", err);
        let name = self.peer_profile(*peer).name;
        let others = match refused.len() - 1 {
            0 => String::new(),
            count => format!(" and {count} more"),
        };
        Err(format!(
            "The story was not shared with {name}{others}: {reason}"
        ))
    }

    fn export_story_link(&self, story_id: FullStoryId) -> Option<String> {
        let input_peer = self.resolve_story_input_peer(story_id.peer)?;
        match self.invoke_stories_rpc(build_export_story_link(input_peer, story_id.story)) {
            Ok(tl_enums::ExportedStoryLink::ExportedStoryLink(exported)) => Some(exported.link),
            Err(err) => {
                debug!(peer = story_id.peer.raw(), story_id = story_id.story, error = %err, "stories.exportStoryLink failed");
                let profile = self.peer_profile(story_id.peer);
                if profile.username.is_empty() {
                    None
                } else {
                    Some(format!(
                        "https://t.me/{}/s/{}",
                        profile.username, story_id.story
                    ))
                }
            }
        }
    }

    fn report_story(&mut self, story_id: FullStoryId, reason: &str) -> Result<(), String> {
        let input_peer = self
            .resolve_story_input_peer(story_id.peer)
            .ok_or_else(|| format!("Unknown story peer {}", story_id.peer.raw()))?;
        let req = build_report_story(
            input_peer.clone(),
            vec![story_id.story],
            Vec::new(),
            reason.to_owned(),
        );
        let mut answer = self.invoke_stories_rpc(req)?;
        let wanted = reason.to_ascii_lowercase();
        let mut is_reason_told = false;
        for _ in 0..MAX_REPORT_STEPS {
            let (option, comment) = match answer {
                tl_enums::ReportResult::Reported => return Ok(()),
                tl_enums::ReportResult::ChooseOption(choice) => {
                    // The first question is about the reason; a narrower one that follows has no
                    // answer in our box, so the first option of the server is taken.
                    let options = choice.options.iter().map(|option| {
                        let tl_enums::MessageReportOption::MessageReportOption(option) = option;
                        option
                    });
                    let mut same = options.clone().filter(|option| {
                        let text = option.text.to_ascii_lowercase();
                        text.contains(&wanted) || wanted.contains(&text)
                    });
                    let chosen = same.next().or_else(|| {
                        let mut others = options.clone();
                        if is_reason_told {
                            others.next()
                        } else {
                            others.find(|option| option.text.eq_ignore_ascii_case("other"))
                        }
                    });
                    let Some(chosen) = chosen else {
                        return Err(format!(
                            "The server does not take \"{reason}\" as a reason. Choose another one."
                        ));
                    };
                    is_reason_told = true;
                    (chosen.option.clone(), String::new())
                }
                tl_enums::ReportResult::AddComment(more) => (more.option, reason.to_owned()),
            };
            answer = self.invoke_stories_rpc(build_report_story(
                input_peer.clone(),
                vec![story_id.story],
                option,
                comment,
            ))?;
        }
        if matches!(answer, tl_enums::ReportResult::Reported) {
            return Ok(());
        }
        Err("The story was not reported.".to_owned())
    }

    fn set_viewer_stories_blocked(&mut self, peer_id: DataPeerId, blocked: bool) {
        let mark = move |live: &Self, blocked: bool| {
            if let Ok(mut guard) = stories_state_for(live).lock() {
                if blocked {
                    guard.blocked_viewers.insert(peer_id);
                } else {
                    guard.blocked_viewers.remove(&peer_id);
                }
                guard.blocklist_edits += 1;
            }
        };
        let Some(id) = self.resolve_story_input_peer(peer_id) else {
            mark(self, blocked);
            return;
        };
        let was_blocked = self.is_viewer_stories_blocked(peer_id);
        mark(self, blocked);
        if let Ok(mut state) = stories_state_for(self).lock() {
            state.viewer_clicks.clicked(peer_id, was_blocked);
        }
        let ask = move |live: &Self| {
            let my_stories_from = true;
            let answer = if blocked {
                live.invoke_stories_rpc(tl_fns::contacts::Block {
                    my_stories_from,
                    id,
                })
            } else {
                live.invoke_stories_rpc(tl_fns::contacts::Unblock {
                    my_stories_from,
                    id,
                })
            };
            let now = answer.is_ok().then_some(blocked);
            let last = stories_state_for(live)
                .lock()
                .ok()
                .and_then(|mut state| state.viewer_clicks.answered(peer_id, now));
            // A later click has its own answer.
            if let Some(server) = last {
                // Also when the server agreed: a list read meanwhile is from before it.
                mark(live, server);
            }
            if let Err(err) = answer {
                live.story_note(ChatAction::HideMyStories(blocked), &err);
            }
        };
        if crate::box_work::may_wait() {
            ask(self);
            return;
        }
        let live = self.clone();
        let work: crate::box_work::Job = Box::new(move |_| ask(&live));
        self.run_box_work(Some(from_data_peer(peer_id)), work);
    }

    fn is_viewer_stories_blocked(&self, peer_id: DataPeerId) -> bool {
        stories_state_for(self)
            .lock()
            .map(|g| g.blocked_viewers.contains(&peer_id))
            .unwrap_or(false)
    }

    fn stories_blocklist(&self) -> Option<Vec<DataPeerId>> {
        let state = stories_state_for(self);
        let mut guard = state.lock().ok()?;
        match guard.blocklist {
            Blocklist::Loaded => {
                let mut list: Vec<DataPeerId> = guard.blocked_viewers.iter().copied().collect();
                list.sort_by_key(|peer| peer.raw());
                return Some(list);
            }
            Blocklist::Loading => return None,
            Blocklist::Failed(at) if at.elapsed() < BLOCKLIST_RETRY => return None,
            Blocklist::Failed(_) | Blocklist::Unknown => guard.blocklist = Blocklist::Loading,
        }
        let edits = guard.blocklist_edits;
        drop(guard);
        let live = self.clone();
        drop(self.runtime().tokio_handle().spawn(async move {
            let list = live.load_stories_blocklist().await;
            if let Ok(mut guard) = stories_state_for(&live).lock() {
                // A list saved meanwhile is newer.
                if matches!(guard.blocklist, Blocklist::Loading) {
                    match list {
                        // Someone was hidden or shown meanwhile: it is asked again.
                        Ok(_) if guard.blocklist_edits != edits => {
                            guard.blocklist = Blocklist::Unknown;
                        }
                        Ok(list) => {
                            guard.blocked_viewers = list;
                            guard.blocklist = Blocklist::Loaded;
                        }
                        Err(err) => {
                            warn!(error = %err, "contacts.getBlocked my_stories_from failed");
                            guard.blocklist = Blocklist::Failed(std::time::Instant::now());
                        }
                    }
                }
            }
            live.bridge_state().notify_ui();
        }));
        None
    }

    fn pending_uploads(&self) -> Vec<StoryUploadStatus> {
        stories_state_for(self)
            .lock()
            .map(|g| g.pending_uploads.iter().map(|u| u.status.clone()).collect())
            .unwrap_or_default()
    }

    fn send_story(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: SendStoryRequest,
        now_secs: TimeId,
    ) -> Result<StoryId, String> {
        LiveSession::send_story(self, store, request, now_secs)
    }

    fn edit_story(
        &mut self,
        store: Option<&mut StoriesStore>,
        request: EditStoryRequest,
        now_secs: TimeId,
    ) -> Result<(), String> {
        LiveSession::edit_story(self, store, request, now_secs)
    }

    fn dismiss_failed_uploads(&mut self, peer_id: DataPeerId) {
        self.dismiss_failed_story_uploads(peer_id);
    }

    fn post_story(
        &mut self,
        upload: u64,
        request: SendStoryRequest,
        now_secs: TimeId,
    ) -> Result<(), String> {
        self.post_new(Try::of(upload), None, request, now_secs)
            .map(drop)
    }

    fn post_edit(
        &mut self,
        upload: u64,
        request: EditStoryRequest,
        now_secs: TimeId,
    ) -> Result<(), String> {
        self.post_changes(Try::of(upload), None, request, now_secs)
    }

    fn retry_upload(&mut self, upload: u64, now_secs: TimeId) -> Result<(), String> {
        self.retry_story_upload(upload, now_secs)
    }

    fn remove_upload(&mut self, upload: u64) {
        self.remove_story_upload(upload);
    }

    fn close_friends(&self) -> Vec<DataPeerId> {
        let mut set: HashSet<DataPeerId> = stories_state_for(self)
            .lock()
            .map(|g| g.close_friends.clone())
            .unwrap_or_default();
        let from_session: Vec<DataPeerId> = self.read_session_stories(|s| {
            known_peer_ids(s)
                .into_iter()
                .filter(|&pid| {
                    s.peer(pid)
                        .and_then(|p| p.as_user())
                        .is_some_and(|u| u.flags.contains(UserFlags::CLOSE_FRIEND))
                })
                .collect()
        });
        set.extend(from_session);
        let mut out: Vec<DataPeerId> = set.into_iter().collect();
        out.sort_by_key(|p| p.raw());
        out
    }

    fn set_close_friends(&mut self, peers: Vec<DataPeerId>) -> Result<(), String> {
        let ids: Vec<i64> = peers
            .iter()
            .filter_map(|pid| pid.to_user().map(|u| u.0 as i64))
            .collect();
        let _ = self.invoke_stories_rpc(tl_fns::contacts::EditCloseFriends { id: ids })?;
        let selected: HashSet<DataPeerId> = peers.iter().copied().collect();
        if let Ok(mut guard) = stories_state_for(self).lock() {
            guard.close_friends = selected.clone();
        }
        self.write_session_stories(|s| {
            for pid in known_peer_ids(s).into_iter().chain(peers.iter().copied()) {
                if let Some(Peer::User(u)) = s.peer_mut(pid) {
                    u.flags
                        .set(UserFlags::CLOSE_FRIEND, selected.contains(&pid));
                }
            }
        });
        self.bridge_state().notify_ui();
        Ok(())
    }

    fn contacts_for_privacy(&self) -> Vec<StoryPeerProfile> {
        self.read_session_stories(|s| {
            let self_id = s.self_peer_id();
            let mut out: Vec<StoryPeerProfile> = known_peer_ids(s)
                .into_iter()
                .filter(|&pid| {
                    pid != self_id
                        && s.peer(pid)
                            .and_then(|p| p.as_user())
                            .is_some_and(|u| !u.is_bot() && !u.flags.contains(UserFlags::DELETED))
                })
                .map(|pid| peer_to_story_profile(s, pid))
                .collect();
            out.sort_by(|a, b| a.name.cmp(&b.name));
            out
        })
    }

    fn save_stories_blocklist(&mut self, peers: &[DataPeerId]) -> Result<bool, String> {
        let saved = crate::contacts_extras::set_blocked_peers(self, peers, true);
        if !matches!(saved, Ok(true)) {
            // Nobody knows which list counts now (`saveBlocklist` reloads it).
            self.forget_stories_blocklist();
        }
        saved
    }

    fn forget_stories_blocklist(&mut self) {
        if let Ok(mut guard) = stories_state_for(self).lock() {
            if !matches!(guard.blocklist, Blocklist::Loading) {
                guard.blocklist = Blocklist::Unknown;
            }
            guard.blocklist_edits += 1;
        }
    }
}

/// Returns the cached count of peers blocked from viewing our stories (`Stories::_blocklist.size()`).
pub(crate) fn blocked_viewers_count(live: &LiveSession) -> usize {
    stories_state_for(live)
        .lock()
        .map(|g| g.blocked_viewers.len())
        .unwrap_or(0)
}

/// Replaces the cached hidden-stories blocklist (`Stories::saveBlocklist`).
pub(crate) fn sync_blocked_viewers(live: &LiveSession, peers: &[DataPeerId]) {
    if let Ok(mut guard) = stories_state_for(live).lock() {
        guard.blocked_viewers = peers.iter().copied().collect();
        guard.blocklist = Blocklist::Loaded;
        guard.blocklist_edits += 1;
    }
}

/// A story must not go out while someone it is hidden from is not known here, for example from a
/// draft of an earlier run: the server would leave them out of the rule and show it to them.
fn knows_all_excluded(session: &Session, privacy: &StoryPrivacyInput) -> Result<(), String> {
    let known = |peer: &DataPeerId| peer.to_user().is_none() || session.peer(*peer).is_some();
    if privacy.disallow_peers.iter().all(known) {
        return Ok(());
    }
    Err("Someone this story is hidden from is not loaded. Check who can see it.".to_owned())
}

/// Converts [`StoryPrivacyInput`] into outgoing TL `InputPrivacyRule`s, matching
/// `StoryPrivacyToInput` (`Telegram/SourceFiles/api/api_stories.cpp:252-317`).
#[must_use]
pub fn story_privacy_to_tl(
    session: &Session,
    privacy: &StoryPrivacyInput,
) -> Vec<tl_enums::InputPrivacyRule> {
    let collect_users = |peers: &[DataPeerId]| -> Vec<tl_enums::InputUser> {
        peers
            .iter()
            .filter_map(|pid| pid.to_user())
            .map(|uid| input_user_for(session, uid))
            .filter(|u| !matches!(u, tl_enums::InputUser::Empty))
            .collect()
    };
    let collect_chats = |peers: &[DataPeerId]| -> Vec<i64> {
        peers
            .iter()
            .filter(|pid| pid.to_user().is_none())
            .map(|pid| pid.bare() as i64)
            .collect()
    };

    let mut rules = Vec::new();
    match privacy.privacy {
        StoryPrivacy::Public => {
            rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueAllowAll);
            let users = collect_users(&privacy.disallow_peers);
            let chats = collect_chats(&privacy.disallow_peers);
            if !users.is_empty() {
                rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueDisallowUsers(
                    tl_types::InputPrivacyValueDisallowUsers { users },
                ));
            }
            if !chats.is_empty() {
                rules.push(
                    tl_enums::InputPrivacyRule::InputPrivacyValueDisallowChatParticipants(
                        tl_types::InputPrivacyValueDisallowChatParticipants { chats },
                    ),
                );
            }
        }
        StoryPrivacy::Contacts => {
            rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueAllowContacts);
            let users = collect_users(&privacy.disallow_peers);
            let chats = collect_chats(&privacy.disallow_peers);
            if !users.is_empty() {
                rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueDisallowUsers(
                    tl_types::InputPrivacyValueDisallowUsers { users },
                ));
            }
            if !chats.is_empty() {
                rules.push(
                    tl_enums::InputPrivacyRule::InputPrivacyValueDisallowChatParticipants(
                        tl_types::InputPrivacyValueDisallowChatParticipants { chats },
                    ),
                );
            }
        }
        StoryPrivacy::CloseFriends => {
            rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueAllowCloseFriends);
        }
        StoryPrivacy::SelectedContacts | StoryPrivacy::Other => {
            let mut users = collect_users(&privacy.allow_peers);
            let chats = collect_chats(&privacy.allow_peers);
            if users.is_empty() && chats.is_empty() {
                users.push(input_user_for(session, session.self_user_id()));
            }
            if !users.is_empty() {
                rules.push(tl_enums::InputPrivacyRule::InputPrivacyValueAllowUsers(
                    tl_types::InputPrivacyValueAllowUsers { users },
                ));
            }
            if !chats.is_empty() {
                rules.push(
                    tl_enums::InputPrivacyRule::InputPrivacyValueAllowChatParticipants(
                        tl_types::InputPrivacyValueAllowChatParticipants { chats },
                    ),
                );
            }
        }
    }
    rules
}

/// Serializes interactive media areas from [`SendStoryRequest`] into TL `MediaArea` items,
/// matching `MediaAreasToMTP` (`Telegram/SourceFiles/api/api_stories.cpp:189-231`).
#[must_use]
pub fn story_media_areas_to_tl(
    session: &Session,
    request: &SendStoryRequest,
) -> Vec<tl_enums::MediaArea> {
    story_media_areas_slices_to_tl(
        session,
        &request.suggested_reactions,
        &request.url_areas,
        &request.locations,
        &request.weather_areas,
        &request.channel_posts,
    )
}

/// Serializes interactive media areas from [`StoryMediaAreasInput`] into TL `MediaArea` items.
#[must_use]
pub fn story_media_areas_input_to_tl(
    session: &Session,
    areas: &StoryMediaAreasInput,
) -> Vec<tl_enums::MediaArea> {
    story_media_areas_slices_to_tl(
        session,
        &areas.suggested_reactions,
        &areas.url_areas,
        &areas.locations,
        &areas.weather_areas,
        &areas.channel_posts,
    )
}

fn story_media_areas_slices_to_tl(
    session: &Session,
    suggested_reactions: &[tg_stories::SuggestedReaction],
    url_areas: &[tg_stories::UrlArea],
    locations: &[tg_stories::StoryLocation],
    weather_areas: &[tg_stories::WeatherArea],
    channel_posts: &[tg_stories::ChannelPost],
) -> Vec<tl_enums::MediaArea> {
    let mut out = Vec::with_capacity(
        suggested_reactions.len()
            + url_areas.len()
            + locations.len()
            + weather_areas.len()
            + channel_posts.len(),
    );
    for reaction in suggested_reactions {
        out.push(tl_enums::MediaArea::SuggestedReaction(
            tl_types::MediaAreaSuggestedReaction {
                dark: reaction.dark,
                flipped: reaction.flipped,
                coordinates: story_area_to_tl(reaction.area),
                reaction: reaction_to_tl(Some(&reaction.reaction)),
            },
        ));
    }
    for url in url_areas {
        out.push(tl_enums::MediaArea::Url(tl_types::MediaAreaUrl {
            coordinates: story_area_to_tl(url.area),
            url: url.url.clone(),
        }));
    }
    for loc in locations {
        let geo = tl_enums::GeoPoint::GeoPoint(tl_types::GeoPoint {
            long: loc.point.lon,
            lat: loc.point.lat,
            access_hash: 0,
            accuracy_radius: loc.point.accuracy_radius,
        });
        if !loc.venue_id.is_empty() {
            out.push(tl_enums::MediaArea::Venue(tl_types::MediaAreaVenue {
                coordinates: story_area_to_tl(loc.area),
                geo,
                title: loc.title.clone(),
                address: loc.address.clone(),
                provider: loc.provider.clone(),
                venue_id: loc.venue_id.clone(),
                venue_type: loc.venue_type.clone(),
            }));
        } else {
            let address = (!loc.country_iso2.is_empty() || !loc.city.is_empty()).then(|| {
                tl_enums::GeoPointAddress::GeoPointAddress(tl_types::GeoPointAddress {
                    country_iso2: loc.country_iso2.clone(),
                    state: (!loc.state.is_empty()).then(|| loc.state.clone()),
                    city: (!loc.city.is_empty()).then(|| loc.city.clone()),
                    street: (!loc.street.is_empty()).then(|| loc.street.clone()),
                })
            });
            out.push(tl_enums::MediaArea::GeoPoint(tl_types::MediaAreaGeoPoint {
                coordinates: story_area_to_tl(loc.area),
                geo,
                address,
            }));
        }
    }
    for weather in weather_areas {
        out.push(tl_enums::MediaArea::Weather(tl_types::MediaAreaWeather {
            coordinates: story_area_to_tl(weather.area),
            emoji: weather.emoji.clone(),
            temperature_c: f64::from(weather.millicelsius) / 1000.0,
            color: weather.color as i32,
        }));
    }
    for post in channel_posts {
        if let Some(peer) = session.peer(post.item_id.peer)
            && let Some(ch) = peer.as_channel()
        {
            out.push(tl_enums::MediaArea::InputMediaAreaChannelPost(
                tl_types::InputMediaAreaChannelPost {
                    coordinates: story_area_to_tl(post.area),
                    channel: tl_enums::InputChannel::InputChannel(tl_types::InputChannel {
                        channel_id: ch.channel_id().0 as i64,
                        access_hash: ch.access_hash as i64,
                    }),
                    msg_id: post.item_id.msg.0 as i32,
                },
            ));
        }
    }
    out
}

/// Extracts the created `StoryId` from a `stories.sendStory` `Updates` response
/// (`StoryIdFromUpdates` in `api_stories.cpp:89-115`).
fn story_id_from_updates(updates: &tl_enums::Updates) -> StoryId {
    let (_, _, story_updates) = extract_story_updates_from_tl(updates);
    let mut found: StoryId = 0;
    for upd in story_updates {
        if let tl_enums::Update::Story(u) = upd {
            match u.story {
                tl_enums::StoryItem::StoryItem(s) => found = s.id,
                tl_enums::StoryItem::Skipped(s) => found = s.id,
                tl_enums::StoryItem::Deleted(_) => {}
            }
        }
    }
    found
}

fn lock_stories_state(
    state: &Mutex<LiveStoriesState>,
) -> std::sync::MutexGuard<'_, LiveStoriesState> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl LiveSession {
    /// The media of `story_id` when it is ready, otherwise `None` while it loads in the
    /// background. Never waits for the network: the story viewer calls it on every frame
    /// (TGB-3101). A photo is downloaded whole; a video becomes ready as a streaming loader
    /// once its first [`STORY_VIDEO_HEADER_BYTES`] are downloaded, and the player streams the
    /// rest. `preload` also downloads the video's preload prefix before a preload counts as
    /// done.
    fn request_story_media(&self, story_id: FullStoryId, preload: bool) -> Option<StoryMediaAsset> {
        let state = stories_state_for(self);
        let (job, number) = {
            let mut guard = lock_stories_state(&state);
            match guard.media_loads.get(&story_id) {
                Some(StoryMediaLoad::Ready(asset)) => return Some(asset.clone()),
                Some(StoryMediaLoad::Loading(_)) => return None,
                Some(StoryMediaLoad::Failed(at)) if at.elapsed() < STORY_MEDIA_RETRY_AFTER => {
                    return None;
                }
                _ => {}
            }
            let job = match guard.story_media.get(&story_id)? {
                StoryMedia::Photo(photo) => StoryMediaJob::Photo(photo_to_location(photo)),
                StoryMedia::Video { document, .. } => StoryMediaJob::Video(Box::new(
                    self.story_range_loader(document_to_location(document)),
                )),
                StoryMedia::VideoStream(_) | StoryMedia::Unsupported => return None,
            };
            let number = guard.next_media_load;
            guard.next_media_load += 1;
            guard
                .media_loads
                .insert(story_id, StoryMediaLoad::Loading(number));
            (job, number)
        };
        self.spawn_story_media_load(story_id, job, number, preload, state);
        None
    }

    /// Polls [`StoriesBackend::load_story_media`] until the media of `story_id` is ready or
    /// `limit` passed. For tests only: the UI never waits for story media.
    #[doc(hidden)]
    pub fn wait_story_media(
        &self,
        story_id: FullStoryId,
        limit: Duration,
    ) -> Option<StoryMediaAsset> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(asset) = self.request_story_media(story_id, false) {
                return Some(asset);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Starts a preload of `story_id` (tdesktop's `Data::Stories::startPreloading`).
    /// `Some(ok)` when the preload is decided now, `None` when it finishes later through
    /// [`Self::drain_story_updates`].
    fn start_story_preload(&self, story_id: FullStoryId) -> Option<bool> {
        let state = stories_state_for(self);
        {
            let mut guard = lock_stories_state(&state);
            if !matches!(
                guard.story_media.get(&story_id),
                Some(StoryMedia::Photo(_) | StoryMedia::Video { .. })
            ) {
                return Some(false);
            }
            if matches!(
                guard.media_loads.get(&story_id),
                Some(StoryMediaLoad::Ready(_))
            ) {
                return Some(true);
            }
            guard.preloads_waiting.insert(story_id);
        }
        // Starts the load unless one is running or failed moments ago.
        if self.request_story_media(story_id, true).is_some() {
            lock_stories_state(&state)
                .preloads_waiting
                .remove(&story_id);
            return Some(true);
        }
        let mut guard = lock_stories_state(&state);
        // A load that failed moments ago is not started again: the preload fails now, unless
        // the load task has already finished it.
        if matches!(
            guard.media_loads.get(&story_id),
            Some(StoryMediaLoad::Failed(_))
        ) && guard.preloads_waiting.remove(&story_id)
        {
            return Some(false);
        }
        None
    }

    /// Loads `job` on the blocking pool, stores the result and wakes the UI.
    fn spawn_story_media_load(
        &self,
        story_id: FullStoryId,
        job: StoryMediaJob,
        number: u64,
        preload: bool,
        state: Arc<Mutex<LiveStoriesState>>,
    ) {
        let rpc = self.runtime().rpc().clone();
        let handle = self.runtime().tokio_handle().clone();
        let bridge = Arc::clone(self.bridge_state());
        drop(self.runtime().tokio_handle().spawn_blocking(move || {
            let (asset, video) = match job {
                StoryMediaJob::Photo(resolved) => {
                    let bytes = download_file_bytes(
                        &rpc,
                        &handle,
                        resolved.dc_id,
                        resolved.location,
                        (resolved.size > 0).then_some(resolved.size),
                    );
                    (bytes.ok().map(StoryMediaAsset::PhotoBytes), None)
                }
                StoryMediaJob::Video(loader) => {
                    let loader = Arc::new(*loader);
                    let asset =
                        prefetch_story_video(&loader, STORY_VIDEO_HEADER_BYTES).then(|| {
                            let shared: Arc<dyn RangeLoader> = loader.clone();
                            StoryMediaAsset::VideoStream(StoryVideoStream::new(shared))
                        });
                    (asset, Some(loader))
                }
            };
            let ok = asset.is_some();
            let wants_prefix = {
                let mut guard = lock_stories_state(&state);
                let entry = match asset {
                    Some(asset) => StoryMediaLoad::Ready(asset),
                    None => StoryMediaLoad::Failed(Instant::now()),
                };
                // The story was edited meanwhile: this is the picture it had before.
                let counts = matches!(
                    guard.media_loads.get(&story_id),
                    Some(StoryMediaLoad::Loading(now)) if *now == number
                );
                if counts {
                    guard.media_loads.insert(story_id, entry);
                }
                preload || guard.preloads_waiting.contains(&story_id)
            };
            bridge.request_repaint();
            if ok
                && wants_prefix
                && let Some(loader) = &video
            {
                let _ = prefetch_story_video(loader, STORY_VIDEO_PRELOAD_PREFIX);
            }
            let mut guard = lock_stories_state(&state);
            if guard.preloads_waiting.remove(&story_id) {
                guard.finished_preloads.push((story_id, ok));
                drop(guard);
                bridge.request_repaint();
            }
        }));
    }
}

/// Downloads the first `bytes` of a video story (all of it when smaller) through `loader`,
/// so later reads of that range are local. `false` when the download failed.
fn prefetch_story_video(
    loader: &TelegramRangeLoader<tg_app_core::core_types::erased_rpc::ErasedRpcClient>,
    bytes: u64,
) -> bool {
    let size = loader.size();
    if size == 0 {
        return true;
    }
    let len = usize::try_from(size.min(bytes)).unwrap_or(usize::MAX);
    loader.load_range(0, len).is_ok()
}
