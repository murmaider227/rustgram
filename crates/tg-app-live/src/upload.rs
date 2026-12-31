//! Live media uploader, album sending, Terms of Service RPCs, clipboard image copy,
//! and media overlay forwarding for [`LiveSession`].
//!
//! Port origin:
//! - `Telegram/SourceFiles/storage/file_upload.cpp`
//! - `Telegram/SourceFiles/storage/localimageloader.cpp`
//! - `Telegram/SourceFiles/storage/storage_media_prepare.cpp`
//! - `Telegram/SourceFiles/api/api_sending.cpp`
//! - `Telegram/SourceFiles/api/api_media.cpp`
//! - `Telegram/SourceFiles/apiwrap.cpp` (`sendFiles`, `sendMedia`, `sendAlbum`, `requestTermsUpdate`, `acceptTerms`)
//! - `Telegram/SourceFiles/main/main_app_config.cpp`
//! - `Telegram/SourceFiles/boxes/terms_box.cpp`

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use tg_api::RpcClient;
use tg_api::SendMessageOutcome;
use tg_api::convert::{apply_tl_users_and_chats, input_peer_for};
use tg_api::rpc::InvocationError;
use tg_crypto::hash::Md5Hasher;
use tg_data::{
    FullMsgId as DataFullMsgId, MessageFlags, MsgId as DataMsgId, PeerId as DataPeerId, Session,
};
use tg_media::transfer::download::CancelToken;
use tg_media::transfer::upload::{
    BIG_FILE_THRESHOLD, MAX_UPLOAD_PER_SESSION, MAX_UPLOAD_SESSIONS, UploadConfig, UploadPlan,
    UploadProgress, UploadSessionBalancer, generate_random_file_id,
};
use tg_text::TextWithEntities;
use tg_tl::{RemoteCall, enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::task::JoinSet;
use tracing::{debug, warn};

use crate::background_sends::{MediaSend, MediaSource, section_place};
use crate::bridge::LiveBridgeState;
use crate::convert::{
    from_data_msg, from_data_peer, message_to_history_message, now_unix_i32, to_data_msg,
    to_data_peer, ui_text_to_data_text, ui_text_to_tl_entities,
};
use crate::history_sections::make_reply_to_message;
use crate::media::{block_on_runtime, with_rpc_timeout};
use crate::optimistic_send::SendResolution;
use crate::optimistic_send::local_reply;
use crate::preview_text::peer_real_name;
use crate::session::LiveSession;
use tg_app_core::core_types::misc::transform_dynamic_image;
use tg_app_core::history::backend::{
    DocumentAttachment, HistoryBackend, HistoryMedia, HistoryMessage, MediaUploadStatus,
    OutgoingVideo, PhotoAttachment, SendMessageExtended, VideoAttachment,
};
use tg_app_core::history::file_sending::OutgoingContent;
use tg_app_core::history::pending_sends::{SendAction, SubmitKind};
use tg_app_core::history::sections_model::{
    ContactAttachment, ForwardOptions, LocationAttachment, ReplyQuote, ThreadKey,
};
use tg_app_core::info::backend::TermsOfServiceData;
use tg_app_core::media::backend::{MediaBackend, MediaRef};
use tg_app_core::stand_in::types::{MsgId, PeerId};

/// Minimum Terms of Service re-check interval (`kTermsUpdateTimeoutMin` = 10s in `apiwrap.cpp`).
const TERMS_UPDATE_TIMEOUT_MIN_SECS: i32 = 10;

/// Maximum Terms of Service re-check interval (`kTermsUpdateTimeoutMax` = 86400s in `apiwrap.cpp`).
const TERMS_UPDATE_TIMEOUT_MAX_SECS: i32 = 86_400;

/// Default timeout for a single upload part RPC (`upload.saveFilePart` / `upload.saveBigFilePart`).
const UPLOAD_PART_RPC_TIMEOUT: Duration = Duration::from_secs(30);

/// Default timeout for send / album / ToS / forward RPCs.
const UPLOAD_SEND_RPC_TIMEOUT: Duration = Duration::from_secs(20);

/// Configuration for [`upload_file_bytes_async`] and [`LiveSession`] media uploads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveUploadConfig {
    /// Byte threshold above which `upload.saveBigFilePart` / `inputFileBig` is used
    /// (default: [`BIG_FILE_THRESHOLD`] = 10 MiB).
    pub big_file_threshold: u64,
    /// Whether the signed-in account has Telegram Premium (allows up to 4000 MiB / 8000 parts).
    pub is_premium: bool,
    /// Forces 32 KiB slices (`PHOTO_UPLOAD_PART_SIZE`) and `.jpg` suffix for compressed photos.
    pub is_photo: bool,
    /// Maximum concurrent upload sessions (`1..=8`, default `4`).
    pub max_sessions: usize,
    /// Maximum retries per part or send RPC on `FLOOD_WAIT`, `FILE_PART_X_MISSING`, or transient errors.
    pub max_retries: usize,
    /// Upper bound on sleep duration for a single `FLOOD_WAIT_X` retry.
    pub max_flood_wait: Duration,
    /// Optional deterministic `file_id` override (primarily for tests).
    pub explicit_file_id: Option<i64>,
}

impl Default for LiveUploadConfig {
    fn default() -> Self {
        Self {
            big_file_threshold: BIG_FILE_THRESHOLD,
            is_premium: false,
            is_photo: false,
            max_sessions: 4,
            max_retries: 5,
            max_flood_wait: Duration::from_secs(60),
            explicit_file_id: None,
        }
    }
}

impl LiveUploadConfig {
    fn to_media_config(self) -> UploadConfig {
        UploadConfig {
            big_file_threshold: self.big_file_threshold,
            is_premium: self.is_premium,
            is_photo: self.is_photo,
            max_sessions: self.max_sessions.clamp(1, MAX_UPLOAD_SESSIONS),
        }
    }
}

/// Errors returned by the live file uploader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    /// Invalid file size or upload planning parameter.
    InvalidFile(String),
    /// Upload was cancelled via [`CancelToken`].
    Cancelled,
    /// MTProto RPC failure (including exhausted retries).
    Rpc(String),
    /// Request timed out.
    Timeout(String),
}

impl std::fmt::Display for UploadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidFile(msg) => write!(f, "invalid upload file: {msg}"),
            Self::Cancelled => write!(f, "upload cancelled"),
            Self::Rpc(msg) => write!(f, "upload RPC error: {msg}"),
            Self::Timeout(msg) => write!(f, "upload timed out: {msg}"),
        }
    }
}

impl std::error::Error for UploadError {}

/// Completed upload descriptor ready to embed into `InputMedia`.
#[derive(Debug, Clone)]
pub struct UploadedFileResult {
    /// Resulting TL `InputFile` (`inputFile` with MD5 for small files, `inputFileBig` for big files).
    pub input_file: tl_enums::InputFile,
    /// Upload plan (retained so `FILE_PART_X_MISSING` on send RPCs can re-upload the exact part).
    pub plan: UploadPlan,
    /// The file, for the parts the server asks for again (`FILE_PART_X_MISSING`).
    pub source: FileSource,
}

/// Outgoing media payload for [`LiveSession::send_uploaded_media`] and [`LiveSession::send_album`].
#[derive(Debug, Clone)]
pub enum OutgoingMedia {
    /// Compressed photo (`inputMediaUploadedPhoto`).
    Photo {
        /// Encoded JPEG/PNG/WebP image.
        bytes: FileSource,
        /// File name (`.jpg` is appended if missing, matching `file_upload.cpp:1130`).
        file_name: String,
        /// Whether to mark the photo with a spoiler veil.
        spoiler: bool,
        /// Optional self-destruct TTL in seconds.
        ttl_seconds: Option<i32>,
    },
    /// Generic document sent as file (`inputMediaUploadedDocument`).
    Document {
        /// The document.
        bytes: FileSource,
        /// Display file name.
        file_name: String,
        /// MIME type (e.g. `"application/pdf"`).
        mime_type: String,
        /// Optional JPEG/WebP thumbnail bytes uploaded as a secondary small file.
        thumb_bytes: Option<Vec<u8>>,
        /// Sets `force_file` flag (`send as file`).
        force_file: bool,
        /// Whether to mark the document with a spoiler veil.
        spoiler: bool,
    },
    /// Video attachment (`inputMediaUploadedDocument` + `documentAttributeVideo`).
    Video {
        /// Encoded video (e.g. MP4).
        bytes: FileSource,
        /// File name.
        file_name: String,
        /// MIME type (defaults to `"video/mp4"` if empty).
        mime_type: String,
        /// Video width in pixels.
        width: i32,
        /// Video height in pixels.
        height: i32,
        /// Duration in seconds.
        duration_secs: f64,
        /// Whether `supports_streaming` is set.
        supports_streaming: bool,
        /// Whether the video has no audio track (`nosound_video` + `documentAttributeVideo.nosound`).
        nosound: bool,
        /// Whether this is a circular round video note (`round_message`).
        round_message: bool,
        /// Optional JPEG thumbnail bytes.
        thumb_bytes: Option<Vec<u8>>,
        /// Optional custom video cover JPEG/PNG bytes uploaded via `messages.uploadMedia` and
        /// attached to `InputMediaUploadedDocument::video_cover` (`history_view_video_cover_uploader.cpp`).
        video_cover_bytes: Option<Vec<u8>>,
        /// Whether to mark the video with a spoiler veil.
        spoiler: bool,
        /// Optional self-destruct TTL in seconds.
        ttl_seconds: Option<i32>,
    },
    /// A photo or a song that is read in the background before the upload.
    LocalFile(Box<LocalFile>),
    /// A video file on the disk with its edits; read, and converted if needed, before the upload.
    LocalVideo(Box<LocalVideo>),
    /// Voice note attachment (`documentAttributeAudio` with `voice: true` and 5-bit waveform).
    Voice {
        /// Encoded OGG/Opus audio bytes.
        bytes: Vec<u8>,
        /// File name (defaults to `"voice.ogg"` if empty).
        file_name: String,
        /// Duration in seconds.
        duration_secs: i32,
        /// Telegram 5-bit packed waveform bytes.
        waveform_5bit: Vec<u8>,
    },
    /// Music / audio file (`documentAttributeAudio` with `voice: false`, title, and performer).
    Audio {
        /// Encoded audio.
        bytes: FileSource,
        /// File name.
        file_name: String,
        /// MIME type (defaults to `"audio/mpeg"` if empty).
        mime_type: String,
        /// Duration in seconds.
        duration_secs: i32,
        /// Optional track title.
        title: Option<String>,
        /// Optional performer/artist.
        performer: Option<String>,
        /// Optional album art JPEG thumbnail bytes.
        thumb_bytes: Option<Vec<u8>>,
    },
    /// Sticker attachment (`documentAttributeSticker` + `documentAttributeImageSize`).
    Sticker {
        /// Encoded sticker bytes (WebP, TGS Lottie, or WebM).
        bytes: Vec<u8>,
        /// File name.
        file_name: String,
        /// MIME type (defaults to `"image/webp"` if empty).
        mime_type: String,
        /// Sticker width in pixels.
        width: i32,
        /// Sticker height in pixels.
        height: i32,
        /// Associated emoji (`alt`).
        alt_emoji: String,
    },
    /// Animated GIF / silent looping video (`documentAttributeAnimated` + `nosound_video`).
    Gif {
        /// Encoded GIF or MP4 animation.
        bytes: FileSource,
        /// File name.
        file_name: String,
        /// MIME type (defaults to `"video/mp4"` if empty).
        mime_type: String,
        /// Animation width in pixels.
        width: i32,
        /// Animation height in pixels.
        height: i32,
        /// Optional duration in seconds (for MP4 GIFv).
        duration_secs: Option<f64>,
        /// Optional JPEG thumbnail bytes.
        thumb_bytes: Option<Vec<u8>>,
        /// Whether to mark the GIF with a spoiler veil.
        spoiler: bool,
        /// Optional self-destruct TTL in seconds.
        ttl_seconds: Option<i32>,
    },
    /// Static/live geo-point or venue (`inputMediaGeoPoint` / `inputMediaVenue` / `inputMediaGeoLive`).
    Location(LocationAttachment),
    /// Shared contact card (`inputMediaContact`).
    Contact(ContactAttachment),
}

impl OutgoingMedia {
    fn display_name(&self) -> String {
        match self {
            Self::Photo { file_name, .. }
            | Self::Document { file_name, .. }
            | Self::Video { file_name, .. }
            | Self::Voice { file_name, .. }
            | Self::Audio { file_name, .. }
            | Self::Sticker { file_name, .. }
            | Self::Gif { file_name, .. } => file_name.clone(),
            Self::LocalFile(local) => local.file_name.clone(),
            Self::LocalVideo(local) => local.file_name(),
            Self::Location(_) => "location".to_owned(),
            Self::Contact(c) => c.full_name(),
        }
    }

    fn total_upload_bytes(&self) -> u64 {
        let extra = |bytes: &Option<Vec<u8>>| bytes.as_ref().map_or(0, |b| b.len() as u64);
        match self {
            Self::Photo { bytes, .. } => bytes.size(),
            Self::Voice { bytes, .. } | Self::Sticker { bytes, .. } => bytes.len() as u64,
            Self::Video {
                bytes,
                thumb_bytes,
                video_cover_bytes,
                ..
            } => bytes.size() + extra(thumb_bytes) + extra(video_cover_bytes),
            Self::Document {
                bytes, thumb_bytes, ..
            }
            | Self::Gif {
                bytes, thumb_bytes, ..
            } => bytes.size() + extra(thumb_bytes),
            Self::Audio {
                bytes, thumb_bytes, ..
            } => bytes.size() + extra(thumb_bytes),
            Self::LocalFile(local) => local.source.size(),
            Self::LocalVideo(local) => local.size,
            Self::Location(_) | Self::Contact(_) => 0,
        }
    }

    fn is_spoiler(&self) -> bool {
        match self {
            Self::Photo { spoiler, .. }
            | Self::Document { spoiler, .. }
            | Self::Video { spoiler, .. }
            | Self::Gif { spoiler, .. } => *spoiler,
            Self::LocalFile(local) => {
                matches!(local.kind, LocalFileKind::Photo { spoiler: true, .. })
            }
            Self::LocalVideo(local) => local.spoiler,
            _ => false,
        }
    }
}

