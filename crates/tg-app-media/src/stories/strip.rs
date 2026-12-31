//! Dialogs-list stories strip widget (`StoriesStrip`).
//!
//! Port origin: `Telegram/SourceFiles/dialogs/ui/dialogs_stories_list.h`,
//! `Telegram/SourceFiles/dialogs/ui/dialogs_stories_list.cpp`,
//! `Telegram/SourceFiles/dialogs/ui/dialogs_stories_content.cpp`,
//! `Telegram/SourceFiles/dialogs/dialogs_widget.cpp` (`setupStories`, `updateControlsGeometry`,
//! `storiesToggleExplicitExpand`) and `Telegram/SourceFiles/dialogs/dialogs.style`.
//!
//! Collapsed, the strip has no row of its own: up to three overlapping 21 px userpics sit at the
//! right end of the chat-list search field (`setLayoutConstraints(..., al_right, ...)`). Expanded,
//! it is a 77 px band right under the search bar that pushes the chat list down.
//!
//! Internally this differs from tdesktop: tdesktop morphs one `List` widget between the small and
//! the full geometry and drives it from the elastic-scroll overscroll; here the collapsed userpics
//! are painted over the search field and the band is allocated in the column with an eased height.

use std::f32::consts::PI;

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_STRIP_ID: AtomicU64 = AtomicU64::new(1);

use egui::epaint::PathStroke;
use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
};
use tg_data::PeerId;
use tg_stories::{
    DialogBarMode, DialogStoriesBarState, DialogStoriesContent, DialogStoryElement,
    RingSegmentKind, StoriesStore, StorySourcesList, StoryUploadStatus, TooltipSummary,
    build_dialog_stories_content, compute_ring_segments,
};

use crate::stories::backend::{PeerProfile, StoriesBackend};
use crate::stories::layout::{
    StoriesStripMetrics, collapsed_photo_center, collapsed_strip_geometry, compute_strip_layout,
    ring_segment_arc_angles,
};
use tg_app_core::stand_in::theme::Palette;
use tg_lang::tr;
use tg_ui::stand_in::{PopupMenuStyle, ToggleStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

/// `kFailFadeDuration`: a failed upload's red ring fades in over 350 ms.
const FAIL_FADE_SECS: f64 = 0.35;
/// Expand/collapse duration in seconds (`kStoriesExpandDuration`, 200 ms).
const EXPAND_ANIM_SECS: f64 = 0.2;
/// `st::dialogsRowHeight`: scrolling the chat list this far past the expand point collapses the
/// expanded strip (`_storiesExplicitExpandScrollTop + st::dialogsRowHeight`).
const COLLAPSE_SCROLL_SKIP: f32 = 62.0;
/// `dialogsStoriesList.readOpacity`: read stories' userpics in the collapsed strip.
const READ_OPACITY: f32 = 0.6;
/// `st::groupCallLive1`: start (top-right) of `Ui::UnreadStoryOutlineGradient`.
const UNREAD_GRADIENT_FROM: Color32 = Color32::from_rgb(0x0D, 0xCC, 0x39);
/// `st::groupCallMuted1`: end (bottom-left) of `Ui::UnreadStoryOutlineGradient`.
const UNREAD_GRADIENT_TILL: Color32 = Color32::from_rgb(0x09, 0x92, 0xEF);

/// User actions emitted by [`StoriesStrip::show_in_search_row`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoriesStripAction {
    /// Open the story viewer for `peer_id` in `list`.
    OpenStory {
        /// Peer whose story should open.
        peer_id: PeerId,
        /// Source list context (`NotHidden` or `Hidden`).
        list: StorySourcesList,
    },
    /// Open Stealth Mode box and then view `peer_id`'s stories anonymously.
    OpenStealth {
        /// Peer to open anonymously.
        peer_id: PeerId,
        /// Source list context.
        list: StorySourcesList,
    },
    /// Hide (archive) or unhide `peer_id`'s stories (`stories.togglePeerStoriesHidden`).
    ToggleHidden {
        /// Target peer.
        peer_id: PeerId,
        /// `true` to hide/archive, `false` to restore to main strip.
        hidden: bool,
    },
    /// Request loading the next page of sources (`stories.getAllStories`).
    LoadMore(StorySourcesList),
    /// Expanded state toggled (`true` = Full, `false` = Small).
    ExpandedChanged(bool),
    /// Open the story composer (`SendStoryBox`): the "+" badge on the own userpic.
    AddStory,
    /// Post a story as a channel ("Post Story" in its menu).
    PostAs(PeerId),
    /// Post this failed upload again.
    RetryUpload(u64),
    /// Stop this upload, after a question.
    StopUpload(u64),
    /// Open the box with the drafts.
    OpenDrafts,
    /// Go to a page of the main window.
    OpenPage(StripPage),
    /// Take the mark of this failed upload away.
    DismissFailedUpload(u64),
    /// The first-run click tooltip was dismissed (`setStoriesClickTooltipHidden(true)`).
    SetClickTooltipHidden(bool),
    /// Hide or return the "Add Story" button of the search field
    /// (`Stories::SetAddStoryButtonHidden`, the `dialogs-add-story-hidden` pref).
    SetAddStoryButtonHidden(bool),
}

/// A page the menu of the strip leads to (`FillSourceMenu`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StripPage {
    /// The chat of a person, a group or a channel.
    Chat(PeerId),
    /// Their profile.
    Profile(PeerId),
    /// The own stories: those on the profile, or the archive.
    OwnStories {
        /// The archive.
        archive: bool,
    },
}

/// Where the strip lives in the chat-list column (`Dialogs::Widget::updateControlsGeometry`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoriesSearchSlot {
    /// The rounded search field; the collapsed userpics right-align to its right edge.
    pub field_rect: Rect,
    /// The search field background, used for the cut-outs between overlapping userpics.
    pub field_bg: Color32,
    /// The chat-list column: a wheel scroll up there at the top of the list expands the strip.
    pub column_rect: Rect,
    /// The chat list's vertical scroll offset.
    pub list_scroll_y: f32,
    /// The chat list's largest scroll offset (`0` when all chats fit).
    pub list_scroll_max: f32,
}

impl StoriesSearchSlot {
    /// A slot for a lone search field (previews and tests): the list is at its top and only the
    /// field itself counts as the column.
    #[must_use]
    pub const fn for_field(field_rect: Rect, palette: &Palette) -> Self {
        Self {
            field_rect,
            field_bg: palette.window_bg_over,
            column_rect: field_rect,
            list_scroll_y: 0.0,
            list_scroll_max: 0.0,
        }
    }
}

/// What [`StoriesStrip::show_in_search_row`] drew this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoriesStripFrame {
    /// Triggered actions.
    pub actions: Vec<StoriesStripAction>,
    /// The collapsed userpics inside the search field, when visible.
    pub collapsed_rect: Option<Rect>,
    /// The expanded band below the search bar, when it has any height.
    pub band_rect: Option<Rect>,
    /// The "Add Story" button at the right end of the search field, when shown.
    pub add_story_rect: Option<Rect>,
}

