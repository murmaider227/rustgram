//! What the boxes of [`BoxHost`] need from the window: the emoji panel, the picture in the clipboard and
//! the box for a date.
//!
//! Port of `Ui::AddEmojiToggleToField` with the `TabbedPanel` of `EditContactBox`
//! (`boxes/peers/edit_contact_box.cpp`) and of `ShowEditBirthday` (`core/local_url_handlers.cpp`).

use egui::{Context, Id, LayerId, Order};
use tg_app_core::info::values::Birthday;
use tg_app_core::session_api::AppSession;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_info::boxes::{BoxHost, BoxKind};
use tg_app_settings::chat_helpers::{ChatHelpersEvent, SelectorTab, TabbedPanel};
use tg_app_settings::settings::folders::NewFolderBox;
use tg_app_settings::settings::information::{SuggestBirthdayBox, SuggestedBirthday};
use tg_ui::theme::Colors;

/// The helpers of one window.
#[derive(Default)]
pub(super) struct BoxHelpers {
    emoji: Option<TabbedPanel>,
    cache: tg_emoji::EmojiTextureCache,
    birthday: Option<(PeerId, SuggestBirthdayBox)>,
    folder: Option<NewFolderBox>,
}

impl BoxHelpers {
    /// Opens the box of a new folder with `chats` in it (`AddCreateFilterAction`).
    pub(super) fn create_folder(&mut self, chats: &[PeerId]) {
        self.folder = Some(NewFolderBox::new(chats.iter().map(|peer| peer.0).collect()));
    }

    /// Draws the box of a new folder; a note to show.
    pub(super) fn show_folder(
        &mut self,
        ctx: &Context,
        backend: &mut dyn AppSession,
        colors: &dyn Colors,
    ) -> Option<String> {
        let shown = self.folder.as_mut()?.show(ctx, backend, colors);
        if !shown.is_open {
            self.folder = None;
        }
        shown.note
    }

    /// Asks for a date of birth to suggest to `peer`.
    pub(super) fn ask_birthday(&mut self, peer: PeerId, name: &str) {
        self.birthday = Some((peer, SuggestBirthdayBox::new(name)));
    }

    /// Whether a box of its own lies over those of the host.
    pub(super) const fn covers_boxes(&self) -> bool {
        self.birthday.is_some() || self.folder.is_some()
    }

    /// Draws the box for a date; the one that was chosen.
    pub(super) fn show_birthday(
        &mut self,
        ctx: &Context,
        colors: &dyn Colors,
    ) -> Option<(PeerId, Birthday)> {
        let (peer, asked) = self.birthday.as_mut()?;
        let peer = *peer;
        match asked.show(ctx, colors) {
            SuggestedBirthday::Open => None,
            SuggestedBirthday::Closed => {
                self.birthday = None;
                None
            }
            SuggestedBirthday::Date(date) => {
                self.birthday = None;
                let (day, month, year) = (date.day, date.month, date.year);
                Some((peer, Birthday { day, month, year }))
            }
        }
    }

    /// Draws the emoji panel over the button of the top box; a note to show.
    pub(super) fn show_emoji(
        &mut self,
        ctx: &Context,
        boxes: &mut BoxHost,
        backend: &mut dyn AppSession,
        palette: &Palette,
    ) -> Option<String> {
        let Some(BoxKind::EditContact(contact)) = boxes.top_kind_mut() else {
            self.emoji = None;
            return None;
        };
        if contact.take_emoji_pressed() {
            let panel = self.emoji.get_or_insert_with(|| {
                let mut panel = TabbedPanel::new();
                panel.selector_mut().set_emoji_only(true);
                panel.set_active_tab(SelectorTab::Emoji);
                panel
            });
            panel.toggle_animated(ctx.input(|i| i.time));
        }
        let (Some(panel), Some(button)) = (&mut self.emoji, contact.emoji_button()) else {
            return None;
        };
        let mut note = None;
        let mut chosen = Vec::new();
        let anchor = super::field_helpers::panel_anchor(button, Some(button));
        let _ = panel.show(ctx, anchor, backend, &mut self.cache, palette, |event| {
            match event {
                ChatHelpersEvent::EmojiChosen { emoji } => chosen.push((emoji, None)),
                // `ShowPremiumPreviewBox(PremiumFeature::AnimatedEmoji)`.
                ChatHelpersEvent::CustomEmojiChosen {
                    is_locked: true, ..
                } => note = Some(tg_lang::tr::lng_animated_emoji_text().replace("**", "")),
                ChatHelpersEvent::CustomEmojiChosen {
                    document_id, emoji, ..
                } => chosen.push((emoji, Some(document_id))),
                ChatHelpersEvent::PremiumRequired { reason, .. } => note = Some(reason),
                _ => {}
            }
        });
        for (emoji, custom) in chosen {
            match custom {
                Some(document_id) => contact.insert_custom_emoji(&emoji, document_id),
                None => contact.insert_emoji(&emoji),
            }
        }
        let layer = Id::unique("tg_tabbed_panel_area");
        ctx.move_to_top(LayerId::new(Order::Foreground, layer));
        note
    }
}