/// Shared options for sending a single media message or grouped album.
#[derive(Debug, Clone, Default)]
pub struct SendMediaOptions {
    /// Formatted caption text and UTF-16 entities.
    pub caption: TextWithEntities,
    /// Optional replied-to message id.
    pub reply_to: Option<MsgId>,
    /// Optional quoted passage within `reply_to`.
    pub reply_quote: Option<ReplyQuote>,
    /// Send silently without notification sound.
    pub silent: bool,
    /// Optional scheduled send Unix timestamp.
    pub schedule_date: Option<i32>,
    /// Optional peer id to send as (channel/alias).
    pub send_as: Option<PeerId>,
    /// Optional message effect id.
    pub effect_id: Option<u64>,
    /// Place caption above media (`invert_media`).
    pub invert_media: bool,
    /// Clear cloud draft on send.
    pub clear_draft: bool,
    /// Topic, comments or direct messages it goes to; `None` for the chat itself.
    pub thread: Option<ThreadKey>,
    /// Offer of a suggested post.
    pub suggest: Option<tg_app_core::core_types::dto::monoforum::SuggestOptions>,
}

impl SendMediaOptions {
    /// What `action` says about a message that is not typed text.
    pub(crate) fn of(action: &SendAction) -> Self {
        Self {
            reply_to: action.reply_to,
            reply_quote: action.reply_quote.clone(),
            silent: action.silent,
            schedule_date: action.schedule_date,
            send_as: action.send_as,
            thread: action.thread_key(),
            suggest: action.suggest.clone(),
            ..Self::default()
        }
    }
}

/// One element of a multi-media album sent via `messages.uploadMedia` + `messages.sendMultiMedia`.
#[derive(Debug, Clone)]
pub struct AlbumUploadItem {
    /// Media payload to upload and attach.
    pub media: OutgoingMedia,
    /// Optional per-item caption; when `None` for all items, `SendMediaOptions::caption`
    /// is placed on the first item (matching tdesktop's `SendingAlbum`).
    pub caption: Option<TextWithEntities>,
}

mod album_queue;
mod local_file;
mod local_video;
mod source;

pub use local_file::{LocalFile, LocalFileKind};
use local_video::LocalMedia;
pub use local_video::LocalVideo;
pub use source::FileSource;

// ============================================================================
// Per-session state registry (keeps LiveSession struct untouched for clean merges)
// ============================================================================

struct TrackedMediaUpload {
    status: MediaUploadStatus,
    cancel: CancelToken,
    /// The album it goes with.
    album: Option<Arc<album_queue::SendingAlbum>>,
}

/// A registered media upload with its not yet started request
/// (`LiveSession::prepare_media_send`).
struct PreparedMediaSend {
    state: Arc<Mutex<UploadLiveState>>,
    upload_id: u64,
    random_id: i64,
    cancel: CancelToken,
    request: std::pin::Pin<Box<dyn std::future::Future<Output = Result<SentMedia, String>> + Send>>,
}

/// The server took a media message.
struct SentMedia {
    updates: tl_enums::Updates,
    /// TGB-2998: the uploaded document, to seed the media cache under the one the server returns.
    seed: Option<FileSource>,
}

/// Progress of [`upload_outgoing_media_async`].
enum UploadStep {
    /// The size is known now: the converted video, not its source, is uploaded.
    Total(u64),
    /// So many more bytes are uploaded.
    Sent(u64),
}

/// Shows `step` in the uploads bar.
fn show_upload_step(
    state: &Mutex<UploadLiveState>,
    upload_id: u64,
    step: &UploadStep,
    bridge: &LiveBridgeState,
) {
    if let Ok(mut guard) = state.lock()
        && let Some(entry) = guard.active_uploads.get_mut(&upload_id)
    {
        let status = &mut entry.status;
        match *step {
            UploadStep::Total(total) => status.total_bytes = total,
            UploadStep::Sent(delta) => {
                status.uploaded_bytes = status
                    .uploaded_bytes
                    .saturating_add(delta)
                    .min(status.total_bytes);
            }
        }
    }
    bridge.notify_ui();
}

/// The message `msg_id` shows the progress of `upload_id`.
fn show_upload_in(state: &Mutex<UploadLiveState>, upload_id: u64, msg_id: DataMsgId) {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(entry) = guard.active_uploads.get_mut(&upload_id) {
        entry.status.msg_id = Some(crate::convert::from_data_msg(msg_id));
    }
}

/// Ends the tracking of `upload_id`: a success drops it from the uploads bar, a failure stays
/// there marked failed (or cancelled).
fn finish_tracked_upload(state: &Mutex<UploadLiveState>, upload_id: u64, error: Option<&str>) {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if error.is_none() {
        guard.active_uploads.remove(&upload_id);
    } else if let Some(entry) = guard.active_uploads.get_mut(&upload_id) {
        if entry.cancel.is_cancelled() {
            entry.status.cancelled = true;
        } else {
            entry.status.failed = true;
        }
    }
}

struct CachedTermsOfService {
    data: TermsOfServiceData,
    next_check_unix: i32,
}

/// Optional test hook overriding OS clipboard image writes during unit tests.
type ClipboardTestSink = Arc<dyn Fn(u32, u32, &[u8]) -> anyhow::Result<()> + Send + Sync>;

struct UploadLiveState {
    active_uploads: HashMap<u64, TrackedMediaUpload>,
    next_upload_id: u64,
    next_random_id: u64,
    tos_cache: Option<CachedTermsOfService>,
    media_forward_target: Option<PeerId>,
    staged_media_bytes: HashMap<String, Vec<u8>>,
    upload_config: LiveUploadConfig,
    clipboard_sink_override: Option<ClipboardTestSink>,
}

impl Default for UploadLiveState {
    fn default() -> Self {
        Self {
            active_uploads: HashMap::new(),
            next_upload_id: 1,
            next_random_id: 1,
            tos_cache: None,
            media_forward_target: None,
            staged_media_bytes: HashMap::new(),
            upload_config: LiveUploadConfig::default(),
            clipboard_sink_override: None,
        }
    }
}

impl UploadLiveState {
    fn next_random_id(&mut self) -> i64 {
        let now = now_unix_i32() as u64;
        self.next_random_id = self.next_random_id.wrapping_add(1);
        ((now << 24) ^ self.next_random_id ^ 0x0001_0AD5_CAFE_BABE) as i64
    }
}

struct UploadStateEntry {
    owner: Weak<LiveBridgeState>,
    state: Arc<Mutex<UploadLiveState>>,
}

fn upload_state_registry() -> &'static Mutex<HashMap<usize, UploadStateEntry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<usize, UploadStateEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn upload_state_for(live: &LiveSession) -> Arc<Mutex<UploadLiveState>> {
    let key = Arc::as_ptr(live.bridge_state()) as usize;
    let mut map = upload_state_registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, entry| entry.owner.strong_count() > 0);
    if let Some(entry) = map.get(&key) {
        Arc::clone(&entry.state)
    } else {
        let state = Arc::new(Mutex::new(UploadLiveState::default()));
        map.insert(
            key,
            UploadStateEntry {
                owner: Arc::downgrade(live.bridge_state()),
                state: Arc::clone(&state),
            },
        );
        state
    }
}

// ============================================================================
// Error parsing & retry helpers
// ============================================================================

/// Parses a Telegram `FILE_PART_<index>_MISSING` RPC error name and returns `<index>`.
#[must_use]
pub fn parse_missing_file_part(error_name: &str) -> Option<u32> {
    let rest = error_name.strip_prefix("FILE_PART_")?;
    let digits = rest.strip_suffix("_MISSING")?;
    digits.parse::<u32>().ok()
}

fn flood_wait_duration(err: &InvocationError, max_wait: Duration) -> Option<Duration> {
    if let InvocationError::Rpc(rpc) = err
        && let Some(secs) = rpc.flood_wait_seconds()
    {
        return Some(Duration::from_secs(u64::from(secs)).min(max_wait));
    }
    None
}

fn missing_part_from_error(err: &InvocationError) -> Option<u32> {
    if let InvocationError::Rpc(rpc) = err {
        parse_missing_file_part(&rpc.name)
    } else {
        None
    }
}

async fn sleep_cancellable(duration: Duration, cancel: &CancelToken) -> Result<(), UploadError> {
    if cancel.is_cancelled() {
        return Err(UploadError::Cancelled);
    }
    if duration.is_zero() {
        return Ok(());
    }
    let step = Duration::from_millis(25);
    let mut remaining = duration;
    while !remaining.is_zero() {
        if cancel.is_cancelled() {
            return Err(UploadError::Cancelled);
        }
        let nap = remaining.min(step);
        tokio::time::sleep(nap).await;
        remaining = remaining.saturating_sub(nap);
    }
    if cancel.is_cancelled() {
        return Err(UploadError::Cancelled);
    }
    Ok(())
}

// ============================================================================
// Core async file uploader (`upload.saveFilePart` / `upload.saveBigFilePart`)
// ============================================================================

/// Offset and length of part `index`.
fn part_range(plan: &UploadPlan, index: u32) -> (u64, usize) {
    let offset = u64::from(index) * u64::from(plan.part_size);
    let left = plan.file_size.saturating_sub(offset);
    (offset, left.min(u64::from(plan.part_size)) as usize)
}

/// Uploads one specific part `part_index` of `plan` from `source` with `FLOOD_WAIT` retry.
pub(crate) async fn upload_single_part_async<C: RpcClient>(
    rpc: &C,
    plan: &UploadPlan,
    source: &FileSource,
    part_index: u32,
    cfg: LiveUploadConfig,
    cancel: &CancelToken,
) -> Result<(), UploadError> {
    if part_index >= plan.total_parts {
        return Err(UploadError::InvalidFile(format!(
            "part index {part_index} out of range (total_parts = {})",
            plan.total_parts
        )));
    }
    let (offset, length) = part_range(plan, part_index);
    let slice = source
        .read(offset, length)
        .await
        .map_err(UploadError::InvalidFile)?;

    let mut attempt = 0usize;
    loop {
        if cancel.is_cancelled() {
            return Err(UploadError::Cancelled);
        }
        let rpc_res: Result<bool, InvocationError> = if plan.is_big {
            let req = tl_fns::upload::SaveBigFilePart {
                file_id: plan.file_id,
                file_part: part_index as i32,
                file_total_parts: plan.total_parts as i32,
                bytes: slice.clone(),
            };
            tokio::time::timeout(UPLOAD_PART_RPC_TIMEOUT, rpc.invoke(&req))
                .await
                .map_err(|_| {
                    UploadError::Timeout(format!(
                        "upload.saveBigFilePart part {part_index} timed out"
                    ))
                })?
                .map_err(Into::into)
        } else {
            let req = tl_fns::upload::SaveFilePart {
                file_id: plan.file_id,
                file_part: part_index as i32,
                bytes: slice.clone(),
            };
            tokio::time::timeout(UPLOAD_PART_RPC_TIMEOUT, rpc.invoke(&req))
                .await
                .map_err(|_| {
                    UploadError::Timeout(format!("upload.saveFilePart part {part_index} timed out"))
                })?
                .map_err(Into::into)
        };

        match rpc_res {
            Ok(true) => return Ok(()),
            Ok(false) => {
                if attempt >= cfg.max_retries {
                    return Err(UploadError::Rpc(format!(
                        "server rejected upload part {part_index}"
                    )));
                }
                attempt += 1;
            }
            Err(err) => {
                if attempt >= cfg.max_retries {
                    return Err(UploadError::Rpc(err.to_string()));
                }
                if let Some(wait) = flood_wait_duration(&err, cfg.max_flood_wait) {
                    debug!(
                        part = part_index,
                        wait_ms = wait.as_millis() as u64,
                        "retrying upload part after FLOOD_WAIT"
                    );
                    sleep_cancellable(wait, cancel).await?;
                    attempt += 1;
                    continue;
                }
                if matches!(&err, InvocationError::Rpc(r) if r.is_temporary())
                    || missing_part_from_error(&err).is_some()
                {
                    attempt += 1;
                    continue;
                }
                return Err(UploadError::Rpc(err.to_string()));
            }
        }
    }
}

/// Uploads `bytes` over `upload.saveFilePart` (for `<= 10 MiB`) or `upload.saveBigFilePart`
/// (for `> 10 MiB`) with tdesktop part sizing, concurrent in-flight sessions, incremental MD5
/// checksum for small files, cooperative cancellation, and `FLOOD_WAIT` / `FILE_PART_X_MISSING`
/// retries.
pub async fn upload_file_bytes_async<C: RpcClient + Clone + 'static>(
    rpc: &C,
    file_name: impl Into<String>,
    bytes: Arc<Vec<u8>>,
    cfg: LiveUploadConfig,
    cancel: &CancelToken,
    on_progress: impl FnMut(UploadProgress),
) -> Result<UploadedFileResult, UploadError> {
    upload_source_async(rpc, file_name, bytes.into(), cfg, cancel, on_progress).await
}

