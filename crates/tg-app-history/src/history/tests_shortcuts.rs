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