/// The dialogs stories strip (`Dialogs::Stories::List`).
pub struct StoriesStrip {
    instance_id: u64,
    metrics: StoriesStripMetrics,
    bar_state: DialogStoriesBarState,
    active_list: StorySourcesList,
    anim_progress: f64,
    last_frame_time: Option<f64>,
    context_menu_peer: Option<PeerId>,
    context_menu: PopupMenuState,
    drafts_count: usize,
    upload_spin_phase: f32,
    expand_scroll_top: f32,
    add_story_button_hidden: bool,
    /// When each failed upload's red ring started fading in (`List::_failFade`).
    fail_fade: std::collections::HashMap<u64, f64>,
    /// The first-run "Click here to view updates from ..." tooltip was closed or the strip was
    /// clicked (`CoreSettings::storiesClickTooltipHidden`).
    click_tooltip_hidden: bool,
    /// Where the first-run tooltip's close button was last drawn (TGB-3127).
    click_tooltip_close: Option<Rect>,
}

impl Default for StoriesStrip {
    fn default() -> Self {
        Self::new()
    }
}

impl StoriesStrip {
    /// Creates a new [`StoriesStrip`] starting in the collapsed (`Small`) state.
    #[must_use]
    pub fn new() -> Self {
        let metrics = StoriesStripMetrics::default();
        let bar_state = DialogStoriesBarState::new(
            metrics.full_height as i32,
            metrics.single_full_width() as i32,
            metrics.full_left as i32,
        );
        Self {
            instance_id: NEXT_STRIP_ID.fetch_add(1, Ordering::Relaxed),
            metrics,
            bar_state,
            active_list: StorySourcesList::NotHidden,
            anim_progress: 0.0,
            last_frame_time: None,
            context_menu_peer: None,
            context_menu: PopupMenuState::new(),
            drafts_count: 0,
            upload_spin_phase: 0.0,
            expand_scroll_top: 0.0,
            add_story_button_hidden: false,
            fail_fade: std::collections::HashMap::new(),
            click_tooltip_hidden: false,
            click_tooltip_close: None,
        }
    }

    /// Creates a new [`StoriesStrip`] already expanded (`Full`) for previews/tests.
    #[must_use]
    pub fn expanded() -> Self {
        let mut strip = Self::new();
        strip.set_expanded_immediate(true);
        strip
    }

    /// Returns the currently displayed source list (`NotHidden` or `Hidden`).
    #[must_use]
    pub const fn active_list(&self) -> StorySourcesList {
        self.active_list
    }

    /// Switches between main and archived stories lists.
    pub fn set_active_list(&mut self, list: StorySourcesList) {
        self.active_list = list;
        self.context_menu_peer = None;
    }

    /// Whether the menu of somebody's userpic is open.
    #[must_use]
    pub const fn is_menu_open(&self) -> bool {
        self.context_menu_peer.is_some()
    }

    /// How many story drafts there are: the own menu leads to them.
    pub const fn set_drafts_count(&mut self, count: usize) {
        self.drafts_count = count;
    }

    /// Shows the hidden stories while the archive is open and the others in the main list;
    /// another list starts collapsed (`Widget::storiesExplicitCollapse`).
    pub fn show_list_of(&mut self, archive: bool) {
        let list = if archive {
            StorySourcesList::Hidden
        } else {
            StorySourcesList::NotHidden
        };
        if self.active_list != list {
            self.set_active_list(list);
            self.set_expanded_immediate(false);
        }
    }

    /// Whether the user hid the search field's "Add Story" button (`AddStoryButtonHidden`).
    #[must_use]
    pub const fn add_story_button_hidden(&self) -> bool {
        self.add_story_button_hidden
    }

    /// Restores the persisted `dialogs-add-story-hidden` pref.
    pub const fn set_add_story_button_hidden(&mut self, hidden: bool) {
        self.add_story_button_hidden = hidden;
    }

    /// Whether the first-run click tooltip was dismissed (`storiesClickTooltipHidden`).
    #[must_use]
    pub const fn click_tooltip_hidden(&self) -> bool {
        self.click_tooltip_hidden
    }

    /// Where the first-run tooltip's close button was drawn in the last frame, if it was.
    #[must_use]
    pub const fn click_tooltip_close_rect(&self) -> Option<Rect> {
        self.click_tooltip_close
    }

    /// Restores the persisted `storiesClickTooltipHidden` setting.
    pub const fn set_click_tooltip_hidden(&mut self, hidden: bool) {
        self.click_tooltip_hidden = hidden;
    }

    /// Returns a reference to the underlying `tg-stories` [`DialogStoriesBarState`].
    #[must_use]
    pub const fn bar_state(&self) -> &DialogStoriesBarState {
        &self.bar_state
    }

    /// Returns the current [`DialogBarMode`] (`Small`, `Changing`, or `Full`).
    #[must_use]
    pub const fn mode(&self) -> DialogBarMode {
        self.bar_state.mode()
    }

    /// Returns `true` if logically expanded.
    #[must_use]
    pub const fn is_expanded(&self) -> bool {
        self.bar_state.is_expanded()
    }

    /// Returns current animated expansion progress in `[0.0, 1.0]`.
    #[must_use]
    pub const fn anim_progress(&self) -> f64 {
        self.anim_progress
    }

    /// Requests smooth animation to expanded (`true`) or collapsed (`false`).
    pub fn request_expanded(&mut self, expanded: bool) {
        self.bar_state.set_expanded(expanded);
        self.context_menu_peer = None;
    }

    /// Immediately snaps the strip to expanded (`true`) or collapsed (`false`) without animation.
    pub fn set_expanded_immediate(&mut self, expanded: bool) {
        self.bar_state.set_expanded(expanded);
        self.anim_progress = if expanded { 1.0 } else { 0.0 };
        self.context_menu_peer = None;
    }

    /// Applies an external vertical pull height (e.g., from pulling down the dialogs scroll list)
    /// using tdesktop's exact `0.72` / `0.68` expand/collapse hysteresis.
    pub fn apply_pull_height(&mut self, height_px: i32) -> Option<bool> {
        let toggled = self.bar_state.set_expanded_height(height_px);
        let ratio = (f64::from(height_px.clamp(0, self.metrics.full_height as i32))
            / f64::from(self.metrics.full_height))
        .clamp(0.0, 1.0);
        self.anim_progress = ratio;
        toggled
    }

    /// Refreshes strip items from `store` and `backend`.
    pub fn sync_from_store(&mut self, store: &StoriesStore, backend: &dyn StoriesBackend) {
        let uploads = backend.pending_uploads();
        let mut content = build_dialog_stories_content(
            store,
            self.active_list,
            |peer_id| backend.peer_profile(peer_id).short_name,
            &uploads,
        );
        if self.active_list == StorySourcesList::NotHidden {
            let own = store.self_peer_id();
            let can_post = backend.can_post_stories_as(own);
            content.place_my_story_first(own, can_post, tg_lang::tr::lng_stories_my_name());
        }
        self.bar_state.set_content(content);
    }

