//! Quick Replies list, Shortcut Messages editor, and `/` compose trigger preview.
//!
//! Port origin:
//! - `Telegram/SourceFiles/settings/business/settings_quick_replies.cpp`
//! - `Telegram/SourceFiles/settings/business/settings_shortcut_messages.cpp`
//! - `Telegram/SourceFiles/data/business/data_shortcut_messages.cpp`

use std::collections::BTreeMap;

use egui::{
    Align2, CornerRadius, CursorIcon, FontId, Frame, Margin, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};

use crate::business::model::{
    BusinessShortcutId, QUICK_REPLIES_LIMIT, QuickReplyAttachment, QuickReplyShortcut,
    SHORTCUT_MESSAGES_LIMIT, SHORTCUT_NAME_LIMIT, match_slash_quick_replies, valid_shortcut_name,
};
use crate::business::ui_helpers::{
    SUCCESS_GREEN, asking_button, asking_pill, business_section_intro, pill_button,
    section_divider, subsection_title, thin_divider, with_alpha,
};
use crate::business::work::{BusinessWork, Note, Task};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::user_error;

/// The shortcut called `name` (`LookupShortcutId`).
#[must_use]
pub fn shortcut_id_by_name(
    shortcuts: &BTreeMap<BusinessShortcutId, QuickReplyShortcut>,
    name: &str,
) -> Option<BusinessShortcutId> {
    shortcuts
        .values()
        .find(|sc| sc.name.eq_ignore_ascii_case(name))
        .map(|sc| sc.id)
}

/// Interactive view-model for Quick Replies & Shortcut Messages.
pub struct QuickRepliesView {
    /// All loaded shortcuts keyed by ID.
    pub shortcuts: BTreeMap<BusinessShortcutId, QuickReplyShortcut>,
    /// Currently open shortcut ID when editing its message list (`None` = list screen).
    pub active_shortcut_id: Option<BusinessShortcutId>,
    /// Create-shortcut form visibility.
    pub creating_shortcut: bool,
    /// Draft name in "Add Shortcut" input.
    pub new_shortcut_name: String,
    /// Inline validation error for create/rename shortcut name.
    pub shortcut_name_error: Option<String>,
    /// Rename form active for `active_shortcut_id`.
    pub renaming_shortcut: bool,
    /// Draft name when renaming the active shortcut.
    pub rename_draft: String,
    /// Compose bar draft inside the Shortcut Messages editor.
    pub editor_message_draft: String,
    /// Selected attachment tag for the next shortcut message.
    pub editor_attachment: QuickReplyAttachment,
    /// Currently edited message `(message_id, draft_text)` inside the active shortcut.
    pub editing_message: Option<(i32, String)>,
    /// Interactive `/` compose sandbox input demonstrating quick reply slash-trigger in chats.
    pub compose_preview_input: String,
    /// Simulated sent chat log from the `/` compose preview.
    pub compose_preview_sent: Vec<String>,
}

impl QuickRepliesView {
    /// Creates a [`QuickRepliesView`] initialized with `shortcuts`.
    #[must_use]
    pub fn new(shortcuts: BTreeMap<BusinessShortcutId, QuickReplyShortcut>) -> Self {
        Self {
            shortcuts,
            active_shortcut_id: None,
            creating_shortcut: false,
            new_shortcut_name: String::new(),
            shortcut_name_error: None,
            renaming_shortcut: false,
            rename_draft: String::new(),
            editor_message_draft: String::new(),
            editor_attachment: QuickReplyAttachment::None,
            editing_message: None,
            compose_preview_input: "/".to_owned(),
            compose_preview_sent: Vec::new(),
        }
    }

