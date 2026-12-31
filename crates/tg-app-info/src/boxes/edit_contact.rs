//! «Edit contact» and «New Contact» of a person: names, a private note, a photo only the own
//! account sees, and deleting the contact.
//!
//! Port origin: `Telegram/SourceFiles/boxes/peers/edit_contact_box.cpp` (`EditContactBox`).

use std::sync::Arc;

use egui::{Align2, Margin, Pos2, Rect, Sense, Ui, Vec2};
use tg_app_core::core_types::dto::contacts_extras::ContactProfilePhotoMode;
use tg_app_core::info::backend::{ContactEdit, ContactToEdit, InfoBackend, PeerProfile};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::countries::format_phone;
use tg_lang::tr;
use tg_text::TextWithEntities;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::layers::{BoxButton, BoxModal};
use tg_ui::stand_in::{CheckStyle, CheckboxStyle, Colors, InputFieldStyle, PopupMenuStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::{ColorsResolver, resolve_color_ref};
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::checkbox::Checkbox;
use tg_ui::widgets::input_field::{InputField, submitted};
use tg_ui::widgets::rich_input::{FormatAction, RichEditState, RichInputPalette, show_rich_field};

use crate::boxes::rows;
use crate::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use crate::info::profile_controls::MAX_CONTACT_NOTE_LENGTH;
use crate::info::values::MAX_USER_FIRST_LAST_NAME;

/// What was clicked in the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditContactAct {
    /// «Suggest Photo for …» or «Set Photo for …»: the menu opened.
    PhotoMenu,
    /// «Photo or video» of that menu.
    ChoosePhoto(ContactProfilePhotoMode),
    /// The picture in the clipboard.
    PastePhoto(ContactProfilePhotoMode),
    /// «Use an Emoji».
    EmojiPhoto(ContactProfilePhotoMode),
    /// «Suggest Date of Birth».
    SuggestBirthday,
    /// «Reset to Original».
    ResetPhoto,
    /// «Delete contact».
    Delete,
}

/// State of the box (`Controller`).
#[derive(Debug, Clone)]
pub struct EditContactBoxState {
    /// The person.
    pub peer_id: PeerId,
    /// The name as the program shows it now.
    pub title: String,
    color_index: u8,
    /// What the box started with.
    known: ContactToEdit,
    /// Typed first name.
    pub first_name: String,
    /// Typed last name.
    pub last_name: String,
    /// Typed note.
    pub note: RichEditState,
    /// «Share my phone number».
    pub share_phone: bool,
    /// Both names were empty when the box was to be saved.
    names_missing: bool,
    /// Enter was pressed in the last field.
    entered: bool,
    /// Why the server refused.
    pub error: Option<String>,
    /// Where the button with the emoji is.
    emoji_button: Option<Rect>,
    /// It was pressed.
    emoji_pressed: bool,
    /// The right click on the note.
    format_menu: EntryMenu,
    /// The menu of a row about the photo.
    photo_menu: EntryMenu,
    photo_mode: ContactProfilePhotoMode,
    /// The picture in the clipboard when the menu opened: a file.
    clipboard: Option<Arc<Vec<u8>>>,
}

/// `Ui::MarkdownSet::Notes`.
const NOTE_FORMATS: [FormatAction; 5] = [
    FormatAction::Bold,
    FormatAction::Italic,
    FormatAction::Underline,
    FormatAction::StrikeOut,
    FormatAction::Spoiler,
];

impl EditContactBoxState {
    /// The box for `peer` with what is known about them.
    #[must_use]
    pub fn new(peer: &PeerProfile, known: ContactToEdit) -> Self {
        Self {
            peer_id: peer.id,
            title: peer.title.clone(),
            color_index: peer.color_index,
            first_name: known.first_name.clone(),
            last_name: known.last_name.clone(),
            note: RichEditState::from_text_with_entities(known.note.clone()),
            share_phone: known.asks_to_share_phone,
            names_missing: false,
            entered: false,
            error: None,
            emoji_button: None,
            emoji_pressed: false,
            format_menu: EntryMenu::default(),
            photo_menu: EntryMenu::default(),
            photo_mode: ContactProfilePhotoMode::Suggest,
            clipboard: None,
            known,
        }
    }

    /// The box for `peer_id`; `None` when it is no person the session knows.
    #[must_use]
    pub fn of(peer_id: PeerId, backend: &dyn InfoBackend) -> Option<Self> {
        let peer = backend.peer_profile(peer_id)?;
        Some(Self::new(&peer, backend.contact_to_edit(peer_id)?))
    }