    /// The collapsed geometry inside `field_rect` for the current content
    /// (`List::countSmallGeometry`), or `None` while there is nothing to show.
    #[must_use]
    pub fn collapsed_rect(&self, field_rect: Rect) -> Option<Rect> {
        let count = self.bar_state.small_visible_indices().len();
        (count > 0).then(|| collapsed_strip_geometry(&self.metrics, field_rect, count))
    }

    /// How far the strip is expanded: `0` in the search field, `1` under it.
    #[must_use]
    pub fn expanded_part(&self) -> f32 {
        self.anim_progress.clamp(0.0, 1.0) as f32
    }

    /// Height of the expanded band for the current animation progress
    /// (`_aboveScrollAdded`, eased with `anim::sineInOut`).
    #[must_use]
    pub fn band_height(&self) -> f32 {
        let t = self.anim_progress.clamp(0.0, 1.0);
        let eased = 0.5 - (PI as f64 * t).cos() / 2.0;
        (f64::from(self.metrics.full_height) * eased).round() as f32
    }

    fn step_animation(&mut self, ui: &Ui) {
        let now_t = ui.input(|i| i.time);
        let dt = self
            .last_frame_time
            .map(|prev| (now_t - prev).clamp(0.0, 0.1))
            .unwrap_or(0.016);
        self.last_frame_time = Some(now_t);

        let target = if self.bar_state.is_expanded() {
            1.0
        } else {
            0.0
        };
        if (self.anim_progress - target).abs() > 0.001 {
            let step = dt / EXPAND_ANIM_SECS;
            if self.anim_progress < target {
                self.anim_progress = (self.anim_progress + step).min(target);
            } else {
                self.anim_progress = (self.anim_progress - step).max(target);
            }
            ui.ctx().request_repaint();
        } else {
            self.anim_progress = target;
        }

        let uploading = self
            .bar_state
            .content()
            .elements
            .iter()
            .any(|e| e.uploading && !e.upload_failed);
        if uploading {
            self.upload_spin_phase = (self.upload_spin_phase + dt as f32 * 2.1) % (2.0 * PI);
            ui.ctx().request_repaint();
        }

        // `List::updateUploadAnimation`: a failed upload starts its fade once.
        let content = self.bar_state.content();
        self.fail_fade.retain(|id, _| {
            content
                .elements
                .iter()
                .any(|e| e.id == *id && e.uploading && e.upload_failed)
        });
        for e in content
            .elements
            .iter()
            .filter(|e| e.uploading && e.upload_failed)
        {
            self.fail_fade.entry(e.id).or_insert(now_t);
        }
        if self
            .fail_fade
            .values()
            .any(|&started| now_t - started < FAIL_FADE_SECS)
        {
            ui.ctx().request_repaint();
        }
    }

    /// `List::failFadeProgress`: the red ring's opacity, `EaseOutQuint` over 350 ms.
    pub(crate) fn fail_fade_progress(&self, id: u64, now: f64) -> f32 {
        self.fail_fade.get(&id).map_or(1.0, |&started| {
            let t = ((now - started) / FAIL_FADE_SECS).clamp(0.0, 1.0);
            (1.0 - (1.0 - t).powi(5)) as f32
        })
    }

    fn expand(&mut self, list_scroll_y: f32, actions: &mut Vec<StoriesStripAction>) {
        if !self.bar_state.is_expanded() {
            self.expand_scroll_top = list_scroll_y;
            self.request_expanded(true);
            actions.push(StoriesStripAction::ExpandedChanged(true));
        }
    }

    fn collapse(&mut self, actions: &mut Vec<StoriesStripAction>) {
        if self.bar_state.is_expanded() {
            self.request_expanded(false);
            actions.push(StoriesStripAction::ExpandedChanged(false));
        }
    }