    /// Synchronizes shortcuts from a refreshed snapshot.
    pub fn sync_shortcuts(&mut self, shortcuts: BTreeMap<BusinessShortcutId, QuickReplyShortcut>) {
        let old = std::mem::replace(&mut self.shortcuts, shortcuts);
        if let Some(id) = self.active_shortcut_id
            && !self.shortcuts.contains_key(&id)
        {
            // The first message gives a new shortcut its real id (`shortcutIdChanged`).
            self.active_shortcut_id = old
                .get(&id)
                .and_then(|was| shortcut_id_by_name(&self.shortcuts, &was.name));
        }
    }

    /// Opens the Shortcut Messages editor for `shortcut_id`.
    pub fn open_shortcut(&mut self, shortcut_id: BusinessShortcutId) {
        self.active_shortcut_id = Some(shortcut_id);
        self.renaming_shortcut = false;
        self.editing_message = None;
        self.shortcut_name_error = None;
    }

    /// Count of non-empty shortcuts (`ShortcutsCount` in `settings_recipients_helper.cpp`).
    #[must_use]
    pub fn active_shortcuts_count(&self) -> usize {
        self.shortcuts
            .values()
            .filter(|sc| !sc.messages.is_empty())
            .count()
    }

    /// Inserts all messages from `shortcut_id` into the `/` compose preview transcript.
    pub fn trigger_slash_shortcut(&mut self, shortcut_id: BusinessShortcutId) -> Option<String> {
        let sc = self.shortcuts.get(&shortcut_id)?.clone();
        for msg in &sc.messages {
            let line = match msg.attachment.badge() {
                Some(b) if !msg.text.is_empty() => format!("You (/{}) {b} {}", sc.name, msg.text),
                Some(b) => format!("You (/{}) {b}", sc.name),
                None => format!("You (/{}) {}", sc.name, msg.text),
            };
            self.compose_preview_sent.push(line);
        }
        self.compose_preview_input.clear();
        Some(format!(
            "Inserted {} message(s) from /{}",
            sc.messages.len(),
            sc.name
        ))
    }

