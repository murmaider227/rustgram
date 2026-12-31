//! Web pages in a bubble (`HistoryView::WebPage`): up to three lines of description, the picture
//! small at the right or large below, the button, and the block over the text.
//!
//! `link_preview_pictures` writes `link_previews_after.png` into `$LINK_SNAP_DIR` when it is set.

use egui::{Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use std::time::Duration;

use crate::history::backend::HistoryMessage;
use crate::history::compose_extras::LinkPreviewEditorState;
use crate::history::inner::InnerEvent;
use crate::history::mock::{MockHistoryStore, synthetic_stripped_thumb};
use crate::history::sections_model::LinkPreviewData;
use crate::history::tests_w4_text_snap::{
    InnerState, click_at, group_peer, inner_harness, page_preview, preview_message,
};
use tg_app_core::history::sections_model::{DraftPage, LinkPage, LinkPreviewAnswer, PreviewPhoto};
use tg_app_core::stand_in::types::MsgId;

type View = Harness<'static, InnerState>;

const LONG: &str = "The hut stands at two thousand metres. It has forty beds, a stove and a \
    spring behind the house. The way up takes five hours from the valley and three from the \
    pass, and the last part of it is steep, so start early and take enough water for the day.";

fn page(large: bool, button: Option<&str>) -> LinkPreviewData {
    LinkPreviewData {
        description: LONG.to_owned(),
        photo: Some(PreviewPhoto {
            width: 1200,
            height: 630,
            stripped_thumb: Some(synthetic_stripped_thumb(0x45)),
            video_secs: None,
        }),
        large_media: large,
        button: button.map(str::to_owned),
        ..page_preview(Some("Example Notes"), Some("A hut in the hills"), false)
    }
}

fn view(previews: Vec<LinkPreviewData>, width: f32) -> View {
    let messages: Vec<HistoryMessage> = previews
        .into_iter()
        .zip(1..)
        .map(|(preview, id)| {
            let mut msg = preview_message(group_peer(), id, preview);
            msg.date_unix = 1_795_340_000;
            msg
        })
        .collect();
    inner_harness(messages, Vec2::new(width, 900.0))
}

fn bubble(view: &View, id: i32) -> Rect {
    let inner = &view.state().inner;
    inner.last_painted_bubble_rect(MsgId(id)).expect("painted")
}

#[test]
fn a_long_description_has_three_lines_and_a_short_one_as_many_as_it_needs() {
    let bare = |text: &str| LinkPreviewData {
        description: text.to_owned(),
        ..page_preview(Some("Example Notes"), Some("Plan"), false)
    };
    let view = view(vec![bare("One line."), bare(LONG), bare("")], 560.0);
    let heights: Vec<f32> = (1..=3).map(|id| bubble(&view, id).height()).collect();
    assert!(
        bubble(&view, 2).width() > 400.0,
        "a long text makes the bubble wide"
    );
    // The same sender: only the first bubble has the name line.
    assert_eq!(heights[1] - heights[2], 3.0 * 18.0);
}

#[test]
fn the_picture_is_small_or_large_as_the_server_says() {
    let pages = [page(false, None), page(true, None)];
    let ctx = egui::Context::default();
    tg_ui::fonts::register_tdesktop_fonts(&ctx);
    let mut done = false;
    ctx.run_ui(egui::RawInput::default(), |_| {})
        .textures_delta
        .clear();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let colors = crate::history::link_preview::PreviewColors {
            accent: egui::Color32::RED,
            name: egui::Color32::RED,
            text: egui::Color32::BLACK,
        };
        let [small, large] = pages
            .each_ref()
            .map(|page| crate::history::link_preview::layout(ui.painter(), page, 400.0, colors));
        let photo = small.photo.expect("small picture");
        assert!(small.small_photo);
        assert_eq!(photo.right(), 400.0 - 7.0);
        assert_eq!(photo.top(), 5.0);
        assert!(photo.height() <= 5.0 * 18.0 && photo.bottom() <= small.size.y);
        let photo = large.photo.expect("large picture");
        assert_eq!(photo.width(), 383.0);
        assert!((photo.height() - 383.0 * 630.0 / 1200.0).abs() < 1.0);
        assert!(large.size.y > small.size.y + 150.0);
        done = true;
    });
    out.textures_delta.clear();
    assert!(done);
}