    /// Renders the strip for the chat-list search row: the collapsed userpics over the right end
    /// of `slot.field_rect`, and, while expanded, the full strip in a band allocated at the
    /// cursor of `ui` (right under the search bar).
    pub fn show_in_search_row(
        &mut self,
        ui: &mut Ui,
        slot: StoriesSearchSlot,
        store: &StoriesStore,
        backend: &dyn StoriesBackend,
        palette: &Palette,
    ) -> StoriesStripFrame {
        self.sync_from_store(store, backend);
        let mut frame = StoriesStripFrame::default();
        // `Dialogs::Stories::List` stays hidden while its content has no elements; the search
        // field then shows the "Add Story" button instead (`updateAddStoryVisibility`).
        if self.bar_state.content().elements.is_empty() {
            if self.bar_state.is_expanded() || self.anim_progress > 0.0 {
                self.set_expanded_immediate(false);
            }
            if self.active_list == StorySourcesList::NotHidden
                && self.add_story_button_visible(store, backend)
            {
                self.show_add_story_button(ui, slot.field_rect, palette, &mut frame);
            }
            return frame;
        }
        self.step_animation(ui);
        let content = self.bar_state.content().clone();

        // A collapse is due once the list scrolled a row past where the strip expanded.
        if self.bar_state.is_expanded()
            && slot.list_scroll_y > self.expand_scroll_top + COLLAPSE_SCROLL_SKIP
        {
            self.collapse(&mut frame.actions);
        }

        // Raw wheel input of this frame (positive = up): the chat list's scroll area consumes
        // the smoothed delta, and a pull is a direction, not a distance.
        let (pointer, scroll_y) = ui.input(|i| {
            let wheel: f32 = i
                .raw
                .events
                .iter()
                .map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => delta.y,
                    _ => 0.0,
                })
                .sum();
            (i.pointer.hover_pos(), wheel)
        });
        // While the strip expands or collapses the userpics morph between the two states
        // (`paint_morph`); at rest the collapsed userpics sit in the search field.
        let morphing = self.anim_progress > 0.0 && self.anim_progress < 1.0;
        if self.anim_progress <= 0.0
            && let Some(small) = self.collapsed_rect(slot.field_rect)
        {
            self.paint_collapsed(ui, small, slot.field_bg, &content, backend, palette, 1.0);
            let resp = ui.interact(
                small,
                ui.make_persistent_id(("stories_strip_small", self.instance_id)),
                // Also senses drag so the press does not reach the search field's text edit
                // under the userpics (it focuses on a drag start).
                Sense::click_and_drag(),
            );
            if resp.clicked() {
                // `List::mousePressEvent`: a click expands and dismisses the tooltip for good.
                self.expand(slot.list_scroll_y, &mut frame.actions);
                self.hide_click_tooltip(&mut frame.actions);
            }
            frame.collapsed_rect = Some(small);
            // `List::toggleTooltip`: only in the window that is active.
            let window_active = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
            if !self.click_tooltip_hidden
                && window_active
                && !self.bar_state.is_expanded()
                && self.anim_progress <= 0.0
            {
                self.show_click_tooltip(ui, small, palette, &mut frame.actions);
            }
        }

        // Scrolling up at the top of the chat list pulls the strip down; scrolling down past
        // the bottom collapses it (`position.overscroll > 0` in `setupStories`).
        let over_column = pointer.is_some_and(|p| slot.column_rect.contains(p));
        if over_column && scroll_y > 0.5 && slot.list_scroll_y <= 0.5 {
            self.expand(slot.list_scroll_y, &mut frame.actions);
        } else if over_column && scroll_y < -0.5 && slot.list_scroll_y >= slot.list_scroll_max - 0.5
        {
            self.collapse(&mut frame.actions);
        }

        let band_h = self.band_height();
        if band_h >= 1.0 {
            let width = ui.available_width().max(120.0);
            self.bar_state.set_viewport_width(width as i32);
            let (band, band_resp) =
                ui.allocate_exact_size(Vec2::new(width, band_h), Sense::click_and_drag());
            // The full strip slides out from under the search bar.
            let full = Rect::from_min_size(
                Pos2::new(band.left(), band.bottom() - self.metrics.full_height),
                Vec2::new(width, self.metrics.full_height),
            );
            let painter = ui.painter().with_clip_rect(band);
            painter.rect_filled(band, 0.0, palette.window_bg);

            if band_resp.hovered() && self.anim_progress > 0.5 {
                let delta = ui.input(|i| i.smooth_scroll_delta);
                if delta.x.abs() > 0.5 && self.bar_state.scroll_by((-delta.x).round() as i32) {
                    frame
                        .actions
                        .push(StoriesStripAction::LoadMore(self.active_list));
                }
                // The band is outside the chat list's scroll area; a wheel down over it scrolls
                // the list in tdesktop, which collapses the strip after a row.
                if scroll_y < -0.5 {
                    self.collapse(&mut frame.actions);
                }
            }
            if self.anim_progress > 0.5 && band_resp.dragged() {
                let dx = -band_resp.drag_delta().x;
                if dx.abs() > 0.5 && self.bar_state.scroll_by(dx.round() as i32) {
                    frame
                        .actions
                        .push(StoriesStripAction::LoadMore(self.active_list));
                }
            }

            let layout = compute_strip_layout(&self.bar_state, &self.metrics, width, 1.0);
            if morphing {
                let target = Rect::from_min_size(band.min, full.size());
                if let Some(small) = self.collapsed_rect(slot.field_rect) {
                    self.paint_morph(ui, small, target, &layout, &content, backend, palette);
                }
            } else {
                self.paint_expanded_bar(
                    ui,
                    &painter,
                    full,
                    band,
                    &layout,
                    &content,
                    backend,
                    palette,
                    &mut frame.actions,
                );
            }
            frame.band_rect = Some(band);
        }

        if let Some(menu_peer) = self.context_menu_peer {
            self.show_context_menu(
                ui.ctx(),
                menu_peer,
                store,
                backend,
                palette,
                &mut frame.actions,
            );
        }
        frame
    }

    fn hide_click_tooltip(&mut self, actions: &mut Vec<StoriesStripAction>) {
        if !self.click_tooltip_hidden {
            self.click_tooltip_hidden = true;
            actions.push(StoriesStripAction::SetClickTooltipHidden(true));
        }
    }

    /// The first-run important tooltip under the collapsed userpics (`List::setShowTooltip`,
    /// `Ui::MakeTooltipWithClose`): `dialogsStoriesTooltipLabel` text up to
    /// `dialogsStoriesTooltipMaxWidth`, an `importantTooltipHide` close button, the arrow pointing
    /// up at the first userpic (`updateTooltipGeometry`).
    fn show_click_tooltip(
        &mut self,
        ui: &mut Ui,
        small: Rect,
        palette: &Palette,
        actions: &mut Vec<StoriesStripAction>,
    ) {
        let colors = crate::media::style::MediaColors::from_palette(palette);
        let bg = colors.color_or("importantTooltipBg", Color32::from_black_alpha(178));
        let fg = colors.color_or("importantTooltipFg", Color32::WHITE);
        let job = click_tooltip_job(&self.bar_state.tooltip_summary(), fg);
        let Some(job) = job else {
            return;
        };
        let galley = ui.painter().layout_job(job);
        let close = &tg_ui::tg_style::st::important_tooltip_hide;
        let close_w = close.width.raw() as f32;
        // `defaultImportantTooltip.padding` (10, 3, 10, 5); the close button replaces the right one.
        let (pad_l, pad_t, pad_b) = (10.0, 3.0, 5.0);
        let (arrow, radius) = (4.0, 4.0);
        let size = Vec2::new(
            pad_l + galley.size().x + close_w,
            pad_t + galley.size().y + pad_b,
        );
        let m = &self.metrics;
        let target = Rect::from_min_size(
            Pos2::new(small.left() + m.small_left, small.top()),
            Vec2::new(2.0 * m.small_photo_left + m.small_photo, small.height()),
        );
        let screen = ui.ctx().viewport_rect();
        let left = (target.center().x - size.x / 2.0)
            .min(screen.right() - size.x)
            .max(screen.left());
        let bubble = Rect::from_min_size(Pos2::new(left, target.bottom() + arrow), size);
        let area = egui::Area::new(Id::unique(("stories_click_tooltip", self.instance_id)))
            // Over the columns and under every page or box: the original makes it a child of the
            // main widget, which the layers cover. What opens later goes over what is there, so
            // the tooltip waits for an open page to close before it comes for the first time.
            .order(egui::Order::Middle)
            .fixed_pos(bubble.min)
            .constrain(false)
            .interactable(true);
        let was_shown = ui
            .ctx()
            .memory(|m| m.areas().visible_last_frame(&area.layer()));
        if !was_shown && tg_ui::over::is_covered(ui.ctx()) {
            return;
        }
        let close_rect = Rect::from_min_max(
            Pos2::new(bubble.right() - close_w, bubble.top()),
            bubble.max,
        );
        self.click_tooltip_close = Some(close_rect);
        let tip_x = target
            .center()
            .x
            .clamp(bubble.left() + 8.0, bubble.right() - 8.0);
        // The button lives on the tooltip's own layer: on the strip's layer it lay outside the
        // search row's clip and under the chat list registered after it, so it never got the
        // click (TGB-3127).
        let clicked = area
            .show(ui.ctx(), |ui| {
                ui.allocate_exact_size(bubble.size(), Sense::hover());
                let painter = ui.painter().with_clip_rect(screen);
                painter.rect_filled(bubble, CornerRadius::same(radius as u8), bg);
                painter.add(Shape::convex_polygon(
                    vec![
                        Pos2::new(tip_x - arrow, bubble.top()),
                        Pos2::new(tip_x, bubble.top() - arrow),
                        Pos2::new(tip_x + arrow, bubble.top()),
                    ],
                    bg,
                    Stroke::NONE,
                ));
                painter.galley(
                    Pos2::new(bubble.left() + pad_l, bubble.top() + pad_t),
                    galley,
                    fg,
                );
                tg_ui::icons::paint_style_icon(
                    &painter,
                    close_rect.translate(Vec2::new(
                        close.icon_position.x.raw() as f32,
                        close.icon_position.y.raw() as f32,
                    )),
                    close.icon,
                    &colors,
                    None,
                );
                let resp = ui
                    .interact(close_rect, ui.scope_id().with("close"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
                resp.clicked()
            })
            .inner;
        if clicked {
            self.hide_click_tooltip(actions);
        }
    }

    /// `Dialogs::Widget::updateAddStoryVisibility` for an empty strip: the main sources are known,
    /// the account can post stories (`Media::Stories::CanPostStory` on the self user) and the
    /// button was not hidden from its menu. The search row is only offered while not searching,
    /// which covers the focus and query conditions.
    fn add_story_button_visible(&self, store: &StoriesStore, backend: &dyn StoriesBackend) -> bool {
        !self.add_story_button_hidden
            && store.sources_known(StorySourcesList::NotHidden)
            && backend.can_post_stories_as(backend.self_peer_id())
    }

    /// The `st::dialogsAddStory` icon button at the right end of the search field
    /// (`updateAddStoryPosition`), with its "Hide" context menu (`setupAddStory`).
    fn show_add_story_button(
        &mut self,
        ui: &mut Ui,
        field_rect: Rect,
        palette: &Palette,
        frame: &mut StoriesStripFrame,
    ) {
        let style = &tg_ui::tg_style::st::dialogs_add_story;
        let size = Vec2::new(style.width.raw() as f32, style.height.raw() as f32);
        let right = field_rect.right() - tg_ui::tg_style::st::dialogs_add_story_right.raw() as f32;
        let rect = Rect::from_min_size(
            Pos2::new(
                right - size.x,
                field_rect.top() + ((field_rect.height() - size.y) / 2.0).floor(),
            ),
            size,
        );
        let label = tg_lang::tr::lng_story_add_button();
        let resp = ui
            .interact(
                rect,
                ui.make_persistent_id(("stories_add_story", self.instance_id)),
                // Drags too: the search field below takes the focus on a press, and the button
                // is gone before the click ends.
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let icon = if resp.hovered() {
            style.icon_over
        } else {
            style.icon
        };
        let colors = crate::media::style::MediaColors::from_palette(palette);
        // `iconPosition: point(-1px, -1px)` is the middle.
        tg_ui::icons::paint_style_icon(ui.painter(), rect, icon, &colors, None);
        if resp.clicked() {
            frame.actions.push(StoriesStripAction::AddStory);
        }
        resp.context_menu(|ui| {
            if ui.button(tg_lang::tr::lng_translate_menu_hide()).clicked() {
                self.add_story_button_hidden = true;
                frame
                    .actions
                    .push(StoriesStripAction::SetAddStoryButtonHidden(true));
                ui.close();
            }
        });
        frame.add_story_rect = Some(rect);
    }

    /// Paints the collapsed userpics (`List::paint` with `expandRatio == 0`): right to left so the
    /// first one is on top, each cut out of its neighbour in the field colour, with the unread
    /// gradient ring and read userpics at `readOpacity`.
    #[allow(clippy::too_many_arguments)]
    fn paint_collapsed(
        &self,
        ui: &Ui,
        small: Rect,
        field_bg: Color32,
        content: &DialogStoriesContent,
        backend: &dyn StoriesBackend,
        palette: &Palette,
        opacity: f32,
    ) {
        let painter = ui.painter();
        let m = &self.metrics;
        let radius = m.small_photo / 2.0;
        let line = m.small_line;
        let visible = self.bar_state.small_visible_indices();
        for (slot_idx, &elem_idx) in visible.iter().enumerate().rev() {
            let Some(elem) = content.elements.get(elem_idx) else {
                continue;
            };
            let center = collapsed_photo_center(m, small, slot_idx);
            let profile = backend.peer_profile(PeerId(elem.id as i64));
            let unread = elem.is_unread_in_small();
            let ring_radius = radius + 1.5 * line;
            if elem.uploading && elem.upload_failed {
                let fade = self.fail_fade_progress(elem.id, ui.input(|i| i.time));
                painter.circle_stroke(
                    center,
                    ring_radius,
                    Stroke::new(line, palette.attention_fg.gamma_multiply(opacity * fade)),
                );
            } else if elem.uploading {
                let color = UNREAD_GRADIENT_TILL;
                let sweep = ((f32::from(elem.upload_progress) / 100.0) * 2.0 * PI).max(0.35);
                let start = -PI / 2.0 + self.upload_spin_phase;
                paint_arc(
                    painter,
                    center,
                    ring_radius,
                    start,
                    start + sweep,
                    Stroke::new(line, color.gamma_multiply(opacity)),
                );
            } else if elem.has_video_stream {
                painter.circle_stroke(
                    center,
                    ring_radius,
                    Stroke::new(line, palette.attention_fg.gamma_multiply(opacity)),
                );
            } else if unread {
                paint_gradient_circle(painter, center, radius, ring_radius, line, opacity);
            }
            painter.circle_filled(center, radius + line, field_bg.gamma_multiply(opacity));
            let photo_opacity = if unread { 1.0 } else { READ_OPACITY };
            paint_avatar_circle_faded(
                painter,
                center,
                radius,
                &profile,
                initials_size(radius),
                opacity * photo_opacity,
            );
        }
    }

    /// `List::paint` while `expandRatio` is between 0 and 1: every userpic moves from its place
    /// in the search field (`small`) to its cell of the full strip (`full`) while the photo grows,
    /// the spacing widens and the names fade in (`List::computeLayout` lerps). Userpics that are
    /// not among the collapsed three start right of the last one and fade in.
    #[allow(clippy::too_many_arguments)]
    fn paint_morph(
        &self,
        ui: &Ui,
        small: Rect,
        full: Rect,
        layout: &crate::stories::layout::StripRenderLayout,
        content: &DialogStoriesContent,
        backend: &dyn StoriesBackend,
        palette: &Palette,
    ) {
        let ratio = self.morph_ratio();
        let m = &self.metrics;
        let lerp = |a: f32, b: f32| a + (b - a) * ratio;
        let painter = ui.painter();
        let small_slots = self.bar_state.small_visible_indices();
        let last_slot = small_slots.len().saturating_sub(1);
        let first_small = small_slots.first().copied().unwrap_or(0);
        let radius = lerp(m.small_photo / 2.0, m.full_photo / 2.0);
        let line = lerp(m.small_line, m.full_line_unread);
        let name_opacity = ((ratio - 0.35) / 0.65).clamp(0.0, 1.0);
        for (i, elem) in content.elements.iter().enumerate() {
            let full_center = Pos2::new(
                full.left() + layout.left_full + (i as f32 + 0.5) * layout.single_full,
                full.top() + m.full_photo_top + m.full_photo / 2.0,
            );
            let (small_center, opacity) = match small_slots.iter().position(|&e| e == i) {
                Some(slot) => (collapsed_photo_center(m, small, slot), 1.0),
                None => {
                    let offset = i as f32 - first_small as f32 - last_slot as f32;
                    let last = collapsed_photo_center(m, small, last_slot);
                    (Pos2::new(last.x + offset * m.small_shift, last.y), ratio)
                }
            };
            let center = Pos2::new(
                lerp(small_center.x, full_center.x),
                lerp(small_center.y, full_center.y),
            );
            let mut faded = painter.clone();
            faded.multiply_opacity(opacity);
            let ring_radius = radius + 1.5 * line;
            if elem.is_unread_in_small() || elem.unread_count > 0 {
                paint_gradient_circle(&faded, center, radius, ring_radius, line, 1.0);
            }
            let profile = backend.peer_profile(PeerId(elem.id as i64));
            paint_avatar_circle_faded(&faded, center, radius, &profile, initials_size(radius), 1.0);
            if name_opacity > 0.0 {
                let color = palette.window_bold_fg.gamma_multiply(name_opacity);
                let at = Pos2::new(full_center.x, full.top() + m.full_name_top + 6.0);
                paint_name_under_userpic(&faded, at, name_under_userpic(&faded, m, elem, color));
            }
        }
    }

    /// The morph's `ratio`: the strip's eased expand progress.
    fn morph_ratio(&self) -> f32 {
        let t = self.anim_progress.clamp(0.0, 1.0);
        (0.5 - (PI as f64 * t).cos() / 2.0) as f32
    }

    /// Puts the expand animation at `progress` (tests).
    #[cfg(test)]
    pub(crate) const fn set_anim_progress(&mut self, progress: f64) {
        self.anim_progress = progress;
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_expanded_bar(
        &mut self,
        ui: &mut Ui,
        painter: &Painter,
        strip_rect: Rect,
        hit_rect: Rect,
        layout: &crate::stories::layout::StripRenderLayout,
        content: &DialogStoriesContent,
        backend: &dyn StoriesBackend,
        palette: &Palette,
        actions: &mut Vec<StoriesStripAction>,
    ) {
        let photo_d = self.metrics.full_photo;
        let photo_r = photo_d / 2.0;
        let photo_top = strip_rect.top() + self.metrics.full_photo_top;
        let name_y = strip_rect.top() + self.metrics.full_name_top;

        for (i, elem) in content.elements.iter().enumerate() {
            let cell_left = strip_rect.left() + layout.left_full + (i as f32) * layout.single_full;
            let cell_rect = Rect::from_min_size(
                Pos2::new(cell_left, strip_rect.top()),
                Vec2::new(layout.single_full, strip_rect.height()),
            );
            if cell_rect.right() < strip_rect.left() || cell_rect.left() > strip_rect.right() {
                continue;
            }

            let peer_id = PeerId(elem.id as i64);
            let profile = backend.peer_profile(peer_id);
            let center = Pos2::new(cell_rect.center().x, photo_top + photo_r);

            let item_resp = ui.interact(
                cell_rect.intersect(hit_rect),
                ui.make_persistent_id((
                    "stories_strip_item",
                    self.instance_id,
                    self.active_list.index(),
                    elem.id,
                )),
                Sense::click(),
            );

            paint_story_ring(
                painter,
                center,
                photo_r + 3.0,
                elem,
                &self.metrics,
                palette,
                self.upload_spin_phase,
                self.fail_fade_progress(elem.id, ui.input(|i| i.time)),
            );
            paint_avatar_circle(painter, center, photo_r, &profile, initials_size(photo_r));

            let mut add_clicked = false;
            if elem.has_video_stream {
                let pill_rect = Rect::from_center_size(
                    Pos2::new(center.x, center.y + photo_r - 1.0),
                    Vec2::new(28.0, 12.0),
                );
                painter.rect_filled(pill_rect, CornerRadius::same(6), palette.attention_fg);
                painter.rect_stroke(
                    pill_rect,
                    CornerRadius::same(6),
                    Stroke::new(1.5, palette.window_bg),
                    egui::StrokeKind::Outside,
                );
                painter.text(
                    pill_rect.center(),
                    Align2::CENTER_CENTER,
                    "LIVE",
                    FontId::proportional(8.0),
                    Color32::WHITE,
                );
            } else if elem.mine && !elem.uploading && backend.can_post_stories_as(peer_id) {
                // `List::paintAddBadge`: a click on it posts a new story (`addStoryClicks`).
                let badge_c = Pos2::new(center.x + photo_r * 0.68, center.y + photo_r * 0.68);
                painter.circle_filled(badge_c, 9.0, palette.window_bg);
                painter.circle_filled(badge_c, 7.0, palette.window_bg_active);
                let plus_stroke = Stroke::new(2.0, palette.window_fg_active);
                painter.line_segment(
                    [
                        Pos2::new(badge_c.x - 4.0, badge_c.y),
                        Pos2::new(badge_c.x + 4.0, badge_c.y),
                    ],
                    plus_stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(badge_c.x, badge_c.y - 4.0),
                        Pos2::new(badge_c.x, badge_c.y + 4.0),
                    ],
                    plus_stroke,
                );
                let badge_rect = Rect::from_center_size(badge_c, Vec2::splat(18.0));
                add_clicked = item_resp.clicked()
                    && item_resp
                        .interact_pointer_pos()
                        .is_some_and(|p| badge_rect.contains(p));
            }

            let name_color = if elem.unread_count > 0 || elem.has_video_stream || elem.mine {
                palette.window_bold_fg
            } else {
                palette.window_sub_text_fg
            };
            let name = name_under_userpic(painter, &self.metrics, elem, name_color);
            paint_name_under_userpic(painter, Pos2::new(center.x, name_y + 6.0), name);

            let item_resp = item_resp.on_hover_text(profile.name.clone());
            // The place for an own story that is not there yet (`Stories::List::clicks`).
            let no_story_yet = elem.mine && elem.count == 0 && !elem.uploading;
            if add_clicked || (no_story_yet && item_resp.clicked()) {
                actions.push(StoriesStripAction::AddStory);
            } else if item_resp.clicked() {
                self.context_menu_peer = None;
                actions.push(StoriesStripAction::OpenStory {
                    peer_id,
                    list: self.active_list,
                });
            } else if item_resp.secondary_clicked() {
                let at = item_resp
                    .interact_pointer_pos()
                    .unwrap_or_else(|| cell_rect.center_bottom());
                let colors = crate::media::style::MediaColors::from_palette(palette);
                let style = PopupMenuStyle::default_popup(&colors);
                self.context_menu_peer = Some(peer_id);
                self.context_menu.open_at(ui.ctx(), at, &style);
            }
        }
    }

    /// The rows of the menu of `peer_id` (`Dialogs::Stories::FillSourceMenu`).
    pub(crate) fn menu_rows(
        &self,
        peer_id: PeerId,
        store: &StoriesStore,
        backend: &dyn StoriesBackend,
    ) -> Vec<(MenuItem, StoriesStripAction)> {
        let mut rows = Vec::new();
        let mut add = |label: String, icon: tg_ui::tg_style::Icon, action| {
            let id = rows.len().to_string();
            rows.push((MenuItem::action(id, label).with_style_icon(icon), action));
        };
        let profile = backend.peer_profile(peer_id);
        let uploads = backend.pending_uploads();
        let of_peer = |failed| {
            let is_one = move |u: &&StoryUploadStatus| u.peer_id == peer_id && u.failed == failed;
            uploads.iter().filter(is_one).map(|upload| upload.id)
        };
        // The one that was begun last.
        if let Some(id) = of_peer(false).next_back() {
            let label = tr::lng_story_sure_stop_title();
            add(
                label,
                st::menu_icon_cancel,
                StoriesStripAction::StopUpload(id),
            );
        }
        for id in of_peer(true) {
            let retry = StoriesStripAction::RetryUpload(id);
            add(tr::lng_story_upload_retry(), st::menu_icon_restore, retry);
            let remove = StoriesStripAction::DismissFailedUpload(id);
            add(tr::lng_story_upload_cancel(), st::menu_icon_delete, remove);
        }
        if profile.is_self {
            if self.drafts_count > 0 {
                let label = tr::lng_story_drafts_button();
                add(label, st::menu_icon_edit, StoriesStripAction::OpenDrafts);
            }
            let page = |archive| StoriesStripAction::OpenPage(StripPage::OwnStories { archive });
            add(
                tr::lng_stories_archive_button(),
                st::menu_icon_stories_archive_section,
                page(true),
            );
            add(
                tr::lng_stories_my_title(),
                st::menu_icon_stories_saved_section,
                page(false),
            );
            if self.add_story_button_hidden {
                add(
                    tr::lng_profile_action_return_story_button(),
                    st::menu_icon_story_post,
                    StoriesStripAction::SetAddStoryButtonHidden(false),
                );
            }
            return rows;
        }
        if backend.can_post_stories_as(peer_id) {
            let action = StoriesStripAction::PostAs(peer_id);
            add(
                tr::lng_story_post_button(),
                st::menu_icon_story_post,
                action,
            );
        }
        let is_channel = profile.is_broadcast || profile.is_megagroup;
        let (chat, info) = if profile.is_megagroup {
            (tr::lng_context_open_group(), tr::lng_context_view_group())
        } else if is_channel {
            (
                tr::lng_context_open_channel(),
                tr::lng_context_view_channel(),
            )
        } else {
            (
                tr::lng_profile_send_message(),
                tr::lng_context_view_profile(),
            )
        };
        let (chat_icon, info_icon) = if is_channel {
            (st::menu_icon_channel, st::menu_icon_info)
        } else {
            (st::menu_icon_chat_bubble, st::menu_icon_profile)
        };
        let page = StoriesStripAction::OpenPage;
        add(chat, chat_icon, page(StripPage::Chat(peer_id)));
        add(info, info_icon, page(StripPage::Profile(peer_id)));

        // `Media::Stories::AddStealthModeMenu`: only stories of people that were not seen yet.
        let source = store.source(peer_id).map(tg_stories::StoriesSource::info);
        let is_unseen = source.is_some_and(|info| info.unread_count > 0 && !info.has_video_stream);
        if is_unseen && !is_channel && backend.is_premium_possible() {
            let is_free =
                backend.account_premium() || store.stealth_mode().is_active(backend.server_now());
            let icon = if is_free {
                st::menu_icon_stealth
            } else {
                st::menu_icon_stealth_locked
            };
            let list = self.active_list;
            let action = StoriesStripAction::OpenStealth { peer_id, list };
            add(tr::lng_stories_view_anonymously(), icon, action);
        }
        let is_in = |list| store.sources(list).iter().any(|s| s.id == peer_id);
        let toggle = |hidden| StoriesStripAction::ToggleHidden { peer_id, hidden };
        if is_in(StorySourcesList::NotHidden) {
            let label = tr::lng_stories_archive();
            add(label, st::menu_icon_archive, toggle(true));
        }
        if is_in(StorySourcesList::Hidden) {
            let label = tr::lng_stories_unarchive();
            add(label, st::menu_icon_unarchive, toggle(false));
        }
        rows
    }

    fn show_context_menu(
        &mut self,
        ctx: &egui::Context,
        peer_id: PeerId,
        store: &StoriesStore,
        backend: &dyn StoriesBackend,
        palette: &Palette,
        actions: &mut Vec<StoriesStripAction>,
    ) {
        let rows = self.menu_rows(peer_id, store, backend);
        let (items, chosen): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let colors = crate::media::style::MediaColors::from_palette(palette);
        let clicked = self.context_menu.show(
            ctx,
            Id::unique("stories_strip_context_menu"),
            &items,
            &PopupMenuStyle::default_popup(&colors),
            &ToggleStyle::default_toggle(&colors),
        );
        let row = clicked.and_then(|id| id.parse::<usize>().ok());
        if let Some(action) = row.and_then(|row| chosen.into_iter().nth(row)) {
            if action == StoriesStripAction::SetAddStoryButtonHidden(false) {
                self.add_story_button_hidden = false;
            }
            actions.push(action);
        }
        if !self.context_menu.is_open() {
            self.context_menu_peer = None;
        }
    }
}

/// "Are you sure you want to stop uploading the story?"
/// (`Api::Stories::stopPostingWithConfirmation`). Returns the answer once there is one.
pub(super) fn show_stop_question(ctx: &egui::Context) -> Option<bool> {
    let over = tg_ui::over::Over::page(ctx, "stories_stop_question");
    let mut answer = over.back().then_some(false);
    egui::Modal::new(Id::unique("stories_stop_question")).show(ctx, |ui| {
        ui.set_max_width(320.0);
        ui.strong(tr::lng_story_sure_stop_title());
        ui.add_space(6.0);
        ui.label(tr::lng_story_sure_stop());
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(tr::lng_story_stop_button()).clicked() {
                answer = Some(true);
            }
            if ui.button(tr::lng_cancel()).clicked() {
                answer = Some(false);
            }
        });
    });
    answer
}