    /// Renders either the Quick Replies list or the active Shortcut Messages editor.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        asks: &mut BusinessWork,
        palette: &Palette,
    ) -> Option<String> {
        if let Some(shortcut_id) = self.active_shortcut_id {
            self.show_shortcut_editor(ui, shortcut_id, asks, palette);
            None
        } else {
            self.show_shortcuts_list(ui, asks, palette)
        }
    }

    fn show_shortcuts_list(
        &mut self,
        ui: &mut Ui,
        asks: &mut BusinessWork,
        palette: &Palette,
    ) -> Option<String> {
        let mut toast = None;

        business_section_intro(
            ui,
            "/R",
            SUCCESS_GREEN,
            &tg_lang::tr::lng_business_subtitle_quick_replies(),
            "Create message presets and type /shortcut in any chat compose field to send them instantly.",
            palette,
        );

        Frame::NONE
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                let count = self.active_shortcuts_count();
                ui.horizontal(|ui| {
                    subsection_title(
                        ui,
                        &format!("Your Shortcuts ({count}/{QUICK_REPLIES_LIMIT})"),
                        palette,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if count < QUICK_REPLIES_LIMIT
                            && pill_button(
                                ui,
                                if self.creating_shortcut {
                                    "Cancel"
                                } else {
                                    "+ Add Shortcut"
                                },
                                palette.window_bg_active,
                                palette.window_fg_active,
                                None,
                            )
                            .clicked()
                        {
                            self.creating_shortcut = !self.creating_shortcut;
                            self.shortcut_name_error = None;
                        }
                    });
                });

                if self.creating_shortcut {
                    ui.add_space(8.0);
                    Frame::NONE
                        .fill(palette.window_bg_over)
                        .stroke(Stroke::new(1.0, palette.window_bg_active))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("New Quick Reply Shortcut")
                                    .size(12.5)
                                    .strong()
                                    .color(palette.window_bold_fg),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("/")
                                        .size(14.0)
                                        .strong()
                                        .color(palette.window_active_text_fg),
                                );
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut self.new_shortcut_name)
                                        .hint_text("e.g. refund, address, catalog")
                                        .desired_width((ui.available_width() - 96.0).max(120.0)),
                                );
                                tg_ui::widgets::input_field::focus_on_open(ui, &field);
                                let len = self.new_shortcut_name.trim().chars().count();
                                ui.label(
                                    egui::RichText::new(format!("{len}/{SHORTCUT_NAME_LIMIT}"))
                                        .size(10.5)
                                        .color(palette.window_sub_text_fg),
                                );
                            });
                            if let Some(ref err) = self.shortcut_name_error {
                                ui.add_space(3.0);
                                ui.label(
                                    egui::RichText::new(err)
                                        .size(11.0)
                                        .color(palette.attention_fg),
                                );
                            }
                            ui.add_space(6.0);
                            if asking_pill(
                                ui,
                                "Create & Edit Messages",
                                palette.window_bg_active,
                                palette.window_fg_active,
                                None,
                                asks.is_busy(Task::NewShortcut),
                            ) {
                                let candidate = self.new_shortcut_name.trim().to_owned();
                                if valid_shortcut_name(&candidate) {
                                    create_shortcut(asks, candidate);
                                } else {
                                    self.shortcut_name_error = Some(
                                        "Use 1-32 letters, numbers, or underscores (no spaces)."
                                            .to_owned(),
                                    );
                                }
                            }
                        });
                }

                ui.add_space(8.0);

                // Reverse-order shortcut rows matching `shortcuts.list | ranges::views::reverse`
                let ordered: Vec<QuickReplyShortcut> =
                    self.shortcuts.values().rev().cloned().collect();
                let mut open_id = None;
                let mut delete_id = None;

                for sc in &ordered {
                    let width = ui.available_width().max(220.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(8),
                            palette.window_bg_over,
                        );
                    }

                    // Slash badge
                    let badge_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 6.0, rect.center().y - 16.0),
                        Vec2::splat(32.0),
                    );
                    ui.painter().rect_filled(
                        badge_rect,
                        CornerRadius::same(8),
                        with_alpha(SUCCESS_GREEN, 0.16),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        Align2::CENTER_CENTER,
                        "/",
                        FontId::proportional(16.0),
                        SUCCESS_GREEN,
                    );

                    // Shortcut command + message count
                    ui.painter().text(
                        Pos2::new(badge_rect.right() + 10.0, rect.top() + 17.0),
                        Align2::LEFT_CENTER,
                        format!("/{}", sc.name),
                        FontId::proportional(13.5),
                        palette.window_bold_fg,
                    );
                    let preview = truncate_preview(&sc.top_message_preview(), 52);
                    ui.painter().text(
                        Pos2::new(badge_rect.right() + 10.0, rect.top() + 36.0),
                        Align2::LEFT_CENTER,
                        preview,
                        FontId::proportional(11.0),
                        palette.window_sub_text_fg,
                    );

                    let msg_lbl = match sc.count() {
                        1 => "1 message".to_owned(),
                        n => format!("{n} messages"),
                    };
                    ui.painter().text(
                        Pos2::new(rect.right() - 22.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        msg_lbl,
                        FontId::proportional(11.5),
                        palette.window_active_text_fg,
                    );
                    ui.painter().text(
                        Pos2::new(rect.right() - 6.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        ">",
                        FontId::proportional(13.0),
                        palette.window_sub_text_fg,
                    );

                    if resp.clicked() {
                        open_id = Some(sc.id);
                    }
                    if resp.secondary_clicked() {
                        delete_id = Some(sc.id);
                    }
                    thin_divider(ui, palette);
                }

                if let Some(id) = open_id {
                    self.open_shortcut(id);
                }
                if let Some(id) = delete_id {
                    remove_shortcut(asks, id, "Quick reply shortcut removed.".to_owned());
                }
            });

        section_divider(ui, palette);

        // Interactive "/" Compose Trigger Preview (`use via "/" in compose`)
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 6))
            .show(ui, |ui| {
                subsection_title(ui, "Try a quick reply", palette);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Type / and the name of a shortcut, as in the field of a chat.",
                    )
                    .size(11.5)
                    .color(palette.window_sub_text_fg),
                );
                ui.add_space(6.0);

                // Mini chat transcript canvas
                Frame::NONE
                    .fill(palette.chat_canvas_bg)
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let start = self.compose_preview_sent.len().saturating_sub(4);
                        for line in &self.compose_preview_sent[start..] {
                            let is_out = line.starts_with("You");
                            let bubble_bg = if is_out {
                                palette.msg_out_bg
                            } else {
                                palette.msg_in_bg
                            };
                            Frame::NONE
                                .fill(bubble_bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(line)
                                            .size(11.5)
                                            .color(palette.window_fg),
                                    );
                                });
                            ui.add_space(4.0);
                        }
                    });

                ui.add_space(6.0);

                // Slash autocomplete popup when compose input starts with `/`
                let all_shortcuts: Vec<QuickReplyShortcut> =
                    self.shortcuts.values().cloned().collect();
                let mut triggered_id = None;
                if let Some(matches) =
                    match_slash_quick_replies(&all_shortcuts, &self.compose_preview_input)
                {
                    Frame::NONE
                        .fill(palette.window_bg)
                        .stroke(Stroke::new(1.0, palette.window_bg_active))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            if matches.is_empty() {
                                ui.label(
                                    egui::RichText::new("No matching quick replies.")
                                        .size(11.5)
                                        .color(palette.window_sub_text_fg),
                                );
                            } else {
                                for sc in matches.iter().take(4) {
                                    let w = ui.available_width().max(180.0);
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                        ui.painter().rect_filled(
                                            r,
                                            CornerRadius::same(6),
                                            palette.window_bg_over,
                                        );
                                    }
                                    ui.painter().text(
                                        Pos2::new(r.left() + 8.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        format!("/{}", sc.name),
                                        FontId::proportional(12.5),
                                        palette.window_active_text_fg,
                                    );
                                    ui.painter().text(
                                        Pos2::new(r.left() + 92.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        truncate_preview(&sc.top_message_preview(), 40),
                                        FontId::proportional(11.5),
                                        palette.window_sub_text_fg,
                                    );
                                    ui.painter().text(
                                        Pos2::new(r.right() - 8.0, r.center().y),
                                        Align2::RIGHT_CENTER,
                                        format!("{} msg", sc.count()),
                                        FontId::proportional(10.5),
                                        SUCCESS_GREEN,
                                    );
                                    if resp.clicked() {
                                        triggered_id = Some(sc.id);
                                    }
                                }
                            }
                        });
                    ui.add_space(4.0);
                }

                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.compose_preview_input)
                            .hint_text("Type /pricing or /thanks...")
                            .desired_width((ui.available_width() - 78.0).max(140.0)),
                    );
                    let send_clicked = pill_button(
                        ui,
                        &tg_lang::tr::lng_send_button(),
                        palette.window_bg_active,
                        palette.window_fg_active,
                        None,
                    )
                    .clicked();
                    if send_clicked
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        if let Some(matches) =
                            match_slash_quick_replies(&all_shortcuts, &self.compose_preview_input)
                            && let Some(first) = matches.first()
                        {
                            triggered_id = Some(first.id);
                        } else if !self.compose_preview_input.trim().is_empty() {
                            self.compose_preview_sent
                                .push(format!("You: {}", self.compose_preview_input.trim()));
                            self.compose_preview_input.clear();
                        }
                    }
                });

                if let Some(id) = triggered_id {
                    toast = self.trigger_slash_shortcut(id);
                }
            });

        toast
    }

    fn show_shortcut_editor(
        &mut self,
        ui: &mut Ui,
        shortcut_id: BusinessShortcutId,
        asks: &mut BusinessWork,
        palette: &Palette,
    ) {
        let Some(shortcut) = self.shortcuts.get(&shortcut_id).cloned() else {
            self.active_shortcut_id = None;
            return;
        };

        // Top shortcut action bar
        Frame::NONE
            .fill(palette.window_bg_over)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if pill_button(
                        ui,
                        "< All Shortcuts",
                        palette.window_bg,
                        palette.window_active_text_fg,
                        Some(palette.divider),
                    )
                    .clicked()
                    {
                        self.active_shortcut_id = None;
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "/{}  ({}/{SHORTCUT_MESSAGES_LIMIT} messages)",
                            shortcut.name,
                            shortcut.count()
                        ))
                        .size(14.0)
                        .strong()
                        .color(palette.window_bold_fg),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let is_changing = asks.is_busy(Task::Shortcut(shortcut_id));
                        if asking_pill(
                            ui,
                            &tg_lang::tr::lng_box_delete(),
                            with_alpha(palette.attention_fg, 0.14),
                            palette.attention_fg,
                            None,
                            is_changing,
                        ) {
                            let done = format!("Deleted /{}", shortcut.name);
                            remove_shortcut(asks, shortcut_id, done);
                        }
                        if pill_button(
                            ui,
                            &tg_lang::tr::lng_settings_rename_device(),
                            palette.window_bg,
                            palette.window_fg,
                            Some(palette.divider),
                        )
                        .clicked()
                        {
                            self.renaming_shortcut = !self.renaming_shortcut;
                            self.rename_draft = shortcut.name.clone();
                            self.shortcut_name_error = None;
                        }
                    });
                });

                if self.renaming_shortcut {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("/");
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut self.rename_draft)
                                .desired_width((ui.available_width() - 90.0).max(120.0)),
                        );
                        tg_ui::widgets::input_field::focus_on_open(ui, &field);
                        if asking_pill(
                            ui,
                            &tg_lang::tr::lng_settings_save(),
                            palette.window_bg_active,
                            palette.window_fg_active,
                            None,
                            asks.is_busy(Task::Shortcut(shortcut_id)),
                        ) {
                            rename_shortcut(asks, shortcut_id, self.rename_draft.clone());
                        }
                    });
                    if let Some(ref err) = self.shortcut_name_error {
                        ui.label(
                            egui::RichText::new(err)
                                .size(11.0)
                                .color(palette.attention_fg),
                        );
                    }
                }
            });

        // Message bubbles inside shortcut (`settings_shortcut_messages.cpp`)
        Frame::NONE
            .fill(palette.chat_canvas_bg)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if shortcut.messages.is_empty() {
                    Frame::NONE
                        .fill(with_alpha(palette.window_bg, 0.92))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "No messages in /{} yet",
                                        shortcut.name
                                    ))
                                    .size(13.5)
                                    .strong()
                                    .color(palette.window_bold_fg),
                                );
                                ui.label(
                                    egui::RichText::new(
                                        "Compose up to 20 text or media messages below.",
                                    )
                                    .size(11.5)
                                    .color(palette.window_sub_text_fg),
                                );
                            });
                        });
                } else {
                    for msg in &shortcut.messages {
                        Frame::NONE
                            .fill(palette.msg_out_bg)
                            .stroke(Stroke::new(1.0, with_alpha(palette.divider, 0.7)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if let Some(badge) = msg.attachment.badge() {
                                    ui.label(
                                        egui::RichText::new(badge)
                                            .size(11.0)
                                            .strong()
                                            .color(palette.window_active_text_fg),
                                    );
                                }
                                let is_editing = self
                                    .editing_message
                                    .as_ref()
                                    .is_some_and(|(id, _)| *id == msg.id);
                                if is_editing {
                                    if let Some((_, ref mut draft)) = self.editing_message {
                                        ui.add(
                                            egui::TextEdit::multiline(draft)
                                                .desired_rows(2)
                                                .desired_width(ui.available_width()),
                                        );
                                    }
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if asking_pill(
                                            ui,
                                            "Save Edit",
                                            palette.window_bg_active,
                                            palette.window_fg_active,
                                            None,
                                            asks.is_busy(Task::Message(msg.id)),
                                        ) && let Some((id, text)) = self.editing_message.clone()
                                        {
                                            edit_message(asks, shortcut_id, id, text);
                                        }
                                        if pill_button(
                                            ui,
                                            &tg_lang::tr::lng_cancel(),
                                            palette.window_bg,
                                            palette.window_sub_text_fg,
                                            Some(palette.divider),
                                        )
                                        .clicked()
                                        {
                                            self.editing_message = None;
                                        }
                                    });
                                } else {
                                    ui.label(
                                        egui::RichText::new(&msg.text)
                                            .size(12.5)
                                            .color(palette.window_fg),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(&msg.time_label)
                                                .size(10.5)
                                                .color(palette.msg_date_fg),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let label = egui::RichText::new(tg_lang::tr::lng_box_delete())
                                                    .color(palette.attention_fg);
                                                let delete = egui::Button::new(label).small();
                                                let is_free = !asks.is_busy(Task::Message(msg.id));
                                                if ui.add_enabled(is_free, delete).clicked() {
                                                    delete_message(asks, shortcut_id, msg.id);
                                                }
                                                if ui.small_button(tg_lang::tr::lng_proxy_menu_edit()).clicked() {
                                                    self.editing_message =
                                                        Some((msg.id, msg.text.clone()));
                                                }
                                            },
                                        );
                                    });
                                }
                            });
                        ui.add_space(6.0);
                    }
                }
            });

        // Bottom compose bar to add messages to the shortcut
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                subsection_title(ui, "Add Message to Shortcut", palette);
                ui.add_space(4.0);
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.editor_message_draft)
                        .desired_rows(2)
                        .hint_text("Write a quick reply message...")
                        .desired_width(ui.available_width()),
                );
                ui.add_space(8.0);
                if asking_button(
                    ui,
                    "Add Message to Quick Reply",
                    palette.window_bg_active,
                    palette.window_fg_active,
                    36.0,
                    asks.is_busy(Task::AddMessage(shortcut_id)),
                ) {
                    let text = self.editor_message_draft.clone();
                    add_message(asks, shortcut_id, text, self.editor_attachment);
                }
            });
    }
}

