//! Fact checks: batched `messages.getFactCheck` queue, `messages.editFactCheck` /
//! `messages.deleteFactCheck`, bubble footer with expandable note, and `EditFactCheckBox`.
//!
//! Port origin:
//! - `Telegram/SourceFiles/data/components/factchecks.cpp`
//! - `Telegram/SourceFiles/ui/boxes/edit_factcheck_box.cpp`

use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Pos2, Rect, Sense, Ui, Vec2};
use tg_lang::tr;
use tg_text::TextWithEntities;
use tg_ui::widgets::rich_input::{
    EditLinkDialogAction, EditLinkDialogState, FormatAction, RichEditState, RichInputPalette,
    detect_format_shortcut, show_rich_text_edit,
};

use crate::history::theme::HistoryColors;
use tg_app_core::stand_in::types::MsgId;

pub use tg_app_core::core_types::dto::factcheck::*;

/// User interaction emitted by [`paint_factcheck_footer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactCheckFooterAction {
    /// Toggle expanded/collapsed state of the fact-check note.
    ToggleExpand(MsgId),
    /// Open `EditFactCheckBox` to edit or remove this fact-check note.
    Edit(MsgId),
}

/// Measures the height needed for the bubble's fact-check footer card.
#[must_use]
pub fn measure_factcheck_footer_height(
    factcheck: &FactCheckData,
    expanded: bool,
    avail_width: f32,
) -> f32 {
    if factcheck.is_empty() {
        return 0.0;
    }
    let body = factcheck
        .text
        .as_ref()
        .map(|t| t.text.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Loading fact-check note...");
    let shown_chars = if expanded {
        body.chars().count()
    } else {
        body.chars().count().min(FACTCHECK_COLLAPSED_PREVIEW_CHARS)
    };
    let chars_per_line = ((avail_width - 26.0) / 6.8).max(16.0) as usize;
    let lines = shown_chars.div_ceil(chars_per_line).clamp(1, 16) as f32;
    let toggle_h = if factcheck.is_expandable() { 18.0 } else { 0.0 };
    28.0 + lines * 16.0 + toggle_h + 10.0
}

/// Space the history list reserves in a message's text block for its fact-check card: the card
/// at the reference width, plus the gap above it.
#[must_use]
pub fn factcheck_reserved_height(factcheck: &FactCheckData, expanded: bool) -> i32 {
    measure_factcheck_footer_height(factcheck, expanded, FACTCHECK_REFERENCE_WIDTH).ceil() as i32
        + FACTCHECK_GAP
}

/// Width the reserved height is measured at.
const FACTCHECK_REFERENCE_WIDTH: f32 = 320.0;

/// Gap between the text above and the card.
const FACTCHECK_GAP: i32 = 8;

/// Where the fact-check card goes (`HistoryView::Factcheck`, a web-page-like block with its own
/// height): at the bottom of the text block, above the line that holds the time, so the
/// reactions and the bottom info come below it. `text_rect` is the message's text block in
/// screen coordinates, `reserved` what [`factcheck_reserved_height`] gave, `date_line` the
/// height of the time line reserved under the block.
#[must_use]
pub fn factcheck_rect(text_rect: Rect, reserved: i32, date_line: f32) -> Rect {
    let card_h = (reserved - FACTCHECK_GAP).max(0) as f32;
    let bottom = (text_rect.bottom() - date_line).max(text_rect.top() + card_h);
    Rect::from_min_max(
        Pos2::new(text_rect.left(), bottom - card_h),
        Pos2::new(text_rect.right(), bottom),
    )
}

/// Paints the fact-check footer card inside a message bubble with an expandable note.
#[allow(clippy::too_many_arguments)]
pub fn paint_factcheck_footer(
    ui: &mut Ui,
    msg_id: MsgId,
    factcheck: &FactCheckData,
    expanded: bool,
    can_edit: bool,
    rect: Rect,
    outgoing: bool,
    colors: &HistoryColors,
) -> Option<FactCheckFooterAction> {
    if factcheck.is_empty() {
        return None;
    }
    let mut action = None;
    let accent = if outgoing {
        colors.msg_out_reply_bar
    } else {
        Color32::from_rgb(0xE5, 0x8A, 0x2B)
    };
    let bg = if outgoing {
        colors.msg_out_reply_bg
    } else {
        colors.msg_in_reply_bg
    };

    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    let stripe = Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height()));
    ui.painter()
        .rect_filled(stripe, CornerRadius::same(2), accent);

    let left = rect.left() + 10.0;
    let inner_w = (rect.width() - 18.0).max(60.0);
    let mut y = rect.top() + 5.0;

    // Header: "Fact-Check (XX)" + optional "Edit" button
    ui.painter().text(
        Pos2::new(left, y),
        Align2::LEFT_TOP,
        factcheck.header_label(),
        FontId::proportional(11.5),
        accent,
    );
    if can_edit {
        let edit_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 40.0, y - 1.0),
            Vec2::new(34.0, 16.0),
        );
        let edit_resp = ui.interact(
            edit_rect,
            Id::unique(("tg_factcheck_edit", msg_id.0)),
            Sense::click(),
        );
        edit_resp
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Edit Fact-Check"));
        if edit_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter().text(
            edit_rect.center(),
            Align2::CENTER_CENTER,
            tg_lang::tr::lng_proxy_menu_edit(),
            FontId::proportional(11.0),
            accent,
        );
        if edit_resp.clicked() {
            action = Some(FactCheckFooterAction::Edit(msg_id));
        }
    }
    y += 17.0;

    // Body note (collapsed snippet or full expanded note)
    let raw_body = factcheck
        .text
        .as_ref()
        .map(|t| t.text.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Loading fact-check note...");
    let display_body = if !expanded && factcheck.is_expandable() {
        let mut s: String = raw_body
            .chars()
            .take(FACTCHECK_COLLAPSED_PREVIEW_CHARS)
            .collect();
        s.push('…');
        s
    } else {
        raw_body.to_owned()
    };
    let galley = ui.painter().layout(
        display_body,
        FontId::proportional(12.0),
        colors.text_fg,
        inner_w,
    );
    let text_h = galley.size().y;
    ui.painter()
        .galley(Pos2::new(left, y), galley, colors.text_fg);
    y += text_h + 3.0;

    // Expandable toggle button ("Show more" / "Show less")
    if factcheck.is_expandable() {
        let toggle_label = if expanded {
            &tg_lang::tr::lng_channels_your_less()
        } else {
            &tg_lang::tr::lng_stories_show_more()
        };
        let toggle_rect = Rect::from_min_size(Pos2::new(left, y), Vec2::new(72.0, 16.0));
        let toggle_resp = ui.interact(
            toggle_rect,
            Id::unique(("tg_factcheck_expand", msg_id.0)),
            Sense::click(),
        );
        toggle_resp
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, toggle_label));
        if toggle_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter().text(
            Pos2::new(left, y),
            Align2::LEFT_TOP,
            toggle_label,
            FontId::proportional(11.0),
            accent,
        );
        if toggle_resp.clicked() {
            action = Some(FactCheckFooterAction::ToggleExpand(msg_id));
        }
    }

    action
}

