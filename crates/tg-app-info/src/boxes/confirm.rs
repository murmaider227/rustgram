//! Generic confirmation modal box.
//!
//! Port origin: `Telegram/SourceFiles/ui/boxes/confirm_box.h`
//! and `Telegram/SourceFiles/ui/boxes/confirm_box.cpp`.

use crate::boxes::delete_chat::{HeaderPicture, icon_with_title};
use egui::Ui;
use tg_lang::tr;
use tg_ui::layers::{BoxButton, BoxModal};
use tg_ui::stand_in::{CheckStyle, CheckboxStyle, Colors, FlatLabelStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::checkbox::Checkbox;
use tg_ui::widgets::labels::FlatLabel;

pub use crate::boxes::confirm_phone::{
    ConfirmPhoneBodyAction, ConfirmPhoneCodeBoxState, format_display_phone,
};

/// Semantic action tag carried by a [`ConfirmBoxState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmTag {
    /// Generic confirmation with caller-chosen key.
    Custom(String),
    /// Confirmed downloading a file again that broke off.
    RetryDownload {
        /// The message and its media.
        item: tg_app_core::media::backend::MediaRef,
        /// What the file is for.
        target: tg_app_core::media::transfers::FileTarget,
    },
    /// Confirmed deleting a finished download of the list, with its file.
    DeleteDownload(u64),
    /// Confirmed looking at media for adults (`ShowSensitiveConfirm`).
    ViewSensitive {
        /// Chat of the message.
        peer_id: tg_app_core::stand_in::types::PeerId,
        /// The message.
        msg_id: tg_app_core::stand_in::types::MsgId,
        /// The page of the profile it was clicked on: it opens then. In a chat it is uncovered.
        page: Option<tg_app_core::info::backend::SharedMediaTab>,
    },
    /// Confirmed deleting a topic with its messages.
    DeleteTopic {
        /// The group.
        peer_id: tg_app_core::stand_in::types::PeerId,
        /// The topic.
        topic_root_id: tg_app_core::stand_in::types::MsgId,
    },
    /// Confirmed declining Terms of Service.
    DeclineTerms,
    /// Confirmed leaving or deleting a peer.
    LeavePeer(tg_app_core::stand_in::types::PeerId),
    /// Confirmed adding and connecting to a proxy from a `tg://proxy` / `t.me/socks` link.
    ApplyProxy(tg_core::ProxyData),
    /// Confirmed joining a shareable chat folder (`tg://addlist?slug=...`).
    JoinChatlist {
        /// Folder invite slug.
        slug: String,
        /// Target peers to add to the folder.
        peers: Vec<tg_app_core::stand_in::types::PeerId>,
    },
    /// Confirmed applying a language pack from `tg://setlanguage?lang=...`.
    ApplyLanguage(String),
    /// Confirmed redeeming a Telegram Premium gift code (`payments.applyGiftCode`).
    ApplyGiftCode {
        /// Gift code slug.
        slug: String,
        /// Subscription duration in days.
        days: i32,
    },
    /// Confirmed irreversible upgrade to a Broadcast Group (`channels.convertToGigagroup`).
    ConvertToGigagroup(tg_app_core::stand_in::types::PeerId),
    /// Confirmed adding a bot to a group.
    AddBot {
        /// The bot.
        bot_id: tg_app_core::stand_in::types::PeerId,
        /// The group.
        chat: tg_app_core::stand_in::types::PeerId,
    },
    /// Confirmed deleting a contact (`contacts.deleteContacts`).
    DeleteContact(tg_app_core::stand_in::types::PeerId),
    /// Confirmed taking back the photo of a person that only the own account sees.
    ResetContactPhoto(tg_app_core::stand_in::types::PeerId),
    /// Confirmed deactivating all collectible usernames (`channels.deactivateAllUsernames`).
    DeactivateAllUsernames(tg_app_core::stand_in::types::PeerId),
}

