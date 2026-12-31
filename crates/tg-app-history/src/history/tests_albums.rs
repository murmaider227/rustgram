//! Albums in a chat: photos, videos and files with one `grouped_id` are one bubble
//! (`HistoryView::GroupedMedia`, `Data::Groups`).
//!
//! `album_pictures` writes `album_*.png` into `$ALBUM_SNAP_DIR` when that variable is set; with
//! `$ALBUM_SNAP_BEFORE` the parts carry no album, as the list showed them before.

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use tg_text::TextWithEntities;

use crate::history::backend::{
    DocumentAttachment, HistoryMedia, HistoryMessage, PhotoAttachment, ReactionCounter,
    VideoAttachment,
};
use crate::history::inline_media::InlineMediaDescriptor;
use crate::history::inner::InnerEvent;
use crate::history::mock::synthetic_stripped_thumb;
use crate::history::tests_w4_text_snap::{
    InnerState, click_at, group_peer, inner_harness, message,
};
use tg_app_core::core_types::dto::inline_media::FileLoadState;
use tg_app_core::core_types::misc::InlineDocumentData;
use tg_app_core::stand_in::types::{MsgId, PeerKind};

type View = Harness<'static, InnerState>;

const ALBUM: u64 = 77;

fn photo(id: i32, (width, height): (i32, i32), caption: &str) -> HistoryMessage {
    let mut msg = message(group_peer(), id, 1001, "Mira Vance", caption);
    msg.date_unix = 1_795_340_700;
    msg.media = Some(HistoryMedia::Photo(PhotoAttachment {
        width,
        height,
        stripped_thumb: Some(synthetic_stripped_thumb((id * 29) as u8)),
        fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
        file_name: format!("photo_{id}.jpg"),
        size_bytes: 200_000,
    }));
    msg.extra.grouped_id = Some(ALBUM);
    msg
}

fn video(id: i32) -> HistoryMessage {
    let mut msg = photo(id, (1280, 720), "");
    msg.media = Some(HistoryMedia::Video(VideoAttachment {
        width: 1280,
        height: 720,
        duration_secs: 14,
        size_bytes: 3_000_000,
        is_gif: false,
        stripped_thumb: Some(synthetic_stripped_thumb(0x63)),
        fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
        file_name: "clip.mp4".to_owned(),
    }));
    msg
}

fn file(id: i32, name: &str, mime: &str, caption: &str) -> HistoryMessage {
    let mut msg = photo(id, (1, 1), caption);
    msg.media = Some(HistoryMedia::Document(DocumentAttachment {
        file_name: name.to_owned(),
        size_bytes: 1_400_000,
        mime_type: mime.to_owned(),
        thumb_rgb: None,
    }));
    msg
}

fn pictures() -> Vec<HistoryMessage> {
    vec![
        photo(11, (1280, 800), ""),
        photo(12, (800, 800), "Three days in the hills"),
        photo(13, (800, 1200), ""),
        video(14),
    ]
}

fn files() -> Vec<HistoryMessage> {
    vec![
        file(21, "route.pdf", "application/pdf", ""),
        file(
            22,
            "packing list.xlsx",
            "application/zip",
            "What everyone brings, please check your line",
        ),
        file(23, "tickets.pdf", "application/pdf", "And the tickets"),
    ]
}

fn view(messages: Vec<HistoryMessage>) -> View {
    inner_harness(messages, Vec2::new(560.0, 620.0))
}

fn bubbles(view: &View, ids: impl IntoIterator<Item = i32>) -> Vec<Option<Rect>> {
    let inner = &view.state().inner;
    ids.into_iter()
        .map(|id| inner.last_painted_bubble_rect(MsgId(id)))
        .collect()
}

/// Where part `index` of the album that `leader` draws is on screen.
fn part(view: &View, leader: i32, index: usize) -> Rect {
    let inner = &view.state().inner;
    let layout = inner
        .cached_message_layout(MsgId(leader))
        .expect("laid out");
    let bubble = inner
        .last_painted_bubble_rect(MsgId(leader))
        .expect("painted");
    let rect = crate::history::album::part_rects(layout)[index];
    let row = bubble.min - Vec2::new(layout.geometry.x as f32, layout.geometry.y as f32);
    crate::history::bubble::hist_rect_to_egui(rect, row.x, row.y)
}

