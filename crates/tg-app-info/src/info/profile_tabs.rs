//! Extended Profile tabs for `InfoSection`:
//! - Profile Stories / Albums (`info/stories/*`, `stories.getPinnedStories` / `getStoriesArchive` / albums)
//! - Saved Music on Profile (`info/saved/info_saved_music*`, `users.getSavedMusic` / `account.saveMusic`)
//!
//! Port origin: `Telegram/SourceFiles/info/stories/info_stories_widget.cpp`,
//! `Telegram/SourceFiles/info/stories/info_stories_inner_widget.cpp`,
//! `Telegram/SourceFiles/info/stories/info_stories_albums.cpp`,
//! and `Telegram/SourceFiles/info/saved/info_saved_music_widget.cpp`.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Role, Sense, Stroke, Ui, Vec2,
    WidgetInfo,
};
use tg_ui::fonts::{family_regular, family_semibold, font_id_from_style};
use tg_ui::stand_in::{Colors, InputFieldStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::input_field::InputField;

use crate::info::backend::{ProfileStoriesPage, ProfileStoryAlbum, STILL_LOADING, SavedMusicTrack};
pub use crate::info::birthday_effect::{
    BIRTHDAY_EFFECT_DURATION_SECS, CONFETTI_PALETTE, ProfileBirthdayEffect, birthday_age,
    current_local_ymd, is_birthday_today,
};
use crate::info::values::{format_duration, format_file_size};
use tg_app_core::button_text::{button_width, paint_button_label};
use tg_app_core::stand_in::types::PeerId;

/// What is in the place of a list that is not here: `why` is the error of the backend.
fn show_missing(ui: &mut Ui, why: &str, failed: &str, colors: &dyn Colors) {
    let text = if why == STILL_LOADING {
        tg_lang::tr::lng_contacts_loading()
    } else {
        format!("{failed}\nTrying again soon.")
    };
    let width = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 64.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        &text,
        font_id_from_style(st::normal_font),
        colors.color("windowSubTextFg"),
    );
}

// =============================================================================
// 1. Profile Stories / Albums (`info/stories/*`)
// =============================================================================

/// User-triggered actions emitted by [`ProfileStoriesSection::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileStoriesAction {
    /// Switch between Pinned Stories (`archive = false`) and Stories Archive (`archive = true`).
    SwitchArchive(bool),
    /// Filter by an album ID (`None` = All Stories).
    SelectAlbum(Option<i32>),
    /// Open a story in the story viewer.
    OpenStory {
        /// Owning peer ID.
        peer_id: PeerId,
        /// Selected story ID.
        story_id: i32,
    },
}

/// Renders the Profile Stories & Albums tab (`info/stories/*`).
pub struct ProfileStoriesSection;