/// `List::computeTooltipText`: "Click here to view updates from **A**, **B** and **C**." with the
/// names in semibold, or `lng_stories_click_to_view_mine`; `None` when there is nothing to show.
pub(crate) fn click_tooltip_job(
    summary: &TooltipSummary,
    fg: Color32,
) -> Option<egui::text::LayoutJob> {
    let regular = egui::TextFormat::simple(FontId::proportional(11.0), fg);
    let bold = egui::TextFormat::simple(FontId::new(11.0, tg_ui::fonts::family_semibold()), fg);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = 200.0;
    match summary {
        TooltipSummary::Empty => return None,
        TooltipSummary::MineOnly => {
            job.append(&tg_lang::tr::lng_stories_click_to_view_mine(), 0.0, regular);
        }
        TooltipSummary::Peers(names) => {
            const MARK: &str = "\u{1}";
            let template = tg_lang::tr::lng_stories_click_to_view(MARK);
            let (before, after) = template.split_once(MARK).unwrap_or((template.as_str(), ""));
            job.append(before, 0.0, regular.clone());
            let last = names.len().saturating_sub(1);
            for (i, name) in names.iter().enumerate() {
                if i > 0 {
                    let joiner = if i == last {
                        tg_lang::tr::lng_stories_click_to_view_and_last(MARK, MARK)
                    } else {
                        tg_lang::tr::lng_stories_click_to_view_and_one(MARK, MARK)
                    };
                    // "{accumulated} and {user}": the text between the two tags.
                    let between = joiner.split(MARK).nth(1).unwrap_or(" ");
                    job.append(between, 0.0, regular.clone());
                }
                job.append(name, 0.0, bold.clone());
            }
            job.append(after, 0.0, regular);
        }
    }
    Some(job)
}

