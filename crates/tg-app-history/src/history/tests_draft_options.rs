//! The bar above the field and the box with its options (`DraftOptionsBox`).
//!
//! `draft_options_pictures` writes its pictures into `$DRAFT_SNAP_DIR` when it is set.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use egui_kittest::kittest::Queryable as _;
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::history::sections_model::{
    DraftPage, ForwardOptions, LinkPage, LinkPreviewAnswer, PreviewPhoto,
};
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_text::{EntityInText, EntityType, TextWithEntities};

use super::compose::{ComposeControls, ComposeMode};
use super::draft_options::Section;
use super::mock::{MockHistoryStore, synthetic_stripped_thumb, synthetic_thumb_picture};
use super::sections_model::LinkPreviewData;
use super::tests_spoiler_snap::message;
use super::{HistoryAction, HistoryWidget};

const PEER: PeerId = PeerId::from_user(1002);
const FIRST: &str = "https://example.org/hut";
const SECOND: &str = "https://example.org/lake";
const THIRD: &str = "https://example.org/nothing";
const ANSWERED: MsgId = MsgId(90_001);

fn answer(url: &str, title: &str) -> LinkPreviewAnswer {
    LinkPreviewAnswer::Page(Box::new(LinkPage {
        bar_title: "Example Notes".to_owned(),
        bar_text: title.to_owned(),
        can_resize: true,
        is_video: false,
        shown: LinkPreviewData {
            url: url.to_owned(),
            site_name: "Example Notes".to_owned(),
            title: title.to_owned(),
            description: "Two thousand metres up, with forty beds and a stove.".to_owned(),
            thumb_rgb: Some([0x40, 0xA7, 0xE3]),
            large_media: false,
            above_text: false,
            photo: Some(PreviewPhoto {
                width: 1200,
                height: 630,
                stripped_thumb: Some(synthetic_stripped_thumb(0x45)),
                video_secs: None,
            }),
            button: None,
            facts: Default::default(),
        },
    }))
}

struct Chat {
    widget: HistoryWidget,
    store: MockHistoryStore,
    mode: ThemeMode,
    actions: Vec<HistoryAction>,
}

type View = Harness<'static, Chat>;

fn chat(mode: ThemeMode, size: Vec2, ppp: f32) -> View {
    let mut store = MockHistoryStore::new();
    let mut picture = Vec::new();
    synthetic_thumb_picture(0x45)
        .write_to(
            &mut std::io::Cursor::new(&mut picture),
            image::ImageFormat::Png,
        )
        .expect("picture");
    for (url, title) in [(FIRST, "A hut in the hills"), (SECOND, "The lake below")] {
        store.link_pages.insert(url.to_owned(), answer(url, title));
        store.link_pictures.insert(url.to_owned(), picture.clone());
    }
    let none = LinkPreviewAnswer::None;
    store.link_pages.insert(THIRD.to_owned(), none);
    let text = TextWithEntities::simple("Shall we meet at the station or at the bridge?");
    store.push_message(PEER, message(PEER, ANSWERED.0, 1002, "Alice", text));
    let state = Chat {
        widget: HistoryWidget::new(),
        store,
        mode,
        actions: Vec::new(),
    };
    let mut view = HarnessBuilder::default()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .with_step_dt(0.05)
        .with_max_steps(8)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, chat: &mut Chat| {
                chat.actions.extend(chat.widget.show_with_backend(
                    ui,
                    PEER,
                    &mut chat.store,
                    false,
                    false,
                    false,
                    &Palette::for_mode(chat.mode),
                    &EnglishStrings,
                ));
            },
            state,
        );
    settle(&mut view);
    view
}

fn day() -> View {
    chat(ThemeMode::Day, Vec2::new(620.0, 760.0), 1.0)
}