impl ProfileStoriesSection {
    /// Draws the Pinned/Archive toggle, album chips, and 3-column story grid.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        ui: &mut Ui,
        peer_id: PeerId,
        archive: bool,
        can_view_archive: bool,
        selected_album: Option<i32>,
        albums: &[ProfileStoryAlbum],
        page: Result<&ProfileStoriesPage, &str>,
        colors: &dyn Colors,
    ) -> Option<ProfileStoriesAction> {
        let mut action = None;
        let width = ui.available_width().max(220.0);

        // Mode tabs (Pinned vs Archive) when allowed
        if can_view_archive {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                if tab_pill(ui, "Pinned Stories", !archive, colors) {
                    action = Some(ProfileStoriesAction::SwitchArchive(false));
                }
                ui.add_space(6.0);
                if tab_pill(ui, "Stories Archive", archive, colors) {
                    action = Some(ProfileStoriesAction::SwitchArchive(true));
                }
            });
        }

        // Story Album chips (`info_stories_albums.cpp`)
        if !albums.is_empty() && !archive {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(12.0);
                if tab_pill(
                    ui,
                    &tg_lang::tr::lng_stories_album_all(),
                    selected_album.is_none(),
                    colors,
                ) {
                    action = Some(ProfileStoriesAction::SelectAlbum(None));
                }
                for album in albums {
                    let lbl = if album.count > 0 {
                        format!("{} ({})", album.title, album.count)
                    } else {
                        album.title.clone()
                    };
                    if tab_pill(ui, &lbl, selected_album == Some(album.album_id), colors) {
                        action = Some(ProfileStoriesAction::SelectAlbum(Some(album.album_id)));
                    }
                }
            });
        }

        ui.add_space(10.0);

        let Ok(page) = page else {
            let why = page.err().unwrap_or_default();
            show_missing(ui, why, "The stories could not be loaded.", colors);
            return action;
        };
        if page.stories.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(if archive {
                        "No archived stories yet."
                    } else if selected_album.is_some() {
                        "This album has no stories yet."
                    } else {
                        "No pinned stories on this profile."
                    })
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
                );
            });
            return action;
        }

        // 3-column story thumbnail grid (`info_stories_inner_widget.cpp`)
        let pad_x = 12.0;
        let gap = 6.0;
        let cols = 3usize;
        let cell_w = ((width - pad_x * 2.0 - gap * (cols as f32 - 1.0)) / cols as f32).max(68.0);
        let cell_h = (cell_w * 1.42).round();

        for row_items in page.stories.chunks(cols) {
            let (row_rect, _) =
                ui.allocate_exact_size(Vec2::new(width, cell_h + gap), Sense::hover());
            for (c_idx, story) in row_items.iter().enumerate() {
                let x = row_rect.left() + pad_x + c_idx as f32 * (cell_w + gap);
                let tile =
                    Rect::from_min_size(Pos2::new(x, row_rect.top()), Vec2::new(cell_w, cell_h));
                let resp = ui.interact(
                    tile,
                    ui.make_persistent_id(("profile_story_tile", peer_id.0, story.id)),
                    Sense::click(),
                );
                let accessible = if story.caption.is_empty() {
                    format!("Story #{}", story.id)
                } else {
                    format!("Story #{}: {}", story.id, story.caption)
                };
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &accessible));
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }

                let tint = Color32::from_rgb(
                    story.preview_rgb[0],
                    story.preview_rgb[1],
                    story.preview_rgb[2],
                );
                ui.painter().rect_filled(tile, CornerRadius::same(8), tint);
                if resp.hovered() {
                    ui.painter().rect_stroke(
                        tile,
                        CornerRadius::same(8),
                        Stroke::new(2.0, colors.color("windowActiveTextFg")),
                        egui::StrokeKind::Inside,
                    );
                }

                // Top-left pinned badge
                if story.pinned {
                    let text = ui.painter().layout_no_wrap(
                        tg_lang::tr::lng_sr_chat_pinned(),
                        FontId::new(9.5, family_semibold()),
                        Color32::WHITE,
                    );
                    let badge = Rect::from_min_size(
                        Pos2::new(tile.left() + 5.0, tile.top() + 5.0),
                        Vec2::new(text.size().x + 10.0, 16.0),
                    );
                    ui.painter().rect_filled(
                        badge,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                    );
                    let at = badge.center() - text.size() / 2.0;
                    ui.painter().galley(at, text, Color32::WHITE);
                }

                // Top-right video duration pill
                if story.is_video && story.duration_secs > 0 {
                    let dur = format_duration(story.duration_secs);
                    let badge = Rect::from_min_size(
                        Pos2::new(tile.right() - 40.0, tile.top() + 5.0),
                        Vec2::new(35.0, 16.0),
                    );
                    ui.painter().rect_filled(
                        badge,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                    );
                    ui.painter().text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        dur,
                        FontId::new(9.5, family_semibold()),
                        Color32::WHITE,
                    );
                }

                // Bottom caption & views scrim
                let scrim =
                    Rect::from_min_max(Pos2::new(tile.left(), tile.bottom() - 36.0), tile.max);
                ui.painter().rect_filled(
                    scrim,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 8,
                        se: 8,
                    },
                    Color32::from_rgba_unmultiplied(0, 0, 0, 128),
                );
                let clip = ui.painter().with_clip_rect(scrim.shrink(4.0));
                if !story.caption.is_empty() {
                    clip.text(
                        Pos2::new(scrim.left() + 5.0, scrim.top() + 4.0),
                        Align2::LEFT_TOP,
                        &story.caption,
                        FontId::new(10.5, family_semibold()),
                        Color32::WHITE,
                    );
                }
                clip.text(
                    Pos2::new(scrim.left() + 5.0, scrim.bottom() - 4.0),
                    Align2::LEFT_BOTTOM,
                    format!("{} views", story.views_count),
                    FontId::new(9.5, family_regular()),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 210),
                );

                if resp.clicked() {
                    action = Some(ProfileStoriesAction::OpenStory {
                        peer_id,
                        story_id: story.id,
                    });
                }
            }
        }

        action
    }
}

// =============================================================================
// 2. Saved Music on Profile (`info/saved/info_saved_music*`)
// =============================================================================

/// User-triggered actions emitted by [`SavedMusicSection::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedMusicAction {
    /// Start or pause playback of the selected track.
    TogglePlay(i64),
    /// Save (`unsave = false`) or remove (`unsave = true`) a track via `account.saveMusic`.
    ToggleSaveProfile {
        /// Track payload.
        track: SavedMusicTrack,
        /// `true` to remove from profile, `false` to save.
        unsave: bool,
    },
}

/// Renders the Saved Music profile tab (`info/saved/info_saved_music_widget.cpp`).
pub struct SavedMusicSection;

