//! Telegram Stories UI subsystem for `tg-app`.
//!
//! Port origin:
//! - `Telegram/SourceFiles/media/stories/media_stories_view.cpp` &
//!   `media_stories_{controller,header,slider,caption_full_view,reply,reactions,recent_views,sibling,share,stealth}.cpp`
//! - `Telegram/SourceFiles/dialogs/ui/dialogs_stories_list.cpp` & `dialogs_stories_content.cpp`
//!
//! Exposes [`StoriesStrip`] (ready for `dialogs/` to embed at the top of the chat list),
//! [`StoryViewerOverlay`] (fullscreen viewer over the window), [`StoriesBackend`] +
//! [`MockStoriesBackend`], and [`AppStoriesHost`] (minimal runtime hook for `app.rs`).

pub mod areas;
pub use tg_app_core::stories::backend;
pub mod boxes;
pub mod compose;
pub mod layout;
pub mod media_loader;
pub mod mock;
mod saved_drafts;
#[cfg(test)]
mod snap_w7;
pub mod strip;
#[cfg(test)]
mod tests_saved_drafts;
#[cfg(test)]
mod tests_w7_strip;
pub mod viewer;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tg_data::{FullStoryId, PeerId, TimeId};
use tg_stories::{StoriesContext, StoriesStore};

pub use areas::{format_url_badge, paint_story_areas, reaction_display_text};
pub use backend::{
    DEFAULT_STORY_PERIOD_SECS, EditStoryRequest, PeerProfile, ReportedStoryRecord,
    STORY_PERIOD_OPTIONS, SendStoryRequest, SentStoryReply, ShareTarget, SharedStoryRecord,
    StoriesBackend, StoriesPosting, StoryDraft, StoryMediaAreasInput, StoryMediaAsset,
    StoryPrivacyInput, StoryUploadMedia, UPLOAD_CANCELLED,
};
pub use boxes::{StoryModalBox, StoryModalOutcome, ViewsFilter, filter_story_views};
pub use compose::{
    MediaAreaEditorKind, PrivacyPeerListKind, STORY_CAPTION_LIMIT_DEFAULT,
    STORY_CAPTION_LIMIT_PREMIUM, SendStoryBox, SendStoryOutcome, StoryDraftsBox,
    StoryDraftsOutcome, StoryPrivacyBox, StoryPrivacyOutcome, format_story_period,
    load_story_media_from_path, parse_story_caption_entities, privacy_mode_label,
};
pub use layout::{
    HeaderLayout, STORIES_MAX_HEIGHT, STORIES_MAX_WIDTH, STORIES_RADIUS, SiblingCardLayout,
    SliderSegmentRect, StoriesStripMetrics, StripRenderLayout, ViewerLayout, argb_u32_to_color32,
    choose_weather_fg, compute_slider_segments, compute_strip_layout, format_compact_count,
    format_story_timestamp, format_temperature, project_area_rect, ring_segment_arc_angles,
    rotated_rect_corners, rotated_rounded_rect_points,
};
pub use media_loader::{
    DecodedRgba, StoryMediaCache, StoryVideoPlayback, decode_photo_via_tg_media,
    video_frame_to_color_image,
};
pub use mock::{GradientPreset, MockStoriesBackend, generate_gradient_story_png, mock_peers};
pub use strip::{
    StoriesSearchSlot, StoriesStrip, StoriesStripAction, StoriesStripFrame, StripPage,
    format_tooltip_summary, paint_avatar_circle,
};
pub use viewer::{
    HOLD_TO_PAUSE_THRESHOLD_MS, QUICK_REACTIONS, StoryViewerOverlay, format_reply_placeholder,
};

use compose::UnsentEdit;
use saved_drafts::DraftsFolder;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::ui_toast::Notes;
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};
use tg_lang::tr;

/// How long a story link waits for the server.
const LINK_WAITS: std::time::Duration = std::time::Duration::from_secs(15);

/// A story link that was opened before the story is here.
struct WaitingLink {
    peer: PeerId,
    story: Option<i32>,
    since: Instant,
    /// What was open at the click: something opened since counts more.
    before: (u64, u64),
}

/// Self-contained stories host wiring [`StoriesStore`], [`StoriesStrip`], [`StoryViewerOverlay`],
/// [`SendStoryBox`], [`StoryDraftsBox`], [`StoryMediaCache`], and a [`StoriesBackend`] into
/// [`crate::app::TgforkApp`] with a minimal footprint in `app.rs`.
pub struct AppStoriesHost {
    started_at: Instant,
    store: StoriesStore,
    backend: Box<dyn StoriesBackend>,
    strip: StoriesStrip,
    viewer: StoryViewerOverlay,
    composer: Option<SendStoryBox>,
    drafts_box: Option<StoryDraftsBox>,
    drafts: Vec<StoryDraft>,
    next_draft_id: u64,
    /// The working folder, where the drafts are kept; without one they end with the program.
    drafts_root: Option<PathBuf>,
    drafts_loaded: bool,
    /// Notes of one moment are shown one after the other.
    notes: Notes,
    /// The audience of the last story, for the next one (`stories.privacy`).
    last_audience: Option<StoryPrivacyInput>,
    media_cache: StoryMediaCache,
    last_strip_rect: Option<egui::Rect>,
    /// Whether [`Self::sync_add_story_button_hidden`] loaded the persisted pref yet.
    add_story_pref_loaded: bool,
    /// What the server was asked for.
    work: ViewWork<Self>,
    /// Counts the composers that were opened: an answer belongs to the one that asked.
    composer_number: u64,
    waiting_link: Option<WaitingLink>,
    /// Changes of stories that were not saved, until the story is edited again.
    unsent_edits: HashMap<FullStoryId, UnsentEdit>,
    /// Changes that wait for an older one of the same story: two requests at a time may arrive in
    /// the other order, and the older text would stay.
    waiting_edits: Vec<WaitingEdit>,
    /// What the uploads that are on their way or failed are for, by their numbers.
    uploads: HashMap<u64, UploadOf>,
    /// The upload the question is about.
    stop_question: Option<u64>,
    /// Posting needs Telegram Premium: its page is asked for.
    wants_premium: bool,
    page: Option<StripPage>,
}

impl HasWork for AppStoriesHost {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }
}

/// How long a note is shown.
pub(crate) const NOTE_SECS: f64 = 3.2;

/// What an upload is for.
enum UploadOf {
    /// A new story, and the draft with the same in it: it goes when the story is posted.
    Story { draft: Option<u64> },
    /// Changes of a story, and what was sent.
    Edit(FullStoryId, Option<Box<StoryDraft>>),
}

/// A change of a story that goes out when the one before it has its answer.
struct WaitingEdit {
    story: FullStoryId,
    upload: u64,
    /// The composer it is from.
    composer: u64,
    request: EditStoryRequest,
}

fn upload_key(upload: u64) -> String {
    format!("upload {upload}")
}

impl Default for AppStoriesHost {
    fn default() -> Self {
        Self::new()
    }
}

impl AppStoriesHost {
    /// Initializes the stories host with [`MockStoriesBackend`] and loads initial strips.
    #[must_use]
    pub fn new() -> Self {
        let now_secs = current_unix_secs();
        let mut mock = MockStoriesBackend::new(now_secs);
        let mut store = StoriesStore::new(mock.self_peer_id());
        mock.bootstrap_store(&mut store, now_secs);
        Self {
            started_at: Instant::now(),
            store,
            backend: Box::new(mock),
            strip: StoriesStrip::new(),
            viewer: StoryViewerOverlay::new(),
            composer: None,
            drafts_box: None,
            drafts: Vec::new(),
            next_draft_id: 1,
            drafts_root: None,
            drafts_loaded: false,
            notes: Notes::default(),
            last_audience: None,
            media_cache: StoryMediaCache::new(),
            last_strip_rect: None,
            add_story_pref_loaded: false,
            work: ViewWork::default(),
            composer_number: 0,
            waiting_link: None,
            unsent_edits: HashMap::new(),
            waiting_edits: Vec::new(),
            uploads: HashMap::new(),
            stop_question: None,
            wants_premium: false,
            page: None,
        }
    }

    /// Initializes the stories host with a custom [`StoriesBackend`] and [`StoriesStore`].
    #[must_use]
    pub fn with_backend(store: StoriesStore, backend: Box<dyn StoriesBackend>) -> Self {
        Self {
            started_at: Instant::now(),
            store,
            backend,
            strip: StoriesStrip::new(),
            viewer: StoryViewerOverlay::new(),
            composer: None,
            drafts_box: None,
            drafts: Vec::new(),
            next_draft_id: 1,
            drafts_root: None,
            drafts_loaded: false,
            notes: Notes::default(),
            last_audience: None,
            media_cache: StoryMediaCache::new(),
            last_strip_rect: None,
            add_story_pref_loaded: false,
            work: ViewWork::default(),
            composer_number: 0,
            waiting_link: None,
            unsent_edits: HashMap::new(),
            waiting_edits: Vec::new(),
            uploads: HashMap::new(),
            stop_question: None,
            wants_premium: false,
            page: None,
        }
    }

    /// Returns a reference to the [`StoriesStore`].
    #[must_use]
    pub const fn store(&self) -> &StoriesStore {
        &self.store
    }

    /// Returns a mutable reference to the [`StoriesStore`].
    pub fn store_mut(&mut self) -> &mut StoriesStore {
        &mut self.store
    }

    /// Returns a reference to the [`StoriesStrip`] widget.
    #[must_use]
    pub const fn strip(&self) -> &StoriesStrip {
        &self.strip
    }

    /// Returns a mutable reference to the [`StoriesStrip`] widget.
    pub fn strip_mut(&mut self) -> &mut StoriesStrip {
        &mut self.strip
    }

    /// Sets where story videos play their sound: the app's mixer, shared with the media viewer
    /// (`AudioPlayerBar::video_sound_output`). Call it every frame like
    /// `MediaOverlayWidget::set_video_sound_output`; it is cheap when nothing changed.
    pub fn set_video_sound_output(&mut self, output: Option<crate::media::VideoSoundOutput>) {
        self.media_cache.set_video_sound_output(output);
    }

    /// A story with sound is on the screen: Picture-in-Picture gives way to it.
    #[must_use]
    pub fn has_video_sound(&self) -> bool {
        self.viewer.is_open() && self.media_cache.has_video_sound()
    }

    /// A call begins or ends: the video of a story waits for its end (`playbackPauseOnCall`).
    pub fn set_in_call(&mut self, in_call: bool) {
        self.viewer
            .set_in_call(in_call, self.media_cache.has_video_sound());
    }

    /// Returns a reference to the [`StoryViewerOverlay`].
    #[must_use]
    pub const fn viewer(&self) -> &StoryViewerOverlay {
        &self.viewer
    }

    /// Returns a mutable reference to the [`StoryViewerOverlay`].
    pub fn viewer_mut(&mut self) -> &mut StoryViewerOverlay {
        &mut self.viewer
    }