// ---------------------------------------------------------------------------
// EditFactCheckBox (`ui/boxes/edit_factcheck_box.cpp`)
// ---------------------------------------------------------------------------

/// Edit state machine matching `EditFactcheckBox` (`edit_factcheck_box.cpp:35-49`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditFactCheckPhase {
    /// No modifications yet.
    Initial,
    /// Non-empty edited text ready to save via `messages.editFactCheck`.
    Changed,
    /// Previously non-empty text cleared — ready to remove via `messages.deleteFactCheck`.
    Removed,
}

/// Outcome emitted by [`EditFactCheckBoxState::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditFactCheckBoxAction {
    /// Save updated fact-check text (`messages.editFactCheck`).
    Save {
        /// Target message id.
        msg_id: MsgId,
        /// Updated fact-check note.
        text: TextWithEntities,
    },
    /// Remove existing fact-check (`messages.deleteFactCheck`).
    Remove {
        /// Target message id.
        msg_id: MsgId,
    },
    /// User cancelled.
    Cancelled,
}

/// Stateful modal for editing or removing a post's fact-check note (`EditFactcheckBox`).
pub struct EditFactCheckBoxState {
    /// The channel of the post.
    pub peer_id: tg_app_core::stand_in::types::PeerId,
    /// Target message id.
    pub msg_id: MsgId,
    /// The server is asked: the button turns.
    pub asks: Option<u64>,
    /// The note before editing.
    pub original: TextWithEntities,
    /// The field, with links and formatting.
    pub draft: RichEditState,
    /// The box for the address of a link (Ctrl+K).
    link: Option<EditLinkDialogState>,
    /// Maximum allowed length (`factcheck_length_limit`, default 1024).
    pub limit: usize,
    /// Optional inline validation error.
    pub error: Option<String>,
}