/// Makes a shortcut and opens it. Until its first message the server does not know it.
fn create_shortcut(asks: &mut BusinessWork, name: String) {
    asks.ask(
        Task::NewShortcut,
        move |backend| {
            let result = backend.emplace_shortcut(&name);
            (name, result)
        },
        |host, (name, result), _| {
            let view = &mut host.quick_replies_view;
            match result {
                Ok(shortcut) => {
                    let id = shortcut.id;
                    view.shortcuts.insert(id, shortcut);
                    // The form may have been closed, or be about another name by now.
                    if view.creating_shortcut && view.new_shortcut_name.trim() == name {
                        view.new_shortcut_name.clear();
                        view.creating_shortcut = false;
                        view.open_shortcut(id);
                    }
                    Note::done(format!("Created shortcut /{name}"))
                }
                // local error: name and count checks, no request
                Err(e) => {
                    view.shortcut_name_error = Some(e); // local error: see above
                    None
                }
            }
        },
    );
}

fn remove_shortcut(asks: &mut BusinessWork, id: BusinessShortcutId, done: String) {
    asks.ask(
        Task::Shortcut(id),
        move |backend| backend.remove_shortcut(id),
        move |host, result, _| match result {
            Ok(()) => {
                let view = &mut host.quick_replies_view;
                view.shortcuts.remove(&id);
                if view.active_shortcut_id == Some(id) {
                    view.active_shortcut_id = None;
                }
                Note::done(done)
            }
            Err(raw) => {
                let site = "messages.deleteQuickReplyShortcut";
                Note::failure(user_error::business_silent(site, &raw), &raw)
            }
        },
    );
}