fn right_click(view: &mut View, pos: Pos2) {
    view.input_mut().events.push(Event::PointerMoved(pos));
    view.step();
    for pressed in [true, false] {
        view.input_mut().events.push(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        view.step();
    }
    view.run_steps(4);
}

fn choose(view: &mut View, label: &str) {
    use egui_kittest::kittest::Queryable as _;
    let pos = view.get_by_label(label).rect().center();
    view.state_mut().events.clear();
    click_at(view, pos);
    view.step();
}

fn ids(list: &[i32]) -> Vec<MsgId> {
    list.iter().map(|&id| MsgId(id)).collect()
}

#[test]
fn an_album_is_one_bubble_with_its_caption() {
    let view = view(pictures());
    let shown = bubbles(&view, 11..=14);
    assert!(shown[0].is_some());
    assert_eq!(&shown[1..], [None, None, None], "one bubble for four parts");
    let inner = &view.state().inner;
    let layout = inner.cached_message_layout(MsgId(11)).expect("laid out");
    assert!(layout.has_bubble, "a caption needs a bubble");
    assert!(
        !layout.text_rect.is_empty(),
        "the caption of the second photo"
    );
    let rects = crate::history::album::part_rects(layout);
    assert_eq!(rects.len(), 4);
    for (i, a) in rects.iter().enumerate() {
        assert!(a.width > 0 && a.height > 0);
        for b in &rects[i + 1..] {
            let apart =
                a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y;
            assert!(apart, "tiles do not overlap: {a:?} {b:?}");
        }
    }
    let rows: i32 = inner
        .list_items()
        .iter()
        .skip(1)
        .map(|item| item.height)
        .sum();
    assert_eq!(rows, 0, "hidden parts take no room");
}

#[test]
fn several_captions_of_pictures_are_not_shown_and_the_album_needs_no_bubble() {
    // `GroupedMedia::itemForText`: only the one text of an album is its caption.
    let mut parts = pictures();
    parts[0].text = TextWithEntities::simple("one");
    for part in &mut parts {
        part.outgoing = true;
    }
    let view = view(parts);
    let layout = view
        .state()
        .inner
        .cached_message_layout(MsgId(11))
        .expect("laid out");
    assert!(layout.text_rect.is_empty());
    assert!(!layout.has_bubble);
}

#[test]
fn files_of_an_album_are_a_column_with_a_caption_each() {
    let view = view(files());
    let shown = bubbles(&view, 21..=23);
    let bubble = shown[0].expect("the bubble");
    assert_eq!(&shown[1..], [None, None]);
    let rects: Vec<Rect> = (0..3).map(|i| part(&view, 21, i)).collect();
    for pair in rects.windows(2) {
        assert!(
            (pair[0].bottom() - pair[1].top()).abs() < 0.5,
            "under each other"
        );
    }
    assert_eq!(rects[0].height(), 54.0, "no caption: 5 + 44 + 5");
    assert!(rects[1].height() > 70.0, "with its caption");
    assert!(rects.iter().all(|r| bubble.contains_rect(*r)));
}

/// While messages are selected, a press on the words of another one adds it: it cleared the selection.
#[test]
fn a_click_on_text_or_a_picture_adds_the_message_to_the_selection() {
    let text = |id, words| message(group_peer(), id, 1001, "Mira Vance", words);
    let mut single = photo(33, (800, 500), "");
    single.extra.grouped_id = None;
    let mut view = view(vec![
        text(31, "The first one"),
        text(32, "The second one"),
        single,
    ]);
    view.state_mut().inner.toggle_select_message(MsgId(31));
    view.run_steps(4);
    for (id, expected) in [(32, &[31, 32][..]), (33, &[31, 32, 33]), (32, &[31, 33])] {
        let bubble = bubbles(&view, [id])[0].expect("painted");
        // On the words: they are above the bottom left corner of the bubble.
        let words = bubble.left_bottom() + Vec2::new(24.0, -16.0);
        click_at(&mut view, words);
        let mut selected = view.state().inner.selected_msg_ids();
        selected.sort();
        assert_eq!(selected, ids(expected), "after {id}");
    }
    assert_eq!(view.state().events, [], "the picture stays closed");
}

#[test]
fn a_picture_opens_itself_and_is_selected_alone() {
    let mut view = view(pictures());
    let tile = part(&view, 11, 2).center();
    click_at(&mut view, tile);
    let opened = InnerEvent::OpenMedia {
        msg_id: MsgId(13),
        album_index: None,
    };
    assert_eq!(view.state().events, [opened]);

    // "Select" on a tile takes that tile; then a click on another one adds it, and a click
    // beside the album takes all of it.
    right_click(&mut view, tile);
    choose(&mut view, "Select");
    assert_eq!(view.state().inner.selected_msg_ids(), ids(&[13]));
    let first = part(&view, 11, 0).center();
    view.state_mut().events.clear();
    click_at(&mut view, first);
    assert_eq!(
        view.state().events,
        [],
        "nothing opens while messages are selected"
    );
    let mut selected = view.state().inner.selected_msg_ids();
    selected.sort();
    assert_eq!(selected, ids(&[11, 13]));
    let beside = Pos2::new(548.0, first.y);
    click_at(&mut view, beside);
    assert_eq!(view.state().inner.selected_count(), 4);
    click_at(&mut view, beside);
    assert_eq!(view.state().inner.selected_count(), 0);
}

#[test]
fn the_menu_forwards_and_deletes_all_and_answers_the_part() {
    let mut view = view(pictures());
    view.state_mut().peer_info.can_delete = true;
    let tile = part(&view, 11, 2).center();
    right_click(&mut view, tile);
    choose(&mut view, "Forward");
    assert_eq!(
        view.state().events,
        [InnerEvent::Forward(ids(&[11, 12, 13, 14]))]
    );
    right_click(&mut view, tile);
    choose(&mut view, "Delete");
    assert_eq!(
        view.state().events,
        [InnerEvent::Delete(ids(&[11, 12, 13, 14]))]
    );
    right_click(&mut view, tile);
    choose(&mut view, "Reply");
    assert_eq!(view.state().events, [InnerEvent::Reply(MsgId(13))]);
    // On the caption the album is meant.
    let caption = {
        let bubble = bubbles(&view, [11])[0].expect("painted");
        Pos2::new(bubble.left() + 40.0, bubble.bottom() - 12.0)
    };
    right_click(&mut view, caption);
    choose(&mut view, "Reply");
    assert_eq!(view.state().events, [InnerEvent::Reply(MsgId(11))]);
}

/// The labels of the open menu.
fn offers(view: &View, label: &str) -> bool {
    use egui_kittest::kittest::Queryable as _;
    view.query_by_label(label).is_some()
}

#[test]
fn the_menu_over_selected_parts_is_about_them_and_not_about_the_album() {
    // `HistoryInner::showContextMenu` with `isUponSelected == 2`: `forwardSelected`,
    // `confirmDeleteSelected`.
    let mut view = view(pictures());
    view.state_mut().peer_info.can_delete = true;
    let tile = part(&view, 11, 2).center();
    view.state_mut().inner.toggle_select_message(MsgId(13));
    view.run_steps(2);
    right_click(&mut view, tile);
    assert!(!offers(&view, "Delete"), "\"Delete\" is about one message");
    choose(&mut view, "Delete Selected");
    assert_eq!(view.state().events, [InnerEvent::Delete(ids(&[13]))]);
    assert_eq!(view.state().inner.selected_msg_ids(), ids(&[13]));
    right_click(&mut view, tile);
    choose(&mut view, "Forward Selected");
    assert_eq!(view.state().events, [InnerEvent::Forward(ids(&[13]))]);
}

#[test]
fn beside_the_selected_parts_nothing_is_forwarded_or_deleted() {
    // `isUponSelected == -2`: the messages are selected, the pointer is on another one.
    let mut view = view(pictures());
    view.state_mut().peer_info.can_delete = true;
    view.state_mut().inner.toggle_select_message(MsgId(13));
    view.run_steps(2);
    let other = part(&view, 11, 0).center();
    right_click(&mut view, other);
    for label in ["Delete", "Delete Selected", "Forward", "Forward Selected"] {
        assert!(!offers(&view, label), "{label}");
    }
    choose(&mut view, "Select");
    let mut selected = view.state().inner.selected_msg_ids();
    selected.sort();
    assert_eq!(selected, ids(&[11, 13]));
}

#[test]
fn a_piece_of_the_caption_is_quoted_from_the_part_that_has_it() {
    let mut view = view(pictures());
    let caption = {
        let bubble = bubbles(&view, [11])[0].expect("painted");
        Pos2::new(bubble.left() + 14.0, bubble.bottom() - 14.0)
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let end = caption + Vec2::new(60.0, 0.0);
    for event in [
        Event::PointerMoved(caption),
        button(caption, true),
        Event::PointerMoved(caption + Vec2::new(20.0, 0.0)),
        Event::PointerMoved(end),
        button(end, false),
    ] {
        view.input_mut().events.push(event);
        view.step();
    }
    let quote = view.state().inner.selected_quote_for_msg(MsgId(12));
    let quote = quote.expect("the part with the caption is quoted");
    assert!("Three days in the hills".starts_with(quote.text.as_str()));
}

#[test]
fn a_picture_with_a_timer_is_no_tile_of_an_album() {
    // It is covered, opened once and never saved or forwarded; a tile knows nothing of that.
    let mut parts = pictures();
    parts[2].extra.ttl_seconds = Some(i32::MAX);
    let view = view(parts);
    let inner = &view.state().inner;
    assert_eq!(inner.with_album(MsgId(11)), ids(&[11, 12, 14]));
    assert_eq!(inner.with_album(MsgId(13)), ids(&[13]));
}

/// `count` messages of one line from `first` on.
fn lines(first: i32, count: i32) -> Vec<HistoryMessage> {
    (first..first + count)
        .map(|id| message(group_peer(), id, 1002, "Ivo Marten", "one line of words"))
        .collect()
}

#[test]
fn a_drag_that_ends_on_an_album_selects_all_of_it() {
    // `addSelectionRange` -> `changeSelectionAsGroup`.
    let mut messages = lines(5, 1);
    messages.extend(pictures());
    let mut view = view(messages);
    let from = bubbles(&view, [5])[0].expect("painted").left_bottom() + Vec2::new(14.0, -14.0);
    let to = part(&view, 11, 1).center();
    crate::history::tests_w5_copy_snap::drag(&mut view, from, to);
    let mut selected = view.state().inner.selected_msg_ids();
    selected.sort();
    assert_eq!(selected, ids(&[5, 11, 12, 13, 14]));
}

#[test]
fn an_album_gets_its_corners_anew_when_a_message_follows_it() {
    let mut next = lines(15, 1).remove(0);
    next.from_id = pictures()[0].from_id;
    next.sender_name = pictures()[0].sender_name.clone();
    next.date_unix = pictures()[0].date_unix + 30;
    let mut all = pictures();
    all.push(next.clone());
    let expected = view(all).state().inner.bubble_corners(MsgId(11));
    let mut view = view(pictures());
    assert_ne!(view.state().inner.bubble_corners(MsgId(11)), expected);
    view.state_mut().inner.append_message(next, PeerKind::Group);
    view.run_steps(6);
    assert_eq!(view.state().inner.bubble_corners(MsgId(11)), expected);
}

#[test]
fn the_view_stays_when_an_album_above_it_loses_a_part() {
    let mut messages = lines(1, 9);
    messages.extend(pictures());
    messages.extend(lines(30, 60));
    let mut view = view(messages);
    // The album is measured, then scrolled out of view.
    for id in [12, 45] {
        let InnerState { inner, store, .. } = view.state_mut();
        inner.jump_to_message(MsgId(id), store, PeerKind::Group, 0);
        view.run_steps(4);
    }
    assert_eq!(bubbles(&view, [11]), [None], "above the view");
    let before = bubbles(&view, [45])[0].expect("on screen");
    view.state_mut()
        .inner
        .remove_messages_collapsing(&ids(&[13, 14]), PeerKind::Group, 1_000.0);
    view.run_steps(4);
    let after = bubbles(&view, [45])[0].expect("still on screen");
    assert_eq!(before.top(), after.top());
}

#[test]
fn a_page_that_completes_an_album_keeps_what_is_below_it() {
    let mut messages = pictures().split_off(2);
    messages.extend(lines(30, 60));
    let mut view = view(messages);
    {
        let InnerState { inner, store, .. } = view.state_mut();
        inner.jump_to_message(MsgId(13), store, PeerKind::Group, 0);
    }
    view.run_steps(4);
    let before = bubbles(&view, [30])[0].expect("on screen");
    let mut older = lines(1, 9);
    older.extend(pictures().into_iter().take(2));
    let total_count = older.len();
    let page = tg_app_core::history::backend::HistorySlice {
        messages: older,
        loaded_at_top: true,
        loaded_at_bottom: false,
        unread_count: 0,
        first_unread_id: None,
        total_count,
    };
    view.state_mut()
        .inner
        .prepend_older_slice(page, PeerKind::Group);
    view.run_steps(4);
    let after = bubbles(&view, [30])[0].expect("still on screen");
    assert!(
        (before.top() - after.top()).abs() <= 1.0,
        "{before:?} -> {after:?}"
    );
}

#[test]
fn parts_come_late_change_and_go() {
    let mut parts = pictures();
    let late = parts.pop().expect("four parts");
    let mut view = view(parts);
    let before = bubbles(&view, [11])[0].expect("painted");
    assert_eq!(view.state().inner.with_album(MsgId(12)).len(), 3);

    assert!(
        view.state_mut()
            .inner
            .apply_live_added_message(late, PeerKind::Group)
    );
    view.run_steps(3);
    assert_eq!(view.state().inner.with_album(MsgId(12)).len(), 4);
    assert_eq!(bubbles(&view, 12..=14), [None, None, None]);

    // The caption is edited, on a part that another message draws.
    let mut edited = view.state().inner.messages()[1].clone();
    edited.text =
        TextWithEntities::simple("Four days in the hills and one more by the lake below them");
    edited.edited = true;
    view.state_mut().inner.update_message_in_place(edited);
    view.run_steps(3);
    let after = bubbles(&view, [11])[0].expect("painted");
    assert_ne!(before.height(), after.height());

    // The first part goes: the next one draws the album.
    view.state_mut()
        .inner
        .remove_messages(&[MsgId(11)], PeerKind::Group);
    view.run_steps(3);
    assert!(bubbles(&view, [12])[0].is_some());
    assert_eq!(bubbles(&view, 13..=14), [None, None]);
    // One left: a plain photo again.
    view.state_mut()
        .inner
        .remove_messages(&ids(&[12, 14]), PeerKind::Group);
    view.run_steps(3);
    assert!(bubbles(&view, [13])[0].is_some());
    assert_eq!(view.state().inner.with_album(MsgId(13)), ids(&[13]));
}

#[test]
fn an_album_that_is_sent_stays_one_bubble() {
    let mut parts = pictures();
    for (i, part) in parts.iter_mut().enumerate() {
        part.id = MsgId(-100 + i as i32);
        part.outgoing = true;
        part.is_sending = true;
    }
    let mut view = view(parts);
    let shown = |view: &View| view.state().inner.painted_message_ids().len();
    assert_eq!(bubbles(&view, [-99, -98, -97]), [None, None, None]);
    assert_eq!(shown(&view), 4);
    for (i, mut sent) in pictures().into_iter().enumerate() {
        sent.outgoing = true;
        sent.extra.grouped_id = Some(5);
        let local = MsgId(-100 + i as i32);
        let inner = &mut view.state_mut().inner;
        assert!(inner.replace_local_message(local, sent, PeerKind::Group));
    }
    view.run_steps(3);
    assert!(bubbles(&view, [11])[0].is_some());
    assert_eq!(bubbles(&view, 12..=14), [None, None, None]);
}

#[test]
fn a_jump_to_a_part_shows_the_album_and_copy_takes_the_captions() {
    let mut messages: Vec<HistoryMessage> = (1..=9)
        .map(|id| {
            message(
                group_peer(),
                id,
                1002,
                "Ivo Marten",
                "words before the album",
            )
        })
        .collect();
    messages.extend(pictures());
    messages
        .extend((30..60).map(|id| message(group_peer(), id, 1002, "Ivo Marten", "words after it")));
    let mut view = view(messages);
    assert_eq!(bubbles(&view, [11]), [None], "above the view");
    {
        let InnerState { inner, store, .. } = view.state_mut();
        inner.jump_to_message(MsgId(14), store, PeerKind::Group, 0);
    }
    view.run_steps(3);
    assert!(bubbles(&view, [11])[0].is_some(), "the album with the part");

    let inner = &mut view.state_mut().inner;
    for id in 11..=14 {
        inner.toggle_select_message(MsgId(id));
    }
    assert_eq!(inner.extract_selected_text(), "Three days in the hills");
}

#[test]
fn album_pictures() {
    let Some(dir) = std::env::var_os("ALBUM_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let before = std::env::var_os("ALBUM_SNAP_BEFORE").is_some();
    let reaction = ReactionCounter {
        emoji: "👍".to_owned(),
        count: 3,
        chosen: false,
    };
    for (name, mut messages) in [
        ("photos", pictures()),
        ("files", files()),
        (
            "gif",
            vec![
                photo(31, (800, 800), "The way up"),
                gif(32, (800, 800)),
                photo(33, (800, 800), ""),
            ],
        ),
    ] {
        if before {
            for msg in &mut messages {
                msg.extra.grouped_id = None;
            }
        }
        messages[0].reactions = vec![reaction.clone()];
        let mut view = view(messages);
        view.run_steps(4);
        let tag = if before { "before" } else { "after" };
        let image = view.render().expect("render");
        image
            .save(dir.join(format!("album_{name}_{tag}.png")))
            .expect("save");
    }
}

fn gif(id: i32, (width, height): (i32, i32)) -> HistoryMessage {
    let mut msg = video(id);
    if let Some(HistoryMedia::Video(video)) = &mut msg.media {
        video.is_gif = true;
        video.width = width;
        video.height = height;
    }
    msg
}

fn describe(view: &mut View, id: i32, descriptor: InlineMediaDescriptor) {
    let InnerState { inner, store, .. } = view.state_mut();
    store.set_media_descriptor(group_peer(), MsgId(id), descriptor);
    inner.request_media_descriptor(group_peer(), MsgId(id), store);
}

/// `Gif::drawGrouped`: a GIF is a tile like a video, and downloads with a click on it.
#[test]
fn a_gif_is_a_tile_of_its_album() {
    let mut view = view(vec![
        photo(11, (800, 800), "The way up"),
        gif(12, (800, 800)),
        photo(13, (800, 800), ""),
    ]);
    view.run_steps(4);
    let [Some(first), second, third] = bubbles(&view, 11..=13)[..] else {
        panic!("the album is not painted");
    };
    assert_eq!((second, third), (None, None), "one bubble for all");
    let tile = part(&view, 11, 1);
    assert!(first.contains_rect(tile));

    let not_here = InlineMediaDescriptor {
        file_load: Some(FileLoadState::NotLoaded),
        ..InlineMediaDescriptor::default()
    };
    describe(&mut view, 12, not_here);
    view.run_steps(2);
    click_at(&mut view, tile.center());
    view.run_steps(2);
    let calls = view.state().store.download_calls();
    assert_eq!(calls, [(MsgId(12), true)], "it has to come first");
    assert_eq!(view.state().events, []);

    let here = InlineMediaDescriptor {
        file_load: Some(FileLoadState::Loaded),
        ..InlineMediaDescriptor::default()
    };
    describe(&mut view, 12, here);
    view.run_steps(2);
    click_at(&mut view, tile.center());
    assert!(
        matches!(
            view.state().events.as_slice(),
            [InnerEvent::OpenMedia {
                msg_id: MsgId(12),
                ..
            }]
        ),
        "{:?}",
        view.state().events
    );
}

/// `Gif::fullFeaturedGrouped`: only a tile from side to side moves by itself.
#[test]
fn a_gif_moves_in_a_wide_tile_only() {
    let Some(mp4) = crate::history::tests_round_video_snap::generated_round_mp4("album_gif") else {
        return;
    };
    let moves = |sizes: [(i32, i32); 2]| {
        let mut view = view(vec![photo(11, sizes[0], ""), gif(12, sizes[1])]);
        let clip = InlineMediaDescriptor {
            file_load: Some(FileLoadState::Loaded),
            video_data: Some(InlineDocumentData::Bytes(mp4.clone())),
            ..InlineMediaDescriptor::default()
        };
        view.run_steps(2);
        describe(&mut view, 12, clip);
        view.run_steps(4);
        view.state().inner.media_runtime().is_clip_open(MsgId(12))
    };
    assert!(moves([(1600, 600), (1600, 600)]), "one above the other");
    assert!(!moves([(800, 1200), (800, 1200)]), "side by side");
}

/// Every part of an album is a post of its own (`HistoryInner::paintEvent` walks over the hidden
/// views, too).
#[test]
fn every_part_of_an_album_counts_as_viewed() {
    let mut messages = pictures();
    for message in &mut messages {
        message.views = Some(3);
    }
    let mut view = view(messages);
    view.run_steps(4);
    let counted = &view.state().store.ext.counted_views;
    let all: Vec<MsgId> = counted.iter().flat_map(|(_, ids)| ids.clone()).collect();
    for id in ids(&[11, 12, 13, 14]) {
        assert!(all.contains(&id), "{id:?} of {counted:?}");
    }
}