/// [`upload_file_bytes_async`] for a file in memory or on the disk; one on the disk is read part by
/// part, so no more of it is in memory than is on its way.
async fn upload_source_async<C: RpcClient + Clone + 'static>(
    rpc: &C,
    file_name: impl Into<String>,
    source: FileSource,
    cfg: LiveUploadConfig,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(UploadProgress),
) -> Result<UploadedFileResult, UploadError> {
    if cancel.is_cancelled() {
        return Err(UploadError::Cancelled);
    }

    let file_id = cfg.explicit_file_id.unwrap_or_else(generate_random_file_id);
    let plan = UploadPlan::with_file_id(file_id, file_name, source.size(), cfg.to_media_config())
        .map_err(|e| UploadError::InvalidFile(e.to_string()))?;

    // Compute MD5 incrementally across parts in sequential order for small files (`file_upload.cpp:665`).
    let md5_checksum = if plan.is_big {
        String::new()
    } else {
        let mut hasher = Md5Hasher::new();
        for part in plan.parts() {
            let piece = source
                .read(part.offset, part.length as usize)
                .await
                .map_err(UploadError::InvalidFile)?;
            hasher.update(&piece);
        }
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(32);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        hex
    };

    let mut pending: VecDeque<u32> = (0..plan.total_parts).collect();
    let mut retries_per_part: HashMap<u32, usize> = HashMap::new();
    let mut acked_parts: BTreeSet<u32> = BTreeSet::new();
    let mut in_flight_parts: BTreeSet<u32> = BTreeSet::new();

    let max_sessions = cfg.max_sessions.clamp(1, MAX_UPLOAD_SESSIONS);
    let mut balancer = UploadSessionBalancer::new(max_sessions);
    let started_at = Instant::now();
    let max_concurrent_parts =
        ((MAX_UPLOAD_PER_SESSION / (plan.part_size as usize).max(1)).max(1) * max_sessions).min(32);

    struct PartOutcome {
        part_index: u32,
        part_len: usize,
        session_index: usize,
        queued_before: usize,
        sent_at_ms: u64,
        result: Result<bool, InvocationError>,
    }

    let mut join_set: JoinSet<PartOutcome> = JoinSet::new();
    let mut uploaded_bytes: u64 = 0;

    on_progress(UploadProgress {
        uploaded: 0,
        total: plan.file_size,
    });

    while !pending.is_empty() || !join_set.is_empty() {
        if cancel.is_cancelled() {
            join_set.abort_all();
            return Err(UploadError::Cancelled);
        }

        // Dispatch as many parts as the multi-session balancer and per-session byte budget allow.
        let mut used_sessions = BTreeSet::new();
        while !pending.is_empty() && join_set.len() < max_concurrent_parts {
            let Some(&next_idx) = pending.front() else {
                break;
            };
            let (offset, part_len) = part_range(&plan, next_idx);
            let now_ms = started_at.elapsed().as_millis() as u64;

            let Some(session_index) = balancer.choose_session(part_len, &used_sessions, now_ms)
            else {
                break;
            };
            let _ = pending.pop_front();
            if in_flight_parts.contains(&next_idx) {
                continue;
            }
            in_flight_parts.insert(next_idx);
            let queued_before = balancer.on_part_sent(session_index, part_len);
            if queued_before + part_len >= MAX_UPLOAD_PER_SESSION {
                used_sessions.insert(session_index);
            }

            let rpc_clone = rpc.clone();
            let source = source.clone();
            let file_id = plan.file_id;
            let total_parts = plan.total_parts;
            let is_big = plan.is_big;

            join_set.spawn(async move {
                let slice = match source.read(offset, part_len).await {
                    Ok(slice) => slice,
                    Err(err) => {
                        return PartOutcome {
                            part_index: next_idx,
                            part_len,
                            session_index,
                            queued_before,
                            sent_at_ms: now_ms,
                            result: Err(InvocationError::Transport(err)),
                        };
                    }
                };
                let res: Result<bool, InvocationError> = if is_big {
                    let req = tl_fns::upload::SaveBigFilePart {
                        file_id,
                        file_part: next_idx as i32,
                        file_total_parts: total_parts as i32,
                        bytes: slice,
                    };
                    match tokio::time::timeout(UPLOAD_PART_RPC_TIMEOUT, rpc_clone.invoke(&req))
                        .await
                    {
                        Ok(inner) => inner.map_err(Into::into),
                        Err(_) => Err(InvocationError::Transport(format!(
                            "upload.saveBigFilePart part {next_idx} timed out"
                        ))),
                    }
                } else {
                    let req = tl_fns::upload::SaveFilePart {
                        file_id,
                        file_part: next_idx as i32,
                        bytes: slice,
                    };
                    match tokio::time::timeout(UPLOAD_PART_RPC_TIMEOUT, rpc_clone.invoke(&req))
                        .await
                    {
                        Ok(inner) => inner.map_err(Into::into),
                        Err(_) => Err(InvocationError::Transport(format!(
                            "upload.saveFilePart part {next_idx} timed out"
                        ))),
                    }
                };
                PartOutcome {
                    part_index: next_idx,
                    part_len,
                    session_index,
                    queued_before,
                    sent_at_ms: now_ms,
                    result: res,
                }
            });
        }

        let Some(joined) = join_set.join_next().await else {
            break;
        };

        if cancel.is_cancelled() {
            join_set.abort_all();
            return Err(UploadError::Cancelled);
        }

        let outcome = joined.map_err(|e| UploadError::Rpc(format!("upload worker failed: {e}")))?;
        in_flight_parts.remove(&outcome.part_index);
        let now_ms = started_at.elapsed().as_millis() as u64;
        let _ = balancer.on_part_finished(
            outcome.session_index,
            outcome.part_len,
            outcome.queued_before,
            outcome.sent_at_ms,
            now_ms,
        );

        match outcome.result {
            Ok(true) => {
                if acked_parts.insert(outcome.part_index) {
                    uploaded_bytes = uploaded_bytes
                        .saturating_add(outcome.part_len as u64)
                        .min(plan.file_size);
                    on_progress(UploadProgress {
                        uploaded: uploaded_bytes,
                        total: plan.file_size,
                    });
                }
            }
            Ok(false) => {
                let count = retries_per_part.entry(outcome.part_index).or_insert(0);
                if *count >= cfg.max_retries {
                    join_set.abort_all();
                    return Err(UploadError::Rpc(format!(
                        "server rejected upload part {}",
                        outcome.part_index
                    )));
                }
                *count += 1;
                pending.push_front(outcome.part_index);
            }
            Err(err) => {
                if let Some(missing_part) = missing_part_from_error(&err)
                    && missing_part < plan.total_parts
                {
                    let count = retries_per_part.entry(missing_part).or_insert(0);
                    if *count >= cfg.max_retries {
                        join_set.abort_all();
                        return Err(UploadError::Rpc(err.to_string()));
                    }
                    *count += 1;
                    if acked_parts.remove(&missing_part) {
                        let mp_offset = u64::from(missing_part) * u64::from(plan.part_size);
                        let mp_len = plan
                            .file_size
                            .saturating_sub(mp_offset)
                            .min(u64::from(plan.part_size));
                        uploaded_bytes = uploaded_bytes.saturating_sub(mp_len);
                    }
                    if !in_flight_parts.contains(&missing_part) && !pending.contains(&missing_part)
                    {
                        pending.push_front(missing_part);
                    }
                    if missing_part != outcome.part_index
                        && !acked_parts.contains(&outcome.part_index)
                        && !pending.contains(&outcome.part_index)
                    {
                        pending.push_front(outcome.part_index);
                    }
                    continue;
                }
                if let Some(wait) = flood_wait_duration(&err, cfg.max_flood_wait) {
                    let count = retries_per_part.entry(outcome.part_index).or_insert(0);
                    if *count >= cfg.max_retries {
                        join_set.abort_all();
                        return Err(UploadError::Rpc(err.to_string()));
                    }
                    *count += 1;
                    debug!(
                        part = outcome.part_index,
                        wait_ms = wait.as_millis() as u64,
                        "upload part hit FLOOD_WAIT; backing off"
                    );
                    if let Err(cancel_err) = sleep_cancellable(wait, cancel).await {
                        join_set.abort_all();
                        return Err(cancel_err);
                    }
                    pending.push_front(outcome.part_index);
                    continue;
                }
                if matches!(&err, InvocationError::Rpc(r) if r.is_temporary()) {
                    let count = retries_per_part.entry(outcome.part_index).or_insert(0);
                    if *count < cfg.max_retries {
                        *count += 1;
                        pending.push_front(outcome.part_index);
                        continue;
                    }
                }
                join_set.abort_all();
                return Err(UploadError::Rpc(err.to_string()));
            }
        }
    }

    let input_file = if plan.is_big {
        tl_enums::InputFile::Big(tl_types::InputFileBig {
            id: plan.file_id,
            parts: plan.total_parts as i32,
            name: plan.filename.clone(),
        })
    } else {
        tl_enums::InputFile::InputFile(tl_types::InputFile {
            id: plan.file_id,
            parts: plan.total_parts as i32,
            name: plan.filename.clone(),
            md5_checksum,
        })
    };

    Ok(UploadedFileResult {
        input_file,
        plan,
        source,
    })
}

/// Invokes a post-upload RPC (`messages.sendMedia`, `messages.uploadMedia`,
/// `messages.sendMultiMedia`, `stories.sendStory`) with automatic retry on `FLOOD_WAIT_X`
/// and `FILE_PART_X_MISSING` (re-uploading the missing part from `uploaded_files`).
pub(crate) async fn invoke_with_upload_retry<C, R>(
    rpc: &C,
    req: &R,
    uploaded_files: &[&UploadedFileResult],
    cfg: LiveUploadConfig,
    cancel: &CancelToken,
) -> Result<R::Return, String>
where
    C: RpcClient + Clone + 'static,
    R: RemoteCall + Send + Sync,
{
    let mut attempt = 0usize;
    loop {
        if cancel.is_cancelled() {
            return Err("upload cancelled".to_owned());
        }
        let res: Result<R::Return, InvocationError> =
            tokio::time::timeout(UPLOAD_SEND_RPC_TIMEOUT, rpc.invoke(req))
                .await
                .map_err(|_| {
                    format!(
                        "request timed out after {}s",
                        UPLOAD_SEND_RPC_TIMEOUT.as_secs()
                    )
                })?
                .map_err(Into::into);
        match res {
            Ok(val) => return Ok(val),
            Err(err) => {
                if attempt >= cfg.max_retries {
                    return Err(err.to_string());
                }
                if let Some(wait) = flood_wait_duration(&err, cfg.max_flood_wait) {
                    sleep_cancellable(wait, cancel)
                        .await
                        .map_err(|e| e.to_string())?;
                    attempt += 1;
                    continue;
                }
                if let Some(missing_part) = missing_part_from_error(&err) {
                    let mut reuploaded = false;
                    for uploaded in uploaded_files {
                        if missing_part < uploaded.plan.total_parts {
                            upload_single_part_async(
                                rpc,
                                &uploaded.plan,
                                &uploaded.source,
                                missing_part,
                                cfg,
                                cancel,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            reuploaded = true;
                        }
                    }
                    if reuploaded {
                        attempt += 1;
                        continue;
                    }
                }
                return Err(err.to_string());
            }
        }
    }
}

// ============================================================================
// Media attribute and InputMedia builders (`api_media.cpp`, `api_sending.cpp`)
// ============================================================================

struct PreparedUploadMedia {
    input_media: tl_enums::InputMedia,
    uploaded_files: Vec<UploadedFileResult>,
}

async fn upload_outgoing_media_async<C: RpcClient + Clone + 'static>(
    rpc: &C,
    peer: &tl_enums::InputPeer,
    media: OutgoingMedia,
    base_cfg: LiveUploadConfig,
    cancel: &CancelToken,
    mut on_step: impl FnMut(UploadStep),
) -> Result<PreparedUploadMedia, UploadError>
where
    C::Error: std::fmt::Display,
{
    let media = match media {
        OutgoingMedia::LocalVideo(local) => match local_video::resolve(*local, cancel).await? {
            LocalMedia::Video(video) => {
                on_step(UploadStep::Total(video.total_bytes()));
                return upload_video_async(rpc, peer, *video, base_cfg, cancel, on_step).await;
            }
            LocalMedia::File(file) => {
                on_step(UploadStep::Total(file.total_upload_bytes()));
                file
            }
        },
        OutgoingMedia::LocalFile(local) => {
            let ready = local_file::resolve(*local).await?;
            on_step(UploadStep::Total(ready.total_upload_bytes()));
            ready
        }
        other => other,
    };
    let mut track_upload = |prev: &mut u64, progress: UploadProgress| {
        if progress.uploaded > *prev {
            let delta = progress.uploaded - *prev;
            *prev = progress.uploaded;
            on_step(UploadStep::Sent(delta));
        }
    };

    match media {
        OutgoingMedia::Photo {
            bytes,
            file_name,
            spoiler,
            ttl_seconds,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = true;
            let mut prev = 0u64;
            let uploaded = upload_source_async(
                rpc,
                if file_name.is_empty() {
                    "photo.jpg".to_owned()
                } else {
                    file_name
                },
                bytes,
                cfg,
                cancel,
                |p| track_upload(&mut prev, p),
            )
            .await?;
            let input_media =
                tl_enums::InputMedia::UploadedPhoto(tl_types::InputMediaUploadedPhoto {
                    spoiler,
                    live_photo: false,
                    file: uploaded.input_file.clone(),
                    stickers: None,
                    ttl_seconds,
                    video: None,
                });
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files: vec![uploaded],
            })
        }
        OutgoingMedia::Document {
            bytes,
            file_name,
            mime_type,
            thumb_bytes,
            force_file,
            spoiler,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = false;
            let mut uploaded_files = Vec::new();
            let thumb = if let Some(tb) = thumb_bytes
                && !tb.is_empty()
            {
                let mut tcfg = base_cfg;
                tcfg.is_photo = true;
                tcfg.explicit_file_id = None;
                let mut prev = 0u64;
                let res =
                    upload_file_bytes_async(rpc, "thumb.jpg", Arc::new(tb), tcfg, cancel, |p| {
                        track_upload(&mut prev, p)
                    })
                    .await?;
                let f = res.input_file.clone();
                uploaded_files.push(res);
                Some(f)
            } else {
                None
            };
            let effective_name = if file_name.is_empty() {
                "file.bin".to_owned()
            } else {
                file_name
            };
            let mut prev = 0u64;
            let main_upload =
                upload_source_async(rpc, effective_name.clone(), bytes, cfg, cancel, |p| {
                    track_upload(&mut prev, p)
                })
                .await?;
            let effective_mime = if mime_type.is_empty() {
                guess_mime_from_filename(&effective_name).to_owned()
            } else {
                mime_type
            };
            let attributes = vec![tl_enums::DocumentAttribute::Filename(
                tl_types::DocumentAttributeFilename {
                    file_name: effective_name,
                },
            )];
            let input_media =
                tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
                    nosound_video: false,
                    force_file,
                    spoiler,
                    file: main_upload.input_file.clone(),
                    thumb,
                    mime_type: effective_mime,
                    attributes,
                    stickers: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                });
            uploaded_files.push(main_upload);
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files,
            })
        }
        OutgoingMedia::Video {
            bytes,
            file_name,
            mime_type,
            width,
            height,
            duration_secs,
            supports_streaming,
            nosound,
            round_message,
            thumb_bytes,
            video_cover_bytes,
            spoiler,
            ttl_seconds,
        } => {
            let video = VideoUpload {
                source: bytes,
                file_name,
                mime_type,
                width,
                height,
                duration_secs,
                start_secs: 0.0,
                supports_streaming,
                nosound,
                nosound_video: nosound,
                animated: false,
                round_message,
                thumb_bytes,
                cover_bytes: video_cover_bytes,
                spoiler,
                ttl_seconds,
            };
            upload_video_async(rpc, peer, video, base_cfg, cancel, on_step).await
        }
        OutgoingMedia::Voice {
            bytes,
            file_name,
            duration_secs,
            waveform_5bit,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = false;
            let effective_name = if file_name.is_empty() {
                "voice.ogg".to_owned()
            } else {
                file_name
            };
            let mut prev = 0u64;
            let main_upload = upload_file_bytes_async(
                rpc,
                effective_name.clone(),
                Arc::new(bytes),
                cfg,
                cancel,
                |p| track_upload(&mut prev, p),
            )
            .await?;
            // `FileLoadTask::process` for a voice note keeps only the audio attribute
            // (`attributes.resize(1)`): no file name.
            let attributes = vec![tl_enums::DocumentAttribute::Audio(
                tl_types::DocumentAttributeAudio {
                    voice: true,
                    duration: duration_secs.max(0),
                    title: None,
                    performer: None,
                    waveform: (!waveform_5bit.is_empty()).then_some(waveform_5bit),
                },
            )];
            let input_media =
                tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
                    nosound_video: false,
                    force_file: false,
                    spoiler: false,
                    file: main_upload.input_file.clone(),
                    thumb: None,
                    mime_type: "audio/ogg".to_owned(),
                    attributes,
                    stickers: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                });
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files: vec![main_upload],
            })
        }
        OutgoingMedia::Audio {
            bytes,
            file_name,
            mime_type,
            duration_secs,
            title,
            performer,
            thumb_bytes,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = false;
            let mut uploaded_files = Vec::new();
            let thumb = if let Some(tb) = thumb_bytes
                && !tb.is_empty()
            {
                let mut tcfg = base_cfg;
                tcfg.is_photo = true;
                tcfg.explicit_file_id = None;
                let mut prev = 0u64;
                let res =
                    upload_file_bytes_async(rpc, "thumb.jpg", Arc::new(tb), tcfg, cancel, |p| {
                        track_upload(&mut prev, p)
                    })
                    .await?;
                let f = res.input_file.clone();
                uploaded_files.push(res);
                Some(f)
            } else {
                None
            };
            let effective_name = if file_name.is_empty() {
                "audio.mp3".to_owned()
            } else {
                file_name
            };
            let mut prev = 0u64;
            let main_upload =
                upload_source_async(rpc, effective_name.clone(), bytes, cfg, cancel, |p| {
                    track_upload(&mut prev, p)
                })
                .await?;
            let effective_mime = if mime_type.is_empty() {
                "audio/mpeg".to_owned()
            } else {
                mime_type
            };
            let attributes = vec![
                tl_enums::DocumentAttribute::Filename(tl_types::DocumentAttributeFilename {
                    file_name: effective_name,
                }),
                tl_enums::DocumentAttribute::Audio(tl_types::DocumentAttributeAudio {
                    voice: false,
                    duration: duration_secs.max(0),
                    title,
                    performer,
                    waveform: None,
                }),
            ];
            let input_media =
                tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
                    nosound_video: false,
                    force_file: false,
                    spoiler: false,
                    file: main_upload.input_file.clone(),
                    thumb,
                    mime_type: effective_mime,
                    attributes,
                    stickers: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                });
            uploaded_files.push(main_upload);
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files,
            })
        }
        OutgoingMedia::Sticker {
            bytes,
            file_name,
            mime_type,
            width,
            height,
            alt_emoji,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = false;
            let effective_name = if file_name.is_empty() {
                "sticker.webp".to_owned()
            } else {
                file_name
            };
            let mut prev = 0u64;
            let main_upload = upload_file_bytes_async(
                rpc,
                effective_name.clone(),
                Arc::new(bytes),
                cfg,
                cancel,
                |p| track_upload(&mut prev, p),
            )
            .await?;
            let effective_mime = if mime_type.is_empty() {
                "image/webp".to_owned()
            } else {
                mime_type
            };
            let attributes = vec![
                tl_enums::DocumentAttribute::Filename(tl_types::DocumentAttributeFilename {
                    file_name: effective_name,
                }),
                tl_enums::DocumentAttribute::ImageSize(tl_types::DocumentAttributeImageSize {
                    w: width.max(1),
                    h: height.max(1),
                }),
                tl_enums::DocumentAttribute::Sticker(tl_types::DocumentAttributeSticker {
                    mask: false,
                    alt: alt_emoji,
                    stickerset: tl_enums::InputStickerSet::Empty,
                    mask_coords: None,
                }),
            ];
            let input_media =
                tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
                    nosound_video: false,
                    force_file: false,
                    spoiler: false,
                    file: main_upload.input_file.clone(),
                    thumb: None,
                    mime_type: effective_mime,
                    attributes,
                    stickers: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                });
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files: vec![main_upload],
            })
        }
        OutgoingMedia::Gif {
            bytes,
            file_name,
            mime_type,
            width,
            height,
            duration_secs,
            thumb_bytes,
            spoiler,
            ttl_seconds,
        } => {
            let mut cfg = base_cfg;
            cfg.is_photo = false;
            let mut uploaded_files = Vec::new();
            let thumb = if let Some(tb) = thumb_bytes
                && !tb.is_empty()
            {
                let mut tcfg = base_cfg;
                tcfg.is_photo = true;
                tcfg.explicit_file_id = None;
                let mut prev = 0u64;
                let res =
                    upload_file_bytes_async(rpc, "thumb.jpg", Arc::new(tb), tcfg, cancel, |p| {
                        track_upload(&mut prev, p)
                    })
                    .await?;
                let f = res.input_file.clone();
                uploaded_files.push(res);
                Some(f)
            } else {
                None
            };
            let effective_name = if file_name.is_empty() {
                "animation.mp4".to_owned()
            } else {
                file_name
            };
            let mut prev = 0u64;
            let main_upload =
                upload_source_async(rpc, effective_name.clone(), bytes, cfg, cancel, |p| {
                    track_upload(&mut prev, p)
                })
                .await?;
            let effective_mime = if mime_type.is_empty() {
                "video/mp4".to_owned()
            } else {
                mime_type
            };
            let mut attributes = vec![tl_enums::DocumentAttribute::Filename(
                tl_types::DocumentAttributeFilename {
                    file_name: effective_name,
                },
            )];
            if effective_mime == "image/gif" {
                attributes.push(tl_enums::DocumentAttribute::ImageSize(
                    tl_types::DocumentAttributeImageSize {
                        w: width.max(1),
                        h: height.max(1),
                    },
                ));
            } else {
                attributes.push(tl_enums::DocumentAttribute::Video(
                    tl_types::DocumentAttributeVideo {
                        round_message: false,
                        supports_streaming: true,
                        nosound: true,
                        duration: duration_secs.unwrap_or(0.0).max(0.0),
                        w: width.max(1),
                        h: height.max(1),
                        preload_prefix_size: None,
                        video_start_ts: None,
                        video_codec: None,
                    },
                ));
            }
            attributes.push(tl_enums::DocumentAttribute::Animated);
            let input_media =
                tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
                    nosound_video: true,
                    force_file: false,
                    spoiler,
                    file: main_upload.input_file.clone(),
                    thumb,
                    mime_type: effective_mime,
                    attributes,
                    stickers: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds,
                });
            uploaded_files.push(main_upload);
            Ok(PreparedUploadMedia {
                input_media,
                uploaded_files,
            })
        }
        OutgoingMedia::LocalFile(_) | OutgoingMedia::LocalVideo(_) => {
            Err(UploadError::InvalidFile("the file was not read".to_owned()))
        }
        OutgoingMedia::Location(loc) => Ok(PreparedUploadMedia {
            input_media: location_input_media(loc),
            uploaded_files: Vec::new(),
        }),
        OutgoingMedia::Contact(c) => Ok(PreparedUploadMedia {
            input_media: contact_input_media(c),
            uploaded_files: Vec::new(),
        }),
    }
}