/// Gives a shortcut another name. The field stays with what was typed until the server agreed.
fn rename_shortcut(asks: &mut BusinessWork, id: BusinessShortcutId, name: String) {
    asks.ask(
        Task::Shortcut(id),
        move |backend| {
            let result = backend.rename_shortcut(id, &name);
            (name, result)
        },
        move |host, (name, result), _| {
            let view = &mut host.quick_replies_view;
            let is_open = view.renaming_shortcut && view.active_shortcut_id == Some(id);
            match result {
                Ok(updated) => {
                    let done = format!("Renamed shortcut to /{}", updated.name);
                    view.shortcuts.insert(id, updated);
                    if is_open && view.rename_draft == name {
                        view.renaming_shortcut = false;
                        view.shortcut_name_error = None;
                    }
                    Note::done(done)
                }
                Err(raw) => {
                    let note = Note::failure(user_error::rename_quick_reply(&raw), &raw)?;
                    if is_open {
                        view.shortcut_name_error = Some(note.text);
                        return None;
                    }
                    Some(note)
                }
            }
        },
    );
}

/// Changes a message. Its text stays in the field until the server agreed.
fn edit_message(asks: &mut BusinessWork, shortcut: BusinessShortcutId, id: i32, text: String) {
    asks.ask(
        Task::Message(id),
        move |backend| {
            let result = backend.edit_shortcut_message(shortcut, id, &text);
            (text, result)
        },
        move |host, (text, result), _| match result {
            Ok(updated) => {
                let view = &mut host.quick_replies_view;
                if let Some(sc) = view.shortcuts.get_mut(&shortcut)
                    && let Some(slot) = sc.messages.iter_mut().find(|m| m.id == id)
                {
                    *slot = updated;
                }
                if view.editing_message == Some((id, text)) {
                    view.editing_message = None;
                }
                Note::done("Shortcut message updated.")
            }
            Err(raw) => Note::failure(user_error::edit_quick_reply_message(&raw), &raw),
        },
    );
}