    /// Returns a reference to the active [`SendStoryBox`] composer, if open.
    #[must_use]
    pub fn composer(&self) -> Option<&SendStoryBox> {
        self.composer.as_ref()
    }

    /// Returns a mutable reference to the active [`SendStoryBox`] composer, if open.
    pub fn composer_mut(&mut self) -> Option<&mut SendStoryBox> {
        self.composer.as_mut()
    }

    /// Returns a reference to the active [`StoryDraftsBox`], if open.
    #[must_use]
    pub fn drafts_box(&self) -> Option<&StoryDraftsBox> {
        self.drafts_box.as_ref()
    }

    /// Returns all currently saved local [`StoryDraft`] entries.
    #[must_use]
    pub fn drafts(&self) -> &[StoryDraft] {
        &self.drafts
    }

    /// Keeps the drafts under `working_dir` over a restart.
    pub fn keep_drafts_in(&mut self, working_dir: &Path) {
        self.drafts_root = Some(working_dir.to_path_buf());
        self.drafts_loaded = false;
    }

    fn drafts_folder(&self) -> Option<DraftsFolder> {
        let root = self.drafts_root.as_deref()?;
        Some(DraftsFolder::new(root, self.backend.self_peer_id()))
    }

    /// Reads the saved drafts once and leaves out the ones older than a week.
    fn load_drafts(&mut self) {
        let folder = self.drafts_folder();
        if let Some(folder) = &folder
            && !self.drafts_loaded
        {
            self.drafts = folder.load();
            self.last_audience = folder.load_audience();
            for (story, edit) in folder.load_edits(self.backend.server_now()) {
                self.unsent_edits.entry(story).or_insert(edit);
            }
        }
        self.drafts_loaded = true;
        self.remove_expired_drafts(folder.as_ref());
    }

    fn remove_expired_drafts(&mut self, folder: Option<&DraftsFolder>) {
        let gone = saved_drafts::take_expired(&mut self.drafts, self.backend.server_now());
        if let Some(folder) = folder
            && !gone.is_empty()
        {
            for draft in &gone {
                folder.remove_files(draft);
            }
            self.write_drafts(folder);
        }
    }

    /// The next story starts with the audience of this one (`SaveStoryPrivacy`). A channel has none.
    fn keep_audience(&mut self, composer: &SendStoryBox) {
        if !composer.has_audience {
            return;
        }
        let audience = composer.privacy_box.to_input();
        if self.last_audience.as_ref() == Some(&audience) {
            return;
        }
        if let Some(folder) = self.drafts_folder()
            && let Err(err) = folder.write_audience(&audience)
        {
            tracing::warn!(%err, "the audience of a story is not kept");
        }
        self.last_audience = Some(audience);
    }

    fn write_drafts(&self, folder: &DraftsFolder) -> bool {
        let written = folder.write(&self.drafts);
        if let Err(err) = &written {
            tracing::warn!(%err, "the list of story drafts is not saved");
        }
        written.is_ok()
    }

    /// Saves or updates a local [`StoryDraft`] and returns its assigned draft ID, or nothing when
    /// it could not be written.
    pub fn save_draft(&mut self, mut draft: StoryDraft) -> Option<u64> {
        self.load_drafts();
        let existing = self.drafts.iter().position(|d| d.id == draft.id);
        if let Some(index) = existing {
            draft.created_at = self.drafts[index].created_at;
        } else {
            draft.id = self.new_draft_id();
        }
        let id = draft.id;
        self.next_draft_id = self.next_draft_id.max(id.saturating_add(1));

        let folder = self.drafts_folder();
        if let Some(folder) = &folder {
            if let Err(err) = folder.save_media(&draft) {
                tracing::warn!(%err, "a story draft is not saved");
                if existing.is_none() {
                    folder.remove_files(&draft);
                }
                return None;
            }
            saved_drafts::forget_bytes(&mut draft);
        }
        match existing {
            Some(index) => {
                let old = std::mem::replace(&mut self.drafts[index], draft);
                if let Some(folder) = &folder {
                    folder.remove_replaced(&old, &self.drafts[index]);
                }
            }
            None => self.drafts.insert(0, draft),
        }
        if let Some(folder) = &folder
            && !self.write_drafts(folder)
        {
            // Without the list the draft is gone after a restart.
            if existing.is_none() {
                folder.remove_files(&self.drafts.remove(0));
            }
            return None;
        }
        self.remove_expired_drafts(folder.as_ref());
        Some(id)
    }

    /// Deletes a saved draft by `id`, returning `true` if a draft was removed.
    pub fn delete_draft(&mut self, id: u64) -> bool {
        self.load_drafts();
        let Some(index) = self.drafts.iter().position(|d| d.id == id) else {
            return false;
        };
        let draft = self.drafts.remove(index);
        if let Some(folder) = self.drafts_folder() {
            folder.remove_files(&draft);
            self.write_drafts(&folder);
        }
        true
    }

    /// Deletes every draft of the account that logs out.
    pub fn clear_drafts(&mut self) {
        self.load_drafts();
        // Nothing is kept again when the box closes.
        self.composer = None;
        self.drafts.clear();
        self.unsent_edits.clear();
        self.waiting_edits.clear();
        self.uploads.clear();
        if let Some(folder) = self.drafts_folder() {
            folder.remove();
        }
    }

    /// Opens the draft `id` in the composer.
    fn resume_draft(&mut self, id: u64, now_ms: i64) {
        let Some(mut draft) = self.drafts.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        let upload = self.upload_of(id);
        if upload.is_some_and(|upload| self.is_uploading(upload)) {
            // It is being posted: it would go out twice.
            return;
        }
        if let Some(folder) = self.drafts_folder() {
            match folder.media(&draft) {
                Ok(media) => draft.media = media,
                Err(err) => {
                    tracing::warn!(%err, "the media of a story draft is gone");
                    self.show_toast(tr::lng_story_draft_lost(), now_ms);
                    return;
                }
            }
        }
        self.backend.forget_stories_blocklist();
        let close_friends = self.backend.close_friends();
        let mut composer = SendStoryBox::from_draft(&draft, &close_friends);
        if upload.is_some() {
            composer.upload = upload;
            composer.sent = Some(Box::new(composer.to_draft(0, 0)));
        }
        self.show_composer(composer);
    }

    /// The upload that posts the draft `id`.
    fn upload_of(&self, id: u64) -> Option<u64> {
        let of_draft =
            |of: &UploadOf| matches!(of, UploadOf::Story { draft } if *draft == Some(id));
        let mut uploads = self.uploads.iter();
        uploads
            .find(|(_, of)| of_draft(of))
            .map(|(upload, _)| *upload)
    }