impl EditFactCheckBoxState {
    /// Opens an `EditFactCheckBox` for `msg_id` of `peer_id` with existing optional text and length limit.
    #[must_use]
    pub fn new(
        peer_id: tg_app_core::stand_in::types::PeerId,
        msg_id: MsgId,
        current: Option<&FactCheckData>,
        limit: usize,
    ) -> Self {
        let original = current.and_then(|fc| fc.text.clone()).unwrap_or_default();
        Self {
            peer_id,
            msg_id,
            asks: None,
            draft: RichEditState::from_text_with_entities(original.clone()),
            original,
            link: None,
            limit: limit.max(1),
            error: None,
        }
    }

    /// Computes the current [`EditFactCheckPhase`] (`Initial` / `Changed` / `Removed`).
    #[must_use]
    pub fn phase(&self) -> EditFactCheckPhase {
        let now = self.draft.text.trim();
        let orig = self.original.text.trim();
        // A word made bold is a change too.
        if now == orig && (now.is_empty() || self.draft.entities == self.original.entities) {
            EditFactCheckPhase::Initial
        } else if now.is_empty() {
            if orig.is_empty() {
                EditFactCheckPhase::Initial
            } else {
                EditFactCheckPhase::Removed
            }
        } else {
            EditFactCheckPhase::Changed
        }
    }

    /// Renders `EditFactCheckBox`.
    pub fn show(&mut self, ui: &mut Ui, colors: &HistoryColors) -> Option<EditFactCheckBoxAction> {
        let over = tg_ui::over::Over::page(ui.ctx(), "tg_edit_factcheck_box");
        let mut action = None;
        egui::Window::new(tr::lng_factcheck_title())
            .id(Id::unique("tg_edit_factcheck_box"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(380.0, 210.0))
            .show(ui.ctx(), |ui| {
                self.show_field(ui, colors);
                let len = self.draft.text.trim().encode_utf16().count();
                let rem = self.limit as isize - len as isize;
                let count_col = if rem < 0 {
                    colors.attention_fg
                } else {
                    colors.sub_text_fg
                };
                ui.label(
                    egui::RichText::new(format!("{len} / {} characters", self.limit))
                        .size(11.5)
                        .color(count_col),
                );

                if let Some(ref err) = self.error {
                    ui.label(egui::RichText::new(err).color(colors.attention_fg));
                }

                ui.add_space(8.0);
                let phase = self.phase();
                ui.horizontal(|ui| {
                    if ui.button(tr::lng_cancel()).clicked() {
                        action = Some(EditFactCheckBoxAction::Cancelled);
                    }
                    if self.asks.is_some() {
                        super::compose_boxes::show_asking(ui, colors);
                        return;
                    }
                    match phase {
                        EditFactCheckPhase::Removed => {
                            if ui
                                .button(
                                    egui::RichText::new(tr::lng_box_remove())
                                        .color(colors.attention_fg),
                                )
                                .clicked()
                            {
                                action = Some(EditFactCheckBoxAction::Remove {
                                    msg_id: self.msg_id,
                                });
                            }
                        }
                        EditFactCheckPhase::Initial => {
                            if ui.button(tr::lng_settings_save()).clicked() {
                                if self.original.text.trim().is_empty() {
                                    self.error = Some("Please enter a fact-check note.".to_owned());
                                } else {
                                    action = Some(EditFactCheckBoxAction::Cancelled);
                                }
                            }
                        }
                        EditFactCheckPhase::Changed => {
                            if ui.button(tr::lng_settings_save()).clicked() {
                                // `getTextWithAppliedMarkdown`: with links and formatting.
                                let text = self.draft.to_send_text_with_entities();
                                if text.text.encode_utf16().count() > self.limit {
                                    self.error = Some(format!(
                                        "Note exceeds {} character limit.",
                                        self.limit
                                    ));
                                } else {
                                    self.error = None;
                                    action = Some(EditFactCheckBoxAction::Save {
                                        msg_id: self.msg_id,
                                        text,
                                    });
                                }
                            }
                        }
                    }
                });
            });

        // The box of a link is over this one and takes Escape before it.
        self.show_link(ui, colors);
        if over.back() {
            action = Some(EditFactCheckBoxAction::Cancelled);
        }
        action
    }

    fn show_field(&mut self, ui: &mut Ui, colors: &HistoryColors) {
        let id = Id::unique("tg_factcheck_input");
        // `FactcheckFieldIniter`: bold, italic and links.
        if self.link.is_none()
            && ui.memory(|memory| memory.has_focus(id))
            && let Some(format) = detect_format_shortcut(ui.ctx())
        {
            match format {
                FormatAction::CreateLink => {
                    let range = self.draft.normalized_selection();
                    let chars = self.draft.text.chars().skip(range.0);
                    let chosen = chars.take(range.1 - range.0).collect();
                    let address = self.draft.existing_link_for_range(range);
                    self.link = Some(EditLinkDialogState::open(chosen, address, range));
                }
                FormatAction::Bold | FormatAction::Italic | FormatAction::ClearFormatting => {
                    self.draft.toggle_format(format, None);
                }
                _ => {}
            }
        }
        let palette =
            RichInputPalette::from_colors(colors.text_fg, colors.link_in_fg, colors.is_night);
        let frame = egui::Frame::NONE
            .stroke(egui::Stroke::new(1.0, colors.divider))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::same(6));
        let field = frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("tg_factcheck_scroll")
                .max_height(72.0)
                .min_scrolled_height(72.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let hint = tr::lng_factcheck_placeholder();
                    let draft = &mut self.draft;
                    show_rich_text_edit(ui, id, draft, &hint, 13.0, 350.0, &palette, false)
                })
                .inner
        });
        tg_ui::widgets::input_field::focus_on_open(ui, &field.inner.response);
        // `Ui::InputField::Mode::NoNewlines`. As many letters as before: the formats stay in place.
        if self.draft.text.contains(['\n', '\r']) {
            self.draft.text = self.draft.text.replace(['\r', '\n'], " ");
        }
    }

    fn show_link(&mut self, ui: &mut Ui, colors: &HistoryColors) {
        let Some(link) = &mut self.link else {
            return;
        };
        let done = link.show(
            ui,
            colors.bar_bg,
            colors.divider,
            colors.text_fg,
            colors.sub_text_fg,
            colors.accent,
        );
        match done {
            None => return,
            Some(EditLinkDialogAction::Confirm { range, text, url }) => {
                if !is_good_factcheck_url(&url) {
                    link.error = Some(tr::lng_factcheck_links().replace("**", ""));
                    return;
                }
                self.draft.set_link(Some(range), &text, &url);
            }
            Some(EditLinkDialogAction::Cancel) => {}
        }
        self.link = None;
    }
}

