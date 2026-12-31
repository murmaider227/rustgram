//! Albums in the message list: messages of one `grouped_id` drawn as one bubble.
//!
//! Port of `Data::Groups` (`data/data_groups.cpp`), of the album branch of
//! `Element::refreshMedia` (`history/view/history_view_element.cpp`) and of
//! `HistoryView::GroupedMedia` (`history/view/media/history_view_media_grouped.cpp`).
//!
//! Every part stays a message of its own in the list. The first part draws the whole album; the
//! others are hidden rows without height (`Element::isHiddenByGroup`), so everything that looks
//! a message up by its id goes on working, whichever part it names.

use std::collections::{BTreeMap, HashMap};

use egui::{Pos2, Rect, Vec2};
use tg_app_core::stand_in::types::MsgId;
use tg_history::{
    GroupedMediaInput, GroupedMode, MediaInput, MessageLayout, Size, TextSelection,
    add_group_item_selection, is_group_item_selection,
};

use crate::history::backend::{AlbumItem, HistoryMedia, HistoryMessage};
use crate::history::bubble::hist_rect_to_egui;
use crate::history::paint_cache::MessagePaintCache;

/// `kMaxItemsInGroup` (`data/data_groups.cpp`).
const MAX_PARTS: usize = 10;

/// One message of an album.
#[derive(Debug)]
pub(super) struct AlbumPart {
    pub message: HistoryMessage,
    /// The file with its caption inside the bubble of the album (columns only).
    pub layout: Option<Box<MessageLayout>>,
    pub paint: MessagePaintCache,
}

/// What the first message of an album shows instead of itself.
#[derive(Debug)]
pub(super) struct AlbumView {
    /// The first message with the media, the caption and the marks of the whole album. In
    /// columns it has neither media nor text: each part draws its own.
    pub message: HistoryMessage,
    pub parts: Vec<AlbumPart>,
    pub mode: GroupedMode,
}

/// `GroupedMedia::DetectMode`, `None` for a message that is not a part of an album
/// (`Groups::isGrouped`, `Media::canBeGrouped`).
fn grouped_mode(msg: &HistoryMessage) -> Option<GroupedMode> {
    msg.extra.grouped_id.filter(|&id| id != 0)?;
    // Media with a timer is covered, opened once and never kept: a tile has none of that.
    if msg.is_service() || msg.extra.restricted || msg.extra.has_timer() {
        return None;
    }
    match &msg.media {
        Some(HistoryMedia::Photo(_)) => Some(GroupedMode::Grid),
        Some(HistoryMedia::Video(_)) => Some(GroupedMode::Grid),
        Some(HistoryMedia::Document(_)) => Some(GroupedMode::Column),
        _ => None,
    }
}

/// The tile of a photo or a video.
fn tile_of(msg: &HistoryMessage) -> Option<AlbumItem> {
    match &msg.media {
        Some(HistoryMedia::Photo(photo)) => Some(AlbumItem {
            msg_id: msg.id,
            width: photo.width,
            height: photo.height,
            stripped_thumb: photo.stripped_thumb.clone(),
            fallback_rgb: photo.fallback_rgb,
            video_duration_secs: None,
            is_gif: false,
            label: photo.file_name.clone(),
        }),
        Some(HistoryMedia::Video(video)) => Some(AlbumItem {
            msg_id: msg.id,
            width: video.width,
            height: video.height,
            stripped_thumb: video.stripped_thumb.clone(),
            fallback_rgb: video.fallback_rgb,
            video_duration_secs: Some(video.duration_secs),
            is_gif: video.is_gif,
            label: video.file_name.clone(),
        }),
        _ => None,
    }
}