    /// The drafts that are not being posted right now.
    fn free_drafts(&self) -> std::borrow::Cow<'_, [StoryDraft]> {
        let is_posted = |draft: &StoryDraft| {
            let upload = self.upload_of(draft.id);
            upload.is_some_and(|upload| self.is_uploading(upload))
        };
        if self.drafts.iter().any(is_posted) {
            self.drafts
                .iter()
                .filter(|d| !is_posted(d))
                .cloned()
                .collect()
        } else {
            self.drafts.as_slice().into()
        }
    }

    /// Whether the upload has no answer yet; one that waits for its turn has none either.
    fn is_uploading(&self, upload: u64) -> bool {
        self.work.is_running(&upload_key(upload))
            || self.waiting_edits.iter().any(|edit| edit.upload == upload)
    }

    /// Sends the changes, or lets them wait for older ones of the same story.
    fn post_edit(&mut self, edit: WaitingEdit, now_secs: TimeId) {
        let is_waited_for = self.waiting_edits.iter().any(|e| e.story == edit.story);
        if is_waited_for || self.is_editing(edit.story) {
            self.waiting_edits.push(edit);
            return;
        }
        let WaitingEdit {
            upload,
            composer,
            request,
            ..
        } = edit;
        self.ask(
            &upload_key(upload),
            move |backend| backend.post_edit(upload, request, now_secs),
            move |host, answer| host.posted(composer, upload, None, answer),
        );
    }

    /// Whether changes of `story` are on their way that a newer one has to wait for. One with a new
    /// photo or video takes long, and the backend stops it for the newer one.
    fn is_editing(&self, story: FullStoryId) -> bool {
        self.uploads.iter().any(|(upload, of)| {
            matches!(of, UploadOf::Edit(of, sent)
                if *of == story && sent.as_ref().is_none_or(|sent| sent.media.is_none()))
                && self.work.is_running(&upload_key(*upload))
        })
    }

    /// Sends the changes whose turn it is.
    fn post_waiting_edits(&mut self) {
        while let Some(next) =
            (0..self.waiting_edits.len()).find(|&at| !self.is_editing(self.waiting_edits[at].story))
        {
            let edit = self.waiting_edits.remove(next);
            let later: Vec<WaitingEdit> = self
                .waiting_edits
                .extract_if(.., |later| later.story == edit.story)
                .collect();
            let now_secs = self.backend.server_now();
            self.post_edit(edit, now_secs);
            self.waiting_edits.extend(later);
        }
    }

    /// The number for the next try of `composer`: that of the last one, whose mark goes with it.
    fn begin_upload(&mut self, composer: &mut SendStoryBox) -> u64 {
        let before = composer.upload;
        let before = before.filter(|upload| !self.is_uploading(*upload));
        let upload = before.unwrap_or_else(backend::next_upload_id);
        composer.upload = Some(upload);
        composer.sent = Some(Box::new(composer.to_draft(0, 0)));
        composer.is_busy = true;
        upload
    }

    fn show_composer(&mut self, mut composer: SendStoryBox) {
        self.close_composer();
        composer.has_audience = composer.peer_id == self.backend.self_peer_id();
        self.composer_number += 1;
        self.composer = Some(composer);
    }

    /// Asks the server in the background; `end` gets the answer.
    fn ask<T: Send + 'static>(
        &mut self,
        key: &str,
        work: impl FnOnce(&mut dyn StoriesBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut Self, T) -> Option<String> + Send + 'static,
    ) {
        let Some(slot) = self.work.begin(Asks::Beside, key) else {
            return;
        };
        let job: backend::StoriesJob = Box::new(move |backend| {
            let answer = work(backend);
            slot.put(Box::new(move |host| end(host, answer)));
        });
        if let Some(job) = self.backend.run_stories_later(job) {
            job(self.backend.as_mut());
        }
    }

    /// The composer that asked, when it is still open.
    fn asking_composer(&mut self, number: u64) -> Option<&mut SendStoryBox> {
        let is_open = self.composer_number == number;
        self.composer.as_mut().filter(|_| is_open)
    }

    /// The server answered the composer `number`. `draft`: what was typed, when it is a new story.
    fn posted(
        &mut self,
        number: u64,
        upload: u64,
        draft: Option<Box<StoryDraft>>,
        answer: Result<(), String>,
    ) -> Option<String> {
        let Err(raw) = answer else {
            if self.asking_composer(number).is_some() {
                self.composer = None;
            }
            return Some(self.upload_done(upload));
        };
        if raw.contains(UPLOAD_CANCELLED) {
            // The person stopped it, or saved the story once more meanwhile.
            self.uploads.remove(&upload);
            if let Some(composer) = self.asking_composer(number) {
                composer.is_busy = false;
            }
            return None;
        }
        let peer = self.posting_as(number, draft.as_deref());
        let error = self.story_refused(peer, &raw);
        if let Some(composer) = self.asking_composer(number) {
            composer.is_busy = false;
            composer.error_message = Some(error); // local error: mapped above
            return None;
        }
        let failed = upload_failed(&error);
        if let Some(mut draft) = draft {
            if self.upload_of(draft.id) != Some(upload) {
                // The draft was changed since, or there is none.
                draft.id = 0;
            }
            if let Some(id) = self.save_draft(*draft) {
                let of = UploadOf::Story { draft: Some(id) };
                self.uploads.insert(upload, of);
                return Some(format!("{failed} {}.", tr::lng_story_draft_saved()));
            }
        }
        Some(failed)
    }

    /// Who the refused story is of: the open box is of the one that asked, or the draft is.
    fn posting_as(&mut self, number: u64, draft: Option<&StoryDraft>) -> PeerId {
        let own = self.backend.self_peer_id();
        let open = self
            .asking_composer(number)
            .map(|composer| composer.peer_id);
        open.or(draft.map(|draft| draft.peer_id)).unwrap_or(own)
    }

    /// Why the story of `peer` was not posted; the page of Telegram Premium opens when that is
    /// missing (`ShowCanSendStoryError`).
    fn story_refused(&mut self, peer: PeerId, raw: &str) -> String {
        self.wants_premium |= raw.contains("PREMIUM_ACCOUNT_REQUIRED");
        let poster = user_error::StoryPoster {
            is_group: self.backend.peer_profile(peer).is_megagroup,
            is_premium: self.backend.account_premium(),
            premium_possible: self.backend.is_premium_possible(),
        };
        user_error::story_refused(raw, poster)
    }

    /// The upload is posted: what was kept for another try goes. Returns what to tell.
    fn upload_done(&mut self, upload: u64) -> String {
        match self.uploads.remove(&upload) {
            Some(UploadOf::Edit(story, sent)) => {
                // Something typed since is not saved yet.
                let kept = self.unsent_edits.get(&story);
                if kept.is_some_and(|kept| kept.upload == Some(upload)) {
                    self.set_unsent_edit(story, None);
                }
                // The story was opened again meanwhile, with the changes as if they were not saved.
                if let Some(composer) = &mut self.composer
                    && composer.editing_story_id == Some(story)
                    && composer.upload == Some(upload)
                    && let Some(sent) = sent
                {
                    composer.edit_was_taken(&sent);
                }
                tr::lng_story_edited()
            }
            Some(UploadOf::Story { draft }) => {
                if let Some(draft) = draft {
                    let _ = self.delete_draft(draft);
                }
                tr::lng_story_posted()
            }
            None => tr::lng_story_posted(),
        }
    }

    /// Posts a failed upload again (`Api::Stories::retry`).
    fn retry_upload(&mut self, upload: u64, now_secs: TimeId) {
        self.ask(
            &upload_key(upload),
            move |backend| backend.retry_upload(upload, now_secs),
            move |host, answer| match answer {
                Ok(()) => Some(host.upload_done(upload)),
                Err(raw) if raw.contains(UPLOAD_CANCELLED) => {
                    host.uploads.remove(&upload);
                    None
                }
                Err(raw) => Some(upload_failed(&user_error::box_error("stories", &raw))),
            },
        );
    }

    /// Stops an upload or takes the mark of a failed one away; its draft stays.
    fn remove_upload(&mut self, upload: u64) {
        self.backend.remove_upload(upload);
        self.uploads.remove(&upload);
        self.waiting_edits.retain(|edit| edit.upload != upload);
    }

    /// The person saved the draft `id` from `composer`. An upload with something else in it does
    /// not take the draft away.
    fn draft_is_saved(&mut self, id: u64, composer: &SendStoryBox) {
        for of in self.uploads.values_mut() {
            if let UploadOf::Story { draft } = of
                && *draft == Some(id)
            {
                *draft = None;
            }
        }
        let is_sent = composer.sent.as_deref() == Some(&composer.to_draft(0, 0));
        if let Some(upload) = composer.upload.filter(|_| is_sent)
            && let Some(UploadOf::Story { draft }) = self.uploads.get_mut(&upload)
        {
            *draft = Some(id);
        }
    }

    /// Closes the composer. What was changed in a story and not saved is there when the story is
    /// edited again.
    fn close_composer(&mut self) {
        if let Some(composer) = self.composer.take() {
            self.keep_edit(&composer);
            self.keep_new_story(&composer);
        }
    }

    /// Nobody was asked whether a new story can go: it is a draft then.
    fn keep_new_story(&mut self, composer: &SendStoryBox) {
        let was_shown = composer.was_shown();
        if composer.editing_story_id.is_some()
            || composer.is_busy
            || !was_shown
            || !composer.is_changed()
        {
            return;
        }
        let draft = composer.to_draft(composer.draft_id.unwrap_or(0), self.backend.server_now());
        if let Some(id) = self.save_draft(draft) {
            self.draft_is_saved(id, composer);
        }
    }

    fn keep_edit(&mut self, composer: &SendStoryBox) {
        let Some(story) = composer.editing_story_id else {
            return;
        };
        self.set_unsent_edit(story, composer.unsent_edit());
    }

    /// Keeps the changes of `story`, also over a restart, or forgets them.
    fn set_unsent_edit(&mut self, story: FullStoryId, edit: Option<UnsentEdit>) {
        self.load_drafts();
        let old = self.unsent_edits.remove(&story);
        if old.is_none() && edit.is_none() {
            return;
        }
        let folder = self.drafts_folder();
        if let Some(mut edit) = edit {
            edit.now.id = match &old {
                Some(old) => old.now.id,
                None => self.new_draft_id(),
            };
            edit.now.created_at = self.backend.server_now();
            if let Some(folder) = &folder
                && let Err(err) = folder.save_media(&edit.now)
            {
                tracing::warn!(%err, "the new picture of a story is not kept");
            }
            self.unsent_edits.insert(story, edit);
        }
        let Some(folder) = folder else {
            return;
        };
        if let Some(old) = &old {
            match self.unsent_edits.get(&story) {
                Some(new) => folder.remove_replaced(&old.now, &new.now),
                None => folder.remove_files(&old.now),
            }
        }
        if let Err(err) = folder.write_edits(&self.unsent_edits) {
            tracing::warn!(%err, "the changes of a story are not kept");
        }
    }

    /// The changes of `story` that wait, with their photo or video.
    fn unsent_edit(&mut self, story: FullStoryId) -> Option<UnsentEdit> {
        let mut edit = self.unsent_edits.get(&story)?.clone();
        let is_on_disk = match &edit.now.media {
            Some(StoryUploadMedia::Photo { bytes, .. } | StoryUploadMedia::Video { bytes, .. }) => {
                bytes.is_empty()
            }
            None => false,
        };
        if is_on_disk && let Some(folder) = self.drafts_folder() {
            match folder.media(&edit.now) {
                Ok(media) => edit.now.media = media,
                Err(err) => {
                    tracing::warn!(%err, "the new picture of a story is gone");
                    edit.now.media = None;
                    self.show_toast(tr::lng_story_draft_lost(), self.elapsed_ms());
                }
            }
        }
        Some(edit)
    }

    /// A number no draft had before.
    fn new_draft_id(&mut self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_millis().min(u128::from(u64::MAX)) as u64);
        let id = now.max(self.next_draft_id);
        self.next_draft_id = id.saturating_add(1);
        id
    }

    /// Saves a list of the account in the background; the list stays open until the answer.
    fn save_list(
        &mut self,
        composer: &mut SendStoryBox,
        kind: PrivacyPeerListKind,
        save: impl FnOnce(&mut dyn StoriesBackend) -> Result<bool, String> + Send + 'static,
        told: &'static str,
    ) {
        composer.privacy_box.editing_list = Some(kind);
        composer.privacy_box.is_saving = true;
        let number = self.composer_number;
        // Each list has a question of its own: saving one does not swallow the other.
        self.ask(&format!("list {kind:?}"), save, move |host, answer| {
            let error = match answer {
                Ok(true) => None,
                Ok(false) => Some("Could not save the list.".to_owned()),
                Err(raw) => Some(user_error::box_error("stories", &raw)),
            };
            let composer = host.asking_composer(number);
            let list = composer
                .map(|composer| &mut composer.privacy_box)
                .filter(|list| list.is_saving && list.editing_list == Some(kind));
            match (list, error) {
                (Some(list), None) => {
                    list.close_list();
                    Some(told.to_owned())
                }
                (Some(list), Some(error)) => {
                    list.is_saving = false;
                    list.error = Some(error); // local error: mapped above
                    None
                }
                (None, None) => Some(told.to_owned()),
                (None, error) => error,
            }
        });
    }

    /// Goes on with a story link when the story is here. The last click counts.
    fn open_waiting_link(&mut self, now_ms: i64) {
        let Some(link) = self.waiting_link.take() else {
            return;
        };
        if link.before != (self.viewer.times_opened(), self.composer_number) {
            return;
        }
        let waits = match link.story {
            Some(id) => {
                let id = FullStoryId::new(link.peer, id);
                self.store.lookup(id) == Err(tg_stories::NoStory::Unknown)
            }
            None => self.store.is_requesting_peer(link.peer),
        };
        if waits && link.since.elapsed() < LINK_WAITS {
            self.waiting_link = Some(link);
        } else if waits || !self.open_known_story(link.peer, link.story) {
            self.show_toast("Story is unavailable or expired.", now_ms);
        }
    }

    /// Takes the answers of the server that came since the last frame. The window calls it with
    /// [`Self::update_and_render`].
    pub fn take_answers(&mut self) {
        let now_ms = self.elapsed_ms();
        if self.backend.answers_later() {
            let now_secs = self.backend.server_now();
            self.backend
                .execute_actions(&mut self.store, Vec::new(), now_secs);
        }
        let mut notes = self.settle();
        self.post_waiting_edits();
        let refused = self.backend.take_notes();
        if !refused.is_empty() {
            self.viewer.refused();
        }
        notes.extend(refused);
        if !self.viewer.is_open() {
            // Closed meanwhile: what was asked for in it is told here.
            notes.extend(self.viewer.settle());
        }
        for note in notes {
            self.show_toast(note, now_ms);
        }
        self.open_waiting_link(now_ms);
    }

    /// Whether something about stories is on its way.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.work.is_idle() || !self.viewer.is_settled() || self.waiting_link.is_some()
    }

    /// Opens the story composer ([`SendStoryBox`]) for the signed-in account.
    pub fn open_composer(&mut self) {
        let own = self.backend.self_peer_id();
        self.open_composer_as(own);
    }

    /// Opens the composer for a story of `peer` where the server lets the account post one
    /// (`Api::Stories::checkCanSend`, `ShowCanSendStoryError`).
    pub fn open_composer_as(&mut self, peer: PeerId) {
        self.when_allowed(peer, move |host| host.open_new_composer(peer));
    }

    /// Goes on with `open` when the server says that `peer` can post one more story. What was opened
    /// meanwhile counts more than this click.
    fn when_allowed(&mut self, peer: PeerId, open: impl FnOnce(&mut Self) + Send + 'static) {
        let is_own = peer == self.backend.self_peer_id();
        match self.backend.stories_posting() {
            StoriesPosting::Disabled => {
                self.show_toast(tr::lng_story_upload_failed(), self.elapsed_ms());
                return;
            }
            StoriesPosting::Premium if is_own && !self.backend.account_premium() => {
                self.wants_premium = true;
                return;
            }
            StoriesPosting::Premium | StoriesPosting::Enabled => {}
        }
        if !self.backend.answers_later() {
            match self.backend.can_send_story(peer) {
                Ok(()) => open(self),
                Err(raw) => {
                    let text = self.story_refused(peer, &raw);
                    self.show_toast(text, self.elapsed_ms());
                }
            }
            return;
        }
        let before = (self.viewer.times_opened(), self.composer_number);
        self.ask(
            "can send",
            move |backend| backend.can_send_story(peer),
            move |host, answer| {
                if let Err(raw) = answer {
                    let text = host.story_refused(peer, &raw);
                    // The page of Telegram Premium says it.
                    return (!host.wants_premium).then_some(text);
                }
                if before == (host.viewer.times_opened(), host.composer_number) {
                    open(host);
                }
                None
            },
        );
    }

    fn open_new_composer(&mut self, peer: PeerId) {
        let is_own = peer == self.backend.self_peer_id();
        self.load_drafts();
        self.backend.forget_stories_blocklist();
        let close_friends = self.backend.close_friends();
        self.drafts_box = None;
        let mut composer = SendStoryBox::new(peer, &close_friends);
        if let Some(audience) = self.last_audience.as_ref().filter(|_| is_own) {
            composer.privacy_box = StoryPrivacyBox::from_input(audience, &close_friends);
        }
        self.show_composer(composer);
    }

    /// Opens the story composer in edit mode for an existing story in the store.
    pub fn open_composer_for_edit(&mut self, story_id: FullStoryId) -> bool {
        let Ok(story) = self.store.lookup(story_id).cloned() else {
            return false;
        };
        self.load_drafts();
        self.backend.forget_stories_blocklist();
        let close_friends = self.backend.close_friends();
        self.viewer.close(&mut self.store, &mut self.media_cache);
        self.close_composer();
        self.drafts_box = None;
        let mut composer = SendStoryBox::for_edit(&story, &close_friends);
        if let Some(edit) = self.unsent_edit(story_id) {
            composer.resume_edit(&edit, &close_friends);
        }
        self.show_composer(composer);
        true
    }

    /// Closes the story viewer, composer and drafts box when the app locks behind the local
    /// passcode (`Application::closeAdditionalWindows`); nothing reopens until the host renders
    /// the stories host again after unlock.
    pub fn close_for_passcode_lock(&mut self) {
        if self.viewer.is_open() {
            self.viewer.close(&mut self.store, &mut self.media_cache);
        }
        self.close_composer();
        self.drafts_box = None;
        self.stop_question = None;
    }

    /// The program closes: what is open in the composer is kept as if it was closed.
    pub fn on_exit(&mut self) {
        self.close_composer();
    }

    /// Returns `true` when the viewer, composer or drafts box is showing.
    #[must_use]
    pub fn has_open_window(&self) -> bool {
        self.viewer.is_open() || self.composer.is_some() || self.drafts_box.is_some()
    }

    /// Whether the window may not be captured: the open story forbids forwarding.
    #[must_use]
    pub fn needs_screenshot_protection(&self) -> bool {
        self.viewer.needs_screenshot_protection(&self.store)
    }

    /// Opens the [`StoryDraftsBox`] modal.
    pub fn open_drafts(&mut self, choosing_media: bool) {
        self.load_drafts();
        self.close_composer();
        self.drafts_box = Some(StoryDraftsBox::new(choosing_media));
    }

    /// Returns the most recent active toast message from composer/upload actions, if any.
    #[must_use]
    pub fn active_toast(&self) -> Option<&str> {
        self.notes.last()
    }

    /// Opens the exact `(peer_id, story_id)` requested by a deep link (`t.me/<user>/s/<id>` or
    /// `t.me/<user>/s/live`), resolving missing stories or peer lists through the backend first.
    pub fn open_story_deep_link(&mut self, peer_id: PeerId, story_id: Option<i32>) -> bool {
        self.waiting_link = None;
        let is_unknown = match story_id {
            Some(id) if id > 0 => {
                let id = FullStoryId::new(peer_id, id);
                let is_unknown = self.store.lookup(id).is_err();
                if is_unknown {
                    self.store.resolve(id, false);
                    self.store.flush_resolve_requests();
                }
                is_unknown
            }
            _ => {
                let source = self.store.source(peer_id);
                let is_unknown = source.is_none_or(|s| s.ids.is_empty());
                if is_unknown {
                    self.store.request_peer_stories(peer_id);
                }
                is_unknown
            }
        };
        let pending = self.store.take_actions();
        if !pending.is_empty() {
            let now_secs = self.backend.server_now();
            self.backend
                .execute_actions(&mut self.store, pending, now_secs);
        }
        if is_unknown && self.backend.answers_later() {
            self.waiting_link = Some(WaitingLink {
                peer: peer_id,
                story: story_id.filter(|id| *id > 0),
                since: Instant::now(),
                before: (self.viewer.times_opened(), self.composer_number),
            });
            return true;
        }
        self.open_known_story(peer_id, story_id)
    }

    fn open_known_story(&mut self, peer_id: PeerId, story_id: Option<i32>) -> bool {
        let now_secs = self.backend.server_now();
        let now_ms = self.elapsed_ms();
        let opened = match story_id {
            Some(sid) if sid > 0 => {
                let full_id = FullStoryId::new(peer_id, sid);
                if self.store.lookup(full_id).is_err() {
                    return false;
                }
                let context = if self
                    .store
                    .source(peer_id)
                    .is_some_and(|src| src.index_of(sid).is_some())
                {
                    StoriesContext::Peer
                } else {
                    StoriesContext::Single
                };
                self.viewer.open_story(
                    &mut self.store,
                    self.backend.as_mut(),
                    full_id,
                    context,
                    now_secs,
                    now_ms,
                )
            }
            _ => self.viewer.open_peer(
                &mut self.store,
                self.backend.as_mut(),
                peer_id,
                StoriesContext::Peer,
                now_secs,
                now_ms,
            ),
        };
        if opened {
            self.close_composer();
            self.drafts_box = None;
        }
        opened
    }

    /// Returns the screen rectangle occupied by [`StoriesStrip`] on the most recent frame,
    /// or `None` if no stories strip was visible.
    #[must_use]
    pub const fn last_strip_rect(&self) -> Option<egui::Rect> {
        self.last_strip_rect
    }

    /// Returns `true` if the stories store currently has at least one visible or archived source.
    #[must_use]
    pub fn has_stories(&self) -> bool {
        !self
            .store
            .sources(tg_stories::StorySourcesList::NotHidden)
            .is_empty()
            || !self
                .store
                .sources(tg_stories::StorySourcesList::Hidden)
                .is_empty()
            || !self.backend.pending_uploads().is_empty()
    }

    /// Opens the first available story in the main strip (`StorySourcesList::NotHidden`).
    pub fn open_first_story(&mut self) -> bool {
        let Some(target_peer) = self
            .store
            .sources(tg_stories::StorySourcesList::NotHidden)
            .first()
            .map(|s| s.id)
        else {
            return false;
        };
        let now_secs = self.backend.server_now();
        let now_ms = self.elapsed_ms();
        self.viewer.open_peer(
            &mut self.store,
            self.backend.as_mut(),
            target_peer,
            StoriesContext::SourcesList(tg_stories::StorySourcesList::NotHidden),
            now_secs,
            now_ms,
        )
    }

    /// Opens a specific `(peer_id, story_id)` in [`StoryViewerOverlay`], falling back to the
    /// peer's first story if `story_id` is `None` or not yet cached locally.
    pub fn open_story_by_id(&mut self, peer_id: tg_data::PeerId, story_id: Option<i32>) -> bool {
        let now_secs = self.backend.server_now();
        let now_ms = self.elapsed_ms();
        if let Some(sid) = story_id
            && self.viewer.open_story(
                &mut self.store,
                self.backend.as_mut(),
                tg_data::FullStoryId::new(peer_id, sid),
                StoriesContext::Single,
                now_secs,
                now_ms,
            )
        {
            return true;
        }
        self.viewer.open_peer(
            &mut self.store,
            self.backend.as_mut(),
            peer_id,
            StoriesContext::SourcesList(tg_stories::StorySourcesList::NotHidden),
            now_secs,
            now_ms,
        )
    }

    /// Renders the [`StoriesStrip`] for the chat-list search row (`slot`): the collapsed userpics
    /// over the right end of the search field, and while expanded the full strip in a band at the
    /// cursor of `ui`, right under the search bar. Dispatches all emitted [`StoriesStripAction`]s.
    pub fn show_strip(&mut self, ui: &mut egui::Ui, slot: StoriesSearchSlot, palette: &Palette) {
        if self.strip.is_menu_open() && !self.drafts_loaded {
            self.load_drafts();
        }
        self.strip.set_drafts_count(self.drafts.len());
        let frame =
            self.strip
                .show_in_search_row(ui, slot, &self.store, self.backend.as_ref(), palette);
        self.last_strip_rect = frame.band_rect.or(frame.collapsed_rect);
        let now_secs = self.backend.server_now();
        let now_ms = self.elapsed_ms();
        self.handle_strip_actions(frame.actions, now_secs, now_ms);
    }

    /// Keeps the persisted strip prefs and the strip in step: the `dialogs-add-story-hidden` pref
    /// and `storiesClickTooltipHidden`. The first call loads them into the strip, later calls
    /// copy a change made in the strip back. Returns `true` when a pref changed and needs saving.
    pub fn sync_strip_prefs(
        &mut self,
        add_story_button_hidden: &mut bool,
        click_tooltip_hidden: &mut bool,
    ) -> bool {
        if !self.add_story_pref_loaded {
            self.add_story_pref_loaded = true;
            self.strip
                .set_add_story_button_hidden(*add_story_button_hidden);
            self.strip.set_click_tooltip_hidden(*click_tooltip_hidden);
            return false;
        }
        let current = (
            self.strip.add_story_button_hidden(),
            self.strip.click_tooltip_hidden(),
        );
        let changed = current != (*add_story_button_hidden, *click_tooltip_hidden);
        (*add_story_button_hidden, *click_tooltip_hidden) = current;
        changed
    }

    /// Notes that the strip is not shown this frame (search active, Archive open, narrow
    /// column): like `storiesExplicitCollapse`, an expanded strip collapses at once.
    pub fn hide_strip(&mut self) {
        self.last_strip_rect = None;
        if self.strip.is_expanded() || self.strip.anim_progress() > 0.0 {
            self.strip.set_expanded_immediate(false);
        }
    }

    /// Consumes a pending request from the story viewer to open the Telegram Premium screen.
    pub const fn take_open_premium_request(&mut self) -> bool {
        self.viewer.take_premium_request() | std::mem::replace(&mut self.wants_premium, false)
    }

    /// Consumes a page chosen in the menu of the strip.
    pub const fn take_page_request(&mut self) -> Option<StripPage> {
        self.page.take()
    }

    /// Consumes a link, place or channel post clicked in the story viewer.
    pub fn take_link_request(&mut self) -> Option<String> {
        self.viewer.take_link_request()
    }

    /// Consumes a pending request from an unsupported story card to check for app updates.
    pub const fn take_update_app_request(&mut self) -> bool {
        self.viewer.take_update_app_request()
    }

    /// Drives store timers and renders the fullscreen [`StoryViewerOverlay`] when open.
    ///
    /// Also binds `Ctrl+Shift+S` to open the featured interactive story viewer for quick manual testing.
    pub fn update_and_render(&mut self, ctx: &egui::Context, palette: &Palette) {
        let _ = palette;
        let now_secs = self.backend.server_now();
        let now_ms = self.elapsed_ms();

        self.take_answers();
        if !self.viewer.is_open()
            && let Some(text) = self.viewer.take_copied()
        {
            // The viewer was closed before the link came.
            ctx.copy_text(text);
        }

        // Advance `StoriesStore` timers (read-batching, polling, expiry) and execute queued actions.
        self.store.tick(now_secs, now_ms);
        let pending = self.store.take_actions();
        if !pending.is_empty() {
            self.backend
                .execute_actions(&mut self.store, pending, now_secs);
        }

        // Debug shortcut: Ctrl+Shift+S opens the story viewer if closed.
        let open_shortcut = ctx.input(|i| {
            i.modifiers
                .matches_logically(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)
                && i.key_pressed(egui::Key::S)
        });
        if open_shortcut && !self.viewer.is_open() {
            let _ = self.open_first_story();
        }

        if self.viewer.is_open() {
            self.viewer.show(
                ctx,
                &mut self.store,
                self.backend.as_mut(),
                &mut self.media_cache,
                now_secs,
                now_ms,
            );
            if let Some(edit_id) = self.viewer.take_edit_story_request() {
                let _ = self.open_composer_for_edit(edit_id);
            }
        }

        let viewport = ctx.input(|i| i.content_rect());
        if let Some(mut composer) = self.composer.take() {
            let outcome = composer.show_modal(
                ctx,
                viewport,
                self.backend.as_ref(),
                self.drafts.len(),
                now_secs,
            );
            let keep_open = self.handle_composer_outcome(outcome, &mut composer, now_secs, now_ms);
            if keep_open {
                self.composer = Some(composer);
            } else if self.composer.is_none() {
                self.keep_edit(&composer);
            }
        }

        if let Some(mut drafts_box) = self.drafts_box.take() {
            let drafts = self.free_drafts();
            let outcome =
                drafts_box.show_modal(ctx, viewport, &drafts, self.backend.as_ref(), now_secs);
            let keep_open = self.handle_drafts_outcome(outcome, drafts_box.peer_id, now_ms);
            if keep_open {
                self.drafts_box = Some(drafts_box);
            }
        }

        if let Some(upload) = self.stop_question {
            // `Api::Stories::stopPostingWithConfirmation`.
            if let Some(stops) = strip::show_stop_question(ctx) {
                self.stop_question = None;
                if stops {
                    self.remove_upload(upload);
                }
            }
        }

        if let Some(msg) = self.notes.at(now_ms as f64 / 1000.0) {
            // The next one comes when this one goes.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            egui::Area::new(egui::Id::unique("stories_host_toast"))
                .order(egui::Order::Tooltip)
                .fade_in(false)
                .anchor(egui::Align2::CENTER_BOTTOM, egui::Vec2::new(0.0, -24.0))
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(egui::Color32::from_rgba_unmultiplied(24, 32, 42, 240))
                        .corner_radius(egui::CornerRadius::same(16))
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(msg)
                                    .size(12.5)
                                    .color(egui::Color32::WHITE),
                            );
                        });
                });
        }
    }

    fn handle_composer_outcome(
        &mut self,
        outcome: SendStoryOutcome,
        composer: &mut SendStoryBox,
        now_secs: TimeId,
        now_ms: i64,
    ) -> bool {
        let is_posted = matches!(outcome, SendStoryOutcome::SubmitSend(_));
        // A list of people counts when the whole choice is confirmed: until then "Cancel" takes
        // it back.
        let is_chosen = !composer.show_privacy_editor
            && std::mem::take(&mut composer.privacy_box.people_chosen);
        if is_chosen || is_posted {
            self.keep_audience(composer);
        }
        match outcome {
            SendStoryOutcome::None => true,
            SendStoryOutcome::Close => false,
            SendStoryOutcome::DiscardEdit => {
                let Some(story) = composer.editing_story_id else {
                    return true;
                };
                self.set_unsent_edit(story, None);
                if let Some(upload) = composer.upload {
                    self.remove_upload(upload);
                }
                if let Ok(story) = self.store.lookup(story) {
                    let close_friends = self.backend.close_friends();
                    *composer = SendStoryBox::for_edit(story, &close_friends);
                }
                true
            }
            SendStoryOutcome::OpenDrafts => {
                self.keep_new_story(composer);
                self.drafts_box = Some(StoryDraftsBox::for_peer(composer.peer_id));
                false
            }
            SendStoryOutcome::SaveDraft(draft) => {
                let saved = self.save_draft(draft);
                if let Some(id) = saved {
                    composer.draft_id = Some(id);
                    self.draft_is_saved(id, composer);
                    self.show_toast(tr::lng_story_draft_saved(), now_ms);
                } else {
                    composer.error_message = Some(tr::lng_story_draft_failed());
                }
                saved.is_none()
            }
            SendStoryOutcome::UpdateCloseFriends(peers) if self.backend.answers_later() => {
                let save = move |backend: &mut dyn StoriesBackend| {
                    backend.set_close_friends(peers).map(|()| true)
                };
                let kind = PrivacyPeerListKind::CloseFriends;
                self.save_list(composer, kind, save, "Close Friends updated");
                true
            }
            SendStoryOutcome::SaveStoriesBlocklist(peers) if self.backend.answers_later() => {
                let told = if peers.is_empty() {
                    "Stories blocklist cleared"
                } else {
                    "Stories blocklist updated"
                };
                let save =
                    move |backend: &mut dyn StoriesBackend| backend.save_stories_blocklist(&peers);
                let kind = PrivacyPeerListKind::StoriesBlocklist;
                self.save_list(composer, kind, save, told);
                true
            }
            SendStoryOutcome::SubmitSend(req) if self.backend.answers_later() => {
                let number = self.composer_number;
                let draft = Box::new(composer.to_draft(composer.draft_id.unwrap_or(0), now_secs));
                let upload = self.begin_upload(composer);
                let of = UploadOf::Story {
                    draft: composer.draft_id,
                };
                self.uploads.insert(upload, of);
                self.ask(
                    &upload_key(upload),
                    move |backend| backend.post_story(upload, req, now_secs),
                    move |host, answer| host.posted(number, upload, Some(draft), answer),
                );
                true
            }
            SendStoryOutcome::SubmitEdit(req) if self.backend.answers_later() => {
                let number = self.composer_number;
                let story = FullStoryId::new(req.peer_id, req.story_id);
                let upload = self.begin_upload(composer);
                self.uploads
                    .insert(upload, UploadOf::Edit(story, composer.sent.clone()));
                // It may end before the answer.
                self.keep_edit(composer);
                let edit = WaitingEdit {
                    story,
                    upload,
                    composer: number,
                    request: req,
                };
                self.post_edit(edit, now_secs);
                true
            }
            SendStoryOutcome::UpdateCloseFriends(peers) => {
                if let Err(err) = self.backend.set_close_friends(peers) {
                    composer.error_message =
                        Some(tg_app_core::user_error::box_error("stories", &err));
                } else {
                    self.show_toast("Close Friends updated", now_ms);
                }
                true
            }
            SendStoryOutcome::SaveStoriesBlocklist(peers) => {
                match self.backend.save_stories_blocklist(&peers) {
                    Ok(false) => {
                        composer.error_message = Some("Could not save the list.".to_owned());
                    }
                    Ok(true) => {
                        self.show_toast(
                            if peers.is_empty() {
                                "Stories blocklist cleared"
                            } else {
                                "Stories blocklist updated"
                            },
                            now_ms,
                        );
                    }
                    Err(err) => {
                        composer.error_message =
                            Some(tg_app_core::user_error::box_error("stories", &err));
                    }
                }
                true
            }
            SendStoryOutcome::SubmitSend(req) => {
                let draft_to_clear = composer.draft_id;
                match self
                    .backend
                    .send_story(Some(&mut self.store), req, now_secs)
                {
                    Ok(_) => {
                        if let Some(did) = draft_to_clear {
                            let _ = self.delete_draft(did);
                        }
                        self.show_toast(tr::lng_story_posted(), now_ms);
                        false
                    }
                    Err(err) => {
                        composer.error_message = Some(self.story_refused(composer.peer_id, &err));
                        true
                    }
                }
            }
            SendStoryOutcome::SubmitEdit(req) => {
                match self
                    .backend
                    .edit_story(Some(&mut self.store), req, now_secs)
                {
                    Ok(()) => {
                        composer.edit_is_saved();
                        self.show_toast(tr::lng_story_edited(), now_ms);
                        false
                    }
                    Err(err) => {
                        composer.error_message = Some(self.story_refused(composer.peer_id, &err));
                        true
                    }
                }
            }
        }
    }

    fn handle_drafts_outcome(
        &mut self,
        outcome: StoryDraftsOutcome,
        peer: Option<PeerId>,
        now_ms: i64,
    ) -> bool {
        match outcome {
            StoryDraftsOutcome::None => true,
            StoryDraftsOutcome::Close => false,
            StoryDraftsOutcome::CreateNew => {
                let own = self.backend.self_peer_id();
                self.open_composer_as(peer.unwrap_or(own));
                false
            }
            StoryDraftsOutcome::ResumeDraft(id) => {
                // `PostStoryDraft`.
                if let Some(draft) = self.drafts.iter().find(|draft| draft.id == id) {
                    let peer = draft.peer_id;
                    self.when_allowed(peer, move |host| host.resume_draft(id, now_ms));
                }
                false
            }
            StoryDraftsOutcome::DeleteDraft(id) => {
                if self.delete_draft(id) {
                    self.show_toast("Draft deleted", now_ms);
                }
                true
            }
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>, now_ms: i64) {
        let Some(msg) = tg_app_core::user_error::visible_toast_text(msg.into()) else {
            return;
        };
        self.notes.show(msg, NOTE_SECS, now_ms as f64 / 1000.0);
    }

    /// Dispatches actions emitted by [`StoriesStrip::show_in_search_row`].
    pub fn handle_strip_actions(
        &mut self,
        actions: Vec<StoriesStripAction>,
        now_secs: TimeId,
        now_ms: i64,
    ) {
        for act in actions {
            match act {
                StoriesStripAction::OpenStory { peer_id, list } => {
                    let _ = self.viewer.open_peer(
                        &mut self.store,
                        self.backend.as_mut(),
                        peer_id,
                        StoriesContext::SourcesList(list),
                        now_secs,
                        now_ms,
                    );
                }
                StoriesStripAction::OpenStealth { peer_id, list } => {
                    self.viewer.open_stealth_prompt(
                        &mut self.store,
                        self.backend.as_mut(),
                        peer_id,
                        StoriesContext::SourcesList(list),
                        now_secs,
                        now_ms,
                    );
                }
                StoriesStripAction::ToggleHidden { peer_id, hidden } => {
                    self.store.toggle_hidden(peer_id, hidden);
                    let pending = self.store.take_actions();
                    self.backend
                        .execute_actions(&mut self.store, pending, now_secs);
                }
                StoriesStripAction::LoadMore(list) => {
                    self.store.load_more(list);
                    let pending = self.store.take_actions();
                    self.backend
                        .execute_actions(&mut self.store, pending, now_secs);
                }
                StoriesStripAction::AddStory => {
                    self.open_composer();
                }
                StoriesStripAction::PostAs(peer_id) => {
                    self.open_composer_as(peer_id);
                }
                StoriesStripAction::DismissFailedUpload(upload) => self.remove_upload(upload),
                StoriesStripAction::RetryUpload(upload) => self.retry_upload(upload, now_secs),
                StoriesStripAction::StopUpload(upload) => self.stop_question = Some(upload),
                StoriesStripAction::OpenDrafts => self.open_drafts(false),
                StoriesStripAction::OpenPage(page) => self.page = Some(page),
                StoriesStripAction::ExpandedChanged(_)
                | StoriesStripAction::SetAddStoryButtonHidden(_)
                | StoriesStripAction::SetClickTooltipHidden(_) => {}
            }
        }
    }

    fn elapsed_ms(&self) -> i64 {
        self.started_at.elapsed().as_millis().min(i64::MAX as u128) as i64
    }
}

