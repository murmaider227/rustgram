//! Shared media goes on to its end while the person scrolls.

use std::cell::Cell;
use std::collections::HashSet;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::history::backend::ListState;
use tg_app_core::stand_in::theme::ThemeMode;

use crate::info::backend::{MediaItem, SharedMediaState, SharedMediaTab, SharedMediaThumb};
use crate::info::colors::InfoColors;
use crate::info::media::MediaListWidget;
use crate::info::mock::{MockBackend, mock_peers};

fn page(tab: SharedMediaTab, state: SharedMediaState) -> Harness<'static, MockBackend> {
    let colors = InfoColors::for_mode(ThemeMode::Day);
    let mut backend = MockBackend::new();
    backend.media_state = state;
    let mut list = MediaListWidget::new();
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(360.0, 600.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, backend: &mut MockBackend| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let none = HashSet::new();
                    let peer = mock_peers::GROUP_CORE;
                    // Nothing fits this search.
                    list.show_all(ui, peer, tab, "zzz", &none, backend, &colors);
                });
            },
            backend,
        );
    harness.run_steps(3);
    harness
}

fn empty_text(tab: SharedMediaTab) -> String {
    tab.localized_section_title().to_lowercase()
}

#[test]
fn a_list_that_is_not_here_yet_does_not_look_empty() {
    let tab = SharedMediaTab::Files;
    let state = |next| SharedMediaState {
        complete: false,
        next,
    };
    let loading = page(tab, state(ListState::Loading));
    let says = |harness: &Harness<'static, MockBackend>, text: &str| {
        harness.query_by_label_contains(text).is_some()
    };
    assert!(says(&loading, &tg_lang::tr::lng_contacts_loading()));
    assert!(!says(&loading, &empty_text(tab)));
    assert!(
        loading.state().asked_for_media.get() > 0,
        "the end is in sight"
    );
    let failed = page(tab, state(ListState::Failed));
    assert!(says(&failed, "The shared media could not be loaded."));
    let here = page(tab, SharedMediaState::default());
    assert!(!says(&here, "could not be loaded"));
    assert_eq!(here.state().asked_for_media.get(), 0, "nothing is left");
}

#[test]
fn pictures_far_below_are_not_asked_for() {
    let photos: Vec<MediaItem> = (0..600)
        .map(|id| MediaItem::Photo {
            id,
            date_group: "May 2026".to_owned(),
            width: 10,
            height: 10,
            caption: String::new(),
            preview_rgb: [1, 2, 3],
        })
        .collect();
    let colors = InfoColors::for_mode(ThemeMode::Day);
    let mut list = MediaListWidget::new();
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(360.0, 600.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, asked: &mut Cell<usize>| {
                asked.set(0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let thumb = |_| {
                        asked.set(asked.get() + 1);
                        SharedMediaThumb::Unavailable
                    };
                    let tab = SharedMediaTab::PhotosVideos;
                    list.show_items_with_thumbs(ui, tab, &photos, &HashSet::new(), &thumb, &colors);
                });
            },
            Cell::new(0),
        );
    harness.run_steps(3);
    let asked = harness.state().get();
    assert!(asked > 0 && asked < 60, "{asked} pictures for one screen");
}
