//! Keyboard shortcuts of the message field ([`ComposeShortcut`]).

use egui::{Rect, Vec2};
use egui_kittest::Harness;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;

use super::compose::{ComposeControls, ComposeEvent, ComposeShortcut};
use super::theme::HistoryColors;

/// Runs `shortcut` in a field that holds `text` and returns what the field asked for.
fn run(text: &str, shortcut: ComposeShortcut) -> (ComposeControls, Vec<ComposeEvent>) {
    let mut compose = ComposeControls::new();
    compose.text = text.to_owned();
    compose.pending_shortcut = Some(shortcut);
    let colors = HistoryColors::from_palette(&Palette::day());
    let mut harness = Harness::builder()
        .with_size(Vec2::new(640.0, 120.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (compose, events): &mut (ComposeControls, Vec<ComposeEvent>)| {
                let rect = Rect::from_min_size(ui.max_rect().min, Vec2::new(600.0, 48.0));
                events.extend(compose.show(
                    ui,
                    rect,
                    PeerId::from_user(5),
                    true,
                    false,
                    "Write a message...",
                    &colors,
                ));
            },
            (compose, Vec::new()),
        );
    harness.step();
    let (compose, events) = harness.state_mut();
    (std::mem::take(compose), std::mem::take(events))
}

#[test]
fn send_shortcuts_send_the_field() {
    for (shortcut, silent) in [
        (ComposeShortcut::Send, false),
        (ComposeShortcut::SendSilent, true),
    ] {
        let (compose, events) = run("hello", shortcut);
        assert!(compose.text.is_empty());
        let sent = events
            .iter()
            .find_map(|ev| match ev {
                ComposeEvent::SendMessageExtended(req) => Some(req),
                _ => None,
            })
            .expect("the message is sent");
        assert_eq!((sent.text.text.as_str(), sent.silent), ("hello", silent));
    }
    let (_, events) = run("", ComposeShortcut::Send);
    assert!(
        !events
            .iter()
            .any(|ev| matches!(ev, ComposeEvent::SendMessageExtended(_)))
    );
}

#[test]
fn schedule_and_rich_editor_shortcuts_open_their_screens() {
    let (compose, events) = run("later", ComposeShortcut::Schedule);
    assert_eq!(compose.text, "later");
    assert!(events.contains(&ComposeEvent::OpenScheduleBox));
    let (_, events) = run("", ComposeShortcut::RichEditor);
    assert!(events.contains(&ComposeEvent::OpenRichEditor));
}

#[test]
fn the_link_preview_shortcut_drops_the_preview() {
    let (compose, _) = run(
        "see https://example.org",
        ComposeShortcut::ToggleLinkPreview,
    );
    assert!(compose.link_preview.is_disabled());
}

#[test]
fn record_voice_does_not_start_over_a_written_message() {
    let (compose, _) = run("written", ComposeShortcut::RecordVoice);
    assert!(!compose.voice_recorder.is_active());
}

#[test]
fn the_spell_checker_switch_of_the_settings_reaches_the_field() {
    let mut widget = super::HistoryWidget::new();
    for spellchecker_enabled in [false, true] {
        widget.apply_core_settings(&tg_core::CoreSettings {
            spellchecker_enabled,
            ..tg_core::CoreSettings::default()
        });
        assert_eq!(
            widget.compose_mut().spellchecker.is_enabled(),
            spellchecker_enabled
        );
    }
}

/// The dictionaries of "Manage dictionaries" are used where the system has no checker.
#[test]
#[cfg(not(windows))]
fn downloaded_dictionaries_underline_misspelled_words() {
    use super::HistoryWidget;
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join("tdata").join("dictionaries");
    let write = |name: &str, dic: &[u8], aff: &[u8]| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join(format!("{name}.dic")), dic).expect("dic");
        std::fs::write(dir.join(format!("{name}.aff")), aff).expect("aff");
    };
    // A prefix and a suffix on one word.
    let rules = b"SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nPFX U Y 1\nPFX U 0 un .\nSFX D Y 1\nSFX D 0 ed [^ey]\n";
    write("en_US", b"4\nhello\nworld\nlock/UD\ndon't\n", rules);
    // KOI8-R, as the Russian dictionary is: one word, "mir".
    write("ru_RU", b"1\n\xCD\xC9\xD2\n", b"SET KOI8-R\n");
    let mut widget = HistoryWidget::new();
    widget.dictionaries_dir = root.clone();
    let mut settings = tg_core::settings::CoreSettings {
        dictionaries_enabled: vec![31, 96],
        ..Default::default()
    };
    widget.apply_core_settings(&settings);
    let wrong = |widget: &mut HistoryWidget, text: &str| -> Vec<String> {
        let checker = &mut widget.compose_mut().spellchecker;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        checker.check("");
        while checker.is_loading() {
            assert!(std::time::Instant::now() < deadline, "not read");
            std::thread::sleep(std::time::Duration::from_millis(2));
            checker.check("");
        }
        let words = checker.check(text).iter();
        words
            .map(|w| text[w.byte_start..w.byte_start + w.byte_len].to_owned())
            .collect()
    };
    let text = "Hello, wrold! Don\u{2019}t unlocked мир мирр שלום a1b2 @helo https://exmple.org";
    assert_eq!(wrong(&mut widget, text), ["wrold", "мирр"]);
    let checker = &mut widget.compose_mut().spellchecker;
    assert_eq!(
        checker.suggestions("wrold").first().map(String::as_str),
        Some("world")
    );

    // An own word is kept for the next run.
    checker.add_to_dictionary("wrold");
    assert_eq!(wrong(&mut widget, text), ["мирр"]);
    let mut widget = HistoryWidget::new();
    widget.dictionaries_dir = root;
    widget.apply_core_settings(&settings);
    assert_eq!(wrong(&mut widget, text), ["мирр"]);

    settings.dictionaries_enabled.clear();
    widget.apply_core_settings(&settings);
    assert!(wrong(&mut widget, text).is_empty());
}