/// `SetupStoryPostToasts`. `text` was made for the person already (`user_error::box_error`).
fn upload_failed(text: &str) -> String {
    format!("{} {text}", tr::lng_story_upload_failed())
}

fn current_unix_secs() -> TimeId {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(i32::MAX as u64) as TimeId)
        .unwrap_or(1_760_000_000)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use egui::{Color32, Pos2, Rect, Vec2};
    use tg_data::{FullStoryId, ReactionId};
    use tg_stories::{
        DialogBarMode, PauseState, PlaybackStatus, ReplyAreaKind, ReplyPlaceholder,
        ShareCapability, SliderState, StealthActivationDecision, StoriesContext, StoriesStore,
        StoryArea, StoryAreaHit, StorySourcesList, StoryViewerController, TooltipSummary,
        ViewerConfig, ViewerEvent,
    };

    use super::*;

    const TEST_NOW_SECS: TimeId = 1_760_000_000;

    fn setup_mock_store() -> (StoriesStore, MockStoriesBackend) {
        let mut backend = MockStoriesBackend::new(TEST_NOW_SECS);
        let mut store = StoriesStore::new(backend.self_peer_id());
        backend.bootstrap_store(&mut store, TEST_NOW_SECS);
        (store, backend)
    }

    // -------------------------------------------------------------------------
    // 1. Viewer layout geometry, slider math, tap zones, close-by-click
    // -------------------------------------------------------------------------

    #[test]
    fn viewer_layout_switches_between_normal_and_outside_header_and_computes_siblings() {
        let normal_vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 760.0));
        let normal = ViewerLayout::compute(normal_vp);
        assert_eq!(normal.header_layout, HeaderLayout::Normal);
        assert!(normal.content.height() > normal.content.width());
        // Portrait aspect ratio 9:16 (540:960).
        let aspect = normal.content.width() / normal.content.height();
        assert!((aspect - (540.0 / 960.0)).abs() < 0.02);
        // Header sits inside the top of the story frame in Normal mode.
        assert!(normal.slider.top() >= normal.content.top());
        assert!(normal.header.top() >= normal.slider.bottom());
        // Sibling cards sit to the left and right of content.
        assert!(normal.sibling_left.geometry.right() <= normal.content.left());
        assert!(normal.sibling_right.geometry.left() >= normal.content.right());

        // Tall viewport triggers `HeaderLayout::Outside`.
        let tall_vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 1180.0));
        let tall = ViewerLayout::compute(tall_vp);
        assert_eq!(tall.header_layout, HeaderLayout::Outside);
        assert!(tall.header.bottom() <= tall.content.top());

        // Left/right tap split & close-by-click zones.
        assert!(normal.is_left_tap(Pos2::new(
            normal.content.left() + 10.0,
            normal.content.center().y
        )));
        assert!(!normal.is_left_tap(Pos2::new(
            normal.content.center().x + 20.0,
            normal.content.center().y
        )));
        assert!(normal.close_by_click_at(Pos2::new(10.0, 400.0)));
        assert!(!normal.close_by_click_at(normal.content.center()));
    }

    #[test]
    fn slider_segments_match_tdesktop_active_completed_upcoming_and_hide_on_livestream() {
        let bar = Rect::from_min_size(Pos2::new(100.0, 10.0), Vec2::new(300.0, 2.0));
        let segs = compute_slider_segments(
            bar,
            SliderState {
                index: 1,
                total: 3,
                active_progress: 0.45,
                video_stream: false,
            },
        );
        assert_eq!(segs.len(), 3);
        assert!((segs[0].fill_ratio - 1.0).abs() < 1e-5);
        assert!(segs[1].is_active);
        assert!((segs[1].fill_ratio - 0.45).abs() < 1e-5);
        assert!((segs[2].fill_ratio - 0.0).abs() < 1e-5);
        assert!(segs[0].rect.right() < segs[1].rect.left());

        let live_segs = compute_slider_segments(
            bar,
            SliderState {
                index: 0,
                total: 1,
                active_progress: 0.0,
                video_stream: true,
            },
        );
        assert!(live_segs.is_empty());
    }

    // -------------------------------------------------------------------------
    // 2. Interactive areas: rotated coordinates, hit testing, weather contrast
    // -------------------------------------------------------------------------

    #[test]
    fn rotated_area_projection_weather_contrast_and_hit_testing_work() {
        let (mut store, mut backend) = setup_mock_store();
        let mut ctrl = StoryViewerController::new();
        let featured = MockStoriesBackend::featured_interactive_story_id();
        assert!(ctrl.show(
            &mut store,
            featured,
            StoriesContext::SourcesList(StorySourcesList::NotHidden),
            ViewerConfig::default(),
            TEST_NOW_SECS,
            1_000,
        ));

        // Hit-test the weather widget center (73%, 42%).
        let weather_hit = ctrl.hit_test_area(&store, 0.73, 0.42);
        assert!(matches!(weather_hit, Some(StoryAreaHit::Weather { .. })));
        assert!(ctrl.weather_in_celsius());
        assert!(!ctrl.toggle_weather_unit());
        assert_eq!(format_temperature(22_400, true), "22°C");
        assert_eq!(format_temperature(22_400, false), "72°F");

        // Hit-test the location area center (36%, 29%).
        let loc_hit = ctrl.hit_test_area(&store, 0.36, 0.29);
        assert!(matches!(
            loc_hit,
            Some(StoryAreaHit::Location { title, .. }) if title == "Harbor Observatory"
        ));

        // Hit-test the URL area center (42%, 55%).
        let url_hit = ctrl.hit_test_area(&store, 0.42, 0.55);
        assert!(matches!(url_hit, Some(StoryAreaHit::Url { .. })));

        // Hit-test the suggested reaction area center (74%, 68%).
        let react_hit = ctrl.hit_test_area(&store, 0.74, 0.68);
        assert!(matches!(
            react_hit,
            Some(StoryAreaHit::SuggestedReaction { .. })
        ));

        // Verify luminance contrast rule (`ChooseWeatherFg`, threshold 0.705).
        assert_eq!(
            choose_weather_fg(Color32::from_rgb(255, 250, 220)),
            Color32::BLACK
        );
        assert_eq!(
            choose_weather_fg(Color32::from_rgb(20, 45, 90)),
            Color32::WHITE
        );

        // Verify rotated polygon corners rotate symmetrically around area center.
        let area = StoryArea::from_tl_coords(50.0, 50.0, 40.0, 10.0, 15.0, Some(10.0));
        let content = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(400.0, 700.0));
        let (proj, radius) = project_area_rect(area, content);
        assert!(radius > 0.0);
        let corners = rotated_rect_corners(proj, area.rotation);
        let avg_x = corners.iter().map(|p| p.x).sum::<f32>() / 4.0;
        let avg_y = corners.iter().map(|p| p.y).sum::<f32>() / 4.0;
        assert!((avg_x - proj.center().x).abs() < 1.0);
        assert!((avg_y - proj.center().y).abs() < 1.0);

        let _ = &mut backend;
    }

    // -------------------------------------------------------------------------
    // 3. Mock backend action execution, strip expand/collapse, hide/archive
    // -------------------------------------------------------------------------

    /// TGB-3008: `List::countSmallGeometry` with the dialogs widget's right-aligned position at
    /// the end of the search field, not a row of its own.
    #[test]
    fn collapsed_strip_is_right_aligned_inside_the_search_field() {
        let m = layout::StoriesStripMetrics::default();
        let field = Rect::from_min_size(Pos2::new(60.0, 9.0), Vec2::new(300.0, 35.0));
        for (count, width) in [(1, 37.0), (2, 53.0), (3, 69.0), (5, 69.0)] {
            let g = layout::collapsed_strip_geometry(&m, field, count);
            assert_eq!(
                g.right(),
                field.right(),
                "{count} userpics end at the field edge"
            );
            assert_eq!(g.width(), width, "{count} userpics");
            assert_eq!(g.top(), field.top() + 3.0, "filterTop + added");
            assert_eq!(g.height(), 29.0, "photoTop + photo + photoTop");
        }
        let g = layout::collapsed_strip_geometry(&m, field, 3);
        let first = layout::collapsed_photo_center(&m, g, 0);
        let last = layout::collapsed_photo_center(&m, g, 2);
        assert_eq!(first.x - 10.5, g.left() + 8.0);
        assert_eq!(last.x + 10.5, field.right() - 8.0);
        assert_eq!(first.y, field.center().y, "userpics centred in the field");

        let (store, backend) = setup_mock_store();
        let mut strip = StoriesStrip::new();
        strip.sync_from_store(&store, &backend);
        let shown = strip.bar_state().small_visible_indices().len();
        assert!((1..=3).contains(&shown));
        assert_eq!(
            strip.collapsed_rect(field),
            Some(layout::collapsed_strip_geometry(&m, field, shown))
        );
        assert_eq!(
            strip.band_height(),
            0.0,
            "collapsed: no band below the search bar"
        );
        strip.set_expanded_immediate(true);
        assert_eq!(strip.band_height(), 77.0, "dialogsStoriesFull.height");
    }

    #[test]
    fn mock_backend_executes_actions_and_strip_handles_expand_hysteresis_and_hide() {
        let (mut store, mut backend) = setup_mock_store();
        assert!(backend.executed_actions_count > 0);
        assert!(!store.sources(StorySourcesList::NotHidden).is_empty());
        assert_eq!(store.sources(StorySourcesList::Hidden).len(), 1);

        let mut strip = StoriesStrip::new();
        strip.sync_from_store(&store, &backend);
        assert_eq!(strip.mode(), DialogBarMode::Small);
        assert!(!strip.is_expanded());

        // Tooltip summary skips self when other peers exist.
        match strip.bar_state().tooltip_summary() {
            TooltipSummary::Peers(names) => {
                assert!(!names.is_empty());
                assert!(!names.contains(&"My Story".to_owned()));
            }
            other => panic!("expected Peers tooltip summary, got {other:?}"),
        }

        // Pull above 0.72 * 77 = 55.4 -> expands!
        assert_eq!(strip.apply_pull_height(60), Some(true));
        assert!(strip.is_expanded());
        // Pull back below 0.68 * 77 = 52.3 -> collapses!
        assert_eq!(strip.apply_pull_height(45), Some(false));
        assert!(!strip.is_expanded());

        // Hide Aurora Studio via `StoriesStore::toggle_hidden` -> moves from NotHidden to Hidden!
        let before_main = store.sources(StorySourcesList::NotHidden).len();
        let before_hidden = store.sources(StorySourcesList::Hidden).len();
        store.toggle_hidden(mock_peers::AURORA, true);
        let acts = store.take_actions();
        backend.execute_actions(&mut store, acts, TEST_NOW_SECS);
        assert_eq!(
            store.sources(StorySourcesList::NotHidden).len(),
            before_main - 1
        );
        assert_eq!(
            store.sources(StorySourcesList::Hidden).len(),
            before_hidden + 1
        );
    }

    // -------------------------------------------------------------------------
    // 4. Auto-advance, hold-to-pause, reactions, stealth mode, views stats filter
    // -------------------------------------------------------------------------

    #[test]
    fn viewer_overlay_drives_auto_advance_hold_pause_reactions_and_stealth() {
        let (mut store, mut backend) = setup_mock_store();
        let mut viewer = StoryViewerOverlay::new();
        assert!(viewer.open_peer(
            &mut store,
            &mut backend,
            mock_peers::AURORA,
            StoriesContext::SourcesList(StorySourcesList::NotHidden),
            TEST_NOW_SECS,
            10_000,
        ));
        assert_eq!(
            viewer.controller().shown_id(),
            Some(FullStoryId::new(mock_peers::AURORA, 201))
        );
        assert_eq!(viewer.controller().pause_state(), PauseState::Playing);

        // Hold-to-pause pauses immediately and resumes on release.
        viewer.controller_mut().content_pressed(true, 11_000);
        assert_eq!(viewer.controller().pause_state(), PauseState::Paused);
        viewer.controller_mut().content_pressed(false, 12_000);
        assert_eq!(viewer.controller().pause_state(), PauseState::Playing);

        // Auto-advance after 5000 ms of playing moves from story 201 -> 202.
        viewer.controller_mut().tick(
            &mut store,
            ViewerConfig::default(),
            TEST_NOW_SECS + 6,
            16_500,
        );
        assert_eq!(
            viewer.controller().shown_id(),
            Some(FullStoryId::new(mock_peers::AURORA, 202))
        );

        // Reaction + Stealth Mode activation execute cleanly against MockStoriesBackend.
        viewer
            .controller_mut()
            .send_reaction(&mut store, Some(ReactionId::Emoji("\u{1F525}".to_owned())));
        let decision = viewer
            .controller_mut()
            .setup_stealth_mode(&mut store, TEST_NOW_SECS, true);
        assert_eq!(decision, StealthActivationDecision::ReadyToActivate);
        let acts = store.take_actions();
        backend.execute_actions(&mut store, acts, TEST_NOW_SECS);
        assert!(store.stealth_mode().is_active(TEST_NOW_SECS + 10));

        // Share capability & views filter on own story.
        assert!(viewer.open_story(
            &mut store,
            &mut backend,
            MockStoriesBackend::featured_self_story_id(),
            StoriesContext::SourcesList(StorySourcesList::NotHidden),
            TEST_NOW_SECS,
            20_000,
        ));
        let cap = viewer
            .controller_mut()
            .share_requested(&store, TEST_NOW_SECS);
        assert!(matches!(
            cap,
            ShareCapability::ShareStory {
                can_copy_link: true,
                ..
            }
        ));
        assert!(
            viewer
                .controller()
                .pending_events()
                .iter()
                .any(|e| matches!(e, ViewerEvent::ShareRequested(_)))
        );

        let self_story = store
            .lookup(MockStoriesBackend::featured_self_story_id())
            .expect("self story present");
        let only_reposts =
            filter_story_views(&self_story.views.list, ViewsFilter::Reposts, "", |pid| {
                backend.peer_profile(pid).name
            });
        assert_eq!(only_reposts.len(), 2);
        let search_cedar =
            filter_story_views(&self_story.views.list, ViewsFilter::All, "cedar", |pid| {
                backend.peer_profile(pid).name
            });
        assert_eq!(search_cedar.len(), 1);
    }

    // -------------------------------------------------------------------------
    // 5. Photo decoding via tg-media & video playback via tg-video::StreamingPlayer
    // -------------------------------------------------------------------------

    #[test]
    fn mock_photo_decodes_via_tg_media_and_timestamps_format() {
        let mut backend = MockStoriesBackend::new(TEST_NOW_SECS);
        let asset = backend
            .load_story_media(MockStoriesBackend::featured_interactive_story_id())
            .expect("generated gradient PNG");
        let StoryMediaAsset::PhotoBytes(bytes) = asset else {
            panic!("expected PhotoBytes");
        };
        let (full, blurred) = decode_photo_via_tg_media(&bytes).expect("tg-media decode succeeds");
        assert_eq!(full.width, 360);
        assert_eq!(full.height, 640);
        assert_eq!(full.rgba.len(), 360 * 640 * 4);
        assert!(blurred.width >= 16 && blurred.height >= 16);

        assert_eq!(
            format_story_timestamp(TEST_NOW_SECS - 20, TEST_NOW_SECS),
            "just now"
        );
        assert_eq!(
            format_story_timestamp(TEST_NOW_SECS - 300, TEST_NOW_SECS),
            "5 minutes ago"
        );
        assert_eq!(
            format_story_timestamp(TEST_NOW_SECS - 7200, TEST_NOW_SECS),
            "2 hours ago"
        );
        assert_eq!(
            format_reply_placeholder(
                &ReplyPlaceholder::StealthModeCountdown {
                    time_left: "24:59".to_owned(),
                },
                ReplyAreaKind::Reply
            ),
            "Stealth Mode active: 24:59"
        );
    }

    #[test]
    fn video_story_decodes_and_advances_through_tg_video_streaming_player() {
        let ffmpeg = crate::media::mock::find_ffmpeg_bin();
        let ffmpeg_available = std::process::Command::new(&ffmpeg)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !ffmpeg_available {
            return;
        }
        let temp_mp4 = std::env::temp_dir().join(format!(
            "rustgram_story_video_test_{}.mp4",
            std::process::id()
        ));
        let status = Command::new(&ffmpeg)
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=180x320:rate=15:duration=1.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(&temp_mp4)
            .status()
            .expect("spawn ffmpeg");
        assert!(status.success(), "ffmpeg failed to generate test mp4");

        let (mut store, mut backend) = setup_mock_store();
        let vid_id = MockStoriesBackend::featured_video_story_id();
        backend.set_video_file(vid_id, temp_mp4.clone());

        let asset = backend.load_story_media(vid_id).expect("video asset");
        let mut cache = StoryMediaCache::new();
        let player = cache
            .ensure_video(None, vid_id, &asset, true, 0.8, false, 1_000)
            .expect("StreamingPlayer opened test mp4");
        assert!(player.current_frame().is_some());
        let state0 = player.step(None, 1_100);
        assert_eq!(state0.status, PlaybackStatus::Playing);
        let state_mid = player.step(None, 1_500);
        assert!(state_mid.position >= state0.position);

        // Feed StreamingPlayer TrackState directly into StoryViewerController.
        let mut viewer = StoryViewerOverlay::new();
        assert!(viewer.open_story(
            &mut store,
            &mut backend,
            vid_id,
            StoriesContext::SourcesList(StorySourcesList::NotHidden),
            TEST_NOW_SECS,
            1_000,
        ));
        viewer.controller_mut().update_video_playback(
            &mut store,
            state_mid,
            ViewerConfig::default(),
            TEST_NOW_SECS,
            1_500,
        );
        assert!(viewer.controller().slider_state().active_progress > 0.0);

        // Pause propagates cleanly.
        player.set_paused(true, 1_500);
        let state_paused = player.step(None, 2_000);
        assert_eq!(state_paused.status, PlaybackStatus::Paused);

        // Clean up temp video file.
        let _ = std::fs::remove_file(&temp_mp4);
    }

    #[test]
    fn caption_expand_sibling_navigation_and_non_premium_stealth_work() {
        let (mut store, mut backend) = setup_mock_store();
        let mut viewer = StoryViewerOverlay::new();
        assert!(viewer.open_story(
            &mut store,
            &mut backend,
            MockStoriesBackend::featured_interactive_story_id(),
            StoriesContext::SourcesList(StorySourcesList::NotHidden),
            TEST_NOW_SECS,
            1_000,
        ));

        // Expand caption pauses playback and fades canvas; closing resumes playback.
        assert!(viewer.controller_mut().show_full_caption(1_100));
        assert!(viewer.controller().is_caption_expanded());
        assert!(viewer.controller().is_content_faded());
        assert_eq!(viewer.controller().pause_state(), PauseState::Inactive);
        viewer.controller_mut().caption_closed(1_200);
        assert!(!viewer.controller().is_caption_expanded());
        assert_eq!(viewer.controller().pause_state(), PauseState::Playing);

        // Sibling previews exist in the SourcesList context and jump_for switches peers.
        let initial_peer = viewer.controller().shown_id().unwrap().peer;
        let has_sibling = viewer.controller().sibling_left().is_some()
            || viewer.controller().sibling_right().is_some();
        assert!(has_sibling);
        let delta = if viewer.controller().sibling_right().is_some() {
            1
        } else {
            -1
        };
        assert!(viewer.controller_mut().jump_for(
            &mut store,
            delta,
            ViewerConfig::default(),
            TEST_NOW_SECS,
            1_300,
        ));
        assert_ne!(viewer.controller().shown_id().unwrap().peer, initial_peer);

        // Non-premium Stealth Mode decision requests Premium unlock.
        backend.set_account_premium(false);
        let dec = viewer.controller_mut().setup_stealth_mode(
            &mut store,
            TEST_NOW_SECS,
            backend.account_premium(),
        );
        assert_eq!(dec, StealthActivationDecision::RequiresPremium);

        // Outgoing replies, shares, reports, and viewer-block state persist on MockStoriesBackend.
        assert!(
            backend
                .send_story_reply(
                    MockStoriesBackend::featured_interactive_story_id(),
                    "Awesome view!",
                    TEST_NOW_SECS
                )
                .is_ok()
        );
        assert_eq!(backend.sent_replies.len(), 1);
        assert!(
            backend
                .share_story(
                    MockStoriesBackend::featured_interactive_story_id(),
                    &[mock_peers::CEDAR],
                    "Check this out"
                )
                .is_ok()
        );
        assert_eq!(backend.shared_records.len(), 1);
        assert!(
            backend
                .report_story(MockStoriesBackend::featured_interactive_story_id(), "Spam")
                .is_ok()
        );
        assert_eq!(backend.reported_records.len(), 1);

        backend.set_viewer_stories_blocked(mock_peers::VIEWER_ORBIT, true);
        assert!(backend.is_viewer_stories_blocked(mock_peers::VIEWER_ORBIT));
    }

    /// Captures real `eframe` PNG screenshots of the stories strip, interactive fullscreen viewer,
    /// and own-story stats/views box into `crates/tg-app/docs/stories*.png`.
    ///
    /// Run explicitly via:
    /// `cargo test -p tg-app capture_stories_screenshots -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn capture_stories_screenshots() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let docs_dir = tg_app_core::core_types::paths::workspace_app_docs_dir();

        /// A search-field stand-in for previews: a 35 px pill across the width.
        fn preview_search_slot(ui: &mut egui::Ui, palette: &Palette) -> StoriesSearchSlot {
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), egui::Sense::hover());
            let field = Rect::from_min_size(
                Pos2::new(row.left() + 8.0, row.top() + 9.0),
                Vec2::new(row.width() - 16.0, 35.0),
            );
            ui.painter()
                .rect_filled(field, egui::CornerRadius::same(18), palette.window_bg_over);
            StoriesSearchSlot::for_field(field, palette)
        }
        let _ = std::fs::create_dir_all(&docs_dir);

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Scene {
            Strip,
            ViewerInteractive,
            ViewerViewsBox,
        }

        struct SceneSpec {
            scene: Scene,
            out_path: PathBuf,
            size: Vec2,
        }

        struct ScreenshotApp {
            scenes: Vec<SceneSpec>,
            current: usize,
            initialized_scene: Option<usize>,
            host: AppStoriesHost,
            collapsed_strip: StoriesStrip,
            night_strip: StoriesStrip,
            palette: Palette,
            frames_in_scene: u32,
            requested_for_scene: Option<usize>,
            completed_count: Arc<AtomicUsize>,
        }

        impl ScreenshotApp {
            fn setup_scene(&mut self, idx: usize) {
                let now_secs = current_unix_secs();
                let mut host = AppStoriesHost::new();
                match self.scenes[idx].scene {
                    Scene::Strip => {}
                    Scene::ViewerInteractive => {
                        let _ = host.viewer.open_story(
                            &mut host.store,
                            host.backend.as_mut(),
                            MockStoriesBackend::featured_interactive_story_id(),
                            StoriesContext::SourcesList(StorySourcesList::NotHidden),
                            now_secs,
                            1_000,
                        );
                        let cfg = ViewerConfig::default();
                        host.viewer
                            .controller_mut()
                            .tick(&mut host.store, cfg, now_secs, 2_800);
                        host.viewer.controller_mut().toggle_paused(true, 2_800);
                    }
                    Scene::ViewerViewsBox => {
                        let _ = host.viewer.open_story(
                            &mut host.store,
                            host.backend.as_mut(),
                            MockStoriesBackend::featured_self_story_id(),
                            StoriesContext::SourcesList(StorySourcesList::NotHidden),
                            now_secs,
                            1_000,
                        );
                        host.viewer.open_views_box(
                            &mut host.store,
                            host.backend.as_mut(),
                            now_secs,
                            1_200,
                        );
                    }
                }
                self.host = host;
                self.initialized_scene = Some(idx);
                self.frames_in_scene = 0;
            }
        }

        impl eframe::App for ScreenshotApp {
            fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
                let ctx = ui.ctx().clone();

                let done_so_far = self.completed_count.load(Ordering::Acquire);
                if done_so_far >= self.scenes.len() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                if done_so_far > self.current {
                    self.current = done_so_far;
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                        self.scenes[self.current].size,
                    ));
                    self.setup_scene(self.current);
                } else if self.initialized_scene != Some(self.current) {
                    self.setup_scene(self.current);
                }

                let scene = self.scenes[self.current].scene;
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(self.palette.window_bg))
                    .show(ui, |ui| match scene {
                        Scene::Strip => {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(360.0);
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(12.0);
                                        ui.label(
                                            egui::RichText::new("Expanded Stories Strip (Full)")
                                                .size(13.0)
                                                .strong()
                                                .color(self.palette.window_bold_fg),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    self.host.strip_mut().set_expanded_immediate(true);
                                    let slot = preview_search_slot(ui, &self.palette);
                                    self.host.show_strip(ui, slot, &self.palette);
                                    for (name, msg, time, rgb) in [
                                        (
                                            "Aurora Studio",
                                            "Shared a new story from Harbor Observatory",
                                            "14:22",
                                            [0xFF, 0x8A, 0x65],
                                        ),
                                        (
                                            "Cedar Labs",
                                            "Streaming video clip ready for review",
                                            "13:50",
                                            [0x66, 0xBB, 0x6A],
                                        ),
                                        (
                                            "Design Journal",
                                            "Issue #18 — Typography grids",
                                            "12:15",
                                            [0xAB, 0x47, 0xBC],
                                        ),
                                        (
                                            "Kestrel Dev",
                                            "Clean modular layout architecture!",
                                            "11:40",
                                            [0x26, 0xC6, 0xDA],
                                        ),
                                    ] {
                                        let (r, _) = ui.allocate_exact_size(
                                            Vec2::new(360.0, 58.0),
                                            egui::Sense::hover(),
                                        );
                                        let c = Pos2::new(r.left() + 32.0, r.center().y);
                                        ui.painter().circle_filled(
                                            c,
                                            20.0,
                                            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                                        );
                                        ui.painter().text(
                                            Pos2::new(r.left() + 64.0, r.top() + 18.0),
                                            egui::Align2::LEFT_CENTER,
                                            name,
                                            egui::FontId::proportional(13.5),
                                            self.palette.window_bold_fg,
                                        );
                                        ui.painter().text(
                                            Pos2::new(r.left() + 64.0, r.top() + 38.0),
                                            egui::Align2::LEFT_CENTER,
                                            msg,
                                            egui::FontId::proportional(12.0),
                                            self.palette.window_sub_text_fg,
                                        );
                                        ui.painter().text(
                                            Pos2::new(r.right() - 12.0, r.top() + 18.0),
                                            egui::Align2::RIGHT_CENTER,
                                            time,
                                            egui::FontId::proportional(11.0),
                                            self.palette.window_sub_text_fg,
                                        );
                                    }
                                });

                                ui.separator();

                                ui.vertical(|ui| {
                                    ui.set_width(360.0);
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(12.0);
                                        ui.label(
                                            egui::RichText::new("Collapsed Stories Strip (Small)")
                                                .size(13.0)
                                                .strong()
                                                .color(self.palette.window_bold_fg),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    let slot = preview_search_slot(ui, &self.palette);
                                    let _ = self.collapsed_strip.show_in_search_row(
                                        ui,
                                        slot,
                                        self.host.store(),
                                        self.host.backend.as_ref(),
                                        &self.palette,
                                    );

                                    ui.add_space(20.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(12.0);
                                        ui.label(
                                            egui::RichText::new("Night Mode — Expanded Strip")
                                                .size(13.0)
                                                .strong()
                                                .color(self.palette.window_bold_fg),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    let night = Palette::night();
                                    let slot = preview_search_slot(ui, &night);
                                    let _ = self.night_strip.show_in_search_row(
                                        ui,
                                        slot,
                                        self.host.store(),
                                        self.host.backend.as_ref(),
                                        &night,
                                    );
                                });
                            });
                        }
                        Scene::ViewerInteractive | Scene::ViewerViewsBox => {
                            self.host.update_and_render(&ctx, &self.palette);
                        }
                    });

                self.frames_in_scene += 1;
                if self.requested_for_scene != Some(self.current) && self.frames_in_scene >= 10 {
                    self.requested_for_scene = Some(self.current);
                    let path = self.scenes[self.current].out_path.clone();
                    let completed = Arc::clone(&self.completed_count);
                    let ctx_cb = ctx.clone();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::ScreenshotCallback::new(move |img| {
                            let [w, h] = img.size;
                            let mut raw = Vec::with_capacity(w * h * 4);
                            for px in &img.pixels {
                                raw.extend_from_slice(&px.to_srgba_unmultiplied());
                            }
                            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, raw) {
                                let _ = buf.save(&path);
                            }
                            completed.fetch_add(1, Ordering::AcqRel);
                            ctx_cb.request_repaint();
                        }),
                    ));
                } else {
                    ctx.request_repaint();
                }
            }
        }

        let scenes = vec![
            SceneSpec {
                scene: Scene::Strip,
                out_path: docs_dir.join("stories_strip.png"),
                size: Vec2::new(760.0, 380.0),
            },
            SceneSpec {
                scene: Scene::ViewerInteractive,
                out_path: docs_dir.join("stories_viewer.png"),
                size: Vec2::new(1120.0, 780.0),
            },
            SceneSpec {
                scene: Scene::ViewerViewsBox,
                out_path: docs_dir.join("stories_views_box.png"),
                size: Vec2::new(1120.0, 780.0),
            },
        ];

        let initial_size = scenes[0].size;
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Rustgram Stories Capture")
                .with_inner_size(initial_size)
                .with_decorations(false),
            event_loop_builder: Some(Box::new(|builder| {
                #[cfg(target_os = "windows")]
                {
                    use winit::platform::windows::EventLoopBuilderExtWindows as _;
                    builder.with_any_thread(true);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = builder;
            })),
            ..Default::default()
        };

        let _ = eframe::run_native(
            "Rustgram Stories Capture",
            options,
            Box::new(move |cc| {
                let palette = Palette::day();
                cc.egui_ctx.set_visuals(
                    palette.to_egui_visuals(tg_app_core::stand_in::theme::ThemeMode::Day),
                );
                Ok(Box::new(ScreenshotApp {
                    scenes,
                    current: 0,
                    initialized_scene: None,
                    host: AppStoriesHost::new(),
                    collapsed_strip: StoriesStrip::new(),
                    night_strip: StoriesStrip::expanded(),
                    palette,
                    frames_in_scene: 0,
                    requested_for_scene: None,
                    completed_count: Arc::new(AtomicUsize::new(0)),
                }))
            }),
        );
    }
}