impl AlbumView {
    fn new(messages: &[&HistoryMessage], mode: GroupedMode) -> Option<Self> {
        let mut message = (*messages.first()?).clone();
        let caption = caption_index(messages, mode).and_then(|i| messages.get(i));
        // `GroupedMedia::displayedEditBadge`: an edit of any part.
        message.edited = messages.iter().any(|m| m.edited);
        message.extra.edited_date = messages.iter().find_map(|m| m.extra.edited_date);
        message.is_sending = messages.iter().any(|m| m.is_sending);
        message.extra.send_failed = messages.iter().any(|m| m.extra.send_failed);
        message.extra.caption_above = messages.iter().any(|m| m.extra.caption_above);
        match caption {
            Some(owner) => {
                message.text = owner.text.clone();
                message.extra.translated_text = owner.extra.translated_text.clone();
            }
            None => {
                message.text = tg_text::TextWithEntities::default();
                message.extra.translated_text = None;
            }
        }
        message.media = match mode {
            GroupedMode::Grid => Some(HistoryMedia::Album(
                messages.iter().filter_map(|m| tile_of(m)).collect(),
            )),
            GroupedMode::Column => None,
        };
        let parts = messages
            .iter()
            .map(|m| AlbumPart {
                message: (*m).clone(),
                layout: None,
                paint: MessagePaintCache::default(),
            })
            .collect();
        Some(Self {
            message,
            parts,
            mode,
        })
    }

    fn shows(&self, messages: &[&HistoryMessage], mode: GroupedMode) -> bool {
        self.mode == mode
            && self.parts.len() == messages.len()
            && self
                .parts
                .iter()
                .zip(messages)
                .all(|(part, message)| part.message == **message)
    }

    /// The ids of all parts, oldest first.
    pub fn ids(&self) -> Vec<MsgId> {
        self.parts.iter().map(|part| part.message.id).collect()
    }

    /// The part whose text is shown under the album; in columns the first one with a text
    /// (`Groups::findItemToEdit`).
    pub fn text_owner(&self) -> MsgId {
        self.parts
            .iter()
            .find(|part| !part.message.text.is_empty())
            .map_or(self.message.id, |part| part.message.id)
    }

    /// What "Copy Text" and a copy of the whole selected album take (`HistoryGroupText`): the
    /// captions of all parts.
    pub fn message_for_copy(&self) -> HistoryMessage {
        let mut message = self.message.clone();
        if message.text.is_empty() {
            for part in self.parts.iter().filter(|p| !p.message.text.is_empty()) {
                if !message.text.is_empty() {
                    message.text.append_char('\n');
                }
                message.text.append(part.message.text.clone());
            }
        }
        if message.media.is_none() {
            message.media = self.parts[0].message.media.clone();
        }
        message
    }

    /// The media of the album for the layout of its bubble in columns; `size_of` measures a file
    /// with its caption (`Document::sizeForGrouping`).
    pub fn column_input(
        &self,
        has_header: bool,
        mut size_of: impl FnMut(&HistoryMessage, bool) -> Size,
    ) -> MediaInput {
        let last = self.parts.len() - 1;
        let mut part_sizes: Vec<Size> = self
            .parts
            .iter()
            .enumerate()
            .map(|(index, part)| size_of(&part.message, index == last))
            .collect();
        let width = part_sizes.iter().map(|size| size.width).max().unwrap_or(0);
        for size in &mut part_sizes {
            size.width = width;
        }
        MediaInput::Grouped(GroupedMediaInput {
            mode: GroupedMode::Column,
            part_sizes,
            is_bubble_top: !has_header,
            is_bubble_bottom: self.message.reactions.is_empty(),
            last_item_has_text: !self.parts[last].message.text.is_empty(),
            column_extra_bottom_info: self.message.views.is_some() || self.message.edited,
            hosted_instant_view: false,
        })
    }