/// A field with an English dictionary of a few words, and the program's own colors.
#[cfg(not(windows))]
fn field_with_dictionary(root: &std::path::Path) -> super::HistoryWidget {
    let dir = root.join("en_US");
    std::fs::create_dir_all(&dir).expect("dir");
    let write = |ext: &str, text: &str| {
        std::fs::write(dir.join(format!("en_US.{ext}")), text).expect("dictionary");
    };
    write("aff", "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\n");
    write("dic", "3\nhello\nworld\nbold\n");
    let mut widget = super::HistoryWidget::new();
    widget.dictionaries_dir = root.to_owned();
    widget.apply_core_settings(&tg_core::settings::CoreSettings {
        dictionaries_enabled: vec![31],
        ..Default::default()
    });
    wait_for_dictionary(widget.compose_mut());
    widget
}

#[cfg(not(windows))]
fn wait_for_dictionary(field: &mut ComposeControls) {
    let checker = &mut field.spellchecker;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    checker.check("");
    while checker.is_loading() {
        assert!(std::time::Instant::now() < deadline, "not read");
        std::thread::sleep(std::time::Duration::from_millis(2));
        checker.check("");
    }
}

#[cfg(not(windows))]
fn write(field: &mut ComposeControls, text: &str, entities: Vec<tg_text::EntityInText>) {
    let text = tg_text::TextWithEntities::with_entities(text.to_owned(), entities);
    field.text.clone_from(&text.text);
    field.rich_edit.set_text_with_entities(text);
}

/// `field` on the screen; the text is `text` with `entities`.
#[cfg(not(windows))]
fn show_field(
    mut field: ComposeControls,
    text: &str,
    entities: Vec<tg_text::EntityInText>,
) -> Harness<'static, ComposeControls> {
    write(&mut field, text, entities);
    let colors = HistoryColors::from_palette(&Palette::day());
    let mut harness = Harness::builder()
        .with_size(Vec2::new(640.0, 400.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, field: &mut ComposeControls| {
                let rect = Rect::from_min_size(egui::pos2(0.0, 300.0), Vec2::new(600.0, 46.0));
                let peer = PeerId::from_user(5);
                let _ = field.show(ui, rect, peer, true, false, "Write", &colors);
            },
            field,
        );
    harness.step();
    harness.step();
    harness
}

#[cfg(not(windows))]
fn underlined(harness: &Harness<'_, ComposeControls>) -> Vec<String> {
    let field = harness.state();
    let errors = field.spellchecker.errors().iter();
    errors
        .map(|w| field.text[w.byte_start..w.byte_start + w.byte_len].to_owned())
        .collect()
}

#[cfg(not(windows))]
fn wait_for_corrections(harness: &mut Harness<'_, ComposeControls>) {
    use egui_kittest::kittest::Queryable;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while harness.query_by_label("world").is_none() {
        assert!(std::time::Instant::now() < deadline, "no correction");
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.step();
    }
}

/// `IsTagUnspellcheckable`: code, links and mentions are not checked, whatever they look like.
#[test]
#[cfg(not(windows))]
fn code_links_and_mentions_are_not_spell_checked() {
    use tg_text::{EntityInText, EntityType};
    let dir = tempfile::tempdir().expect("dir");
    let mut widget = field_with_dictionary(dir.path());
    // The emoji makes bytes, letters and UTF-16 units differ.
    let text = "😀 cdoe lnik nmae udnr blod";
    let entity = |kind, needle: &str, data: &str| {
        let at = text[..text.find(needle).expect("needle")].encode_utf16();
        EntityInText::with_data(kind, at.count() as i32, 4, data)
    };
    let entities = vec![
        entity(EntityType::Code, "cdoe", ""),
        entity(EntityType::CustomUrl, "lnik", "https://example.org/"),
        entity(EntityType::MentionName, "nmae", "77"),
        entity(EntityType::Underline, "udnr", ""),
        entity(EntityType::Bold, "blod", ""),
    ];
    let field = std::mem::take(widget.compose_mut());
    let harness = show_field(field, text, entities);
    assert_eq!(underlined(&harness), ["blod"], "formatted text is checked");
}