    /// Whether the person was a contact when the box opened.
    #[must_use]
    pub const fn was_contact(&self) -> bool {
        self.known.is_contact
    }

    /// Whether Enter was pressed in the last field since the last call.
    pub(super) fn take_entered(&mut self) -> bool {
        std::mem::take(&mut self.entered)
    }

    /// The person is no contact any more: the box closes.
    pub(super) fn is_over(&self, backend: &dyn InfoBackend) -> bool {
        self.known.is_contact
            && backend
                .contact_to_edit(self.peer_id)
                .is_some_and(|now| !now.is_contact)
    }

    /// Where the emoji button of the note is.
    #[must_use]
    pub const fn emoji_button(&self) -> Option<Rect> {
        self.emoji_button
    }

    /// Whether it was pressed since the last call.
    pub fn take_emoji_pressed(&mut self) -> bool {
        std::mem::take(&mut self.emoji_pressed)
    }

    /// Puts an emoji of the panel into the note (`Ui::InsertEmojiAtCursor`).
    pub fn insert_emoji(&mut self, emoji: &str) {
        self.note.paste_rich(&TextWithEntities::simple(emoji), None);
    }

    /// Puts a custom emoji of the panel into the note (`Data::InsertCustomEmoji`).
    pub fn insert_custom_emoji(&mut self, emoji: &str, document_id: u64) {
        self.note.insert_custom_emoji(emoji, document_id, None);
    }

    /// The picture in the clipboard, for the menu that has just opened.
    pub fn set_clipboard(&mut self, picture: Option<Arc<Vec<u8>>>) {
        self.clipboard = picture;
    }

    /// The picture of [`Self::set_clipboard`].
    pub(super) fn clipboard(&self) -> Option<&[u8]> {
        self.clipboard.as_deref().map(Vec::as_slice)
    }

    /// Builds the `tg-ui` [`BoxModal`] descriptor.
    #[must_use]
    pub fn to_modal(&self, id: &str) -> BoxModal {
        let title = if self.known.is_contact {
            tr::lng_edit_contact_title()
        } else {
            tr::lng_enter_contact_data()
        };
        let mut modal = BoxModal::new(id, title)
            .width(st::box_wide_width.0 as f32)
            .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
            .add_button(BoxButton::default_btn("save", tr::lng_box_done()));
        modal.show_close_button = false;
        modal.max_content_height = f32::MAX;
        modal
    }

    /// By how much the note is too long.
    fn note_excess(&self) -> usize {
        let typed = self.note.text.trim().chars().count();
        typed.saturating_sub(MAX_CONTACT_NOTE_LENGTH)
    }

    /// Whether the box can be saved as it is.
    pub(super) fn can_save(&self) -> bool {
        self.names() != Default::default() && self.note_excess() == 0
    }

    /// Both names on one line without spaces around them.
    fn names(&self) -> (String, String) {
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        (one_line(&self.first_name), one_line(&self.last_name))
    }

    /// Says why the box cannot be saved; the text of a toast, if there is one.
    pub(super) fn complain(&mut self) -> Option<String> {
        self.names_missing = self.names() == Default::default();
        let excess = self.note_excess();
        (!self.names_missing && excess > 0)
            .then(|| tr::lng_contact_notes_limit_reached(excess as i64))
    }

    /// What is saved; `note` only when it was changed.
    fn edit(&self) -> ContactEdit {
        let mut note = self.note.to_text_with_entities();
        tg_text::trim(&mut note);
        let is_changed = note != self.known.note;
        let (first_name, last_name) = self.names();
        ContactEdit {
            first_name,
            last_name,
            note: is_changed.then_some(note),
            share_phone: self.known.asks_to_share_phone && self.share_phone,
        }
    }

    /// Saves the contact. What to tell when the person was none before.
    pub fn submit(&mut self, backend: &mut dyn InfoBackend) -> Result<Option<String>, String> {
        let edit = self.edit();
        match backend.save_contact(self.peer_id, &edit) {
            Ok(()) => {
                self.error = None;
                Ok((!self.known.is_contact)
                    .then(|| tr::lng_new_contact_add_done(edit.first_name.trim())))
            }
            Err(err) => {
                self.error = Some(tg_app_core::user_error::box_error("add contact", &err));
                Err(err)
            }
        }
    }