/// `(size * 13) / 33` of `EmptyUserpic::paint`.
fn initials_size(radius: f32) -> f32 {
    (2.0 * radius * 13.0 / 33.0).floor().max(1.0)
}

/// Paints the peer's userpic: its loaded small photo, or until then the empty userpic (vertical
/// gradient with initials), like `PeerData::paintUserpic` in `Dialogs::Stories::List`.
pub fn paint_avatar_circle(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    profile: &PeerProfile,
    font_size: f32,
) {
    paint_avatar_circle_faded(painter, center, radius, profile, font_size, 1.0);
}

/// [`paint_avatar_circle`] at `opacity` (`readOpacity` for read stories in the collapsed strip).
pub fn paint_avatar_circle_faded(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    profile: &PeerProfile,
    font_size: f32,
    opacity: f32,
) {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let mut faded = painter.clone();
    faded.multiply_opacity(opacity.clamp(0.0, 1.0));
    if tg_ui::userpic_images::paint_userpic_image(&faded, rect, profile.peer_id.0) {
        return;
    }
    let [r0, g0, b0] = profile.avatar_top_rgb;
    let [r1, g1, b1] = profile.avatar_bottom_rgb;
    tg_ui::userpic::paint_vertical_gradient_circle(
        &faded,
        rect,
        Color32::from_rgb(r0, g0, b0),
        Color32::from_rgb(r1, g1, b1),
    );
    faded.text(
        center,
        Align2::CENTER_CENTER,
        &profile.initials,
        // `historyPeerUserpicFont`.
        FontId::new(font_size, tg_ui::fonts::family_semibold()),
        Color32::WHITE,
    );
}

