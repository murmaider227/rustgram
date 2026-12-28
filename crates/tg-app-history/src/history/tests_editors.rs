//! The photo and video editors work on the person's own pictures.

use std::time::{Duration, Instant};

use egui::{Event, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use image::{Rgba, RgbaImage};
use tg_app_core::history::backend::HistoryBackend as _;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_editor::CropPreset;

use super::HistoryWidget;
use super::compose_boxes::PhotoEditorModalState;
use super::file_entry::{ClipboardFiles, FileSources};
use super::inner::InnerEvent;
use super::tests_attach_files::clip;
use super::tests_user_errors::{FailingBackend, backend};
use super::theme::HistoryColors;
use super::video_editor::VideoEditorModalState;

const LEFT: Rgba<u8> = Rgba([20, 160, 60, 255]);
const RIGHT: Rgba<u8> = Rgba([30, 60, 200, 255]);

/// From the first row of buttons to the middle of the 220 px high canvas above it.
const CANVAS_ABOVE: f32 = 9.0 + 110.0;

/// Green on the left, blue on the right.
fn picture() -> RgbaImage {
    RgbaImage::from_fn(600, 300, |x, _| if x < 300 { LEFT } else { RIGHT })
}

fn is_drawn(pixel: Rgba<u8>) -> bool {
    pixel.0[0] > 150
}

fn save(harness: &mut Harness<'_, impl Sized>, name: &str) {
    if let Some(dir) = std::env::var_os("EDITOR_SHOTS") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        harness.render().expect("render").save(path).expect("save");
    }
}

fn drag<S>(harness: &mut Harness<'_, S>, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.event(Event::PointerMoved(from));
    harness.step();
    harness.event(button(from, true));
    harness.step();
    for part in 1..=8 {
        harness.event(Event::PointerMoved(
            from + (to - from) * (part as f32 / 8.0),
        ));
        harness.step();
    }
    harness.event(button(to, false));
    harness.step();
    harness.step();
}

#[derive(Debug)]
struct NoFiles;

impl FileSources for NoFiles {
    fn pick(&self, _: bool) -> Vec<std::path::PathBuf> {
        Vec::new()
    }
    fn clipboard(&self) -> ClipboardFiles {
        ClipboardFiles::default()
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        None
    }
}

struct Chat {
    widget: HistoryWidget,
    backend: FailingBackend,
    peer: PeerId,
}

fn chat(photo: Option<Vec<u8>>) -> Harness<'static, Chat> {
    let (mut backend, peer, _) = backend();
    backend.photo = photo;
    let mut chat = Chat {
        widget: HistoryWidget::new(),
        backend,
        peer,
    };
    chat.widget
        .set_file_sources(Some(std::sync::Arc::new(NoFiles)));
    let mut harness = HarnessBuilder::default()
        .with_size(Vec2::new(900.0, 900.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, chat: &mut Chat| {
                let _ = chat.widget.show_with_backend(
                    ui,
                    chat.peer,
                    &mut chat.backend,
                    false,
                    false,
                    true,
                    &Palette::day(),
                    &EnglishStrings,
                );
            },
            chat,
        );
    harness.step();
    harness.step();
    harness
}

/// "Draw to Reply" in the menu of the newest message.
fn draw_to_reply(harness: &mut Harness<'_, Chat>) -> MsgId {
    let ctx = harness.ctx.clone();
    let chat = harness.state_mut();
    let slice = chat
        .backend
        .load_slice_around(chat.peer, MsgId::SHOW_AT_END, 5, 0);
    let message = slice.messages.last().expect("a message").id;
    let info = chat.backend.peer_info(chat.peer).expect("info");
    let _ = chat.widget.handle_inner_events(
        &ctx,
        vec![InnerEvent::DrawToReply(message)],
        chat.peer,
        &info,
        None,
        &mut chat.backend,
        0.0,
        0,
    );
    message
}