/// A video as `inputMediaUploadedDocument` describes it.
struct VideoUpload {
    source: FileSource,
    file_name: String,
    /// `"video/mp4"` if empty.
    mime_type: String,
    width: i32,
    height: i32,
    duration_secs: f64,
    /// The frame shown before it plays (`video_start_ts`).
    start_secs: f64,
    supports_streaming: bool,
    /// It has no sound (`documentAttributeVideo.nosound`).
    nosound: bool,
    /// It stays a video although it has no sound (`nosound_video`).
    nosound_video: bool,
    /// It is a GIF (`documentAttributeAnimated`).
    animated: bool,
    round_message: bool,
    thumb_bytes: Option<Vec<u8>>,
    cover_bytes: Option<Vec<u8>>,
    spoiler: bool,
    ttl_seconds: Option<i32>,
}

impl VideoUpload {
    fn total_bytes(&self) -> u64 {
        let extra = |bytes: &Option<Vec<u8>>| bytes.as_ref().map_or(0, |b| b.len() as u64);
        self.source.size() + extra(&self.thumb_bytes) + extra(&self.cover_bytes)
    }
}

async fn upload_video_async<C: RpcClient + Clone + 'static>(
    rpc: &C,
    peer: &tl_enums::InputPeer,
    video: VideoUpload,
    base_cfg: LiveUploadConfig,
    cancel: &CancelToken,
    mut on_step: impl FnMut(UploadStep),
) -> Result<PreparedUploadMedia, UploadError>
where
    C::Error: std::fmt::Display,
{
    let mut track_upload = |prev: &mut u64, progress: UploadProgress| {
        if progress.uploaded > *prev {
            let delta = progress.uploaded - *prev;
            *prev = progress.uploaded;
            on_step(UploadStep::Sent(delta));
        }
    };
    let VideoUpload {
        source,
        file_name,
        mime_type,
        width,
        height,
        duration_secs,
        start_secs,
        supports_streaming,
        nosound,
        nosound_video,
        animated,
        round_message,
        thumb_bytes,
        cover_bytes,
        spoiler,
        ttl_seconds,
    } = video;
    let mut cfg = base_cfg;
    cfg.is_photo = false;
    let mut uploaded_files = Vec::new();
    let thumb = if let Some(tb) = thumb_bytes
        && !tb.is_empty()
    {
        let mut tcfg = base_cfg;
        tcfg.is_photo = true;
        tcfg.explicit_file_id = None;
        let mut prev = 0u64;
        let res = upload_file_bytes_async(rpc, "thumb.jpg", Arc::new(tb), tcfg, cancel, |p| {
            track_upload(&mut prev, p)
        })
        .await?;
        let f = res.input_file.clone();
        uploaded_files.push(res);
        Some(f)
    } else {
        None
    };
    let video_cover = if let Some(cover_bytes) = cover_bytes
        && !cover_bytes.is_empty()
    {
        let mut ccfg = base_cfg;
        ccfg.is_photo = true;
        ccfg.explicit_file_id = None;
        let mut prev = 0u64;
        let cover_res =
            upload_file_bytes_async(rpc, "cover.jpg", Arc::new(cover_bytes), ccfg, cancel, |p| {
                track_upload(&mut prev, p)
            })
            .await?;
        let cover_input_file = cover_res.input_file.clone();
        uploaded_files.push(cover_res);
        let upload_cover_req = tl_fns::messages::UploadMedia {
            business_connection_id: None,
            peer: peer.clone(),
            media: tl_enums::InputMedia::UploadedPhoto(tl_types::InputMediaUploadedPhoto {
                spoiler: false,
                live_photo: false,
                file: cover_input_file,
                stickers: None,
                ttl_seconds: None,
                video: None,
            }),
        };
        let uploaded_cover_media =
            with_rpc_timeout(UPLOAD_PART_RPC_TIMEOUT, rpc.invoke(&upload_cover_req))
                .await
                .map_err(UploadError::Rpc)?;
        match uploaded_cover_media {
            tl_enums::MessageMedia::Photo(p) => match p.photo {
                Some(tl_enums::Photo::Photo(photo)) => {
                    Some(tl_enums::InputPhoto::InputPhoto(tl_types::InputPhoto {
                        id: photo.id,
                        access_hash: photo.access_hash,
                        file_reference: photo.file_reference,
                    }))
                }
                _ => {
                    return Err(UploadError::Rpc(
                        "messages.uploadMedia returned empty video cover photo".to_owned(),
                    ));
                }
            },
            other => {
                return Err(UploadError::Rpc(format!(
                    "messages.uploadMedia returned unexpected video cover media: {other:?}"
                )));
            }
        }
    } else {
        None
    };
    let effective_name = if file_name.is_empty() {
        "video.mp4".to_owned()
    } else {
        file_name
    };
    let mut prev = 0u64;
    let main_upload = upload_source_async(rpc, effective_name.clone(), source, cfg, cancel, |p| {
        track_upload(&mut prev, p)
    })
    .await?;
    let effective_mime = if mime_type.is_empty() {
        "video/mp4".to_owned()
    } else {
        mime_type
    };
    let mut attributes = vec![
        tl_enums::DocumentAttribute::Filename(tl_types::DocumentAttributeFilename {
            file_name: effective_name,
        }),
        tl_enums::DocumentAttribute::Video(tl_types::DocumentAttributeVideo {
            round_message,
            supports_streaming,
            nosound,
            duration: duration_secs.max(0.0),
            w: width.max(1),
            h: height.max(1),
            preload_prefix_size: None,
            video_start_ts: (start_secs > 0.0).then_some(start_secs),
            video_codec: None,
        }),
    ];
    if animated {
        attributes.push(tl_enums::DocumentAttribute::Animated);
    }
    let input_media =
        tl_enums::InputMedia::UploadedDocument(tl_types::InputMediaUploadedDocument {
            nosound_video,
            force_file: false,
            spoiler,
            file: main_upload.input_file.clone(),
            thumb,
            mime_type: effective_mime,
            attributes,
            stickers: None,
            video_cover,
            video_timestamp: None,
            ttl_seconds,
        });
    uploaded_files.push(main_upload);
    Ok(PreparedUploadMedia {
        input_media,
        uploaded_files,
    })
}

/// A place, a venue or a live location, as `messages.sendMedia` takes it.
fn location_input_media(loc: LocationAttachment) -> tl_enums::InputMedia {
    let geo_point = tl_enums::InputGeoPoint::InputGeoPoint(tl_types::InputGeoPoint {
        lat: loc.lat,
        long: loc.lon,
        accuracy_radius: None,
    });
    if let Some(title) = loc.venue_title {
        tl_enums::InputMedia::Venue(tl_types::InputMediaVenue {
            geo_point,
            title,
            address: loc.venue_address.unwrap_or_default(),
            provider: String::new(),
            venue_id: String::new(),
            venue_type: String::new(),
        })
    } else if let Some(period) = loc.live_period_secs {
        tl_enums::InputMedia::GeoLive(tl_types::InputMediaGeoLive {
            stopped: false,
            geo_point,
            heading: None,
            period: Some(period as i32),
            proximity_notification_radius: None,
        })
    } else {
        tl_enums::InputMedia::GeoPoint(tl_types::InputMediaGeoPoint { geo_point })
    }
}

fn contact_input_media(contact: ContactAttachment) -> tl_enums::InputMedia {
    tl_enums::InputMedia::Contact(tl_types::InputMediaContact {
        phone_number: contact.phone_number,
        first_name: contact.first_name,
        last_name: contact.last_name,
        vcard: String::new(),
    })
}