/// `Ui::UnreadStoryOutlineGradient` over the userpic square of `photo_radius` around `center`:
/// `groupCallLive1` at the top-right corner to `groupCallMuted1` at the bottom-left one.
fn unread_gradient_stroke(center: Pos2, photo_radius: f32, width: f32, opacity: f32) -> PathStroke {
    let from = Pos2::new(center.x + photo_radius, center.y - photo_radius);
    let dir = Vec2::new(-2.0 * photo_radius, 2.0 * photo_radius);
    let len_sq = dir.length_sq().max(f32::EPSILON);
    PathStroke::new_uv(width, move |_bounds, pos| {
        let t = ((pos - from).dot(dir) / len_sq).clamp(0.0, 1.0);
        UNREAD_GRADIENT_FROM
            .lerp_to_gamma(UNREAD_GRADIENT_TILL, t)
            .gamma_multiply(opacity)
    })
}

/// Unread ring of a collapsed userpic: one gradient circle of `ring_radius`.
fn paint_gradient_circle(
    painter: &Painter,
    center: Pos2,
    photo_radius: f32,
    ring_radius: f32,
    width: f32,
    opacity: f32,
) {
    let points = arc_points(center, ring_radius, -PI / 2.0, 3.0 * PI / 2.0);
    painter.add(Shape::closed_line(
        points,
        unread_gradient_stroke(center, photo_radius, width, opacity),
    ));
}