#[test]
fn a_page_whose_address_the_text_does_not_name_is_opened_after_a_question() {
    // `previewOfHiddenUrl`, `UrlClickHandler::IsSuspicious`.
    let click = |change: &dyn Fn(&mut HistoryMessage)| {
        let mut msg = preview_message(group_peer(), 1, page(true, None));
        change(&mut msg);
        let mut view = inner_harness(vec![msg], Vec2::new(560.0, 900.0));
        let at = bubble(&view, 1).center();
        click_at(&mut view, at);
        view.state().events.clone()
    };
    let set = |url: &'static str| {
        move |msg: &mut HistoryMessage| {
            let page = msg.extra.link_preview.as_mut().expect("page");
            page.url = url.to_owned();
        }
    };
    let other = "https://evil.example/login";
    let asked = [InnerEvent::OpenHiddenLink(other.to_owned())];
    assert_eq!(click(&set(other)), asked);
    // Written another way it is the same address.
    let same = "HTTP://Example.org/notes/42/";
    let open = [InnerEvent::OpenLink(same.to_owned())];
    assert_eq!(click(&set(same)), open);
    // An Instant View stays in the app.
    let events = click(&|msg| {
        set(other)(msg);
        let page = msg.extra.link_preview.as_mut().expect("page");
        page.facts.opens_inside = true;
    });
    assert_eq!(events, [InnerEvent::OpenLink(other.to_owned())]);
}

#[test]
fn a_web_page_cannot_draw_a_payment_card() {
    for (site, title) in [
        ("Payment Receipt", "Order — $500.00"),
        ("Invoice", "Order — $500.00"),
        ("Paid Media", "Unlock for 1000 ⭐"),
    ] {
        let mut view = view(vec![page_preview(Some(site), Some(title), false)], 560.0);
        let whole = bubble(&view, 1);
        for up in [16.0, 40.0, 60.0] {
            click_at(&mut view, whole.center_bottom() - Vec2::new(0.0, up));
        }
        let url = "https://example.org/notes/42".to_owned();
        assert!(!view.state().events.is_empty(), "{site}: the page opens");
        for event in &view.state().events {
            assert_eq!(*event, InnerEvent::OpenLink(url.clone()), "{site}");
        }
    }
}

#[test]
fn the_button_and_the_picture_open_the_page() {
    let mut view = view(vec![page(true, Some("INSTANT VIEW"))], 560.0);
    let block = view.get_by_label("INSTANT VIEW").rect();
    let whole = bubble(&view, 1);
    assert!(whole.contains_rect(block), "{whole:?} holds {block:?}");
    for at in [block.center_bottom() - Vec2::new(0.0, 12.0), block.center()] {
        view.state_mut().events.clear();
        click_at(&mut view, at);
        assert_eq!(
            view.state().events,
            [InnerEvent::OpenLink(
                "https://example.org/notes/42".to_owned()
            )]
        );
    }
}

#[test]
fn the_magnifier_opens_the_picture_and_nothing_else() {
    let mut view = view(vec![page(true, None), page(false, None)], 560.0);
    let name = tg_lang::tr::lng_in_dlg_photo();
    // The small picture of the second page has none.
    let magnifier = view.get_by_label(&name).rect();
    assert!(bubble(&view, 1).contains_rect(magnifier));
    click_at(&mut view, magnifier.center());
    let picture = InnerEvent::OpenMedia {
        msg_id: MsgId(1),
        album_index: None,
    };
    assert_eq!(view.state().events, [picture]);
    view.state_mut().events.clear();
    click_at(&mut view, magnifier.left_center() - Vec2::new(20.0, 0.0));
    assert!(matches!(
        view.state().events.as_slice(),
        [InnerEvent::OpenLink(_)]
    ));
}

#[test]
fn a_block_over_the_text_is_over_it_and_a_narrow_window_holds_it() {
    for width in [560.0, 300.0] {
        for above in [false, true] {
            let mut lp = page(true, Some("INSTANT VIEW"));
            lp.above_text = above;
            let view = view(vec![lp], width);
            let block = view.get_by_label("INSTANT VIEW").rect();
            let whole = bubble(&view, 1);
            assert!(
                whole.contains_rect(block),
                "{width}: {whole:?} holds {block:?}"
            );
            // The name line is over both.
            let over = block.top() - whole.top();
            assert_eq!(over < 40.0, above, "{over} px above the block");
        }
    }
}