/// Converts a `messages.uploadMedia` response (`MessageMedia`) into a reusable `InputMedia`
/// for `messages.sendMultiMedia`, matching `ApiWrap::uploadAlbumMedia` (`apiwrap.cpp:5283-5342`).
fn uploaded_message_media_to_input_media(
    media: tl_enums::MessageMedia,
    spoiler: bool,
) -> Result<tl_enums::InputMedia, String> {
    match media {
        tl_enums::MessageMedia::Photo(p) => {
            let Some(tl_enums::Photo::Photo(photo)) = p.photo else {
                return Err("messages.uploadMedia returned empty photo".to_owned());
            };
            Ok(tl_enums::InputMedia::Photo(tl_types::InputMediaPhoto {
                spoiler: spoiler || p.spoiler,
                live_photo: false,
                id: tl_enums::InputPhoto::InputPhoto(tl_types::InputPhoto {
                    id: photo.id,
                    access_hash: photo.access_hash,
                    file_reference: photo.file_reference,
                }),
                ttl_seconds: p.ttl_seconds,
                video: None,
            }))
        }
        tl_enums::MessageMedia::Document(d) => {
            let Some(tl_enums::Document::Document(doc)) = d.document else {
                return Err("messages.uploadMedia returned empty document".to_owned());
            };
            let video_cover = match d.video_cover {
                Some(tl_enums::Photo::Photo(cover)) => {
                    Some(tl_enums::InputPhoto::InputPhoto(tl_types::InputPhoto {
                        id: cover.id,
                        access_hash: cover.access_hash,
                        file_reference: cover.file_reference,
                    }))
                }
                _ => None,
            };
            Ok(tl_enums::InputMedia::Document(
                tl_types::InputMediaDocument {
                    spoiler: spoiler || d.spoiler,
                    id: tl_enums::InputDocument::InputDocument(tl_types::InputDocument {
                        id: doc.id,
                        access_hash: doc.access_hash,
                        file_reference: doc.file_reference,
                    }),
                    video_cover,
                    video_timestamp: d.video_timestamp,
                    ttl_seconds: d.ttl_seconds,
                    query: None,
                },
            ))
        }
        other => Err(format!(
            "messages.uploadMedia returned unsupported media variant: {other:?}"
        )),
    }
}

fn guess_mime_from_filename(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/wav",
        Some("tgs") => "application/x-tgsticker",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

fn read_session_sync<R>(live: &LiveSession, f: impl FnOnce(&Session) -> R + Send) -> R
where
    R: Send,
{
    let lock = live.runtime().session();
    if let Ok(guard) = lock.try_read() {
        return f(&guard);
    }
    let arc = Arc::clone(lock);
    block_on_runtime(live.runtime().tokio_handle(), async move {
        let guard = arc.read().await;
        f(&guard)
    })
}

fn resolve_input_peer_sync(live: &LiveSession, peer_id: PeerId) -> Option<tl_enums::InputPeer> {
    let data_peer = to_data_peer(peer_id);
    let peer = read_session_sync(live, |s| input_peer_for(s, data_peer));
    if matches!(peer, tl_enums::InputPeer::Empty) {
        None
    } else {
        Some(peer)
    }
}

fn is_self_premium(live: &LiveSession) -> bool {
    read_session_sync(live, |s| {
        s.peer(s.self_peer_id())
            .and_then(|p| p.as_user())
            .is_some_and(tg_data::User::is_premium)
    })
}

fn effective_upload_config(live: &LiveSession) -> LiveUploadConfig {
    let mut cfg = upload_state_for(live)
        .lock()
        .map(|s| s.upload_config)
        .unwrap_or_default();
    if is_self_premium(live) {
        cfg.is_premium = true;
    }
    cfg
}

fn fallback_sent_history_message(
    live: &LiveSession,
    peer_id: PeerId,
    msg_id: DataMsgId,
    caption: &TextWithEntities,
    media: Option<HistoryMedia>,
    silent: bool,
    schedule_date: Option<i32>,
) -> HistoryMessage {
    let data_peer = to_data_peer(peer_id);
    read_session_sync(live, |s| {
        if msg_id.0 > 0
            && let Some(m) = s.message(DataFullMsgId::new(data_peer, msg_id))
        {
            return message_to_history_message(s, m);
        }
        let self_pid = s.self_peer_id();
        HistoryMessage {
            id: from_data_msg(msg_id),
            peer_id,
            from_id: from_data_peer(self_pid),
            sender_name: peer_real_name(s, self_pid),
            date_unix: now_unix_i32(),
            outgoing: true,
            is_post: false,
            text: caption.clone(),
            media,
            service: None,
            reply: None,
            forward: None,
            reactions: Vec::new(),
            views: None,
            edited: false,
            is_read: false,
            is_sending: false,
            is_pinned: false,
            extra: tg_app_core::history::backend::MessageExtra {
                scheduled_date: schedule_date,
                silent,
                ..Default::default()
            },
        }
    })
}

fn staged_bytes(live: &LiveSession, key: &str) -> Option<Vec<u8>> {
    let state = upload_state_for(live);
    let guard = state.lock().ok()?;
    guard
        .staged_media_bytes
        .get(key)
        .filter(|bytes| !bytes.is_empty())
        .cloned()
}

/// The bytes of an attachment: staged ones, the file at that path, or `fallback`. A file is not
/// read here, this runs on the UI thread.
fn resolve_source_for_attachment(
    live: &LiveSession,
    key_or_path: &str,
    fallback: Option<&[u8]>,
) -> Result<FileSource, String> {
    if !key_or_path.is_empty() {
        if let Some(staged) = staged_bytes(live, key_or_path) {
            return Ok(staged.into());
        }
        let p = Path::new(key_or_path);
        if p.is_file() {
            return FileSource::file(p).map_err(|e| format!("failed to read the media file: {e}"));
        }
    }
    if let Some(fb) = fallback
        && !fb.is_empty()
        // The preview is no replacement for a file that is gone.
        && !Path::new(key_or_path).is_absolute()
    {
        return Ok(fb.to_vec().into());
    }
    Err(format!(
        "no file bytes available for attachment '{key_or_path}'"
    ))
}

/// How the photos and documents of one message are read.
struct FilesOnDisk<'a> {
    contents: &'a [OutgoingContent],
    side_limit: u32,
    spoiler: bool,
    ttl_seconds: Option<i32>,
}

impl FilesOnDisk<'_> {
    /// The bytes that go out under the name `path` instead of the file.
    fn content(&self, path: &str) -> Option<FileSource> {
        let content = self.contents.iter().find(|content| content.path == path)?;
        Some(Arc::clone(&content.bytes).into())
    }

    fn photo(
        &self,
        live: &LiveSession,
        path: &str,
        thumb: Option<&[u8]>,
        default_name: &str,
    ) -> Result<OutgoingMedia, String> {
        let content = self.content(path);
        let file_name = file_basename(path, default_name);
        // Staged bytes are sent as they are.
        let staged = content.is_none() && staged_bytes(live, path).is_some();
        let on_disk = content.is_some() || (!staged && Path::new(path).is_file());
        let source = match content {
            Some(content) => content,
            None => resolve_source_for_attachment(live, path, thumb)?,
        };
        if on_disk {
            return Ok(OutgoingMedia::LocalFile(Box::new(LocalFile {
                source,
                mime_type: guess_mime_from_filename(&file_name).to_owned(),
                file_name,
                kind: LocalFileKind::Photo {
                    side_limit: self.side_limit,
                    ttl_seconds: self.ttl_seconds,
                    spoiler: self.spoiler,
                },
            })));
        }
        Ok(OutgoingMedia::Photo {
            bytes: source,
            file_name,
            spoiler: self.spoiler,
            ttl_seconds: self.ttl_seconds,
        })
    }

    fn document(
        &self,
        live: &LiveSession,
        doc: &DocumentAttachment,
        videos: &mut Vec<OutgoingVideo>,
    ) -> Result<OutgoingMedia, String> {
        if videos.iter().any(|video| video.path == doc.file_name)
            && let Some(local) = local_video(live, &doc.file_name, videos, false)
        {
            return Ok(OutgoingMedia::LocalVideo(Box::new(LocalVideo {
                as_file: true,
                ..local
            })));
        }
        let source = match self.content(&doc.file_name) {
            Some(content) => content,
            None => resolve_source_for_attachment(live, &doc.file_name, None)?,
        };
        let file_name = file_basename(&doc.file_name, "file.bin");
        if doc.mime_type.starts_with("audio/") && Path::new(&doc.file_name).is_file() {
            return Ok(OutgoingMedia::LocalFile(Box::new(LocalFile {
                source,
                file_name,
                mime_type: doc.mime_type.clone(),
                kind: LocalFileKind::Song,
            })));
        }
        Ok(OutgoingMedia::Document {
            bytes: source,
            file_name,
            mime_type: doc.mime_type.clone(),
            thumb_bytes: None,
            force_file: true,
            spoiler: false,
        })
    }
}

/// The video at `path` when it is a file on the disk: it is read in the background. `None` for
/// staged bytes, which are sent as described.
fn local_video(
    live: &LiveSession,
    path: &str,
    videos: &mut Vec<OutgoingVideo>,
    spoiler: bool,
) -> Option<LocalVideo> {
    if staged_bytes(live, path).is_some() || !Path::new(path).is_file() {
        return None;
    }
    let size = std::fs::metadata(path).ok()?.len();
    let video = match videos.iter().position(|v| v.path == path) {
        Some(at) => videos.remove(at),
        None => OutgoingVideo {
            path: path.to_owned(),
            ..OutgoingVideo::default()
        },
    };
    Some(LocalVideo {
        video,
        size,
        in_album: false,
        as_file: false,
        spoiler,
        ttl_seconds: None,
        temp_dir: live.account_temp_dir().map(|dir| dir.join("video_edit")),
    })
}