    /// Puts every file of a column into the bubble laid out as `album`; `head` is the height of
    /// a file without its caption.
    pub fn place_parts(&mut self, album: &MessageLayout, head: impl Fn(&HistoryMessage) -> i32) {
        let rects = part_rects(album);
        for (part, rect) in self.parts.iter_mut().zip(rects) {
            let head = head(&part.message).min(rect.height);
            let mut layout = album.clone();
            layout.has_bubble = false;
            layout.unwrapped = false;
            layout.geometry = rect;
            layout.header_heights = Default::default();
            layout.media_rect = tg_history::Rect::new(rect.x, rect.y, rect.width, head);
            layout.text_rect = if part.message.text.is_empty() {
                tg_history::Rect::ZERO
            } else {
                tg_history::Rect::new(
                    rect.x + tg_history::consts::MSG_PADDING.left,
                    rect.y + head,
                    rect.width - tg_history::consts::MSG_PADDING.horizontal(),
                    rect.height - head,
                )
            };
            layout.unwrapped_content_rect = tg_history::Rect::ZERO;
            layout.bottom_info_rect = tg_history::Rect::ZERO;
            layout.reactions_rect = tg_history::Rect::ZERO;
            layout.reaction_buttons.clear();
            layout.keyboard_rect = tg_history::Rect::ZERO;
            layout.comments_rect = tg_history::Rect::ZERO;
            layout.media_layout = None;
            part.layout = Some(Box::new(layout));
        }
    }
}

/// `GroupedMedia::itemForText`: the one part with a text; none when several have one.
fn caption_index(messages: &[&HistoryMessage], mode: GroupedMode) -> Option<usize> {
    if mode == GroupedMode::Column {
        return None;
    }
    let mut with_text = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.text.is_empty())
        .map(|(index, _)| index);
    let first = with_text.next();
    if with_text.next().is_some() {
        None
    } else {
        first
    }
}

/// Where the parts of an album are inside its row (`GroupedMedia::groupItemRect`).
pub(super) fn part_rects(layout: &MessageLayout) -> Vec<tg_history::Rect> {
    let Some(grouped) = layout
        .media_layout
        .as_ref()
        .and_then(|media| media.grouped.as_ref())
    else {
        return Vec::new();
    };
    let origin = layout.media_rect;
    (0..grouped.parts.len())
        .filter_map(|index| grouped.group_item_rect(index))
        .map(|rect| rect.translated(origin.x, origin.y))
        .collect()
}

/// The part under `at` (`PointState::GroupPart`); `row` is the top left corner of the row.
pub(super) fn part_at(layout: &MessageLayout, row: Pos2, at: Pos2) -> Option<usize> {
    part_rects(layout)
        .into_iter()
        .position(|rect| hist_rect_to_egui(rect, row.x, row.y).contains(at))
}

/// The bands behind the selected files of a column
/// (`GroupedMedia::getBubbleSelectionIntervals`), inside the bubble.
pub(super) fn selection_bands(
    layout: &MessageLayout,
    row: Pos2,
    selection: TextSelection,
) -> Vec<Rect> {
    let Some(grouped) = layout
        .media_layout
        .as_ref()
        .and_then(|media| media.grouped.as_ref())
    else {
        return Vec::new();
    };
    let media = hist_rect_to_egui(layout.media_rect, row.x, row.y);
    let bubble = hist_rect_to_egui(layout.geometry_without_outside_reactions(), row.x, row.y);
    grouped
        .bubble_selection_intervals(selection)
        .into_iter()
        .map(|band| {
            Rect::from_min_size(
                Pos2::new(bubble.left(), media.top() + band.top as f32),
                Vec2::new(bubble.width(), band.height as f32),
            )
        })
        .collect()
}

/// Selection of the row of an album: everything, some parts, or nothing.
pub(super) fn selection_of(parts: &[MsgId], is_selected: impl Fn(MsgId) -> bool) -> TextSelection {
    let mut selection = TextSelection::EMPTY;
    let mut count = 0;
    for (index, &part) in parts.iter().enumerate() {
        if is_selected(part) {
            selection = add_group_item_selection(selection, index);
            count += 1;
        }
    }
    if count == parts.len() {
        tg_history::FULL_SELECTION
    } else {
        selection
    }
}

/// Whether part `index` is selected in `selection` of the row.
pub(super) fn is_part_selected(selection: TextSelection, index: usize) -> bool {
    selection.is_full() || is_group_item_selection(selection, index)
}