impl SavedMusicSection {
    /// Renders the search bar and list of saved profile audio tracks.
    pub fn show(
        ui: &mut Ui,
        tracks: &[SavedMusicTrack],
        search_query: &mut String,
        playing_doc_id: Option<i64>,
        can_manage: bool,
        colors: &dyn Colors,
    ) -> Option<SavedMusicAction> {
        let mut action = None;
        let width = ui.available_width().max(220.0);

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.allocate_ui(Vec2::new((width - 24.0).max(160.0), 34.0), |ui| {
                InputField::single_line(
                    "saved_music_search",
                    search_query,
                    "Search saved music",
                    InputFieldStyle::default_input(colors),
                )
                .show(ui);
            });
        });
        ui.add_space(8.0);

        let q = search_query.trim().to_lowercase();
        let filtered: Vec<&SavedMusicTrack> = tracks
            .iter()
            .filter(|t| {
                q.is_empty()
                    || t.title.to_lowercase().contains(&q)
                    || t.performer.to_lowercase().contains(&q)
            })
            .collect();

        if filtered.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(if tracks.is_empty() {
                        "No saved music on this profile yet."
                    } else {
                        "No matching tracks found."
                    })
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
                );
            });
            return None;
        }

        for track in filtered {
            let is_playing = playing_doc_id == Some(track.document_id);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::click());
            resp.widget_info(|| {
                WidgetInfo::labeled(
                    Role::Button,
                    true,
                    format!("{} — {}", track.title, track.performer),
                )
            });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
            }

            // Circular play/pause button
            let play_center = Pos2::new(rect.left() + 30.0, rect.center().y);
            ui.painter()
                .circle_filled(play_center, 18.0, colors.color("windowBgActive"));
            if is_playing {
                tg_app_core::ui_icons::paint_pause(ui.painter(), play_center, 13.0, Color32::WHITE);
            } else {
                tg_app_core::ui_icons::paint_triangle(
                    ui.painter(),
                    play_center + Vec2::new(1.5, 0.0),
                    13.0,
                    tg_app_core::ui_icons::ArrowDir::Right,
                    Color32::WHITE,
                );
            }

            // Title & performer/duration/size subtitle
            let text_x = rect.left() + 58.0;
            let btn_lbl = if track.saved_on_profile {
                tg_lang::tr::lng_box_remove()
            } else {
                tg_lang::tr::lng_settings_save()
            };
            let btn_font = FontId::new(11.0, family_semibold());
            let btn_w = button_width(ui.painter(), &btn_lbl, &btn_font, 68.0, width / 3.0);
            let right_reserve = if can_manage { btn_w + 18.0 } else { 14.0 };
            let clip = Rect::from_min_max(
                Pos2::new(text_x, rect.top()),
                Pos2::new(
                    (rect.right() - right_reserve).max(text_x + 40.0),
                    rect.bottom(),
                ),
            );
            let p = ui.painter().with_clip_rect(clip);
            p.text(
                Pos2::new(text_x, rect.top() + 9.0),
                Align2::LEFT_TOP,
                &track.title,
                font_id_from_style(st::semibold_font),
                if is_playing {
                    colors.color("windowActiveTextFg")
                } else {
                    colors.color("windowFg")
                },
            );
            let sub = format!(
                "{} · {} · {}",
                track.performer,
                format_duration(track.duration_secs),
                format_file_size(track.size_bytes)
            );
            p.text(
                Pos2::new(text_x, rect.top() + 29.0),
                Align2::LEFT_TOP,
                sub,
                FontId::new(11.5, family_regular()),
                colors.color("windowSubTextFg"),
            );

            // Optional Save / Remove pill on the right
            let mut action_btn_clicked = false;
            if can_manage {
                let corner = Pos2::new(rect.right() - 10.0 - btn_w, rect.center().y - 13.0);
                let btn_rect = Rect::from_min_size(corner, Vec2::new(btn_w, 26.0));
                let btn_resp = ui.interact(
                    btn_rect,
                    ui.make_persistent_id(("saved_music_toggle", track.document_id)),
                    Sense::click(),
                );
                btn_resp.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, format!("{btn_lbl} {}", track.title))
                });
                if btn_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                ui.painter().rect_filled(
                    btn_rect,
                    CornerRadius::same(13),
                    colors.color("windowBgOver"),
                );
                let ink = if track.saved_on_profile {
                    colors.color("attentionButtonFg")
                } else {
                    colors.color("windowActiveTextFg")
                };
                paint_button_label(ui.painter(), btn_rect, &btn_lbl, btn_font, ink);
                if btn_resp.clicked() {
                    action_btn_clicked = true;
                    action = Some(SavedMusicAction::ToggleSaveProfile {
                        track: track.clone(),
                        unsave: track.saved_on_profile,
                    });
                }
            }

            if resp.clicked() && !action_btn_clicked {
                action = Some(SavedMusicAction::TogglePlay(track.document_id));
            }
        }

        action
    }
}

fn tab_pill(ui: &mut Ui, label: &str, active: bool, colors: &dyn Colors) -> bool {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::new(12.0, family_semibold()),
        if active {
            Color32::WHITE
        } else {
            colors.color("windowFg")
        },
    );
    let size = Vec2::new(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let bg = if active {
        colors.color("windowBgActive")
    } else if resp.hovered() {
        colors.color("windowBgOver")
    } else {
        Color32::from_rgba_unmultiplied(128, 128, 128, 28)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(14), bg);
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        Color32::WHITE,
    );
    resp.clicked()
}