fn file_basename(path_or_name: &str, default_name: &str) -> String {
    if path_or_name.is_empty() {
        return default_name.to_owned();
    }
    Path::new(path_or_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(path_or_name)
        .to_owned()
}

// ============================================================================
// Public LiveSession upload, ToS, clipboard, and media-forward methods
// ============================================================================

impl LiveSession {
    /// Overrides the per-session [`LiveUploadConfig`] (e.g. concurrency or retry backoff cap).
    pub fn set_upload_config(&self, config: LiveUploadConfig) {
        if let Ok(mut guard) = upload_state_for(self).lock() {
            guard.upload_config = config;
        }
    }

    /// Returns the active per-session [`LiveUploadConfig`].
    #[must_use]
    pub fn upload_config(&self) -> LiveUploadConfig {
        effective_upload_config(self)
    }

    /// Stages in-memory file bytes keyed by attachment path/name for subsequent
    /// [`HistoryBackend::send_message_extended`] calls when bytes are not on disk.
    pub fn stage_media_bytes(&self, key: impl Into<String>, bytes: Vec<u8>) {
        if let Ok(mut guard) = upload_state_for(self).lock() {
            guard.staged_media_bytes.insert(key.into(), bytes);
        }
    }

    /// Sets the target peer used by [`MediaBackend::forward_item`] from the media overlay.
    pub fn set_media_forward_target(&self, peer_id: Option<PeerId>) {
        if let Ok(mut guard) = upload_state_for(self).lock() {
            guard.media_forward_target = peer_id;
        }
    }

    /// Uploads raw `bytes` using `upload.saveFilePart` / `upload.saveBigFilePart` and returns
    /// the resulting [`UploadedFileResult`].
    pub fn upload_file_bytes(
        &self,
        file_name: impl Into<String>,
        bytes: Vec<u8>,
        config: LiveUploadConfig,
        cancel: &CancelToken,
        on_progress: impl FnMut(UploadProgress) + Send,
    ) -> Result<UploadedFileResult, UploadError> {
        let rpc = self.runtime().rpc().clone();
        let name = file_name.into();
        let cancel_clone = cancel.clone();
        block_on_runtime(self.runtime().tokio_handle(), async move {
            upload_file_bytes_async(
                &rpc,
                name,
                Arc::new(bytes),
                config,
                &cancel_clone,
                on_progress,
            )
            .await
        })
    }

    /// Sends an existing Telegram document (sticker, GIF or track) via `messages.sendMedia`
    /// using [`tl_types::InputMediaDocument`] with its existing `id`, `access_hash`, and
    /// `file_reference`, in the background (`Api::SendExistingDocument` in `api_sending.cpp:692`,
    /// which adds the local message first). `shown` is what the pending message shows.
    pub fn send_existing_document(
        &self,
        peer_id: PeerId,
        document: tl_enums::InputDocument,
        shown: HistoryMedia,
        update_stickersets_order: bool,
        options: SendMediaOptions,
    ) -> Result<HistoryMessage, String> {
        let media = tl_enums::InputMedia::Document(tl_types::InputMediaDocument {
            spoiler: false,
            id: document,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
            query: None,
        });
        self.queue_ready_media(peer_id, media, shown, update_stickersets_order, options)
    }

    /// The chat that media with these options goes to (the discussion group for comments), and the
    /// `reply_to` that puts it into its topic, comments or direct messages.
    fn media_destination(
        &self,
        peer_id: PeerId,
        options: &SendMediaOptions,
    ) -> Result<(PeerId, Option<tl_enums::InputReplyTo>), String> {
        self.check_place(options.thread)?;
        let quote = options.reply_quote.as_ref();
        Ok(match options.thread {
            None | Some(ThreadKey::Main(_)) => {
                let reply = self.read_session(|s| {
                    let answered = options.reply_to?;
                    Some(make_reply_to_message(answered.0, None, quote, s))
                });
                (peer_id, self.reply_at_home(to_data_peer(peer_id), reply))
            }
            thread => self.resolve_thread_send_target(peer_id, thread, options.reply_to, quote),
        })
    }

    /// Sends media the server needs no upload for.
    fn queue_ready_media(
        &self,
        peer_id: PeerId,
        media: tl_enums::InputMedia,
        shown: HistoryMedia,
        update_stickersets_order: bool,
        options: SendMediaOptions,
    ) -> Result<HistoryMessage, String> {
        let (target, reply) = self.media_destination(peer_id, &options)?;
        self.queue_media(MediaSend {
            kind: SubmitKind::Media,
            target,
            place: section_place(peer_id, options.thread, options.schedule_date),
            reply,
            media: MediaSource::Ready(Box::new(media)),
            shown,
            options,
            update_stickersets_order,
        })
    }

    /// Sends a contact with the caption of `options` (`ApiWrap::sendSharedContact`).
    pub(crate) fn send_contact(
        &self,
        peer_id: PeerId,
        contact: ContactAttachment,
        options: SendMediaOptions,
    ) -> Result<HistoryMessage, String> {
        let shown = HistoryMedia::Contact(contact.clone());
        self.queue_ready_media(peer_id, contact_input_media(contact), shown, false, options)
    }

    /// Uploads and sends a single typed media attachment via `messages.sendMedia`, reporting
    /// progress via [`HistoryBackend::pending_media_uploads`].
    pub fn send_uploaded_media(
        &mut self,
        peer_id: PeerId,
        media: OutgoingMedia,
        options: SendMediaOptions,
    ) -> Result<HistoryMessage, String> {
        self.send_uploaded_media_with_cancel(peer_id, media, options, CancelToken::new())
    }

    /// Same as [`Self::send_uploaded_media`], accepting a caller-controlled [`CancelToken`].
    pub fn send_uploaded_media_with_cancel(
        &mut self,
        peer_id: PeerId,
        media: OutgoingMedia,
        options: SendMediaOptions,
        cancel: CancelToken,
    ) -> Result<HistoryMessage, String> {
        let send = self.prepare_media_send(peer_id, media, &options, cancel)?;
        let send_res = block_on_runtime(self.runtime().tokio_handle(), send.request);

        match send_res {
            Ok(SentMedia { updates, seed }) => {
                finish_tracked_upload(&send.state, send.upload_id, None);
                let new_ids = self.apply_updates_to_session(&updates);
                let msg_id = new_ids.last().copied().unwrap_or(DataMsgId(0));
                if let Some(file) = seed {
                    crate::sent_media_cache::seed(self, to_data_peer(peer_id), msg_id, &file);
                }
                Ok(fallback_sent_history_message(
                    self,
                    peer_id,
                    msg_id,
                    &options.caption,
                    None,
                    options.silent,
                    options.schedule_date,
                ))
            }
            Err(err) => {
                finish_tracked_upload(&send.state, send.upload_id, Some(&err));
                self.bridge_state().notify_ui();
                Err(err)
            }
        }
    }

    /// Sends one media attachment the way tdesktop does (`ApiWrap::sendFile` -> `FileLoadTask`
    /// -> `Uploader`): the local message with the clock is stored and returned at once, the
    /// upload and `messages.sendMedia` run on the runtime, and the next history drain turns the
    /// local message into the server one ([`HistoryLiveUpdate::LocalMessageSent`]), marks it
    /// failed, or removes it when the upload was cancelled (TGB-3033). `shown` is the media
    /// the pending bubble shows until then. Upload progress and cancel stay in
    /// [`HistoryBackend::pending_media_uploads`] / [`HistoryBackend::cancel_media_upload`].
    pub(crate) fn send_uploaded_media_queued(
        &self,
        peer_id: PeerId,
        media: OutgoingMedia,
        options: SendMediaOptions,
        shown: HistoryMedia,
    ) -> Result<HistoryMessage, String> {
        let send = self.prepare_media_send(peer_id, media, &options, CancelToken::new())?;
        let data_peer = to_data_peer(peer_id);
        let local_id = self.sends.next_local_id();
        show_upload_in(&send.state, send.upload_id, local_id);
        let local_full = DataFullMsgId::new(data_peer, local_id);
        let caption = ui_text_to_data_text(&options.caption);
        let reply_to = options.reply_to.map(to_data_msg);
        let reply_quote = options.reply_quote.clone();
        let silent = options.silent;
        let effect_id = options.effect_id;
        let random_id = send.random_id;
        self.sends.set_local_media(local_full, shown.clone());
        let stored = self.write_session(move |s| {
            let mut local = tg_data::Message::new_text(
                data_peer,
                local_id,
                Some(s.self_peer_id()),
                now_unix_i32(),
                caption,
            );
            local
                .flags
                .insert(MessageFlags::OUTGOING | MessageFlags::BEING_SENT);
            local.flags.set(MessageFlags::SILENT, silent);
            local.effect_id = effect_id.map(tg_data::EffectId);
            local.reply_to = local_reply(s, data_peer, reply_to, reply_quote.as_ref());
            s.register_random_id(random_id, local_full);
            s.insert_message(local);
            s.message(local_full)
                .map(|m| message_to_history_message(s, m))
        });
        let Some(mut pending) = stored else {
            self.sends.take_local_media(local_full);
            finish_tracked_upload(&send.state, send.upload_id, Some("not stored"));
            return Err("sent message was not stored in session".to_owned());
        };
        pending.media = Some(shown.clone());

        let live = self.clone();
        let request = send.request;
        let finish = move |outcome: Result<SentMedia, String>| {
            let cancelled = send.cancel.is_cancelled();
            finish_tracked_upload(
                &send.state,
                send.upload_id,
                outcome.as_ref().err().map(String::as_str),
            );
            let resolution = match outcome {
                Ok(SentMedia { updates, seed }) => {
                    let sent_id = live.apply_updates_to_session(&updates).last().copied();
                    if let (Some(id), Some(file)) = (sent_id, seed) {
                        crate::sent_media_cache::seed(&live, data_peer, id, &file);
                    }
                    // A server message that did not replace the local one through
                    // `updateMessageID` still replaces it on screen.
                    live.write_session(move |s| {
                        s.unregister_random_id(random_id);
                        s.delete_messages(data_peer, &[local_id]);
                    });
                    live.sends.take_local_media(local_full);
                    let fallback = fallback_sent_history_message(
                        &live,
                        peer_id,
                        sent_id.unwrap_or(DataMsgId(0)),
                        &options.caption,
                        Some(shown),
                        silent,
                        options.schedule_date,
                    );
                    SendResolution {
                        peer: data_peer,
                        local_ids: vec![local_id],
                        outcome: Ok(SendMessageOutcome {
                            messages: Vec::new(),
                            updates: vec![updates],
                        }),
                        sent_ids: vec![sent_id],
                        effect_id,
                        fallback: vec![sent_id.map(|_| fallback)],
                        cancelled: false,
                        article: false,
                        reported: false,
                    }
                }
                Err(err) => {
                    live.write_session(move |s| {
                        s.unregister_random_id(random_id);
                        if cancelled {
                            // tdesktop destroys the item when its upload is cancelled.
                            s.delete_messages(data_peer, &[local_id]);
                        } else if let Some(msg) = s.message_mut(local_full) {
                            msg.flags.remove(MessageFlags::BEING_SENT);
                            msg.flags.insert(MessageFlags::SENDING_FAILED);
                        }
                    });
                    if cancelled {
                        live.sends.take_local_media(local_full);
                    }
                    SendResolution {
                        peer: data_peer,
                        local_ids: vec![local_id],
                        outcome: Err(err),
                        sent_ids: vec![None],
                        effect_id,
                        fallback: Vec::new(),
                        cancelled,
                        article: false,
                        reported: false,
                    }
                }
            };
            live.sends.push_resolution(resolution);
            live.bridge_state().mark_views_changed();
            live.bridge_state().notify_ui();
        };
        // Taken here, on the caller's thread, so the queue order is the order of the sends. A send that
        // waits for its turn holds no thread: there are 512, and reading the files needs one too.
        let mut in_flight = self.sends.begin_media_send();
        self.runtime().tokio_handle().spawn(async move {
            in_flight.previous().await;
            let outcome = request.await;
            let done = tokio::task::spawn_blocking(move || finish(outcome));
            if done.await.is_err() {
                warn!("a sent file was not put into its chat");
            }
            drop(in_flight);
        });
        self.bridge_state().notify_ui();
        Ok(pending)
    }

    /// Waits until the media sends started without waiting have finished. `false` after
    /// `limit`. For tests only.
    #[doc(hidden)]
    pub fn wait_media_sends(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while self.sends.media_sends_in_flight() > 0 {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    /// Registers the upload for progress and cancel and builds the request future that
    /// uploads `media` and sends it with `messages.sendMedia`. Nothing is sent before the
    /// future runs.
    fn prepare_media_send(
        &self,
        peer_id: PeerId,
        media: OutgoingMedia,
        options: &SendMediaOptions,
        cancel: CancelToken,
    ) -> Result<PreparedMediaSend, String> {
        let (target, reply_to) = self.media_destination(peer_id, options)?;
        let input_peer = resolve_input_peer_sync(self, target)
            .ok_or_else(|| "Peer not found in session.".to_owned())?;
        let send_as = options
            .send_as
            .and_then(|pid| resolve_input_peer_sync(self, pid));
        let entities = read_session_sync(self, |s| ui_text_to_tl_entities(&options.caption, s));

        let state_arc = upload_state_for(self);
        let total_bytes = media.total_upload_bytes();
        let display_name = media.display_name();
        // TGB-2998: the document seeds the media cache under the one the server returns.
        let seeds = crate::sent_media_cache::seeds(&media);
        let (upload_id, random_id) = {
            let mut guard = state_arc
                .lock()
                .map_err(|_| "upload state lock poisoned".to_owned())?;
            let uid = guard.next_upload_id;
            guard.next_upload_id = guard.next_upload_id.wrapping_add(1);
            let rid = guard.next_random_id();
            if total_bytes > 0 {
                guard.active_uploads.insert(
                    uid,
                    TrackedMediaUpload {
                        status: MediaUploadStatus {
                            upload_id: uid,
                            peer_id,
                            file_name: display_name,
                            uploaded_bytes: 0,
                            total_bytes,
                            failed: false,
                            cancelled: false,
                            msg_id: None,
                        },
                        cancel: cancel.clone(),
                        album: None,
                    },
                );
            }
            (uid, rid)
        };
        if total_bytes > 0 {
            self.bridge_state().notify_ui();
        }

        let cfg = effective_upload_config(self);
        let rpc = self.runtime().rpc().clone();
        let bridge = Arc::clone(self.bridge_state());
        let state_for_progress = Arc::clone(&state_arc);
        let caption_text = options.caption.text.clone();
        let silent = options.silent;
        let schedule_date = options.schedule_date;
        let effect = options.effect_id.map(|id| id as i64);
        let invert_media = options.invert_media;
        let clear_draft = options.clear_draft;
        let suggested_post = options
            .suggest
            .as_ref()
            .map(crate::layer233_extras::suggest_options_to_tl);
        let request_cancel = cancel.clone();

        let request = Box::pin(async move {
            let cancel = request_cancel;
            let prepared =
                upload_outgoing_media_async(&rpc, &input_peer, media, cfg, &cancel, |step| {
                    show_upload_step(&state_for_progress, upload_id, &step, &bridge);
                })
                .await
                .map_err(|e| e.to_string())?;

            let req = tl_fns::messages::SendMedia {
                silent,
                background: false,
                clear_draft,
                noforwards: false,
                update_stickersets_order: false,
                invert_media,
                allow_paid_floodskip: false,
                peer: input_peer,
                reply_to,
                media: prepared.input_media,
                message: caption_text,
                random_id,
                reply_markup: None,
                entities: (!entities.is_empty()).then_some(entities),
                schedule_date,
                schedule_repeat_period: None,
                send_as,
                quick_reply_shortcut: None,
                effect,
                allow_paid_stars: None,
                suggested_post,
            };
            let refs: Vec<&UploadedFileResult> = prepared.uploaded_files.iter().collect();
            let updates = invoke_with_upload_retry(&rpc, &req, &refs, cfg, &cancel).await?;
            // The main file is the last one, after its thumbnail and cover.
            let seed = prepared.uploaded_files.last().map(|f| f.source.clone());
            Ok(SentMedia {
                updates,
                seed: seed.filter(|_| seeds),
            })
        });
        Ok(PreparedMediaSend {
            state: state_arc,
            upload_id,
            random_id,
            cancel,
            request,
        })
    }

    /// Uploads a grouped album via `upload.save*FilePart` -> `messages.uploadMedia` ->
    /// `messages.sendMultiMedia`, matching `ApiWrap::uploadAlbumMedia` / `sendAlbumIfReady`.
    pub fn send_album(
        &mut self,
        peer_id: PeerId,
        items: Vec<AlbumUploadItem>,
        options: SendMediaOptions,
    ) -> Result<Vec<HistoryMessage>, String> {
        self.send_album_with_cancel(peer_id, items, options, CancelToken::new())
    }

    /// Same as [`Self::send_album`], accepting a caller-controlled [`CancelToken`].
    pub fn send_album_with_cancel(
        &mut self,
        peer_id: PeerId,
        mut items: Vec<AlbumUploadItem>,
        options: SendMediaOptions,
        cancel: CancelToken,
    ) -> Result<Vec<HistoryMessage>, String> {
        if items.is_empty() {
            return Err("Album must contain at least one item.".to_owned());
        }
        // Single-item album falls back to `messages.sendMedia`, matching `apiwrap.cpp:5648`.
        if items.len() == 1 {
            let item = items.remove(0);
            let mut single_opts = options;
            if let Some(cap) = item.caption {
                single_opts.caption = cap;
            }
            let sent =
                self.send_uploaded_media_with_cancel(peer_id, item.media, single_opts, cancel)?;
            return Ok(vec![sent]);
        }

        let input_peer = resolve_input_peer_sync(self, peer_id)
            .ok_or_else(|| "Peer not found in session.".to_owned())?;
        let send_as = options
            .send_as
            .and_then(|pid| resolve_input_peer_sync(self, pid));
        let quote = options.reply_quote.as_ref();
        let reply_to = read_session_sync(self, |s| {
            Some(make_reply_to_message(options.reply_to?.0, None, quote, s))
        });
        let reply_to = self.reply_at_home(to_data_peer(peer_id), reply_to);

        let has_per_item_caption = items.iter().any(|i| i.caption.is_some());
        let prepared_captions: Vec<(String, Vec<tl_enums::MessageEntity>)> =
            read_session_sync(self, |s| {
                items
                    .iter()
                    .enumerate()
                    .map(|(idx, item)| {
                        let text_ref = if let Some(ref cap) = item.caption {
                            cap
                        } else if !has_per_item_caption && idx == 0 {
                            &options.caption
                        } else {
                            return (String::new(), Vec::new());
                        };
                        (text_ref.text.clone(), ui_text_to_tl_entities(text_ref, s))
                    })
                    .collect()
            });

        let total_bytes: u64 = items.iter().map(|i| i.media.total_upload_bytes()).sum();
        let state_arc = upload_state_for(self);
        let (upload_id, random_ids) = {
            let mut guard = state_arc
                .lock()
                .map_err(|_| "upload state lock poisoned".to_owned())?;
            let uid = guard.next_upload_id;
            guard.next_upload_id = guard.next_upload_id.wrapping_add(1);
            let rids: Vec<i64> = items.iter().map(|_| guard.next_random_id()).collect();
            if total_bytes > 0 {
                guard.active_uploads.insert(
                    uid,
                    TrackedMediaUpload {
                        status: MediaUploadStatus {
                            upload_id: uid,
                            peer_id,
                            file_name: format!("Album ({} items)", items.len()),
                            uploaded_bytes: 0,
                            total_bytes,
                            failed: false,
                            cancelled: false,
                            msg_id: None,
                        },
                        cancel: cancel.clone(),
                        album: None,
                    },
                );
            }
            (uid, rids)
        };
        if total_bytes > 0 {
            self.bridge_state().notify_ui();
        }

        let cfg = effective_upload_config(self);
        let rpc = self.runtime().rpc().clone();
        let bridge = Arc::clone(self.bridge_state());
        let state_for_progress = Arc::clone(&state_arc);
        let silent = options.silent;
        let schedule_date = options.schedule_date;
        let effect = options.effect_id.map(|id| id as i64);
        let invert_media = options.invert_media;
        let clear_draft = options.clear_draft;

        let send_res: Result<tl_enums::Updates, String> =
            block_on_runtime(self.runtime().tokio_handle(), async move {
                let mut multi_media = Vec::with_capacity(items.len());

                for ((item, (cap_text, cap_entities)), random_id) in
                    items.into_iter().zip(prepared_captions).zip(random_ids)
                {
                    if cancel.is_cancelled() {
                        return Err("upload cancelled".to_owned());
                    }
                    let spoiler = item.media.is_spoiler();
                    let prepared = upload_outgoing_media_async(
                        &rpc,
                        &input_peer,
                        item.media,
                        cfg,
                        &cancel,
                        |step| match step {
                            // The bar counts the whole album, not this file.
                            UploadStep::Total(_) => {}
                            step => {
                                show_upload_step(&state_for_progress, upload_id, &step, &bridge)
                            }
                        },
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let upload_req = tl_fns::messages::UploadMedia {
                        business_connection_id: None,
                        peer: input_peer.clone(),
                        media: prepared.input_media,
                    };
                    let refs: Vec<&UploadedFileResult> = prepared.uploaded_files.iter().collect();
                    let uploaded_msg_media =
                        invoke_with_upload_retry(&rpc, &upload_req, &refs, cfg, &cancel).await?;
                    let reusable_media =
                        uploaded_message_media_to_input_media(uploaded_msg_media, spoiler)?;

                    multi_media.push(tl_enums::InputSingleMedia::InputSingleMedia(
                        tl_types::InputSingleMedia {
                            media: reusable_media,
                            random_id,
                            message: cap_text,
                            entities: (!cap_entities.is_empty()).then_some(cap_entities),
                        },
                    ));
                }

                let send_multi = tl_fns::messages::SendMultiMedia {
                    silent,
                    background: false,
                    clear_draft,
                    noforwards: false,
                    update_stickersets_order: false,
                    invert_media,
                    allow_paid_floodskip: false,
                    peer: input_peer,
                    reply_to,
                    multi_media,
                    schedule_date,
                    send_as,
                    quick_reply_shortcut: None,
                    effect,
                    allow_paid_stars: None,
                };
                invoke_with_upload_retry(&rpc, &send_multi, &[], cfg, &cancel).await
            });

        match send_res {
            Ok(updates) => {
                if let Ok(mut guard) = state_arc.lock() {
                    guard.active_uploads.remove(&upload_id);
                }
                let new_ids = self.apply_updates_to_session(&updates);
                if new_ids.is_empty() {
                    Ok(vec![fallback_sent_history_message(
                        self,
                        peer_id,
                        DataMsgId(0),
                        &options.caption,
                        None,
                        silent,
                        schedule_date,
                    )])
                } else {
                    Ok(new_ids
                        .into_iter()
                        .map(|mid| {
                            fallback_sent_history_message(
                                self,
                                peer_id,
                                mid,
                                &options.caption,
                                None,
                                silent,
                                schedule_date,
                            )
                        })
                        .collect())
                }
            }
            Err(err) => {
                if let Ok(mut guard) = state_arc.lock()
                    && let Some(entry) = guard.active_uploads.get_mut(&upload_id)
                {
                    if entry.cancel.is_cancelled() {
                        entry.status.cancelled = true;
                    } else {
                        entry.status.failed = true;
                    }
                }
                self.bridge_state().notify_ui();
                Err(err)
            }
        }
    }

    /// Forces a fresh `help.getTermsOfServiceUpdate` RPC and updates the cached ToS document.
    pub fn refresh_terms_of_service(&self) -> Result<TermsOfServiceData, String> {
        let rpc = self.runtime().rpc().clone();
        let resp = block_on_runtime(self.runtime().tokio_handle(), async move {
            with_rpc_timeout(UPLOAD_SEND_RPC_TIMEOUT, async move {
                rpc.invoke(&tl_fns::help::GetTermsOfServiceUpdate {}).await
            })
            .await
        })?;
        let now = now_unix_i32();
        let (data, expires) = match resp {
            tl_enums::help::TermsOfServiceUpdate::Empty(empty) => (
                TermsOfServiceData {
                    id: String::new(),
                    title: "Terms of Service".to_owned(),
                    body: String::new(),
                    min_age_confirm: None,
                    accepted: true,
                },
                empty.expires,
            ),
            tl_enums::help::TermsOfServiceUpdate::TermsOfServiceUpdate(upd) => {
                let tl_enums::help::TermsOfService::TermsOfService(tos) = upd.terms_of_service;
                let tl_enums::DataJSON::DataJSON(id_json) = tos.id;
                let min_age_confirm = tos.min_age_confirm.and_then(|v| u8::try_from(v).ok());
                (
                    TermsOfServiceData {
                        id: id_json.data,
                        title: "Terms of Service".to_owned(),
                        body: tos.text,
                        min_age_confirm,
                        accepted: false,
                    },
                    upd.expires,
                )
            }
        };
        let timeout = (expires.saturating_sub(now))
            .clamp(TERMS_UPDATE_TIMEOUT_MIN_SECS, TERMS_UPDATE_TIMEOUT_MAX_SECS);
        let next_check_unix = now.saturating_add(timeout);
        if let Ok(mut guard) = upload_state_for(self).lock() {
            guard.tos_cache = Some(CachedTermsOfService {
                data: data.clone(),
                next_check_unix,
            });
        }
        Ok(data)
    }

    /// Forwards the message of `item` to `to_peer` via `messages.forwardMessages`.
    pub fn forward_media_item_to_peer(
        &self,
        item: MediaRef,
        to_peer: PeerId,
        options: ForwardOptions,
    ) -> anyhow::Result<Vec<HistoryMessage>> {
        forward_media_item_impl(self, item, Some(to_peer), options)
    }

    #[cfg(test)]
    pub(crate) fn set_clipboard_test_sink(&self, sink: Option<ClipboardTestSink>) {
        if let Ok(mut guard) = upload_state_for(self).lock() {
            guard.clipboard_sink_override = sink;
        }
    }
}

// ============================================================================
// Delegation entry points called by `live/session.rs`
// ============================================================================

/// Whether the message belongs into a list of its own and not into the chat.
fn in_section(options: &SendMediaOptions) -> bool {
    !matches!(options.thread, None | Some(ThreadKey::Main(_)))
}

/// Sends one uploaded attachment from the compose box without waiting: with a pending bubble
/// (TGB-3033), or for a scheduled send into the scheduled section (TGB-3130).
fn send_single_media(
    shown: HistoryMedia,
    live: &mut LiveSession,
    peer_id: PeerId,
    media: OutgoingMedia,
    opts: SendMediaOptions,
) -> Result<HistoryMessage, String> {
    if in_section(&opts) {
        let item = album_queue::QueuedAlbumItem {
            media,
            caption: None,
            shown,
        };
        live.send_album_queued(peer_id, vec![item], opts)
    } else if opts.schedule_date.is_some() {
        live.send_scheduled_media_queued(peer_id, media, opts, shown)
    } else {
        live.send_uploaded_media_queued(peer_id, media, opts, shown)
    }
}

/// What a pending message shows: the name of the file, not where it is on this computer.
fn without_folder(mut media: HistoryMedia) -> HistoryMedia {
    if let HistoryMedia::Document(DocumentAttachment { file_name, .. })
    | HistoryMedia::Photo(PhotoAttachment { file_name, .. })
    | HistoryMedia::Video(VideoAttachment { file_name, .. }) = &mut media
    {
        *file_name = file_basename(file_name, "");
    }
    media
}

/// Handles `HistoryBackend::send_message_extended` when `request.media.is_some()`.
pub(super) fn send_history_media_extended(
    live: &mut LiveSession,
    peer_id: PeerId,
    request: SendMessageExtended,
) -> Result<HistoryMessage, String> {
    let Some(media) = request.media else {
        return Err("send_history_media_extended called without media".to_owned());
    };
    if request.ttl_seconds.is_some_and(|ttl| ttl > 0)
        && !matches!(
            media,
            HistoryMedia::Photo(_) | HistoryMedia::Video(_) | HistoryMedia::RoundVideo(_)
        )
    {
        // It would stay for ever, and the person chose that it does not.
        return Err("Only a photo or a video can be sent with a timer.".to_owned());
    }
    let opts = SendMediaOptions {
        caption: request.text,
        reply_to: request.reply_to,
        reply_quote: request.reply_quote,
        silent: request.silent,
        schedule_date: request.schedule_date,
        send_as: request.send_as,
        effect_id: request.effect_id,
        invert_media: request.caption_above,
        clear_draft: request.clear_draft,
        thread: request.thread_key,
        suggest: request.suggest,
    };
    let files = FilesOnDisk {
        contents: &request.contents,
        side_limit: tg_chat::media_prepare::photo_side_limit(request.large_photos) as u32,
        spoiler: request.spoiler,
        ttl_seconds: request.ttl_seconds,
    };
    let mut videos = request.videos;
    if !request.more_files.is_empty() {
        let mut items = Vec::with_capacity(request.more_files.len() + 1);
        for shown in std::iter::once(media).chain(request.more_files) {
            let HistoryMedia::Document(doc) = &shown else {
                return Err("Only files can be grouped with files.".to_owned());
            };
            items.push(album_queue::QueuedAlbumItem {
                media: files.document(live, doc, &mut videos)?,
                caption: None,
                shown: without_folder(shown),
            });
        }
        return live.send_album_queued(peer_id, items, opts);
    }

    let req_ttl_seconds = request.ttl_seconds;
    let req_spoiler = request.spoiler;
    let spoilers = request.spoilers;
    let req_round_video_path = request.round_video_path.clone();
    let req_voice_ogg = request.voice_ogg.filter(|bytes| !bytes.is_empty());
    let shown = without_folder(media.clone());

    match media {
        HistoryMedia::Photo(photo) => {
            let thumb = photo.stripped_thumb.as_deref();
            let media = files.photo(live, &photo.file_name, thumb, "photo.jpg")?;
            send_single_media(shown, live, peer_id, media, opts)
        }
        HistoryMedia::Document(doc) => {
            let media = files.document(live, &doc, &mut videos)?;
            send_single_media(shown, live, peer_id, media, opts)
        }
        HistoryMedia::Video(video) => {
            if guess_mime_from_filename(&video.file_name) == "image/gif" {
                let outgoing = OutgoingMedia::Gif {
                    bytes: resolve_source_for_attachment(live, &video.file_name, None)?,
                    file_name: file_basename(&video.file_name, "animation.gif"),
                    mime_type: "image/gif".to_owned(),
                    width: video.width,
                    height: video.height,
                    duration_secs: None,
                    thumb_bytes: None,
                    spoiler: req_spoiler,
                    ttl_seconds: req_ttl_seconds,
                };
                return send_single_media(shown, live, peer_id, outgoing, opts);
            }
            if let Some(mut local) = local_video(live, &video.file_name, &mut videos, req_spoiler) {
                local.ttl_seconds = req_ttl_seconds;
                if video.is_gif {
                    local.video.as_gif = Some(true);
                }
                let outgoing = OutgoingMedia::LocalVideo(Box::new(local));
                return send_single_media(shown, live, peer_id, outgoing, opts);
            }
            let cover = videos.pop().and_then(|v| v.cover_jpeg);
            let bytes = resolve_source_for_attachment(live, &video.file_name, None)?;
            let name = file_basename(
                &video.file_name,
                if video.is_gif {
                    "animation.mp4"
                } else {
                    "video.mp4"
                },
            );
            let outgoing = if video.is_gif {
                OutgoingMedia::Gif {
                    bytes,
                    file_name: name,
                    mime_type: "video/mp4".to_owned(),
                    width: video.width,
                    height: video.height,
                    duration_secs: Some(f64::from(video.duration_secs)),
                    thumb_bytes: video.stripped_thumb,
                    spoiler: req_spoiler,
                    ttl_seconds: req_ttl_seconds,
                }
            } else {
                OutgoingMedia::Video {
                    bytes,
                    file_name: name,
                    mime_type: "video/mp4".to_owned(),
                    width: video.width,
                    height: video.height,
                    duration_secs: f64::from(video.duration_secs),
                    supports_streaming: true,
                    nosound: false,
                    round_message: false,
                    thumb_bytes: video.stripped_thumb,
                    video_cover_bytes: cover,
                    spoiler: req_spoiler,
                    ttl_seconds: req_ttl_seconds,
                }
            };
            send_single_media(shown, live, peer_id, outgoing, opts)
        }
        HistoryMedia::Voice(voice) => {
            // The recorder hands over the encoded file (`sendVoiceMessage(result.bytes, ..)`);
            // bytes staged under "voice.ogg" remain the fallback for programmatic sends.
            let bytes = match req_voice_ogg {
                Some(bytes) => bytes,
                None => staged_bytes(live, "voice.ogg")
                    .ok_or("no file bytes available for attachment 'voice.ogg'")?,
            };
            send_single_media(
                shown,
                live,
                peer_id,
                OutgoingMedia::Voice {
                    bytes,
                    file_name: "voice.ogg".to_owned(),
                    duration_secs: voice.duration_secs as i32,
                    waveform_5bit: voice.waveform_5bit,
                },
                opts,
            )
        }
        HistoryMedia::Sticker(sticker) => {
            let fallback =
                (!sticker.lottie_json.is_empty()).then_some(sticker.lottie_json.as_bytes());
            let key = format!("sticker_{}", sticker.sticker_id);
            let bytes = staged_bytes(live, &key)
                .or_else(|| fallback.map(<[u8]>::to_vec))
                .ok_or_else(|| format!("no file bytes available for attachment '{key}'"))?;
            let is_lottie = !sticker.lottie_json.is_empty();
            send_single_media(
                shown,
                live,
                peer_id,
                OutgoingMedia::Sticker {
                    bytes,
                    file_name: if is_lottie {
                        "sticker.tgs".to_owned()
                    } else {
                        "sticker.webp".to_owned()
                    },
                    mime_type: if is_lottie {
                        "application/x-tgsticker".to_owned()
                    } else {
                        "image/webp".to_owned()
                    },
                    width: sticker.width,
                    height: sticker.height,
                    alt_emoji: sticker.emoji,
                },
                opts,
            )
        }
        HistoryMedia::RoundVideo(rv) => {
            let source_key = req_round_video_path
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("round_video.mp4");
            let bytes = resolve_source_for_attachment(live, source_key, None)?;
            send_single_media(
                shown,
                live,
                peer_id,
                OutgoingMedia::Video {
                    bytes,
                    file_name: "round_video.mp4".to_owned(),
                    mime_type: "video/mp4".to_owned(),
                    width: 384,
                    height: 384,
                    duration_secs: f64::from(rv.duration_secs),
                    supports_streaming: true,
                    nosound: false,
                    round_message: true,
                    thumb_bytes: None,
                    video_cover_bytes: None,
                    spoiler: false,
                    ttl_seconds: req_ttl_seconds,
                },
                opts,
            )
        }
        HistoryMedia::Album(album_items) => {
            let mut upload_items = Vec::with_capacity(album_items.len());
            for item in album_items {
                let spoiler = req_spoiler || spoilers.contains(&item.label);
                let is_video = item.video_duration_secs.is_some();
                let local = is_video
                    .then(|| local_video(live, &item.label, &mut videos, spoiler))
                    .flatten();
                // The preview is no replacement for a video that is gone.
                let thumb = item.stripped_thumb.as_deref().filter(|_| !is_video);
                let bytes = match files.content(&item.label) {
                    Some(content) => content,
                    None => resolve_source_for_attachment(live, &item.label, thumb)?,
                };
                let name = file_basename(&item.label, "album_item.jpg");
                let size_bytes = bytes.size();
                let shown = match item.video_duration_secs {
                    Some(duration_secs) => {
                        HistoryMedia::Video(tg_app_core::history::backend::VideoAttachment {
                            width: item.width,
                            height: item.height,
                            duration_secs,
                            size_bytes,
                            is_gif: false,
                            stripped_thumb: item.stripped_thumb.clone(),
                            fallback_rgb: item.fallback_rgb,
                            file_name: item.label.clone(),
                        })
                    }
                    None => HistoryMedia::Photo(tg_app_core::history::backend::PhotoAttachment {
                        width: item.width,
                        height: item.height,
                        stripped_thumb: item.stripped_thumb.clone(),
                        fallback_rgb: item.fallback_rgb,
                        file_name: item.label.clone(),
                        size_bytes,
                    }),
                };
                let media = if let Some(local) = local {
                    OutgoingMedia::LocalVideo(Box::new(LocalVideo {
                        in_album: true,
                        ..local
                    }))
                } else if let Some(dur) = item.video_duration_secs {
                    OutgoingMedia::Video {
                        bytes,
                        file_name: name,
                        mime_type: "video/mp4".to_owned(),
                        width: item.width,
                        height: item.height,
                        duration_secs: f64::from(dur),
                        supports_streaming: true,
                        nosound: false,
                        round_message: false,
                        thumb_bytes: item.stripped_thumb,
                        video_cover_bytes: None,
                        spoiler,
                        ttl_seconds: None,
                    }
                } else {
                    let thumb = item.stripped_thumb.as_deref();
                    let files = FilesOnDisk { spoiler, ..files };
                    files.photo(live, &item.label, thumb, "album_item.jpg")?
                };
                upload_items.push(album_queue::QueuedAlbumItem {
                    media,
                    caption: None,
                    shown: without_folder(shown),
                });
            }
            live.send_album_queued(peer_id, upload_items, opts)
        }
        HistoryMedia::Location(loc) => {
            live.queue_ready_media(peer_id, location_input_media(loc), shown, false, opts)
        }
        HistoryMedia::Contact(c) => {
            live.queue_ready_media(peer_id, contact_input_media(c), shown, false, opts)
        }
        HistoryMedia::Poll(poll) => {
            let create = tg_app_core::history::sections_model::CreatePollRequest {
                question: poll.question,
                options: poll.options.iter().map(|o| o.text.clone()).collect(),
                is_anonymous: poll.is_anonymous,
                multiple_choice: poll.multiple_choice,
                is_quiz: poll.is_quiz,
                correct_option: poll.options.iter().position(|o| o.correct),
                explanation: poll.explanation,
                silent: opts.silent,
                schedule_date: opts.schedule_date,
            };
            HistoryBackend::send_poll(live, peer_id, None, create)
        }
        HistoryMedia::Game(_) => {
            Err("Sending bot game media directly is not supported.".to_owned())
        }
        HistoryMedia::TodoList(_) => {
            Err("Checklists are sent through the checklist box (create_todo_list).".to_owned())
        }
        HistoryMedia::Widget(_) => {
            Err("Sending HTML widget media directly is not supported.".to_owned())
        }
        HistoryMedia::Story(_)
        | HistoryMedia::Giveaway(_)
        | HistoryMedia::GiveawayResults(_)
        | HistoryMedia::VideoStream(_) => {
            Err("Sending this attachment type directly from history is not supported.".to_owned())
        }
    }
}

/// Returns active outgoing media uploads for `peer_id`.
pub(super) fn pending_media_uploads_for(
    live: &LiveSession,
    peer_id: PeerId,
) -> Vec<MediaUploadStatus> {
    upload_state_for(live)
        .lock()
        .map(|guard| {
            let mut out: Vec<MediaUploadStatus> = guard
                .active_uploads
                .values()
                .filter(|u| u.status.peer_id == peer_id)
                .map(|u| u.status.clone())
                .collect();
            out.sort_by_key(|s| s.upload_id);
            out
        })
        .unwrap_or_default()
}

/// Cancels an active media upload by `upload_id`.
pub(super) fn cancel_media_upload_by_id(live: &LiveSession, upload_id: u64) -> bool {
    album_queue::cancel_upload(live, upload_id)
}

/// Registers an active synthetic upload entry on `live` for UI/cancellation tests.
#[doc(hidden)]
pub fn register_test_upload_for(
    live: &LiveSession,
    peer_id: PeerId,
    file_name: impl Into<String>,
    uploaded_bytes: u64,
    total_bytes: u64,
) -> (u64, CancelToken) {
    let cancel = CancelToken::new();
    let state_arc = upload_state_for(live);
    let uid = {
        let mut guard = state_arc.lock().expect("lock upload state");
        let uid = guard.next_upload_id;
        guard.next_upload_id = guard.next_upload_id.wrapping_add(1);
        guard.active_uploads.insert(
            uid,
            TrackedMediaUpload {
                status: MediaUploadStatus {
                    upload_id: uid,
                    peer_id,
                    file_name: file_name.into(),
                    uploaded_bytes,
                    total_bytes,
                    failed: false,
                    cancelled: false,
                    msg_id: None,
                },
                cancel: cancel.clone(),
                album: None,
            },
        );
        uid
    };
    live.bridge_state().notify_ui();
    (uid, cancel)
}

/// Fetches or returns cached Terms of Service via `help.getTermsOfServiceUpdate`.
pub(super) fn fetch_terms_of_service(live: &LiveSession) -> TermsOfServiceData {
    let now = now_unix_i32();
    if let Ok(guard) = upload_state_for(live).lock()
        && let Some(ref cached) = guard.tos_cache
        && now < cached.next_check_unix
    {
        return cached.data.clone();
    }
    match live.refresh_terms_of_service() {
        Ok(data) => data,
        Err(err) => {
            warn!(error = %err, "help.getTermsOfServiceUpdate failed");
            // Cache a short backoff so 60fps UI frames don't spam the RPC on error.
            let fallback = TermsOfServiceData {
                id: String::new(),
                title: "Terms of Service".to_owned(),
                body: String::new(),
                min_age_confirm: None,
                accepted: true,
            };
            if let Ok(mut guard) = upload_state_for(live).lock() {
                guard.tos_cache = Some(CachedTermsOfService {
                    data: fallback.clone(),
                    next_check_unix: now.saturating_add(TERMS_UPDATE_TIMEOUT_MIN_SECS),
                });
            }
            fallback
        }
    }
}

/// Accepts a Terms of Service revision via `help.acceptTermsOfService`.
pub(super) fn accept_terms_of_service(live: &mut LiveSession, tos_id: &str) -> Result<(), String> {
    let effective_id = if !tos_id.trim().is_empty() {
        tos_id.to_owned()
    } else if let Ok(guard) = upload_state_for(live).lock()
        && let Some(ref cached) = guard.tos_cache
        && !cached.data.id.is_empty()
    {
        cached.data.id.clone()
    } else {
        return Err("Terms of Service ID is empty.".to_owned());
    };

    let req = tl_fns::help::AcceptTermsOfService {
        id: tl_enums::DataJSON::DataJSON(tl_types::DataJSON { data: effective_id }),
    };
    let rpc = live.runtime().rpc().clone();
    let accepted = block_on_runtime(live.runtime().tokio_handle(), async move {
        with_rpc_timeout(
            UPLOAD_SEND_RPC_TIMEOUT,
            async move { rpc.invoke(&req).await },
        )
        .await
    })?;
    if !accepted {
        return Err("Server rejected Terms of Service acceptance.".to_owned());
    }
    if let Ok(mut guard) = upload_state_for(live).lock()
        && let Some(ref mut cached) = guard.tos_cache
    {
        cached.data.accepted = true;
        cached.next_check_unix = 0;
    }
    live.bridge_state().notify_ui();
    Ok(())
}

/// Decodes raw image bytes into top-down RGBA8 `(width, height, rgba_bytes)` applying
/// `rotation_degrees`, enforcing [`tg_media::image::READ_BYTES_LIMIT`] and
/// [`tg_media::image::READ_MAX_AREA`] before pixel decoding.
pub fn decode_image_for_clipboard(
    bytes: &[u8],
    rotation_degrees: i32,
) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    let decoded = tg_media::image::read_image(tg_media::image::ReadArgs {
        content: bytes.to_vec(),
        ..Default::default()
    })
    .map_err(|e| anyhow!("failed to decode media image for clipboard: {e}"))?;
    let rgba = if rotation_degrees % 360 != 0 {
        transform_dynamic_image(
            &image::DynamicImage::ImageRgba8(decoded.image),
            rotation_degrees,
            false,
            false,
        )
        .to_rgba8()
    } else {
        decoded.image
    };
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err(anyhow!("decoded media image has zero dimensions"));
    }
    Ok((width, height, rgba.into_raw()))
}

/// Copies an RGBA8 image into the OS clipboard using `arboard`.
pub fn copy_rgba_to_clipboard(width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| anyhow!("clipboard image dimensions overflow"))?;
    if rgba.len() != expected {
        return Err(anyhow!(
            "clipboard RGBA buffer length mismatch: expected {expected}, got {}",
            rgba.len()
        ));
    }
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| anyhow!("failed to open OS clipboard: {e}"))?;
    clipboard
        .set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: Cow::Borrowed(rgba),
        })
        .map_err(|e| anyhow!("failed to write image to OS clipboard: {e}"))
}