    /// `UserData::shortName`.
    pub(super) fn short_name(&self) -> String {
        [&self.known.first_name, &self.known.last_name]
            .into_iter()
            .find(|name| !name.is_empty())
            .map_or_else(|| self.title.clone(), String::clone)
    }

    /// The first name as it is typed, for the buttons about the photo.
    fn typed_name(&self) -> String {
        match self.first_name.trim() {
            "" => "…".to_owned(),
            name => name.to_owned(),
        }
    }

    /// The box between its title and its buttons.
    pub fn show_body(
        &mut self,
        ui: &mut Ui,
        backend: &dyn InfoBackend,
        colors: &dyn Colors,
    ) -> Option<EditContactAct> {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        self.show_cover(ui, colors);
        self.show_names(ui, colors);
        self.show_note(ui, colors);
        let mut act = None;
        if self.known.is_contact {
            act = self.show_photo_rows(ui, backend, colors);
            let look = &st::settings_attention_button;
            let text = tr::lng_info_delete_contact();
            if rows::button(ui, &text, look, None, colors) {
                act = Some(EditContactAct::Delete);
            }
            rows::skip(ui);
        } else if self.known.phone.is_empty() {
            let text = tr::lng_contact_phone_after(&self.short_name());
            grey_text(ui, &text, colors);
        }
        if self.known.asks_to_share_phone {
            padded(ui, st::add_contact_warning_margin, |ui| {
                let look = CheckboxStyle::box_checkbox(colors);
                let check = CheckStyle::default_check(colors);
                let label = tr::lng_contact_share_phone();
                Checkbox::new(&mut self.share_phone, &label, look, check).show(ui);
            });
            let name = self.short_name();
            grey_text(ui, &tr::lng_contact_phone_will_be_shared(&name), colors);
        }
        if let Some(error) = &self.error {
            padded(ui, st::add_contact_warning_margin, |ui| {
                ui.label(
                    egui::RichText::new(error)
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            });
        }
        act
    }

    /// `Cover`: photo, name and number.
    fn show_cover(&self, ui: &mut Ui, colors: &dyn Colors) {
        let look = &st::info_edit_contact_cover;
        let size = Vec2::new(ui.available_width(), look.height.0 as f32);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let photo = Rect::from_min_size(
            rect.min + Vec2::new(look.photo_left.0 as f32, look.photo_top.0 as f32),
            Vec2::splat(look.photo.photo_size.0 as f32),
        );
        EmptyUserpic::for_color_index(self.color_index, &self.title, colors).paint_circle_or_photo(
            ui.painter(),
            photo,
            self.peer_id.0,
        );
        let right = rect.right() - look.right_skip.0 as f32;
        let line = |x: i32, y: i32, text: &str, label: &tg_ui::tg_style::structs::FlatLabel| {
            let at = rect.min + Vec2::new(x as f32, y as f32);
            let font = font_id_from_style(label.style.font);
            let text = tg_ui::elide::elide_end(ui.painter(), text, &font, right - at.x);
            let ink = resolve_color_ref(label.text_fg, colors);
            ui.painter().text(at, Align2::LEFT_TOP, text, font, ink);
        };
        line(look.name_left.0, look.name_top.0, &self.title, &look.name);
        let phone = if self.known.phone.is_empty() {
            tr::lng_contact_mobile_hidden()
        } else {
            format_phone(&self.known.phone)
        };
        line(look.status_left.0, look.status_top.0, &phone, &look.status);
    }

    fn show_names(&mut self, ui: &mut Ui, colors: &dyn Colors) {
        let style = InputFieldStyle::default_input(colors);
        let is_empty = self.first_name.trim().is_empty() && self.last_name.trim().is_empty();
        let mut first = None;
        padded(ui, st::add_contact_field_margin, |ui| {
            let hint = tr::lng_signup_firstname();
            let field =
                InputField::single_line("edit_contact_first", &mut self.first_name, &hint, style)
                    .error(self.names_missing && is_empty);
            // An empty box starts with the first name, another one with the last.
            let field = if is_empty { field.main_field() } else { field };
            first = Some(field.show(ui));
        });
        padded(ui, st::add_contact_field_margin, |ui| {
            let hint = tr::lng_signup_lastname();
            let field =
                InputField::single_line("edit_contact_last", &mut self.last_name, &hint, style);
            let field = if is_empty { field } else { field.main_field() };
            let last = field.show(ui);
            if first.is_some_and(|first| submitted(ui, &first)) {
                last.request_focus();
            } else if submitted(ui, &last) {
                self.entered = true;
            }
        });
        // `InputField::setMaxLength`.
        for name in [&mut self.first_name, &mut self.last_name] {
            if let Some((end, _)) = name.char_indices().nth(MAX_USER_FIRST_LAST_NAME) {
                name.truncate(end);
            }
        }
        self.names_missing &= is_empty;
    }

    fn show_note(&mut self, ui: &mut Ui, colors: &dyn Colors) {
        rows::divider(ui, colors);
        let excess = self.note_excess();
        padded(ui, st::add_contact_field_margin, |ui| {
            let style = InputFieldStyle::from_tg(&st::notes_field_with_emoji, colors);
            let hint = tr::lng_contact_add_notes();
            let fg = colors.color("windowFg");
            let is_dark = colors.color("windowBg").r() < 128;
            let link = colors.color("windowActiveTextFg");
            let palette = RichInputPalette::from_colors(fg, link, is_dark);
            let note = &mut self.note;
            let id = "edit_contact_note";
            let field = show_rich_field(ui, id, note, &hint, style, &palette, &NOTE_FORMATS);
            // The keyboard may have been in it before the click on the right button.
            if field.secondary_clicked()
                && let Some(at) = ui.ctx().pointer_interact_pos()
            {
                self.format_menu.open_at(ui.ctx(), at);
            }
            self.show_emoji_button(ui, field.rect, colors);
            if excess > 0 {
                // `CharactersLimitLabel`.
                ui.painter().text(
                    field.rect.right_top(),
                    Align2::RIGHT_BOTTOM,
                    format!("-{excess}"),
                    font_id_from_style(st::normal_font),
                    colors.color("attentionButtonFg"),
                );
            }
        });
        self.show_format_menu(ui, colors);
        rows::divider_text(ui, &tr::lng_contact_add_notes_about(), colors);
    }

    /// `Ui::AddEmojiToggleToField`.
    fn show_emoji_button(&mut self, ui: &mut Ui, field: Rect, colors: &dyn Colors) {
        let look = &st::box_attach_emoji.inner;
        let size = Vec2::new(look.width.0 as f32, look.height.0 as f32);
        // The field has room for it at the right; its text does not begin at its top.
        let edge = ui.max_rect().right();
        let top = field.top() - st::notes_field_with_emoji.text_margins.top.0 as f32;
        let at = st::send_gif_with_caption_emoji_position;
        let left = edge + at.x.0 as f32;
        let place = Rect::from_min_size(Pos2::new(left, top + at.y.0 as f32), size);
        self.emoji_button = Some(place);
        let button = ui.interact(
            place,
            egui::Id::unique("edit_contact_note_emoji"),
            Sense::click(),
        );
        let label = tr::lng_switch_emoji();
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if button.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let (icon, line) = if button.hovered() {
            (look.icon_over, st::history_attach_emoji.line_fg_over)
        } else {
            (look.icon, st::history_attach_emoji.line_fg)
        };
        let colors = ColorsResolver(colors);
        paint_style_icon(ui.painter(), place, icon, &colors, None);
        // The ring around the face (`EmojiButton::paintEvent`).
        let line = egui::Stroke::new(
            st::history_emoji_circle_line as f32,
            resolve_color_ref(line, colors.0),
        );
        let face = crate::dialogs::layout::icon_size(icon).x;
        ui.painter().circle_stroke(place.center(), face / 4.0, line);
        self.emoji_pressed |= button.clicked();
    }

    fn show_format_menu(&mut self, ui: &Ui, colors: &dyn Colors) {
        if !self.format_menu.is_open() {
            return;
        }
        let rows = NOTE_FORMATS.map(|format| {
            let label = format!("{}\t{}", format.label(), format.shortcut_hint());
            EntryMenuRow::action(format.label(), label, None)
        });
        let style = PopupMenuStyle::from_tg(&st::default_popup_menu, colors);
        let id = egui::Id::unique("edit_contact_format");
        let resolver = ColorsResolver(colors);
        let picked = self
            .format_menu
            .show(ui.ctx(), id, &rows, &style, &resolver);
        let format = NOTE_FORMATS
            .into_iter()
            .find(|format| picked.as_deref() == Some(format.label()));
        if let Some(format) = format {
            self.note.toggle_format(format, None);
        }
    }

    /// `Controller::showPhotoMenu`.
    fn show_photo_menu(&mut self, ui: &Ui, colors: &dyn Colors) -> Option<EditContactAct> {
        const FILE: &str = "file";
        const CLIPBOARD: &str = "clipboard";
        const EMOJI: &str = "emoji";
        if !self.photo_menu.is_open() {
            return None;
        }
        let icon = Some(st::menu_icon_photo);
        let mut rows = vec![EntryMenuRow::action(FILE, tr::lng_attach_photo(), icon)];
        if self.clipboard.is_some() {
            let label = tr::lng_profile_photo_from_clipboard();
            rows.push(EntryMenuRow::action(CLIPBOARD, label, icon));
        }
        let label = tr::lng_attach_profile_emoji();
        let icon = Some(st::menu_icon_emoji);
        rows.push(EntryMenuRow::action(EMOJI, label, icon));
        let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, colors);
        let id = egui::Id::unique("edit_contact_photo");
        let resolver = ColorsResolver(colors);
        let picked = self.photo_menu.show(ui.ctx(), id, &rows, &style, &resolver);
        Some(match picked?.as_str() {
            FILE => EditContactAct::ChoosePhoto(self.photo_mode),
            CLIPBOARD => EditContactAct::PastePhoto(self.photo_mode),
            _ => EditContactAct::EmojiPhoto(self.photo_mode),
        })
    }