fn delete_message(asks: &mut BusinessWork, shortcut: BusinessShortcutId, id: i32) {
    asks.ask(
        Task::Message(id),
        move |backend| backend.delete_shortcut_message(shortcut, id),
        move |host, result, _| match result {
            Ok(()) => {
                if let Some(sc) = host.quick_replies_view.shortcuts.get_mut(&shortcut) {
                    sc.messages.retain(|m| m.id != id);
                }
                Note::done("Message deleted.")
            }
            Err(raw) => {
                let site = "messages.deleteQuickReplyMessages";
                Note::failure(user_error::business_silent(site, &raw), &raw)
            }
        },
    );
}

/// Adds a message. What was typed goes from the field when the server has it.
pub(super) fn add_message(
    asks: &mut BusinessWork,
    shortcut: BusinessShortcutId,
    text: String,
    attachment: QuickReplyAttachment,
) {
    asks.ask(
        Task::AddMessage(shortcut),
        move |backend| {
            let result = backend.add_shortcut_message(shortcut, &text, attachment);
            (text, result)
        },
        move |host, (text, result), _| match result {
            Ok(message) => {
                let view = &mut host.quick_replies_view;
                if let Some(sc) = view.shortcuts.get_mut(&shortcut) {
                    sc.messages.push(message);
                }
                if view.editor_message_draft == text {
                    view.editor_message_draft.clear();
                    view.editor_attachment = QuickReplyAttachment::None;
                }
                Note::done("Message added to shortcut.")
            }
            Err(raw) => Note::failure(user_error::quick_reply_send(&raw), &raw),
        },
    );
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut s: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}