/// Downloads, decodes, and copies the media of `item_ref` to the OS clipboard.
pub(super) fn copy_media_item_to_clipboard(
    live: &LiveSession,
    item_ref: MediaRef,
) -> anyhow::Result<()> {
    let item = live.get_item(item_ref);
    if let Some(ref meta) = item
        && !meta.allows_save
    {
        return Err(anyhow!("Saving or copying this media is restricted."));
    }
    let bytes = live.load_bytes(item_ref.id)?;
    let rotation = item.map_or(0, |m| m.rotation_degrees);
    let (width, height, rgba) = decode_image_for_clipboard(&bytes, rotation)?;
    put_on_clipboard(live, width, height, &rgba)
}

/// Copies the picture the media viewer shows, if the message lets its media out.
pub(super) fn copy_picture_to_clipboard(
    live: &LiveSession,
    item_ref: MediaRef,
    picture: &image::RgbaImage,
) -> anyhow::Result<()> {
    if live
        .get_item(item_ref)
        .is_some_and(|item| !item.allows_save)
    {
        return Err(anyhow!("Saving or copying this media is restricted."));
    }
    put_on_clipboard(live, picture.width(), picture.height(), picture.as_raw())
}

fn put_on_clipboard(
    live: &LiveSession,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> anyhow::Result<()> {
    let override_sink = upload_state_for(live)
        .lock()
        .ok()
        .and_then(|g| g.clipboard_sink_override.clone());
    if let Some(sink) = override_sink {
        return sink(width, height, rgba);
    }
    copy_rgba_to_clipboard(width, height, rgba)
}

/// Forwards the message of `item_ref` from the media overlay via `messages.forwardMessages`, in the
/// background.
pub(super) fn forward_media_item(
    live: &LiveSession,
    item_ref: MediaRef,
    explicit_target: Option<PeerId>,
) -> anyhow::Result<()> {
    let _ = forward_media_item_impl(live, item_ref, explicit_target, ForwardOptions::default())?;
    Ok(())
}

fn forward_media_item_impl(
    live: &LiveSession,
    item_ref: MediaRef,
    explicit_target: Option<PeerId>,
    options: ForwardOptions,
) -> anyhow::Result<Vec<HistoryMessage>> {
    let meta = live
        .get_item(item_ref)
        .ok_or_else(|| anyhow!("media item {} is not loaded in session", item_ref.id.0))?;
    if !meta.allows_forward {
        return Err(anyhow!("Forwarding this media is restricted."));
    }

    let target_peer = explicit_target
        .or_else(|| {
            upload_state_for(live)
                .lock()
                .ok()
                .and_then(|g| g.media_forward_target)
        })
        .unwrap_or_else(|| read_session_sync(live, |s| from_data_peer_id(s.self_peer_id())));

    live.forward_messages_extended(
        PeerId(item_ref.peer_id),
        &[MsgId(item_ref.msg_id)],
        target_peer,
        options.into(),
    )
    .map_err(|e| anyhow!(e))
}

#[inline]
const fn from_data_peer_id(peer: DataPeerId) -> PeerId {
    from_data_peer(peer)
}

/// Applies `users` and `chats` from an RPC response into `session` (helper for story/upload callers).
#[allow(dead_code)]
pub(crate) fn apply_users_and_chats_sync(
    live: &LiveSession,
    users: &[tl_enums::User],
    chats: &[tl_enums::Chat],
) {
    if users.is_empty() && chats.is_empty() {
        return;
    }
    let lock = live.runtime().session();
    if let Ok(mut guard) = lock.try_write() {
        apply_tl_users_and_chats(&mut guard, users, chats);
        return;
    }
    let arc = Arc::clone(lock);
    let users_owned = users.to_vec();
    let chats_owned = chats.to_vec();
    block_on_runtime(live.runtime().tokio_handle(), async move {
        let mut guard = arc.write().await;
        apply_tl_users_and_chats(&mut guard, &users_owned, &chats_owned);
    });
}

#[cfg(test)]
mod sec2c_tests {
    use super::*;

    fn encode_1bit_gray_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::One);
            let mut writer = encoder.write_header().expect("png header");
            let row_bytes = (width as usize).div_ceil(8);
            let mut stream = writer.stream_writer().expect("png stream writer");
            let row = vec![0_u8; row_bytes];
            for _ in 0..height {
                std::io::Write::write_all(&mut stream, &row).expect("write png row");
            }
            stream.finish().expect("finish png");
        }
        out
    }

    #[test]
    fn sec2c_w5_decode_image_for_clipboard_rejects_oversized_pixel_dimensions() {
        // 12_100 * 9_100 = 110_110_000 pixels > tg_media::image::READ_MAX_AREA (108_576_768).
        let oversized_png = encode_1bit_gray_png(12_100, 9_100);
        let err = decode_image_for_clipboard(&oversized_png, 0)
            .expect_err("oversized clipboard image must be rejected before pixel decode");
        let msg = err.to_string().to_ascii_lowercase();
        assert!(
            msg.contains("limit") || msg.contains("area"),
            "expected area limit error, got: {err}"
        );

        // Small image with 90-degree rotation still decodes cleanly.
        let small_png = encode_1bit_gray_png(8, 4);
        let (w, h, rgba) =
            decode_image_for_clipboard(&small_png, 90).expect("small clipboard image must decode");
        assert_eq!((w, h), (4, 8));
        assert_eq!(rgba.len(), 4 * 8 * 4);
    }
}
