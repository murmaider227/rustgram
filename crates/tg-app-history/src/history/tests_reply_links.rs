//! What a click on a reply opens, and the colours of the reply (`Reply::setLinkFrom`,
//! `Reply::paint`).
//!
//! `reply_pictures` writes `replies_*.png` into `$REPLY_SNAP_DIR` when that variable is set.

use egui::Vec2;

use crate::history::backend::{HistoryMessage, ReplyHeader, ReplyLink};
use crate::history::inner::InnerEvent;
use crate::history::tests_w4_text_snap::{click_at, group_peer, inner_harness, message};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_lang::tr;

fn header(to: i32, author: (u64, &str), text: &str) -> ReplyHeader {
    ReplyHeader {
        reply_to_msg_id: MsgId(to),
        author_name: author.1.to_owned(),
        author_color_id: author.0,
        author_accent: None,
        preview_text: text.to_owned(),
        preview_thumb_rgb: None,
        preview_thumb: None,
        preview_colored_len: 0,
        preview_spoilers: Vec::new(),
        preview_italic: false,
        quote_text: None,
    }
}

fn answer(id: i32, reply: ReplyHeader, link: Option<ReplyLink>) -> HistoryMessage {
    let mut msg = message(
        group_peer(),
        id,
        1001,
        "Mira Vance",
        "Now I see what you mean.",
    );
    msg.reply = Some(reply);
    msg.extra.reply_link = link;
    msg
}

const STORY: ReplyLink = ReplyLink::Story {
    peer_id: PeerId::from_user(1002),
    story_id: 5,
};

fn messages() -> Vec<HistoryMessage> {
    let ivo = (1002, "Ivo Marten");
    vec![
        message(
            group_peer(),
            1,
            1002,
            "Ivo Marten",
            "The desk is by the window.",
        ),
        answer(2, header(1, ivo, "The desk is by the window."), None),
        answer(3, header(1, (1003, "Noor Ilves"), "Another colour"), None),
        answer(4, header(1, (1005, "Lia Moss"), "And one more"), None),
        answer(5, header(0, ivo, "Story, sunset"), Some(STORY)),
        answer(6, header(0, (0, ""), &tr::lng_deleted_story()), Some(STORY)),
        answer(7, header(1, (0, ""), &tr::lng_deleted_message()), None),
    ]
}

/// What a click on the reply of message `id` asks for.
fn click(messages: Vec<HistoryMessage>, id: i32) -> Vec<InnerEvent> {
    let mut view = inner_harness(messages, Vec2::new(620.0, 900.0));
    let bubble = view.state().inner.last_painted_bubble_rect(MsgId(id));
    let layout = view.state().inner.cached_message_layout(MsgId(id));
    let name = layout.expect("laid out").header_heights.from_name_or_via;
    let on_reply = bubble.expect("painted").min + Vec2::new(40.0, name as f32 + 24.0);
    view.state_mut().events.clear();
    click_at(&mut view, on_reply);
    view.run_steps(2);
    std::mem::take(&mut view.state_mut().events)
}

#[test]
fn a_click_on_a_reply_opens_the_story_or_the_message_of_the_other_chat() {
    let story = InnerEvent::OpenStory {
        peer_id: PeerId::from_user(1002),
        story_id: 5,
    };
    assert_eq!(click(messages(), 5), [story]);
    // The header says that there is nothing left; it leads nowhere.
    assert_eq!(click(messages(), 6), []);
    assert_eq!(click(messages(), 7), []);

    let other = ReplyLink::OtherChat {
        channel: 700,
        msg_id: 80,
    };
    let quoted = || header(0, (1003, "Noor Ilves"), "from elsewhere");
    let there = "tg://privatepost?channel=700&post=80".to_owned();
    assert_eq!(
        click(vec![answer(2, quoted(), Some(other))], 2),
        [InnerEvent::OpenLink(there)]
    );
    assert_eq!(
        click(vec![answer(2, quoted(), Some(ReplyLink::PrivateChat))], 2),
        [InnerEvent::Copied(tr::lng_reply_from_private_chat())]
    );
}

#[test]
fn a_jump_to_a_message_that_is_gone_says_so() {
    let gone = vec![
        message(group_peer(), 20, 1002, "Ivo Marten", "Hello"),
        answer(21, header(12, (1002, "Ivo Marten"), "It was here"), None),
    ];
    assert_eq!(
        click(gone, 21),
        [InnerEvent::Copied(tr::lng_message_not_found())]
    );
}