/// The menu with corrections is open, and the person goes on writing.
#[test]
#[cfg(not(windows))]
fn a_correction_never_replaces_other_text() {
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().expect("dir");
    let mut widget = field_with_dictionary(dir.path());
    let field = std::mem::take(widget.compose_mut());
    let mut harness = show_field(field, "hello wrold", Vec::new());
    let open_menu = |field: &mut ComposeControls| {
        let text = field.text.clone();
        let wrong = field.spellchecker.errors().first().copied();
        let checker = &mut field.spellchecker;
        checker.open_menu_for_text(&text, egui::pos2(100.0, 40.0), wrong);
    };
    open_menu(harness.state_mut());
    wait_for_corrections(&mut harness);
    assert!(harness.query_by_label("world").is_some());
    write(harness.state_mut(), "bold hello wrold", Vec::new());
    harness.step();
    harness.step();
    if let Some(correction) = harness.query_by_label("world") {
        correction.click();
        harness.step();
        harness.step();
    }
    let text = harness.state().text.clone();
    assert!(
        ["bold hello wrold", "bold hello world"].contains(&text.as_str()),
        "{text:?}"
    );
    // Opened again it corrects the word where it is now.
    open_menu(harness.state_mut());
    wait_for_corrections(&mut harness);
    harness.get_by_label("world").click();
    harness.step();
    harness.step();
    assert_eq!(harness.state().text, "bold hello world");
}

/// Bold letters are wider than plain ones: the line is under the word all the same.
#[test]
#[cfg(not(windows))]
fn the_wavy_line_is_under_the_misspelled_word() {
    let dir = tempfile::tempdir().expect("dir");
    let mut widget = field_with_dictionary(dir.path());
    let text = "hello world hello world hello world blod";
    let kind = tg_text::EntityType::Code;
    let mono = tg_text::EntityInText::new(kind, 0, 35);
    let field = std::mem::take(widget.compose_mut());
    let harness = show_field(field, text, vec![mono]);
    assert_eq!(underlined(&harness), ["blod"]);
    let drawn = harness.state().field_text_for_tests().expect("the text");
    let at = egui::text::CCursor::new(36);
    let word_x = drawn.pos.x + drawn.galley.pos_from_cursor(at).left();
    let red = HistoryColors::from_palette(&Palette::day()).attention_fg;
    let lines: Vec<f32> = harness
        .output()
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(red) => {
                path.points.first().map(|point| point.x)
            }
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1);
    assert!((lines[0] - word_x).abs() < 1.0, "{lines:?}, word {word_x}");
}

/// Comments, topics, direct messages and separate windows have fields of their own.
#[test]
#[cfg(not(windows))]
fn every_field_uses_the_downloaded_dictionaries() {
    use tg_app_core::history::backend::SendPlace;
    let dir = tempfile::tempdir().expect("dir");
    let mut main = field_with_dictionary(dir.path());
    let place = SendPlace::chat(PeerId::from_user(5));
    let mut of_place = ComposeControls::for_place(place, main.compose_mut());
    let mut window = super::HistoryWidget::new();
    window.share_field_settings_of(&main);
    for (name, field) in [
        ("a place", &mut of_place),
        ("a window", window.compose_mut()),
    ] {
        wait_for_dictionary(field);
        assert_eq!(field.spellchecker.check("hello wrold").len(), 1, "{name}");
        assert_eq!(field.spellchecker.suggestions("wrold"), ["world"], "{name}");
    }
    // An own word is known in all of them at once.
    of_place.spellchecker.add_to_dictionary("wrold");
    let field = window.compose_mut();
    assert!(field.spellchecker.check("hello wrold").is_empty());
    let field = main.compose_mut();
    assert!(field.spellchecker.check("hello wrold").is_empty());
}

