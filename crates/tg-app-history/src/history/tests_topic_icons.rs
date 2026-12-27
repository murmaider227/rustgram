//! Every topic has a picture: its emoji, or a coloured bubble with a letter
//! (`ForumTopic::validateDefaultIcon`).

use egui::{Color32, Pos2, Rect, Vec2};
use tg_app_core::history::sections_model::ForumTopic;

use super::HistoryColors;
use super::sections_ui::paint_forum_topic_icon;
use super::tests_places::chat;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::MsgId;

pub(super) fn topic(id: i32, title: &str, icon: Option<&str>) -> ForumTopic {
    ForumTopic {
        root_id: MsgId(id),
        peer_id: chat(),
        title: title.to_owned(),
        icon_color: 0x6F_B9F0,
        custom_emoji: icon.map(str::to_owned),
        is_general: false,
        is_pinned: false,
        is_closed: false,
        muted: false,
        unread_count: 0,
        unread_mentions: 0,
        last_sender: "Robin Vale".to_owned(),
        last_preview: "See you there".to_owned(),
        last_date_unix: 1_795_300_000 + id,
        draft_preview: None,
    }
}

/// How many pixels of the bubble's colour the icon of `topic` paints.
fn coloured(topic: ForumTopic) -> usize {
    let mut cache = tg_emoji::egui_ext::EmojiTextureCache::new();
    let mut found = 0;
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let colors = HistoryColors::from_palette(&Palette::for_mode(ThemeMode::Day));
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(38.0));
        let ctx = ui.ctx().clone();
        paint_forum_topic_icon(ui.painter(), &ctx, &mut cache, &topic, rect, &colors);
    });
    output.textures_delta.clear();
    let bubble = Color32::from_rgb(0x6F, 0xB9, 0xF0);
    for shape in output.shapes {
        if let egui::Shape::Rect(rect) = shape.shape
            && rect.fill == bubble
        {
            found += 1;
        }
    }
    found
}

#[test]
fn a_topic_without_a_picture_of_its_own_has_a_coloured_bubble() {
    assert_eq!(coloured(topic(5, "Routes", None)), 1);
    // The number of a custom emoji that has not been loaded: no white digits on white.
    assert_eq!(coloured(topic(5, "Routes", Some("5312345678901234567"))), 1);
    assert_eq!(coloured(topic(5, "Routes", Some("🏔"))), 0);
}