/// State for a reusable confirmation modal (`Ui::ConfirmBox`).
#[derive(Debug, Clone)]
pub struct ConfirmBoxState {
    /// Modal title.
    pub title: String,
    /// Body message.
    pub body: String,
    /// Label of the primary confirmation button (e.g. `"Confirm"`, `"Delete"`, `"Leave"`).
    pub confirm_label: String,
    /// Label of the cancel button (e.g. `"Cancel"`).
    pub cancel_label: String,
    /// Whether the confirmation button should use red destructive styling (`attentionBoxButton`).
    pub is_attention: bool,
    /// Optional checkbox label (e.g. `"Also block user"`).
    pub checkbox_label: Option<String>,
    /// Current state of the optional checkbox.
    pub checkbox_checked: bool,
    /// Tag identifying what to execute on confirmation.
    pub tag: ConfirmTag,
    /// A person and their picture over the text, with a title (`Ui::IconWithTitle`).
    pub person: Option<ConfirmPerson>,
}

/// Who a question is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmPerson {
    /// Whose picture it is.
    pub peer_id: tg_app_core::stand_in::types::PeerId,
    /// Their name.
    pub name: String,
    /// The color of the picture without a photo.
    pub color_index: u8,
    /// The words beside the picture.
    pub title: String,
}

impl ConfirmBoxState {
    /// Creates a standard confirmation dialog.
    #[must_use]
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        tag: ConfirmTag,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            confirm_label: confirm_label.into(),
            cancel_label: tr::lng_cancel(),
            is_attention: false,
            checkbox_label: None,
            checkbox_checked: false,
            tag,
            person: None,
        }
    }

    /// «Delete contact» (`PeerMenuDeleteContact`).
    #[must_use]
    pub fn delete_contact(peer: &tg_app_core::info::backend::PeerProfile) -> Self {
        let text = tr::lng_sure_delete_contact(&peer.title);
        let tag = ConfirmTag::DeleteContact(peer.id);
        let mut state = Self::new("", text, tr::lng_box_delete(), tag).attention(true);
        state.person = Some(ConfirmPerson {
            peer_id: peer.id,
            name: peer.title.clone(),
            color_index: peer.color_index,
            title: tr::lng_info_delete_contact(),
        });
        state
    }

    /// Marks the confirm action as destructive (`attentionBoxButton`).
    #[must_use]
    pub const fn attention(mut self, attention: bool) -> Self {
        self.is_attention = attention;
        self
    }

    /// Adds an optional confirmation checkbox.
    #[must_use]
    pub fn with_checkbox(mut self, label: impl Into<String>, initial: bool) -> Self {
        self.checkbox_label = Some(label.into());
        self.checkbox_checked = initial;
        self
    }

    /// Builds the `tg-ui` [`BoxModal`] descriptor for this confirmation box.
    #[must_use]
    pub fn to_modal(&self, id: &str) -> BoxModal {
        let confirm_btn = if self.is_attention {
            BoxButton::attention("confirm", &self.confirm_label)
        } else {
            BoxButton::default_btn("confirm", &self.confirm_label)
        };
        let mut modal = BoxModal::new(id, &self.title)
            .width(st::box_width.0 as f32)
            .add_button(BoxButton::default_btn("cancel", &self.cancel_label))
            .add_button(confirm_btn);
        modal.show_close_button = false;
        modal
    }

    /// Renders the modal body inside `ui`.
    pub fn show_body(&mut self, ui: &mut Ui, colors: &dyn Colors) {
        if let Some(person) = &self.person {
            ui.add_space(st::default_vertical_list_skip.0 as f32);
            let picture = HeaderPicture::Peer {
                peer_id: person.peer_id,
                title: &person.name,
                color_index: person.color_index,
                is_forum: false,
            };
            icon_with_title(ui, picture, person.title.clone(), colors);
        }
        if self.title.is_empty() {
            ui.add_space(st::box_padding.top.0 as f32);
        }
        FlatLabel::plain(&self.body, FlatLabelStyle::box_label(colors))
            .id_salt("confirm_body")
            .show(ui);

        if let Some(ref label) = self.checkbox_label {
            ui.add_space(12.0);
            Checkbox::new(
                &mut self.checkbox_checked,
                label,
                CheckboxStyle::box_checkbox(colors),
                CheckStyle::default_check(colors),
            )
            .show(ui);
        }
    }
}