/// The buttons in the row of the field are on one line.
#[test]
fn the_offer_button_is_level_with_the_emoji_button() {
    use egui_kittest::kittest::Queryable;
    let mut field = ComposeControls::new();
    field.offers = true;
    let colors = HistoryColors::from_palette(&Palette::day());
    let mut harness = Harness::builder()
        .with_size(Vec2::new(640.0, 100.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, field: &mut ComposeControls| {
                let rect = Rect::from_min_size(egui::pos2(0.0, 20.0), Vec2::new(600.0, 46.0));
                let peer = PeerId::from_user(5);
                let _ = field.show(ui, rect, peer, true, false, "Write", &colors);
            },
            field,
        );
    harness.step();
    let middle = |label: &str| harness.get_by_label(label).rect().center().y;
    let emoji = middle("Emoji, stickers and GIFs");
    assert_eq!(middle("Suggest Post"), emoji);
}

/// The list of the server: languages have the numbers of Qt 6, and an archive holds the files under
/// the name of the language, whatever number that has.
#[test]
#[cfg(not(windows))]
fn dictionaries_of_the_server_are_used_after_the_download() {
    use tg_app_core::core_types::dto::dictionaries::{
        DictionaryCloudSource, DictionaryEntry, build_dictionary_zip_bytes,
        parse_dictionaries_manifest,
    };
    use tg_app_settings::settings::dictionaries::ManageDictionariesState;

    struct Server;
    impl DictionaryCloudSource for Server {
        fn fetch_manifest(&mut self) -> Result<Vec<DictionaryEntry>, String> {
            parse_dictionaries_manifest(
                br#"{ "dictionaries": [
                    { "id": 75, "size": 9, "name": "English", "location": "tdhbcfiles#1" },
                    { "id": 239, "size": 9, "name": "Russian", "location": "tdhbcfiles#2" },
                    { "id": 96, "size": 9, "name": "Greek", "location": "tdhbcfiles#3" },
                    { "id": 9999, "size": 9, "name": "New", "location": "tdhbcfiles#4",
                      "locale": "../../elsewhere" }
                ] }"#,
            )
        }
        fn download_dictionary_archive(&mut self, _: &str, post: i32) -> Result<Vec<u8>, String> {
            let (stem, word) = [
                ("en_US", "hello"),
                ("ru_RU", "мир"),
                ("el_GR", "κόσμος"),
                ("xx_YY", "שלום"),
            ][post as usize - 1];
            let words = format!("1\n{word}\n");
            Ok(build_dictionary_zip_bytes(stem, &words, "SET UTF-8\n"))
        }
    }

    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join("tdata").join("dictionaries");
    let mut manage = ManageDictionariesState::new(root.clone());
    manage.refresh(&[], &[], &mut Server).expect("the list");
    let ids = [75, 239, 96, 9999];
    for id in ids {
        manage.set_enabled(id, true, &mut Server).expect("download");
    }
    let mut settings = tg_core::settings::CoreSettings::default();
    manage.save_to_core_settings(&mut settings);
    assert_eq!(settings.dictionaries_enabled, ids, "downloaded and chosen");
    assert!(root.join("ru_RU").is_dir(), "where Telegram Desktop has it");
    assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 1);

    let mut widget = super::HistoryWidget::new();
    widget.dictionaries_dir = root;
    widget.apply_core_settings(&settings);
    let field = widget.compose_mut();
    wait_for_dictionary(field);
    let text = "hello hellp мир мирр κόσμος κόσμο שלום שלוש";
    let wrong = field.spellchecker.check(text).iter();
    let wrong: Vec<_> = wrong
        .map(|w| &text[w.byte_start..w.byte_start + w.byte_len])
        .collect();
    assert_eq!(wrong, ["hellp", "мирр", "κόσμο", "שלוש"]);
}

/// To find corrections takes up to half a second: the window does not wait for them.
#[test]
#[cfg(not(windows))]
fn the_menu_opens_before_the_corrections_are_found() {
    let dir = tempfile::tempdir().expect("dir");
    drop(field_with_dictionary(dir.path()));
    let words: String = (0..20_000)
        .map(|n| format!("w{}rd{}\n", "o".repeat(n % 19), n * 7_919))
        .collect();
    let file = dir.path().join("en_US").join("en_US.dic");
    std::fs::write(file, format!("20001\nworld\n{words}")).expect("dictionary");
    let mut widget = super::HistoryWidget::new();
    widget.dictionaries_dir = dir.path().to_owned();
    widget.apply_core_settings(&tg_core::settings::CoreSettings {
        dictionaries_enabled: vec![31],
        ..Default::default()
    });
    wait_for_dictionary(widget.compose_mut());
    let checker = &mut widget.compose_mut().spellchecker;
    let started = std::time::Instant::now();
    let _ = checker.suggestions("wooooooooorldwide");
    let search = started.elapsed();
    let text = "wooooooooorldwide";
    let wrong = checker.check(text).first().copied();
    let started = std::time::Instant::now();
    checker.open_menu_for_text(text, egui::Pos2::ZERO, wrong);
    let opening = started.elapsed();
    assert!(opening * 4 < search, "{opening:?}, the search {search:?}");
}