#[test]
fn link_preview_pictures() {
    let Some(dir) = std::env::var_os("LINK_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let mut view = view(
        vec![
            page(false, None),
            page(true, Some("INSTANT VIEW")),
            LinkPreviewData {
                photo: None,
                button: Some("VIEW CHANNEL".to_owned()),
                ..page(false, None)
            },
        ],
        560.0,
    );
    view.run_steps(4);
    let image = view.render().expect("render");
    image
        .save(dir.join("link_previews_after.png"))
        .expect("save");
}

/// The card comes after its message: what is read stays where it is, and a list at its end stays
/// there.
#[test]
fn a_card_that_comes_later_moves_nothing_on_the_screen() {
    let list = || -> Vec<HistoryMessage> {
        (1..=40)
            .map(|id| preview_message(group_peer(), id, page(false, None)))
            .collect()
    };
    let show = |view: &mut View, id: i32, card: Option<LinkPreviewData>| {
        let mut message = preview_message(group_peer(), id, page(true, None));
        message.extra.link_preview = card;
        view.state_mut().inner.update_message_in_place(message);
        for _ in 0..6 {
            view.step();
        }
    };
    let card = || Some(page(true, None));
    let mut view = inner_harness(list(), Vec2::new(560.0, 900.0));
    view.state_mut().inner.set_scroll_offset(4_000.0);
    for _ in 0..6 {
        view.step();
    }
    let on_screen = |id: &i32| {
        let inner = &view.state().inner;
        let painted = inner.last_painted_bubble_rect(MsgId(*id));
        painted.is_some_and(|rect| rect.top() > 0.0 && rect.bottom() < 900.0)
    };
    let seen = (5..=40).find(on_screen).expect("a whole message");
    // The one at the edge keeps its own top (`scrollTopItem`) and grows into the view. These are
    // out of it.
    for waits in [seen - 2, seen - 3] {
        show(&mut view, waits, None);
        let before = bubble(&view, seen);
        show(&mut view, waits, card());
        let after = bubble(&view, seen);
        assert!(
            (after.top() - before.top()).abs() < 1.0,
            "{seen} was at {before:?} and is at {after:?}"
        );
    }

    let mut view = inner_harness(list(), Vec2::new(560.0, 900.0));
    show(&mut view, 40, None);
    let before = bubble(&view, 40);
    show(&mut view, 40, card());
    let after = bubble(&view, 40);
    assert!(after.height() > before.height() + 100.0);
    assert!((after.bottom() - before.bottom()).abs() < 1.0);
}

const FIRST: &str = "https://example.org/first";
const SECOND: &str = "https://example.org/second";

/// The page of `url` as the server has it.
fn answer(url: &str) -> LinkPreviewAnswer {
    let shown = LinkPreviewData {
        url: url.to_owned(),
        ..page(false, None)
    };
    LinkPreviewAnswer::Page(Box::new(LinkPage {
        bar_title: shown.site_name.clone(),
        bar_text: shown.title.clone(),
        can_resize: true,
        is_video: false,
        shown,
    }))
}

fn made() -> LinkPreviewAnswer {
    LinkPreviewAnswer::BeingMade { ask_in: 60 }
}

fn shown_link(field: &LinkPreviewEditorState) -> Option<&str> {
    field.preview.as_ref().map(|page| page.url.as_str())
}

#[test]
fn a_page_that_is_being_made_is_shown_when_it_comes() {
    let mut store = MockHistoryStore::new();
    let mut field = LinkPreviewEditorState::default();
    store.link_pages.insert(FIRST.to_owned(), made());
    field.sync_from_text(FIRST, &store);
    assert!(field.is_visible(), "\"Getting Link Info...\"");
    assert!(field.preview.is_none(), "nothing to send with the message");
    assert_eq!(field.look_again_in(), Some(Duration::from_secs(60)));
    store.link_pages.insert(FIRST.to_owned(), answer(FIRST));
    field.sync_from_text(FIRST, &store);
    assert_eq!(shown_link(&field), Some(FIRST));
    assert_eq!(field.look_again_in(), None);

    // It never comes: the bar goes.
    let mut field = LinkPreviewEditorState::default();
    store.link_pages.insert(FIRST.to_owned(), made());
    field.sync_from_text(FIRST, &store);
    let none = LinkPreviewAnswer::None;
    store.link_pages.insert(FIRST.to_owned(), none);
    field.sync_from_text(FIRST, &store);
    assert!(!field.is_visible());
}

