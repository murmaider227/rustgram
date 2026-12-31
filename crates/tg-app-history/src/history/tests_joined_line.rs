//! The line "{who} added you to this channel".

use tg_app_core::history::backend::{HistoryMessage, HistorySlice, ServiceAction};
use tg_app_core::stand_in::types::{MsgId, PeerKind};

use super::inner::HistoryInnerWidget;
use super::tests_w4_text_snap::{group_peer, message};

const KIND: PeerKind = PeerKind::Channel;

fn said(id: i32) -> HistoryMessage {
    HistoryMessage {
        date_unix: 1000 + id * 10,
        ..message(group_peer(), id, 1002, "Ivo Marten", "A post")
    }
}

fn line(date: i32) -> HistoryMessage {
    let text = tg_lang::tr::lng_action_add_you("Robin");
    HistoryMessage {
        id: MsgId::JOINED_LINE,
        date_unix: date,
        service: Some(ServiceAction::Custom(text)),
        ..said(1)
    }
}

fn list(loaded_at_top: bool, loaded_at_bottom: bool) -> HistoryInnerWidget {
    let mut inner = HistoryInnerWidget::new();
    let slice = HistorySlice {
        messages: (1..=5).map(said).collect(),
        loaded_at_top,
        loaded_at_bottom,
        total_count: 5,
        ..HistorySlice::default()
    };
    inner.apply_slice(group_peer(), slice, KIND, true);
    inner
}

fn ids(inner: &HistoryInnerWidget) -> Vec<i32> {
    inner.messages().iter().map(|m| m.id.0).collect()
}

#[test]
fn the_line_stands_where_its_date_belongs() {
    let mut inner = list(true, true);
    // The account was added after the last post, as the list of chats shows it then.
    inner.place_joined_line(Some(line(1055)), KIND);
    inner.place_joined_line(Some(line(1055)), KIND);
    assert_eq!(ids(&inner), [1, 2, 3, 4, 5, -1]);
    // A new post comes under it.
    assert!(inner.apply_live_added_message(said(6), KIND));
    inner.place_joined_line(Some(line(1055)), KIND);
    assert_eq!(ids(&inner), [1, 2, 3, 4, 5, -1, 6]);

    inner.place_joined_line(Some(line(1020)), KIND);
    assert_eq!(ids(&inner), [1, 2, -1, 3, 4, 5, 6]);
    inner.place_joined_line(Some(line(900)), KIND);
    assert_eq!(ids(&inner), [-1, 1, 2, 3, 4, 5, 6]);
    // The account left.
    inner.place_joined_line(None, KIND);
    assert_eq!(ids(&inner), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_part_that_is_not_loaded_does_not_show_the_line() {
    let mut inner = list(false, false);
    inner.place_joined_line(Some(line(900)), KIND);
    inner.place_joined_line(Some(line(1500)), KIND);
    assert_eq!(ids(&inner), [1, 2, 3, 4, 5]);
    inner.place_joined_line(Some(line(1030)), KIND);
    assert_eq!(ids(&inner), [1, 2, 3, -1, 4, 5]);
    // The page above brings its messages, and the line stays.
    let older = HistorySlice {
        messages: vec![said(0)],
        loaded_at_top: true,
        ..HistorySlice::default()
    };
    inner.prepend_older_slice(older, KIND);
    inner.place_joined_line(Some(line(1030)), KIND);
    assert_eq!(ids(&inner), [0, 1, 2, 3, -1, 4, 5]);
}