/// `IsGoodFactcheckUrl`: a note links only to Telegram.
fn is_good_factcheck_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .unwrap_or(url)
        .starts_with("t.me/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_app_core::stand_in::types::{FullMsgId, PeerId};

    #[test]
    fn factcheck_batcher_coalesces_same_peer_and_flushes_on_peer_switch() {
        let mut batcher = FactCheckBatcher::new();
        let ch1 = PeerId::from_channel(3001);
        let ch2 = PeerId::from_channel(3002);

        assert!(!batcher.enqueue(
            FullMsgId {
                peer: ch1,
                msg: MsgId(10)
            },
            100
        ));
        assert!(!batcher.enqueue(
            FullMsgId {
                peer: ch1,
                msg: MsgId(11)
            },
            200
        ));
        // Duplicate enqueue ignored
        assert!(!batcher.enqueue(
            FullMsgId {
                peer: ch1,
                msg: MsgId(10)
            },
            300
        ));
        // Not ready before 1000ms
        assert!(batcher.take_ready_batch(900, false).is_none());

        // Switching peer signals immediate flush for ch1
        assert!(batcher.enqueue(
            FullMsgId {
                peer: ch2,
                msg: MsgId(5)
            },
            400
        ));
        let batch1 = batcher.take_ready_batch(400, false);
        assert_eq!(batch1, Some((ch1, vec![MsgId(10), MsgId(11)])));

        let resolved = batcher.finish_batch(Ok(vec![FactCheckData {
            need_check: false,
            country: Some("US".to_owned()),
            text: Some(TextWithEntities::simple("Verified claim")),
            hash: 42,
        }]));
        assert_eq!(resolved.len(), 2);
        assert_eq!(
            resolved[&FullMsgId {
                peer: ch1,
                msg: MsgId(10)
            }]
                .hash,
            42
        );
        // Short server response clears missing item
        assert!(
            resolved[&FullMsgId {
                peer: ch1,
                msg: MsgId(11)
            }]
                .is_empty()
        );

        let batch2 = batcher.take_ready_batch(2_000, false);
        assert_eq!(batch2, Some((ch2, vec![MsgId(5)])));
    }

    #[test]
    fn edit_factcheck_box_transitions_between_initial_changed_and_removed() {
        let existing = FactCheckData {
            need_check: false,
            country: Some("DE".to_owned()),
            text: Some(TextWithEntities::simple("Original fact check")),
            hash: 7,
        };
        let mut box_state = EditFactCheckBoxState::new(
            PeerId::from_channel(3001),
            MsgId(1),
            Some(&existing),
            FACTCHECK_DEFAULT_LENGTH_LIMIT,
        );
        assert_eq!(box_state.phase(), EditFactCheckPhase::Initial);

        box_state.draft.text = "Updated fact check".to_owned();
        assert_eq!(box_state.phase(), EditFactCheckPhase::Changed);

        box_state.draft.text = "   ".to_owned();
        assert_eq!(box_state.phase(), EditFactCheckPhase::Removed);
    }

    fn linked_note() -> FactCheckData {
        use tg_text::{EntityInText, EntityType};
        let mut text = TextWithEntities::simple("The bridge opened in 1902, see the archive.");
        text.entities = vec![
            EntityInText::new(EntityType::Bold, 21, 4),
            EntityInText::with_data(EntityType::CustomUrl, 35, 7, "https://t.me/archive/7"),
        ];
        FactCheckData {
            need_check: false,
            country: Some("DE".to_owned()),
            text: Some(text),
            hash: 7,
        }
    }

    struct Edit {
        shown: EditFactCheckBoxState,
        saved: Option<TextWithEntities>,
    }

    fn open() -> egui_kittest::Harness<'static, Edit> {
        let note = linked_note();
        let peer = PeerId::from_channel(3001);
        let shown = EditFactCheckBoxState::new(peer, MsgId(1), Some(&note), 1024);
        let palette = tg_app_core::stand_in::theme::Palette::day();
        let colors = HistoryColors::from_palette(&palette);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(Vec2::new(600.0, 400.0))
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                move |ui, edit: &mut Edit| {
                    if let Some(EditFactCheckBoxAction::Save { text, .. }) =
                        edit.shown.show(ui, &colors)
                    {
                        edit.saved = Some(text);
                    }
                },
                Edit { shown, saved: None },
            );
        harness.run_steps(4);
        harness
    }

    /// The parts of a text that have a format, with the format.
    fn formats(text: &TextWithEntities) -> Vec<(String, tg_text::EntityType)> {
        let units: Vec<u16> = text.text.encode_utf16().collect();
        let part = |e: &tg_text::EntityInText| {
            let from = e.offset() as usize;
            String::from_utf16_lossy(&units[from..from + e.length() as usize])
        };
        text.entities
            .iter()
            .map(|e| (part(e), e.entity_type()))
            .collect()
    }

    #[test]
    fn an_edited_note_keeps_its_links_and_formats() {
        use egui_kittest::kittest::Queryable;
        let mut harness = open();
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        field.focus();
        harness.run_steps(2);
        harness.state_mut().shown.draft.pending_cursor_char = Some(0);
        harness.run_steps(2);
        harness.event(egui::Event::Text("Yes. ".to_owned()));
        harness.run_steps(2);
        harness.get_by_label(&tr::lng_settings_save()).click();
        harness.run_steps(2);
        let saved = harness.state().saved.clone().expect("saved");
        assert_eq!(
            saved.text,
            "Yes. The bridge opened in 1902, see the archive."
        );
        assert_eq!(
            formats(&saved),
            [
                ("1902".to_owned(), tg_text::EntityType::Bold),
                ("archive".to_owned(), tg_text::EntityType::CustomUrl),
            ]
        );
        let link = saved
            .entities
            .iter()
            .find(|e| e.data() == "https://t.me/archive/7");
        assert!(link.is_some());
    }

    #[test]
    fn a_new_format_alone_is_a_change() {
        let note = linked_note();
        let peer = PeerId::from_channel(3001);
        let mut shown = EditFactCheckBoxState::new(peer, MsgId(1), Some(&note), 1024);
        assert_eq!(shown.phase(), EditFactCheckPhase::Initial);
        shown
            .draft
            .toggle_format(FormatAction::Italic, Some((4, 10)));
        assert_eq!(shown.phase(), EditFactCheckPhase::Changed);
        assert!(is_good_factcheck_url("https://t.me/archive"));
        assert!(!is_good_factcheck_url("https://t.me.example.org/archive"));
        assert!(!is_good_factcheck_url("https://example.org"));
    }
}