fn until(harness: &mut Harness<'_, Chat>, what: &str, done: impl Fn(&Harness<'_, Chat>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness) {
        assert!(Instant::now() < deadline, "{what}");
        harness.step();
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// Media for adults that is covered in the chat is not shown in the editor without the question.
#[test]
fn a_covered_photo_is_not_opened_for_drawing() {
    use crate::history::inline_media::{CoverTag, InlineMediaDescriptor};
    let mut harness = chat(None);
    let ctx = harness.ctx.clone();
    let chat = harness.state_mut();
    let slice = chat
        .backend
        .load_slice_around(chat.peer, MsgId::SHOW_AT_END, 5, 0);
    let message = slice.messages.last().expect("a message").id;
    let info = chat.backend.peer_info(chat.peer).expect("info");
    let covered = InlineMediaDescriptor {
        has_spoiler: true,
        cover_tag: Some(CoverTag::Sensitive),
        ..InlineMediaDescriptor::default()
    };
    let runtime = chat.widget.media_runtime_mut();
    runtime.register_descriptor(message, covered);
    let action = chat.widget.handle_inner_events(
        &ctx,
        vec![InnerEvent::DrawToReply(message)],
        chat.peer,
        &info,
        None,
        &mut chat.backend,
        0.0,
        0,
    );
    let asks = crate::history::HistoryAction::AskSensitive {
        peer_id: chat.peer,
        msg_id: message,
    };
    assert_eq!(action, Some(asks));
    assert!(chat.widget.drawing.is_none());
}

#[test]
fn a_drawing_on_a_photo_is_sent_as_a_reply_to_it() {
    let mut png = std::io::Cursor::new(Vec::new());
    picture()
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    let mut harness = chat(Some(png.into_inner()));
    let message = draw_to_reply(&mut harness);
    until(&mut harness, "the editor", |h| {
        h.query_by_label("Apply Edit").is_some()
    });
    harness.step();
    let middle = harness.ctx.content_rect().center().x;
    let y = harness.get_by_label("Rotate 90°").rect().top() - CANVAS_ABOVE;
    drag(
        &mut harness,
        Pos2::new(middle - 60.0, y),
        Pos2::new(middle + 60.0, y),
    );
    save(&mut harness, "draw_to_reply");
    for story_tool in ["+ Location", "+ Weather", "+ Reaction", "+ Link"] {
        assert!(harness.query_by_label(story_tool).is_none(), "{story_tool}");
    }
    harness.get_by_label("Apply Edit").click();
    until(&mut harness, "the send files box", |h| {
        let files = h.state().widget.attach_box();
        files.is_some_and(|files| !files.checks.is_reading())
    });
    for _ in 0..3 {
        harness.step();
    }
    save(&mut harness, "draw_to_reply_box");
    harness
        .get_all_by_label("Send")
        .last()
        .expect("send")
        .click();
    until(&mut harness, "the photo goes", |h| {
        !h.state().backend.requests.is_empty()
    });
    let sent = &harness.state().backend.requests[0];
    assert_eq!(sent.reply_to, Some(message));
    let sent = image::load_from_memory(&sent.contents[0].bytes)
        .expect("a picture")
        .to_rgba8();
    assert_eq!(sent.dimensions(), (600, 300));
    assert_eq!(*sent.get_pixel(20, 20), LEFT);
    assert_eq!(*sent.get_pixel(580, 20), RIGHT);
    assert!(is_drawn(*sent.get_pixel(300, 150)), "the line is there");
}

/// An edit goes on: the drawing took its place, and the text of the edited message stayed in the
/// field and became the caption of a new one.
#[test]
fn a_drawing_does_not_end_an_edit() {
    let mut png = std::io::Cursor::new(Vec::new());
    picture()
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    let mut harness = chat(Some(png.into_inner()));
    let edited = MsgId(77);
    let edits = |harness: &Harness<'_, Chat>| {
        let mode = &harness.state().widget.compose.mode;
        matches!(mode, super::compose::ComposeMode::Edit { msg_id, .. } if *msg_id == edited)
    };
    draw_to_reply(&mut harness);
    let compose = harness.state_mut().widget.compose_mut();
    compose.start_edit(edited, "the old text".to_owned(), String::new());
    until(&mut harness, "the editor", |h| {
        h.query_by_label("Apply Edit").is_some()
    });
    harness.step();
    harness.get_by_label("Apply Edit").click();
    for _ in 0..5 {
        harness.step();
    }
    assert!(edits(&harness), "the edit is gone");
    assert!(harness.state().widget.attach_box().is_none());
    let note = tg_lang::tr::lng_edit_caption_attach();
    let said = |h: &Harness<'_, Chat>| h.state().widget.active_toast() == Some(note.as_str());
    assert!(said(&harness));

    // It is said before anything is drawn.
    draw_to_reply(&mut harness);
    assert!(harness.state().widget.drawing.is_none());
    assert!(said(&harness) && edits(&harness));
}