/// The albums among the loaded messages (`Data::Groups`).
#[derive(Debug, Default)]
pub(super) struct Albums {
    /// What the first part of every album shows.
    views: HashMap<MsgId, AlbumView>,
    /// The first part, for every part of an album.
    leaders: HashMap<MsgId, MsgId>,
}

impl Albums {
    pub fn clear(&mut self) {
        self.views.clear();
        self.leaders.clear();
    }

    /// Finds the albums in `messages` again. Returns the messages that look different now.
    pub fn refresh(&mut self, messages: &[HistoryMessage]) -> Vec<MsgId> {
        // Most chats have no albums: nothing is allocated for them.
        let mut found: BTreeMap<(bool, u64), Vec<&HistoryMessage>> = BTreeMap::new();
        for msg in messages {
            if let (Some(_), Some(id)) = (grouped_mode(msg), msg.extra.grouped_id) {
                found
                    .entry((msg.id.is_old_part(), id))
                    .or_default()
                    .push(msg);
            }
        }
        if found.is_empty() && self.leaders.is_empty() {
            return Vec::new();
        }
        let mut changed = Vec::new();
        let old_leaders = std::mem::take(&mut self.leaders);
        let mut old_views = std::mem::take(&mut self.views);
        for mut parts in found.into_values() {
            let mode = grouped_mode(parts[0]);
            // The parts of an album are all pictures or all files.
            parts.retain(|m| grouped_mode(m) == mode);
            parts.truncate(MAX_PARTS);
            let Some(mode) = mode.filter(|_| parts.len() > 1) else {
                continue;
            };
            // Local messages have negative ids: the order is the one of the list.
            let leader = parts[0].id;
            for part in &parts {
                self.leaders.insert(part.id, leader);
            }
            let kept = old_views
                .remove(&leader)
                .filter(|view| view.shows(&parts, mode));
            if kept.is_none() {
                changed.push(leader);
            }
            if let Some(view) = kept.or_else(|| AlbumView::new(&parts, mode)) {
                self.views.insert(leader, view);
            }
        }
        for (part, leader) in &old_leaders {
            if self.leaders.get(part) != Some(leader) {
                changed.push(*part);
            }
        }
        for (part, leader) in &self.leaders {
            if old_leaders.get(part) != Some(leader) {
                changed.push(*part);
            }
        }
        changed
    }

    /// Whether another message draws `id`.
    pub fn is_hidden(&self, id: MsgId) -> bool {
        self.leaders.get(&id).is_some_and(|leader| *leader != id)
    }

    /// The message that draws `id`: the first part of its album, or itself.
    pub fn leader(&self, id: MsgId) -> MsgId {
        self.leaders.get(&id).copied().unwrap_or(id)
    }

    /// The album `id` is a part of.
    pub fn of(&self, id: MsgId) -> Option<&AlbumView> {
        self.views.get(self.leaders.get(&id)?)
    }

    pub fn view_mut(&mut self, leader: MsgId) -> Option<&mut AlbumView> {
        self.views.get_mut(&leader)
    }

    /// `Session::itemOrItsGroup`.
    pub fn ids_with(&self, id: MsgId) -> Vec<MsgId> {
        self.of(id).map_or_else(|| vec![id], AlbumView::ids)
    }

    /// Takes the view of `leader` for the time it is painted; [`Self::put`] brings it back.
    pub fn take(&mut self, leader: MsgId) -> Option<AlbumView> {
        self.views.remove(&leader)
    }

    pub fn put(&mut self, leader: MsgId, view: AlbumView) {
        self.views.insert(leader, view);
    }

    /// Lets go of the prepared captions of an album that is not on screen any more.
    pub fn drop_paint(&mut self, leader: MsgId) {
        if let Some(view) = self.views.get_mut(&leader) {
            for part in &mut view.parts {
                part.paint = MessagePaintCache::default();
            }
        }
    }
}