    fn open_photo_menu(&mut self, ui: &Ui, mode: ContactProfilePhotoMode) -> EditContactAct {
        self.photo_mode = mode;
        self.clipboard = None;
        if let Some(at) = ui.ctx().pointer_interact_pos() {
            self.photo_menu.open_at(ui.ctx(), at);
        }
        EditContactAct::PhotoMenu
    }

    /// `Controller::setupPhotoButtons`.
    fn show_photo_rows(
        &mut self,
        ui: &mut Ui,
        backend: &dyn InfoBackend,
        colors: &dyn Colors,
    ) -> Option<EditContactAct> {
        let name = self.typed_name();
        let look = &st::settings_button_light;
        let mut act = self.show_photo_menu(ui, colors);
        rows::skip(ui);
        if !self.known.charges_for_messages && !self.known.has_birthday {
            let icon = Some(st::edit_contact_suggest_birthday);
            if rows::button(ui, &tr::lng_suggest_birthday(), look, icon, colors) {
                act = Some(EditContactAct::SuggestBirthday);
            }
        }
        if !self.known.charges_for_messages {
            let icon = Some(st::menu_icon_photo_suggest);
            if rows::button(ui, &tr::lng_suggest_photo_for(&name), look, icon, colors) {
                act = Some(self.open_photo_menu(ui, ContactProfilePhotoMode::Suggest));
            }
        }
        let icon = Some(st::menu_icon_photo_set);
        if rows::button(ui, &tr::lng_set_photo_for_user(&name), look, icon, colors) {
            act = Some(self.open_photo_menu(ui, ContactProfilePhotoMode::Save));
        }
        let has_own = backend
            .contact_to_edit(self.peer_id)
            .is_some_and(|now| now.has_personal_photo);
        if has_own {
            let icon = Some(st::menu_icon_photo);
            if rows::button(ui, &tr::lng_profile_photo_reset(), look, icon, colors) {
                act = Some(EditContactAct::ResetPhoto);
            }
        }
        rows::skip(ui);
        rows::divider_text(ui, &tr::lng_contact_photo_replace_info(&name), colors);
        rows::skip(ui);
        act
    }
}

/// `Ui::GenericBox::addRow` with a margin.
fn padded(ui: &mut Ui, margin: tg_ui::tg_style::Margins, add: impl FnOnce(&mut Ui)) {
    let side = |value: tg_ui::tg_style::Pixels| value.0 as i8;
    let margin = Margin {
        left: side(margin.left),
        right: side(margin.right),
        top: side(margin.top),
        bottom: side(margin.bottom),
    };
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// `st::changePhoneLabel` under the fields.
fn grey_text(ui: &mut Ui, text: &str, colors: &dyn Colors) {
    padded(ui, st::add_contact_warning_margin, |ui| {
        let label = egui::RichText::new(text)
            .font(font_id_from_style(st::change_phone_label.style.font))
            .color(resolve_color_ref(st::change_phone_label.text_fg, colors));
        ui.label(label);
    });
}
