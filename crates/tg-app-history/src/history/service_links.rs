//! The names in service messages are links to the profiles, and the quoted message is one to itself
//! (`HistoryItem::fromLinkText`, `PreparedServiceText::links`, `HistoryView::Service::textState`).

use egui::{CursorIcon, Id, Pos2, Rect, Sense, Stroke, Ui, WidgetInfo};
use tg_history::ServiceLayout;

use super::bubble::{service_galley, service_text};
use super::theme::HistoryColors;
use crate::history::backend::{HistoryMessage, ServiceAction, ServiceLink, ServiceLinkTarget};

/// The chars of `part` in `text`.
fn chars_of(text: &str, part: &str) -> Option<std::ops::Range<usize>> {
    let at = text.find(part).filter(|_| !part.is_empty())?;
    let start = text[..at].chars().count();
    Some(start..start + part.chars().count())
}

/// The links in the shown `text` of `msg`.
fn links(msg: &HistoryMessage, text: &str) -> Vec<ServiceLink> {
    if !msg.extra.service_links.is_empty() {
        return msg.extra.service_links.clone();
    }
    let link = |part: &str, target| {
        let chars = chars_of(text, part)?;
        Some(ServiceLink { chars, target })
    };
    let author = link(&msg.sender_name, ServiceLinkTarget::Peer(msg.from_id));
    let pinned = match &msg.service {
        Some(ServiceAction::PinnedMessage { msg_id, preview }) => {
            link(preview, ServiceLinkTarget::Message(*msg_id))
        }
        _ => None,
    };
    author.into_iter().chain(pinned).collect()
}

/// Underlines the link under the pointer; where a click leads.
pub(super) fn follow(
    ui: &mut Ui,
    msg: &HistoryMessage,
    layout: &ServiceLayout,
    origin: Pos2,
    colors: &HistoryColors,
) -> Option<ServiceLinkTarget> {
    let text = service_text(msg, msg.service.as_ref()?);
    let links = links(msg, &text);
    if links.is_empty() || layout.text_bubble_rect.is_empty() {
        return None;
    }
    let names: Vec<String> = links
        .iter()
        .map(|link| {
            let chars = text.chars().skip(link.chars.start);
            chars.take(link.chars.len()).collect()
        })
        .collect();
    let (galley, at) = service_galley(ui.painter(), text, layout, origin, colors);
    let mut opened = None;
    for (number, (link, name)) in links.into_iter().zip(names).enumerate() {
        let (from, to) = (link.chars.start, link.chars.end);
        let rects = tg_ui::bidi::char_range_rects(&galley, at, from, to);
        let id = Id::unique(("tg_service_link", msg.peer_id.0, msg.id.0, number));
        let mut whole: Option<egui::Response> = None;
        for (line, rect) in rects.iter().enumerate() {
            let part = ui.interact(*rect, id.with(line), Sense::click());
            whole = Some(match whole {
                Some(before) => before | part,
                None => part,
            });
        }
        let Some(response) = whole else {
            continue;
        };
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Link, true, &name));
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            for rect in &rects {
                underline(ui, *rect, colors);
            }
        }
        if response.clicked() {
            opened = Some(link.target);
        }
    }
    opened
}

fn underline(ui: &Ui, rect: Rect, colors: &HistoryColors) {
    let y = (rect.bottom() - 3.0).round() + 0.5;
    let line = Stroke::new(1.0, colors.service_fg);
    ui.painter().hline(rect.x_range(), y, line);
}

#[cfg(test)]
mod tests {
    use egui::Vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use tg_app_core::stand_in::types::{MsgId, PeerId};
    use tg_history::ServiceInput;

    use super::*;

    fn clicked(msg: HistoryMessage, name: &str) -> Option<ServiceLinkTarget> {
        let mut harness = Harness::builder()
            .with_size(Vec2::new(600.0, 120.0))
            .with_accessibility_check(false)
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                move |ui, opened: &mut Option<ServiceLinkTarget>| {
                    let input = ServiceInput {
                        text_max_width: 420,
                        text_min_height: 18,
                        text_wrapped_height: 18,
                        ..ServiceInput::default()
                    };
                    let fonts = &tg_history::FontMetrics::default();
                    let layout = tg_history::layout_service_message(&input, 600, fonts);
                    let palette = tg_app_core::stand_in::theme::Palette::day();
                    let colors = HistoryColors::from_palette(&palette);
                    let at = ui.min_rect().min;
                    *opened = opened.or(follow(ui, &msg, &layout, at, &colors));
                },
                None,
            );
        harness.run_steps(2);
        harness.get_by_label(name).click();
        harness.run_steps(3);
        *harness.state()
    }

    #[test]
    fn names_and_the_quoted_message_can_be_clicked() {
        let msg = HistoryMessage {
            from_id: PeerId::from_user(7),
            sender_name: "Anna".to_owned(),
            service: Some(ServiceAction::PinnedMessage {
                msg_id: MsgId(5),
                preview: "Lunch at one".to_owned(),
            }),
            ..HistoryMessage::default()
        };
        let person = ServiceLinkTarget::Peer(PeerId::from_user(7));
        assert_eq!(clicked(msg.clone(), "Anna"), Some(person));
        let quoted = clicked(msg, "Lunch at one");
        assert_eq!(quoted, Some(ServiceLinkTarget::Message(MsgId(5))));
        // Links that came with the text.
        let bob = ServiceLinkTarget::Peer(PeerId::from_user(8));
        let msg = HistoryMessage {
            from_id: PeerId::from_user(7),
            sender_name: "Anna".to_owned(),
            service: Some(ServiceAction::Custom("Anna added Bob".to_owned())),
            extra: crate::history::backend::MessageExtra {
                service_links: vec![ServiceLink {
                    chars: 11..14,
                    target: bob,
                }],
                ..Default::default()
            },
            ..HistoryMessage::default()
        };
        assert_eq!(clicked(msg, "Bob"), Some(bob));
    }
}