/// Paints segmented story rings matching `List::validateSegments` (`dialogs_stories_list.cpp`).
#[allow(clippy::too_many_arguments)]
pub fn paint_story_ring(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    element: &DialogStoryElement,
    metrics: &StoriesStripMetrics,
    palette: &Palette,
    upload_spin_phase: f32,
    fail_opacity: f32,
) {
    // A failed upload: the whole ring in `attentionButtonFg`, fading in (`List::paint`).
    if element.uploading && element.upload_failed {
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(
                metrics.full_line_unread,
                palette.attention_fg.gamma_multiply(fail_opacity),
            ),
        );
        return;
    }
    // Active upload ring overrides regular segments.
    if element.uploading {
        let color = UNREAD_GRADIENT_TILL;
        let sweep = ((f32::from(element.upload_progress) / 100.0) * 2.0 * PI).max(0.35);
        let start = -PI / 2.0 + upload_spin_phase;
        paint_arc(
            painter,
            center,
            radius,
            start,
            start + sweep,
            Stroke::new(metrics.full_line_unread, color),
        );
        return;
    }

    let segments = compute_ring_segments(element);
    if segments.is_empty() {
        return;
    }
    let total = segments.len() as u32;
    let photo_radius = metrics.full_photo / 2.0;
    for seg in &segments {
        let (start, end) = ring_segment_arc_angles(total, seg.index);
        let points = arc_points(center, radius, start, end);
        match seg.kind {
            RingSegmentKind::VideoStream => {
                painter.add(Shape::line(
                    points,
                    Stroke::new(metrics.full_line_unread, palette.attention_fg),
                ));
            }
            RingSegmentKind::Unread => {
                painter.add(Shape::line(
                    points,
                    unread_gradient_stroke(center, photo_radius, metrics.full_line_unread, 1.0),
                ));
            }
            RingSegmentKind::Read => {
                painter.add(Shape::line(
                    points,
                    Stroke::new(metrics.full_line_read, palette.unread_badge_muted_bg),
                ));
            }
        }
    }
}

fn arc_points(center: Pos2, radius: f32, start_rad: f32, end_rad: f32) -> Vec<Pos2> {
    let sweep = (end_rad - start_rad).abs();
    let steps = ((sweep * radius / 3.0).ceil() as usize).clamp(4, 64);
    (0..=steps)
        .map(|i| {
            let a = start_rad + (end_rad - start_rad) * (i as f32 / steps as f32);
            Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect()
}

/// Draws a smooth circular arc polyline from `start_rad` to `end_rad`.
pub fn paint_arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start_rad: f32,
    end_rad: f32,
    stroke: Stroke,
) {
    painter.add(Shape::line(
        arc_points(center, radius, start_rad, end_rad),
        stroke,
    ));
}

/// Formats `TooltipSummary` into the exact collapsed-strip tooltip text.
#[must_use]
pub fn format_tooltip_summary(summary: &TooltipSummary) -> String {
    match summary {
        TooltipSummary::Empty => "No active stories".to_owned(),
        TooltipSummary::MineOnly => "Click to view your stories".to_owned(),
        TooltipSummary::Peers(names) => {
            format!("Click to expand stories from {}", names.join(", "))
        }
    }
}

/// The name under a userpic of the expanded strip (`List::validateName`): "My Story" for the own
/// one, or its name where that does not fit.
pub(crate) fn name_under_userpic(
    painter: &Painter,
    metrics: &StoriesStripMetrics,
    elem: &DialogStoryElement,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let font = FontId::proportional(11.0);
    let space = painter
        .layout_no_wrap(" ".to_owned(), font.clone(), color)
        .size()
        .x;
    // `AvailableNameWidth`
    let width = metrics.single_full_width() - 2.0 * space;
    if elem.mine {
        let my = tg_lang::tr::lng_stories_my_name();
        let my = painter.layout_no_wrap(my, font.clone(), color);
        if my.size().x <= width {
            return my;
        }
    }
    let mut job = egui::text::LayoutJob::simple_singleline(elem.name.clone(), font, color);
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}

fn paint_name_under_userpic(painter: &Painter, center: Pos2, name: std::sync::Arc<egui::Galley>) {
    let at = center - name.size() / 2.0;
    painter.galley(at, name, Color32::PLACEHOLDER);
}