#[test]
fn a_photo_that_cannot_be_drawn_on_says_so() {
    let mut harness = chat(None);
    draw_to_reply(&mut harness);
    assert_eq!(
        harness.state().widget.active_toast(),
        Some("This photo could not be loaded.")
    );
    let mut harness = chat(Some(b"not a picture".to_vec()));
    draw_to_reply(&mut harness);
    until(&mut harness, "the note", |h| {
        h.state().widget.active_toast().is_some()
    });
}

#[test]
fn a_line_stays_where_it_was_drawn_on_a_turned_flipped_and_cropped_photo() {
    let colors = HistoryColors::from_palette(&Palette::day());
    for (turns, flipped, crop) in [
        (0, false, CropPreset::Original),
        (1, false, CropPreset::Original),
        (3, true, CropPreset::Original),
        (0, true, CropPreset::Square),
        (1, true, CropPreset::Square),
        (2, false, CropPreset::Square),
    ] {
        let mut editor = PhotoEditorModalState::open_for_picture(0, "a.png", picture());
        for _ in 0..turns {
            editor.rotate_cw();
        }
        if flipped {
            editor.toggle_flip();
        }
        editor.set_crop_preset(crop);
        let mut harness = HarnessBuilder::default()
            .with_size(Vec2::new(600.0, 600.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                |ui, editor: &mut PhotoEditorModalState| {
                    let _ = editor.show(ui, &colors);
                },
                editor,
            );
        harness.step();
        harness.step();
        let shown = harness.state().render_edited_image();
        let (w, h) = (shown.width() as f32, shown.height() as f32);
        // The canvas is 220 px high; the picture fits into it, in the middle.
        let button = harness.get_by_label("Rotate 90°").rect();
        let canvas_w = 2.0 * (300.0 - button.left());
        let scale = (canvas_w / w).min(220.0 / h);
        let center = Pos2::new(300.0, button.top() - CANVAS_ABOVE);
        let at = |x: f32, y: f32| center + Vec2::new((x - 0.5) * w * scale, (y - 0.5) * h * scale);
        // A short line near the upper left corner of what is shown.
        drag(&mut harness, at(0.15, 0.2), at(0.35, 0.2));
        let drawn = harness.state().render_edited_image();
        let pixel = |x: f32, y: f32| *drawn.get_pixel((w * x) as u32, (h * y) as u32);
        let what = format!("{turns} turns, flipped: {flipped}, {crop:?}");
        assert!(is_drawn(pixel(0.25, 0.2)), "{what}: the line");
        for (x, y) in [(0.75, 0.2), (0.25, 0.8), (0.75, 0.8)] {
            assert!(!is_drawn(pixel(x, y)), "{what}: nothing at {x}, {y}");
        }
    }
}

#[test]
fn the_video_editor_offers_only_what_is_written_into_the_video() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "clip.mp4", (640, 360), 3_000, true);
    let colors = HistoryColors::from_palette(&Palette::day());
    let show = |name: String| {
        let editor = VideoEditorModalState::open_for_file(0, name, 640, 360, 3_000, 9_000, None, 1);
        let mut harness = HarnessBuilder::default()
            .with_size(Vec2::new(700.0, 800.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .renderer(tg_test_support::serialized_wgpu_renderer())
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                move |ui, editor: &mut VideoEditorModalState| {
                    let _ = editor.show(ui, &colors);
                },
                editor,
            );
        harness.step();
        harness.step();
        harness
    };
    let not_written = [
        "+ Text",
        "+ Shape",
        "+ Location",
        "+ Clip",
        "+ Attach Soundtrack",
    ];
    let real = dir.path().join("clip.mp4").to_string_lossy().into_owned();
    let mut harness = show(real);
    save(&mut harness, "video_editor");
    for tool in not_written {
        assert!(harness.query_by_label(tool).is_none(), "{tool}");
    }
    for tool in ["Mute audio", "Flip", "Apply Edit"] {
        assert!(harness.query_by_label(tool).is_some(), "{tool}");
    }
    let sample = show("sample.mp4".to_owned());
    for tool in not_written {
        assert!(sample.query_by_label(tool).is_some(), "{tool}");
    }
}
