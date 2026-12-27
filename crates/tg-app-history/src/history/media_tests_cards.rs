//! A click on a location or contact card leads somewhere.

use egui_kittest::Harness;

use super::*;
use crate::history::sections_model::{ContactAttachment, LocationAttachment};

fn click(
    paint: impl Fn(&mut Ui, Rect, &HistoryColors) -> Option<MediaInteraction> + 'static,
) -> Option<MediaInteraction> {
    let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(260.0, 160.0));
    let colors = HistoryColors::from_palette(&tg_app_core::stand_in::theme::Palette::day());
    let mut harness = Harness::builder()
        .with_size(Vec2::new(320.0, 220.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, clicked: &mut Option<MediaInteraction>| {
                if let Some(interaction) = paint(ui, rect, &colors) {
                    *clicked = Some(interaction);
                }
            },
            None,
        );
    harness.hover_at(rect.center());
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.state().clone()
}

#[test]
fn a_place_opens_the_map() {
    let place = LocationAttachment {
        lat: 50.5,
        lon: 30.25,
        venue_title: None,
        venue_address: None,
        live_period_secs: None,
    };
    let url = "https://maps.google.com/maps?q=50.5,30.25&ll=50.5,30.25&z=16";
    assert_eq!(
        click(move |ui, rect, colors| paint_location(ui, MsgId(1), &place, rect, colors)),
        Some(MediaInteraction::OpenLink(url.to_owned()))
    );
}

#[test]
fn a_contact_opens_the_person() {
    let person = tg_app_core::stand_in::types::PeerId::from_user(77);
    let contact = ContactAttachment {
        user_id: Some(person),
        first_name: "Ann".to_owned(),
        last_name: String::new(),
        phone_number: "000".to_owned(),
    };
    assert_eq!(
        click(move |ui, rect, colors| paint_contact(ui, MsgId(1), &contact, rect, colors)),
        Some(MediaInteraction::OpenPeer(person))
    );
}