fn settle(view: &mut View) {
    for _ in 0..16 {
        view.step();
        // The picture in the bar is made on another thread.
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn compose(view: &mut View) -> &mut ComposeControls {
    view.state_mut().widget.compose_mut()
}

fn write(view: &mut View, text: &str) {
    compose(view).text = text.to_owned();
    settle(view);
}

fn press(view: &mut View, label: &str) {
    view.get_by_label(label).click();
    settle(view);
}

fn section(view: &View) -> Option<Section> {
    let options = view.state().widget.draft_options();
    options.map(super::draft_options::DraftOptionsBox::section)
}

fn draft_page(view: &mut View) -> Option<DraftPage> {
    compose(view).link_preview.draft_page()
}

fn reply(view: &mut View) {
    let text = "Shall we meet at the station or at the bridge?".to_owned();
    compose(view).start_reply(ANSWERED, "Alice".to_owned(), text);
    settle(view);
}

#[test]
fn the_box_moves_and_resizes_the_page_when_it_is_saved() {
    let mut view = day();
    write(&mut view, &format!("Look: {FIRST}"));
    let before = draft_page(&mut view).expect("page");
    assert_eq!(
        (before.large, before.above, before.manual),
        (None, false, false)
    );
    press(&mut view, "Example Notes");
    assert_eq!(section(&view), Some(Section::Link));
    press(&mut view, "Move Up");
    press(&mut view, "Enlarge Photo");
    assert!(view.query_by_label("Move Down").is_some());
    assert!(view.query_by_label("Shrink Photo").is_some());
    assert_eq!(draft_page(&mut view), Some(before.clone()), "not yet");
    press(&mut view, "Cancel");
    assert_eq!(section(&view), None);
    assert_eq!(draft_page(&mut view), Some(before));

    press(&mut view, "Example Notes");
    press(&mut view, "Move Up");
    press(&mut view, "Enlarge Photo");
    press(&mut view, "Save");
    assert_eq!(section(&view), None);
    let sent = compose(&mut view).build_pending_extended(None);
    let page = sent.link_preview.expect("the page goes with the message");
    assert!(page.large_media && page.above_text && !sent.no_webpage);
    let draft = draft_page(&mut view).expect("page");
    assert_eq!(
        (draft.large, draft.above, draft.manual),
        (Some(true), true, true)
    );
}

#[test]
fn do_not_preview_and_the_cross_take_the_page_away() {
    for by_cross in [false, true] {
        let mut view = day();
        write(&mut view, FIRST);
        if by_cross {
            press(&mut view, "Cancel compose mode");
        } else {
            press(&mut view, "Example Notes");
            press(&mut view, "Do Not Preview");
        }
        assert!(!compose(&mut view).has_field_bar());
        let sent = compose(&mut view).build_pending_extended(None);
        assert!(sent.no_webpage && sent.link_preview.is_none());
    }
}

#[test]
fn a_message_goes_without_a_page_that_is_still_made() {
    let mut view = day();
    let made = LinkPreviewAnswer::BeingMade { ask_in: 60 };
    let store = &mut view.state_mut().store;
    store.link_pages.insert(FIRST.to_owned(), made);
    write(&mut view, FIRST);
    view.get_by_label("Getting Link Info...").click();
    settle(&mut view);
    assert_eq!(section(&view), None, "there is nothing to choose yet");
    let sent = compose(&mut view).build_pending_extended(None);
    // The server adds the page to the message itself.
    assert!(!sent.no_webpage && sent.link_preview.is_none());
}

/// Puts `text` with `entities` into the field, as it is after Ctrl+K or "Monospace".
fn write_formatted(view: &mut View, text: &str, kind: EntityType, range: (i32, i32), data: &str) {
    let mut formatted = TextWithEntities::simple(text);
    let entity = EntityInText::with_data(kind, range.0, range.1, data);
    formatted.entities.push(entity);
    let compose = compose(view);
    compose.text = text.to_owned();
    compose.rich_edit.set_text_with_entities(formatted);
    settle(view);
}

/// What is above the field is what goes out: a link behind words has a page, one in code has none.
#[test]
fn a_link_behind_words_has_its_bar_and_one_in_code_has_none() {
    let mut view = day();
    write_formatted(&mut view, "come here", EntityType::CustomUrl, (5, 4), FIRST);
    assert_eq!(compose(&mut view).link_preview.link(), Some(FIRST));
    assert!(view.query_by_label("Example Notes").is_some());
    let sent = compose(&mut view).build_pending_extended(None);
    assert_eq!(sent.link_preview.expect("its page").url, FIRST);
    // The box knows the link, too, and the text stays as it is.
    press(&mut view, "Example Notes");
    assert_eq!(section(&view), Some(Section::Link));
    press(&mut view, "Cancel");
    assert_eq!(compose(&mut view).text, "come here");

    let length = tg_text::utf16_len(FIRST) as i32;
    for kind in [EntityType::Code, EntityType::Pre] {
        let mut view = day();
        write_formatted(&mut view, FIRST, kind, (0, length), "");
        assert!(!compose(&mut view).has_field_bar(), "{kind:?}");
        let sent = compose(&mut view).build_pending_extended(None);
        assert!(sent.link_preview.is_none());
    }
    // Also when the code is written with its marks, and only the other link counts.
    let mut view = day();
    write(&mut view, &format!("`{FIRST}` and {SECOND}"));
    assert_eq!(compose(&mut view).link_preview.link(), Some(SECOND));
    // Bold hides nothing.
    write_formatted(&mut view, FIRST, EntityType::Bold, (0, length), "");
    assert_eq!(compose(&mut view).link_preview.link(), Some(FIRST));
}

/// `ChatRestriction::EmbedLinks`: nothing is shown and nothing is sent, until it is allowed.
#[test]
fn a_group_that_forbids_previews_shows_and_sends_none() {
    let mut view = day();
    write(&mut view, FIRST);
    assert!(compose(&mut view).has_field_bar());
    view.state_mut().store.ext.no_previews.insert(PEER);
    settle(&mut view);
    assert!(!compose(&mut view).has_field_bar());
    let sent = compose(&mut view).build_pending_extended(None);
    assert!(sent.no_webpage && sent.link_preview.is_none());
    view.state_mut().store.ext.no_previews.clear();
    write(&mut view, SECOND);
    assert!(compose(&mut view).has_field_bar());
    let sent = compose(&mut view).build_pending_extended(None);
    assert!(!sent.no_webpage && sent.link_preview.is_some());
}

/// The phone chose a small picture above the text, and Enter comes before the page.
#[test]
fn a_chosen_page_that_is_late_is_sent_as_it_was_chosen() {
    let mut view = day();
    let waits = LinkPreviewAnswer::Asked;
    let store = &mut view.state_mut().store;
    store.link_pages.insert(FIRST.to_owned(), waits);
    for (large, manual) in [(Some(false), true), (None, true), (Some(true), false)] {
        write(&mut view, FIRST);
        let chosen = DraftPage {
            url: FIRST.to_owned(),
            large,
            above: true,
            manual,
        };
        let preview = &mut compose(&mut view).link_preview;
        preview.apply_draft(Some(chosen.clone()), false);
        let sent = compose(&mut view).build_pending_extended(None);
        let page = sent.link_preview.clone().expect("the choice goes along");
        assert_eq!((page.url.as_str(), page.above_text), (FIRST, true));
        assert_eq!(page.size_to_send(), large, "nobody chose more than that");
        // The server refuses the message: the choice is there again.
        compose(&mut view).clear_after_send();
        compose(&mut view).restore_request(&sent);
        let back = compose(&mut view).link_preview.draft_page();
        let back = back.expect("the page");
        assert_eq!((back.large, back.above), (large, true));
        compose(&mut view).clear_after_send();
    }
}

/// Where the text of the message in the box is.
fn text_in_box(view: &View, text: &str) -> Rect {
    fn find(shape: &egui::Shape, text: &str, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Text(shape) if shape.galley.text().contains(text) => {
                out.push(shape.visual_bounding_rect());
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, text, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for shape in &view.output().shapes {
        find(&shape.shape, text, &mut found);
    }
    // The box is over the list and the field.
    let middle = view.ctx.viewport_rect().center();
    let near = |rect: &Rect| (rect.center() - middle).length() as i32;
    found.into_iter().min_by_key(near).expect("the text")
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click(view: &mut View, at: Pos2) {
    view.event(Event::PointerMoved(at));
    view.step();
    view.event(button(at, true));
    view.step();
    view.event(button(at, false));
    settle(view);
}

#[test]
fn a_click_on_another_link_shows_its_page() {
    let mut view = day();
    write(&mut view, &format!("{FIRST}\n{SECOND}\n{THIRD}"));
    press(&mut view, "Example Notes");
    let text = text_in_box(&view, FIRST);
    let line = |number: f32| {
        Pos2::new(
            text.left() + 60.0,
            text.top() + (number + 0.5) * text.height() / 3.0,
        )
    };
    // This one has no preview: the box says so and stays as it is.
    click(&mut view, line(2.0));
    let note = view
        .state()
        .widget
        .active_toast()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(note, "Could not generate preview for this link.");
    click(&mut view, line(1.0));
    assert_eq!(section(&view), Some(Section::Link));
    press(&mut view, "Save");
    let page = draft_page(&mut view).expect("page");
    assert_eq!((page.url.as_str(), page.manual), (SECOND, true));
    assert_eq!(compose(&mut view).link_preview.link(), Some(SECOND));
}

#[test]
fn a_link_and_an_answer_are_two_tabs_of_one_box() {
    let mut view = day();
    reply(&mut view);
    let one = compose(&mut view).desired_height(620.0, true);
    write(&mut view, FIRST);
    let both = compose(&mut view).desired_height(620.0, true);
    assert_eq!(one, both, "there is one bar");
    press(&mut view, "Example Notes");
    assert_eq!(section(&view), Some(Section::Link));
    let center = view.ctx.viewport_rect().center().x;
    let tabs = text_in_box(&view, "Reply");
    assert!(tabs.center().x > center, "the second tab");
    click(&mut view, tabs.center());
    assert_eq!(section(&view), Some(Section::Reply));
    press(&mut view, "Do Not Reply");
    assert!(matches!(compose(&mut view).mode, ComposeMode::Normal));
    assert!(draft_page(&mut view).is_some(), "the page stays");
}

#[test]
fn a_part_of_the_answered_message_can_be_quoted() {
    let mut view = day();
    reply(&mut view);
    press(&mut view, "Reply to Alice");
    assert_eq!(section(&view), Some(Section::Reply));
    let text = text_in_box(&view, "Shall we meet");
    // In its first line.
    let from = text.left_top() + Vec2::new(1.0, 9.0);
    let to = Pos2::new(text.center().x, from.y);
    view.event(Event::PointerMoved(from));
    view.step();
    view.event(button(from, true));
    view.step();
    for part in 1..=6 {
        view.event(Event::PointerMoved(
            from + (to - from) * (part as f32 / 6.0),
        ));
        view.step();
    }
    view.event(button(to, false));
    settle(&mut view);
    press(&mut view, "Quote Selected");
    let ComposeMode::Reply { quote, .. } = &compose(&mut view).mode else {
        panic!("still an answer");
    };
    let quote = quote.as_ref().expect("quote");
    assert_eq!(quote.offset_utf16, 0);
    assert!(quote.text.starts_with("Shall we"), "{}", quote.text);
    assert!(quote.text.len() < 40, "{}", quote.text);

    // The box shows it again, and "Show in Chat" changes nothing.
    settle(&mut view);
    press(&mut view, "Reply to quote from Alice");
    assert!(view.query_by_label("Quote Selected").is_some());
    press(&mut view, "Show in Chat");
    assert_eq!(section(&view), None);
}

#[test]
fn the_names_of_the_senders_and_another_recipient_are_chosen_in_the_box() {
    let mut view = day();
    compose(&mut view).start_forward(PEER, vec![ANSWERED], "1 message from Alice".to_owned());
    settle(&mut view);
    press(&mut view, "Forward Message");
    assert_eq!(section(&view), Some(Section::Forward));
    press(&mut view, "Hide Sender Name");
    assert!(view.query_by_label("Show Sender Name").is_some());
    view.key_press(Key::Enter);
    settle(&mut view);
    let hidden = ForwardOptions {
        drop_author: true,
        drop_media_captions: false,
    };
    assert!(matches!(
        &compose(&mut view).mode,
        ComposeMode::Forward { options, .. } if *options == hidden
    ));
    // The bar says that the names are hidden (`ForwardPanel::updateTexts`).
    assert!(view.query_by_label("Forward Message").is_none());
    press(&mut view, "Sender names removed");
    press(&mut view, "Change Recipient");
    assert!(matches!(compose(&mut view).mode, ComposeMode::Normal));
    let asked = view.state().actions.iter().any(|action| {
        matches!(action, HistoryAction::ForwardMessages { msg_ids, .. } if *msg_ids == [ANSWERED])
    });
    assert!(asked);
}

#[test]
fn escape_closes_the_box_and_leaves_the_field() {
    let mut view = day();
    write(&mut view, FIRST);
    press(&mut view, "Example Notes");
    view.key_press(Key::Escape);
    settle(&mut view);
    assert_eq!(section(&view), None);
    assert_eq!(compose(&mut view).text, FIRST);
    assert!(draft_page(&mut view).is_some());
}

#[test]
fn draft_options_pictures() {
    let Some(dir) = std::env::var_os("DRAFT_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("create snap dir");
    for (name, mode) in [("day", ThemeMode::Day), ("night", ThemeMode::Night)] {
        let save = |view: &mut View, what: &str| {
            let picture = view.render().expect("render");
            let path = dir.join(format!("{what}_{name}.png"));
            picture.save(path).expect("save");
        };
        let new = || chat(mode, Vec2::new(620.0, 640.0), 2.0);
        let mut view = new();
        write(&mut view, &format!("Look: {FIRST}\nand {SECOND}"));
        save(&mut view, "bar_link");
        press(&mut view, "Example Notes");
        save(&mut view, "box_link");
        press(&mut view, "Move Up");
        press(&mut view, "Enlarge Photo");
        save(&mut view, "box_link_large_above");

        let mut view = new();
        reply(&mut view);
        save(&mut view, "bar_reply");
        write(&mut view, FIRST);
        press(&mut view, "Example Notes");
        let tab = text_in_box(&view, "Reply").center();
        click(&mut view, tab);
        save(&mut view, "box_reply");

        let mut view = new();
        compose(&mut view).start_forward(PEER, vec![ANSWERED], "1 message from Alice".to_owned());
        settle(&mut view);
        save(&mut view, "bar_forward");
        press(&mut view, "Forward Message");
        save(&mut view, "box_forward");
    }
}

#[test]
fn an_edited_message_with_a_link_keeps_its_own_bar() {
    let mut view = day();
    write(&mut view, FIRST);
    press(&mut view, "Example Notes");
    press(&mut view, "Move Up");
    press(&mut view, "Save");
    let page = draft_page(&mut view);
    assert!(page.is_some());
    compose(&mut view).start_edit(ANSWERED, SECOND.to_owned(), "An old text".to_owned());
    settle(&mut view);
    assert!(view.query_by_label("Edit message").is_some());
    press(&mut view, "Cancel compose mode");
    assert_eq!(compose(&mut view).text, FIRST);
    assert_eq!(draft_page(&mut view), page, "the draft is back as it was");
    assert!(view.query_by_label("Example Notes").is_some());
}

fn drag(view: &mut View, from: Pos2, to: Pos2) {
    view.event(Event::PointerMoved(from));
    view.step();
    view.event(button(from, true));
    view.step();
    for part in 1..=6 {
        view.event(Event::PointerMoved(
            from + (to - from) * (part as f32 / 6.0),
        ));
        view.step();
    }
    view.event(button(to, false));
    settle(view);
}

fn quote_of(view: &mut View) -> Option<String> {
    match &compose(view).mode {
        ComposeMode::Reply { quote, .. } => quote.as_ref().map(|quote| quote.text.clone()),
        mode => panic!("no answer: {mode:?}"),
    }
}

fn quote(text: &str) -> super::sections_model::ReplyQuote {
    super::sections_model::ReplyQuote {
        text: text.to_owned(),
        entities: Vec::new(),
        offset_utf16: 0,
    }
}

fn set_quote(view: &mut View, text: &str) {
    if let ComposeMode::Reply { quote: now, .. } = &mut compose(view).mode {
        *now = Some(quote(text));
    }
    settle(view);
}

/// The text of the tab "Link" is the one being written: what is pressed there is no part of the
/// answered message (`PreviewWrap::mousePressEvent`).
#[test]
fn a_press_on_the_text_of_the_link_leaves_the_quote() {
    let mut view = day();
    reply(&mut view);
    set_quote(&mut view, "Shall we");
    write(&mut view, &format!("Look at this: {FIRST}\n{SECOND}"));
    press(&mut view, "Example Notes");
    assert_eq!(section(&view), Some(Section::Link));
    let text = text_in_box(&view, "Look at this");
    let from = text.left_top() + Vec2::new(1.0, 9.0);
    drag(&mut view, from, from + Vec2::new(70.0, 0.0));
    press(&mut view, "Save");
    assert_eq!(quote_of(&mut view).as_deref(), Some("Shall we"));
}

/// "Change Recipient": the names that were hidden stay hidden, and the page stays as the box shows
/// it.
#[test]
fn another_recipient_gets_the_messages_as_they_were_chosen() {
    let mut view = day();
    write(&mut view, FIRST);
    press(&mut view, "Example Notes");
    press(&mut view, "Cancel");
    compose(&mut view).start_forward(PEER, vec![ANSWERED], "1 message from Alice".to_owned());
    settle(&mut view);
    press(&mut view, "Example Notes");
    press(&mut view, "Move Up");
    let tab = text_in_box(&view, "Forward").center();
    click(&mut view, tab);
    assert_eq!(section(&view), Some(Section::Forward));
    press(&mut view, "Hide Sender Name");
    press(&mut view, "Change Recipient");
    let actions = std::mem::take(&mut view.state_mut().actions);
    let chosen = actions.iter().find_map(|action| match action {
        HistoryAction::ForwardMessages { options, .. } => Some(*options),
        _ => None,
    });
    assert!(chosen.expect("asked for").drop_author);
    assert!(draft_page(&mut view).expect("page").above);
}

/// Enter on a row does what the row says and leaves the box open to look at it.
#[test]
fn enter_on_a_row_does_not_save_the_box() {
    let mut view = day();
    write(&mut view, FIRST);
    // There is a place for the page only when there is more than the link.
    write(&mut view, &format!("Look: {FIRST}"));
    press(&mut view, "Example Notes");
    view.get_by_label("Move Up").focus();
    settle(&mut view);
    view.key_press(Key::Enter);
    settle(&mut view);
    assert_eq!(section(&view), Some(Section::Link));
    assert!(view.query_by_label("Move Down").is_some());
}

/// A quote of one message is not put on an answer to another.
#[test]
fn a_quote_stays_with_its_message() {
    let mut view = day();
    reply(&mut view);
    set_quote(&mut view, "Shall we");
    press(&mut view, "Reply to quote from Alice");
    let other = MsgId(ANSWERED.0 + 1);
    compose(&mut view).start_reply(other, "Bob".to_owned(), "Something else".to_owned());
    settle(&mut view);
    press(&mut view, "Quote Selected");
    assert_eq!(quote_of(&mut view), None);
}

/// `lng_reply_quote_long_text`: more than the server takes is told, and the box stays.
#[test]
fn a_quote_that_is_too_long_is_not_taken() {
    let mut view = day();
    let long = "All the words of a very long letter. ".repeat(40);
    let text = TextWithEntities::simple(&long);
    let store = &mut view.state_mut().store;
    store.push_message(PEER, message(PEER, ANSWERED.0 + 1, 1002, "Alice", text));
    compose(&mut view).start_reply(MsgId(ANSWERED.0 + 1), "Alice".to_owned(), long.clone());
    set_quote(&mut view, long.trim_end());
    press(&mut view, "Reply to quote from Alice");
    press(&mut view, "Quote Selected");
    assert_eq!(section(&view), Some(Section::Reply));
    let note = tg_lang::tr::lng_reply_quote_long_text();
    assert_eq!(view.state().widget.active_toast(), Some(note.as_str()));
}

/// The smallest window of a chat: the buttons are in it.
#[test]
fn the_buttons_of_the_box_are_in_a_small_window() {
    let mut view = chat(ThemeMode::Day, Vec2::new(320.0, 360.0), 1.0);
    compose(&mut view).start_forward(PEER, vec![ANSWERED], "1 message from Alice".to_owned());
    settle(&mut view);
    press(&mut view, "Forward Message");
    let window = view.ctx.viewport_rect();
    for name in ["Save", "Cancel"] {
        let rect = view.get_by_label(name).rect();
        assert!(window.contains_rect(rect), "{name}: {rect:?}");
    }
}

/// The phone changes the draft while the box is open: the page of the old text is not put on the
/// new one.
#[test]
fn a_draft_of_another_device_waits_for_the_box() {
    use tg_app_core::history::backend::HistoryBackend as _;
    let mut view = day();
    write(&mut view, &format!("Look: {FIRST}"));
    press(&mut view, "Example Notes");
    let other = tg_app_core::core_types::dto::rich_compose::RichThreadDraft {
        text: TextWithEntities::simple(SECOND),
        ..Default::default()
    };
    let thread = tg_app_core::history::sections_model::ThreadKey::Main(PEER);
    let store = &mut view.state_mut().store;
    store.save_rich_draft(thread, Some(other));
    for _ in 0..3 {
        settle(&mut view);
    }
    press(&mut view, "Move Up");
    press(&mut view, "Save");
    let page = draft_page(&mut view).expect("page");
    let text = compose(&mut view).text.clone();
    assert!(text.contains(&page.url), "{} on {text:?}", page.url);
}