#[test]
fn the_bar_has_the_two_or_three_colours_of_the_author() {
    // `help.peerColors`: a set of two and one of three. No other test of this program that runs
    // by itself has colour sets.
    use tg_ui::peer_color::{ColorIndexData, PeerAccent, set_color_indices};
    let mut table = [ColorIndexData::default(); 64];
    let sets = [
        [Some(0x3E_88_F7), Some(0xFF_32_A0), None],
        [Some(0x3E_88_F7), Some(0xFF_32_A0), Some(0x20_C0_40)],
    ];
    for (index, set) in sets.into_iter().enumerate() {
        table[10 + index] = ColorIndexData {
            light: set,
            dark: set,
        };
    }
    set_color_indices(table);
    let accent = |index| {
        Some(PeerAccent {
            index,
            collectible: None,
        })
    };
    let mut messages: Vec<HistoryMessage> = [10, 11, 3]
        .into_iter()
        .zip(1..)
        .map(|(index, id)| {
            let mut msg = answer(id, header(9, (1002, "Ivo Marten"), "By the window."), None);
            msg.reply.as_mut().expect("a reply").author_accent = accent(index);
            msg
        })
        .collect();
    let mut page = crate::history::tests_w4_text_snap::page_preview(Some("Notes"), None, false);
    page.description = "Three lines of a page.".to_owned();
    messages.push(crate::history::tests_w4_text_snap::preview_message(
        group_peer(),
        4,
        page,
    ));
    messages[3].extra.sender_accent = accent(11);
    let mut view = inner_harness(messages, Vec2::new(480.0, 420.0));
    view.run_steps(2);
    let image = view.render().expect("render");
    if let Some(dir) = std::env::var_os("REPLY_SNAP_DIR").map(std::path::PathBuf::from) {
        image.save(dir.join("reply_bars.png")).expect("save");
    }
    // The colours in the middle of the bar, down the bubble.
    let count = |id: i32, rgb: [u8; 3]| {
        let bubble = view.state().inner.last_painted_bubble_rect(MsgId(id));
        let bubble = bubble.expect("painted");
        let x = (bubble.left() + 12.0) as u32;
        (bubble.top() as u32..bubble.bottom() as u32)
            .filter(|y| {
                let at = image.get_pixel(x, *y).0;
                (0..3).all(|i| at[i].abs_diff(rgb[i]) < 12)
            })
            .count()
    };
    let (blue, pink, green) = ([0x3E, 0x88, 0xF7], [0xFF, 0x32, 0xA0], [0x20, 0xC0, 0x40]);
    assert!(count(1, blue) >= 12 && count(1, pink) >= 12, "two");
    assert_eq!(count(1, green), 0);
    for id in [2, 4] {
        for (name, colour) in [("blue", blue), ("pink", pink), ("green", green)] {
            assert!(count(id, colour) >= 8, "message {id}: {name}");
        }
    }
    assert_eq!(count(3, pink) + count(3, green), 0, "one of the seven");
}

#[test]
fn reply_pictures() {
    let Some(dir) = std::env::var_os("REPLY_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let tag = std::env::var("REPLY_SNAP_TAG").unwrap_or_else(|_| "after".to_owned());
    let mut view = inner_harness(messages(), Vec2::new(480.0, 640.0));
    view.run_steps(2);
    let image = view.render().expect("render");
    image
        .save(dir.join(format!("replies_{tag}.png")))
        .expect("save");
}

/// `CornerButtons::pushReplyReturn` and `downClick`: after a click on a reply the button at the
/// bottom leads back to the message with the reply first, and to the end only then.
#[test]
fn the_button_goes_back_to_the_message_whose_reply_was_clicked() {
    use tg_app_core::stand_in::types::PeerKind;

    let mut all: Vec<_> = (1..=80)
        .map(|id| message(group_peer(), id, 1002, "Ivo Marten", "One more line."))
        .collect();
    for (id, to) in [(60, 30), (30, 5)] {
        let index = usize::try_from(id - 1).expect("an index");
        all[index] = answer(id, header(to, (1002, "Ivo Marten"), "One more line."), None);
    }
    let mut view = inner_harness(all.clone(), Vec2::new(620.0, 600.0));
    let shows = |view: &egui_kittest::Harness<'static, _>, id: i32| {
        let view: &crate::history::tests_w4_text_snap::InnerState = view.state();
        view.inner.last_painted_bubble_rect(MsgId(id)).is_some()
    };
    let go = |view: &mut egui_kittest::Harness<'static, _>, id: i32| {
        let state: &mut crate::history::tests_w4_text_snap::InnerState = view.state_mut();
        let store = &state.store;
        state
            .inner
            .jump_to_message(MsgId(id), store, PeerKind::Group, 0);
        view.run_steps(3);
    };
    let click_reply = |view: &mut egui_kittest::Harness<'static, _>, id: i32| {
        let state: &crate::history::tests_w4_text_snap::InnerState = view.state();
        let bubble = state.inner.last_painted_bubble_rect(MsgId(id));
        let layout = state.inner.cached_message_layout(MsgId(id));
        let name = layout.expect("laid out").header_heights.from_name_or_via;
        click_at(
            view,
            bubble.expect("painted").min + Vec2::new(40.0, name as f32 + 24.0),
        );
        view.run_steps(3);
    };

    go(&mut view, 60);
    click_reply(&mut view, 60);
    assert!(shows(&view, 30));
    assert_eq!(view.state().inner.reply_return(), Some(MsgId(60)));
    click_reply(&mut view, 30);
    assert!(shows(&view, 5));
    assert_eq!(view.state().inner.reply_return(), Some(MsgId(30)));
    // Back, one place after the other.
    go(&mut view, 30);
    assert_eq!(view.state().inner.reply_return(), Some(MsgId(60)));
    go(&mut view, 60);
    assert_eq!(view.state().inner.reply_return(), None);

    // Who scrolls past the place has no way back to it, and neither has a deleted message.
    click_reply(&mut view, 60);
    view.state_mut().inner.request_scroll_to_bottom();
    view.run_steps(3);
    assert_eq!(view.state().inner.reply_return(), None);
    go(&mut view, 60);
    click_reply(&mut view, 60);
    let kind = PeerKind::Group;
    view.state_mut().inner.remove_messages(&[MsgId(60)], kind);
    assert_eq!(view.state().inner.reply_return(), None);
}
