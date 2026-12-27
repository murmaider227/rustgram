//! The unsent Article a chat shows in place of its field.
//!
//! `article_bar_snapshot` writes `article_bar.png` into `$ARTICLE_BAR_SNAP_DIR` when that variable
//! is set.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::HarnessBuilder;
use egui_kittest::kittest::Queryable;

use super::HistoryWidget;
use super::mock::MockHistoryStore;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;

struct Chat {
    widget: HistoryWidget,
    backend: MockHistoryStore,
}

fn peer() -> PeerId {
    PeerId::from_user(1001)
}

/// A chat whose draft is an Article.
fn chat() -> Harness<'static, Chat> {
    let mut backend = MockHistoryStore::new();
    let mut widget = HistoryWidget::new();
    widget.open_article(peer(), &backend);
    let editor = widget.rich_editor_mut().expect("editor");
    let _ = editor
        .state_mut()
        .insert_text("Plan for the spring trip: trains, tickets and where to stay");
    widget.save_unsent(&mut backend);
    let mut harness = HarnessBuilder::default()
        .with_size(Vec2::new(640.0, 480.0))
        .with_max_steps(8)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
        })
        .build_ui_state(
            |ui, chat: &mut Chat| {
                let _ = chat.widget.show_with_backend(
                    ui,
                    peer(),
                    &mut chat.backend,
                    false,
                    false,
                    true,
                    &Palette::day(),
                    &EnglishStrings,
                );
            },
            Chat {
                widget: HistoryWidget::new(),
                backend,
            },
        );
    harness.run_steps(4);
    harness
}

#[test]
fn a_click_opens_the_article_again() {
    let mut harness = chat();
    let label = "Article: Plan for the spring trip: trains, tickets and where to stay";
    harness.get_by_label(label).click();
    harness.run_steps(3);
    let editor = harness.state().widget.rich_editor().expect("editor");
    assert!(
        editor
            .state()
            .to_markdown()
            .contains("Plan for the spring trip")
    );
}

#[test]
fn discarding_asks_first() {
    let mut harness = chat();
    harness.get_by_label("Discard").click();
    harness.run_steps(3);
    let stored = |h: &Harness<'static, Chat>| h.state().backend.load_article_draft(peer());
    assert!(stored(&harness).is_some());
    let question = tg_lang::tr::lng_iv_editor_discard_draft_sure();
    assert!(harness.query_by_label(&question).is_some());
    harness.get_by_label("Cancel").click();
    harness.run_steps(3);
    assert!(stored(&harness).is_some());
    assert!(harness.query_by_label(&question).is_none());

    harness.get_by_label("Discard").click();
    harness.run_steps(3);
    harness
        .get_all_by_label("Discard")
        .last()
        .expect("the question's Discard")
        .click();
    harness.run_steps(3);
    assert!(stored(&harness).is_none());
    assert!(harness.query_by_label("Discard").is_none());
}

#[test]
fn article_bar_snapshot() {
    let Some(dir) = std::env::var_os("ARTICLE_BAR_SNAP_DIR") else {
        return;
    };
    let image = chat().render().expect("render snapshot");
    image
        .save(std::path::PathBuf::from(dir).join("article_bar.png"))
        .expect("save snapshot");
}