#[test]
fn a_new_link_takes_the_place_of_one_that_waits() {
    let mut store = MockHistoryStore::new();
    let mut field = LinkPreviewEditorState::default();
    store.link_pages.insert(FIRST.to_owned(), made());
    store.link_pages.insert(SECOND.to_owned(), answer(SECOND));
    field.sync_from_text(FIRST, &store);
    field.sync_from_text(SECOND, &store);
    assert_eq!(shown_link(&field), Some(SECOND));
    // The first one comes now: too late.
    store.link_pages.insert(FIRST.to_owned(), answer(FIRST));
    field.sync_from_text(SECOND, &store);
    assert_eq!(shown_link(&field), Some(SECOND));

    // Another chat (its draft is put into the field) and a sent message end the waiting.
    store.link_pages.insert(FIRST.to_owned(), made());
    field.sync_from_text(FIRST, &store);
    field.apply_draft(None, false);
    assert!(!field.is_visible());
}

#[test]
fn a_link_without_a_preview_leaves_it_to_the_next_one() {
    let mut store = MockHistoryStore::new();
    let none = LinkPreviewAnswer::None;
    store.link_pages.insert(FIRST.to_owned(), none);
    store.link_pages.insert(SECOND.to_owned(), answer(SECOND));
    let mut field = LinkPreviewEditorState::default();
    let text = format!("{FIRST} and {SECOND}");
    field.sync_from_text(&text, &store);
    assert_eq!(shown_link(&field), Some(SECOND));
    assert_eq!(field.link(), Some(SECOND));
}

#[test]
fn a_removed_preview_stays_away_until_the_links_are_gone() {
    let store = MockHistoryStore::new();
    let mut field = LinkPreviewEditorState::default();
    field.sync_from_text(FIRST, &store);
    assert!(field.is_visible());
    field.remove();
    assert!(field.is_disabled() && !field.is_visible());
    assert_eq!(field.draft_page(), None);
    field.sync_from_text(&format!("{FIRST} {SECOND}"), &store);
    assert!(!field.is_visible(), "also with one more link");
    field.sync_from_text("no link", &store);
    assert!(!field.is_disabled());
    field.sync_from_text(SECOND, &store);
    assert_eq!(shown_link(&field), Some(SECOND));
}

#[test]
fn the_page_of_a_draft_is_shown_as_it_was_chosen() {
    let mut store = MockHistoryStore::new();
    store.link_pages.insert(FIRST.to_owned(), answer(FIRST));
    store.link_pages.insert(SECOND.to_owned(), answer(SECOND));
    let text = format!("{FIRST} {SECOND}");
    let draft = DraftPage {
        url: SECOND.to_owned(),
        large: Some(true),
        above: true,
        manual: false,
    };
    // Of the two links, the one another device showed.
    let mut field = LinkPreviewEditorState::default();
    field.apply_draft(Some(draft.clone()), false);
    field.sync_from_text(&text, &store);
    let page = field.preview.clone().expect("page");
    assert_eq!(page.url, SECOND);
    assert!(page.large_media && page.above_text);
    assert_eq!(field.draft_page(), Some(draft.clone()));

    // A page someone chose stays when its link is not in the text.
    let draft = DraftPage {
        manual: true,
        ..draft
    };
    field.apply_draft(Some(draft.clone()), false);
    assert_eq!(field.draft_page(), Some(draft), "before it is here, too");
    field.sync_from_text("only words", &store);
    assert_eq!(shown_link(&field), Some(SECOND));
    // Not without a text.
    field.sync_from_text("", &store);
    assert_eq!(field.draft_page(), None);
}

/// The site is slow: what the phone chose for the page of the draft is not taken away.
#[test]
fn a_chosen_page_stays_with_the_draft_when_it_is_late() {
    const LINK: &str = "https://example.org/hut";
    let store = MockHistoryStore::new();
    let mut field = LinkPreviewEditorState::default();
    let chosen = DraftPage {
        url: LINK.to_owned(),
        large: Some(false),
        above: true,
        manual: true,
    };
    field.apply_draft(Some(chosen.clone()), false);
    let mut store = store;
    store
        .link_pages
        .insert(LINK.to_owned(), LinkPreviewAnswer::None);
    field.sync_from_text(LINK, &store);
    assert_eq!(field.draft_page(), Some(chosen));
}
