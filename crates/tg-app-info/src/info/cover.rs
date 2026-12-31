//! Profile cover header: centered avatar, peer display name, verification/premium badges,
//! status, and the row of rounded action buttons (Message / Mute / Gift / Manage / Leave).
//!
//! Port origin: `Telegram/SourceFiles/info/profile/info_profile_top_bar.cpp`
//! (`TopBar::setupActions`, `info_profile_top_bar.style`),
//! `Telegram/SourceFiles/info/profile/info_profile_top_bar_action_button.cpp`,
//! and `Telegram/SourceFiles/info/profile/info_profile_badge.cpp`.

use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Ui, Vec2};
use tg_lang::tr;
use tg_ui::fonts::{family_regular, family_semibold, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::Colors;
use tg_ui::style::px;
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;
use tg_ui::userpic::EmptyUserpic;

use crate::info::backend::{InfoPeerKind, PeerProfile, ProfileBalanceInfo, ProfileOffers};
use crate::info::balance_pill::{BalancePillClick, ProfileBalancePill};
use crate::info::birthday_effect::ProfileBirthdayEffect;
use crate::info::cover_extras::show_gifts;
use crate::info::cover_look::{
    CoverInk, is_night, paint_background, paint_pattern, paint_rating, paint_ring, rating_width,
};
use crate::info::strings;
use crate::payments::backend::ReceivedGiftItem;
use tg_app_core::core_types::video_userpic::{DialogVideoUserpic, paint_dialog_userpic};
use tg_app_core::info::own_profile::CoverLook;

/// Events emitted by [`ProfileCover::show`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CoverAction {
    /// Clicked the avatar circle (opens photo viewer or photo crop editor).
    AvatarClicked,
    /// "Open Photo" in the menu of the avatar.
    OpenPhoto,
    /// Clicked the TON or Stars `info_profile_balance_pill` (`info_profile_balance_pill.cpp`).
    BalancePillClicked(BalancePillClick),
    /// Requested reporting this peer's profile photo (`account.reportProfilePhoto`).
    ReportProfilePhoto,
    /// Requested deleting own profile photo (`photos.deletePhotos`).
    DeleteOwnProfilePhoto,
    /// Requested suggesting or setting a personal photo for a contact (`photos.uploadContactProfilePhoto`).
    SuggestContactPhoto,
    /// Requested viewing sticker/mask sets attached to the profile photo (`messages.getAttachedStickers`).
    ViewAttachedStickers,
    /// Clicked the level of the rating.
    Rating,
    /// Clicked one of the gifts around the photo.
    Gift(usize),
    /// Clicked one of the rounded action buttons under the status line.
    Button(CoverButton),
    /// Right-clicked the Mute button: open the mute menu (`MuteMenu::SetupMuteMenu`) with its
    /// top-left at `anchor` (the button's bottom-left plus `infoProfileTopBarActionMenuSkip`).
    MuteMenu {
        /// Screen position of the popup's top-left corner.
        anchor: Pos2,
    },
    /// Clicked "More" (`TopBar::showTopBarMenu`): the menu of the chat with its top-right corner
    /// at `anchor`.
    MoreMenu {
        /// Screen position of the popup's top-right corner.
        anchor: Pos2,
    },
}

/// Rounded action buttons under the profile status (`TopBar::setupActions`): at most three and
/// "More".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverButton {
    /// `lng_profile_action_short_message`.
    Message,
    /// `lng_profile_action_short_mute` / `_unmute`.
    Mute,
    /// `lng_profile_action_short_call` (users, outside the side column).
    Call,
    /// `lng_profile_action_short_manage`.
    Manage,
    /// `lng_profile_action_short_video_chat` (groups) / `_live_stream` (channels).
    VideoChat {
        /// `peer->isBroadcast()`: the button reads "Live stream".
        live_stream: bool,
    },
    /// `lng_profile_action_short_gift`.
    Gift,
    /// `lng_profile_action_short_join`: a group or channel the account is not in.
    Join,
    /// `lng_profile_action_short_discuss`: the group of a channel.
    Discuss,
    /// `lng_profile_action_short_report`: a group or channel the account is not in.
    Report,
    /// `lng_profile_action_short_leave`.
    Leave,
    /// `lng_profile_set_photo_button`, on "My Profile".
    SetPhoto,
    /// `lng_story_add_button`, on "My Profile" and for a chat the account may post for.
    AddStory,
    /// `lng_profile_action_short_edit_info`, on "My Profile".
    EditInfo,
    /// `lng_profile_action_short_more`: the menu of the chat, outside the side column.
    More,
}

/// The cover of the own profile: a person with a photo, colours and stories, not the bookmark.
pub(super) struct CoverFace<'a> {
    /// How the person made it look.
    pub look: &'a CoverLook,
    /// The photo, when it is a video.
    pub video: Option<&'a mut DialogVideoUserpic>,
    /// The gifts around the photo.
    pub gifts: &'a [ReceivedGiftItem],
}

impl CoverButton {
    fn label(self, muted: bool) -> String {
        match self {
            Self::Message => tr::lng_profile_action_short_message(),
            Self::Mute if muted => tr::lng_profile_action_short_unmute(),
            Self::Mute => tr::lng_profile_action_short_mute(),
            Self::Call => tr::lng_profile_action_short_call(),
            Self::Manage => tr::lng_profile_action_short_manage(),
            Self::VideoChat { live_stream: true } => tr::lng_profile_action_short_live_stream(),
            Self::VideoChat { live_stream: false } => tr::lng_profile_action_short_video_chat(),
            Self::Gift => tr::lng_profile_action_short_gift(),
            Self::Join => tr::lng_profile_action_short_join(),
            Self::Discuss => tr::lng_profile_action_short_discuss(),
            Self::Report => tr::lng_profile_action_short_report(),
            Self::Leave => tr::lng_profile_action_short_leave(),
            Self::SetPhoto => tr::lng_profile_set_photo_button(),
            Self::AddStory => tr::lng_story_add_button(),
            Self::EditInfo => tr::lng_profile_action_short_edit_info(),
            Self::More => tr::lng_profile_action_short_more(),
        }
    }

    fn icon(self, muted: bool) -> tg_ui::tg_style::Icon {
        match self {
            Self::Message | Self::Discuss => st::info_profile_top_bar_action_message,
            Self::Join => st::info_profile_top_bar_action_join,
            Self::Report => st::info_profile_top_bar_action_report,
            Self::Mute if muted => st::info_profile_top_bar_action_unmute,
            Self::Mute => st::info_profile_top_bar_action_mute,
            Self::Call => st::info_profile_top_bar_action_call,
            Self::Manage => st::info_profile_top_bar_action_manage,
            Self::VideoChat { .. } => st::info_profile_top_bar_action_live_stream,
            Self::Gift => st::info_profile_top_bar_action_gift,
            Self::Leave => st::info_profile_top_bar_action_leave,
            Self::SetPhoto => st::info_profile_top_bar_action_set_photo,
            Self::AddStory => st::info_profile_top_bar_action_story,
            Self::EditInfo => st::info_profile_top_bar_action_edit_info,
            Self::More => st::info_profile_top_bar_action_more,
        }
    }
}

/// Action buttons tdesktop shows for `peer` (`TopBar::setupActions`), in its order: at most three,
/// then "More". `am_in` is `false` for a group or channel the account is not in. `is_side` is `true`
/// for the third-column profile, which has neither Call nor "More" (`!isSide`).
#[must_use]
pub fn cover_buttons(
    peer: &PeerProfile,
    offers: &ProfileOffers,
    am_in: bool,
    is_side: bool,
) -> Vec<CoverButton> {
    let mut out = Vec::new();
    let is_self = peer.kind == InfoPeerKind::SavedMessages;
    let is_chat = peer.kind.is_group() || peer.kind.is_channel();
    let is_outside = is_chat && !am_in;
    if !is_chat {
        out.push(CoverButton::Message);
    }
    if offers.can_join {
        out.push(CoverButton::Join);
    }
    if !is_self {
        out.push(CoverButton::Mute);
    }
    if offers.can_add_story {
        out.push(CoverButton::AddStory);
    }
    // Bots and self have `CallsStatus::Disabled` (`user->sharedMediaInfo()` / bot users).
    if !is_side && peer.kind == InfoPeerKind::User {
        out.push(CoverButton::Call);
    }
    if peer.kind.is_channel() && peer.linked_discussion_peer.is_some() {
        out.push(CoverButton::Discuss);
    }
    if is_chat && peer.can_edit {
        out.push(CoverButton::Manage);
    }
    // `peer->groupCall() || (!peer->isUser() && peer->canManageGroupCall())`.
    if peer.group_call.active || (is_chat && peer.group_call.can_manage) {
        out.push(CoverButton::VideoChat {
            live_stream: peer.kind == InfoPeerKind::Channel,
        });
    }
    if offers.takes_gifts {
        out.push(CoverButton::Gift);
    }
    if is_outside && !peer.can_edit {
        out.push(CoverButton::Report);
    }
    if is_chat && am_in {
        out.push(CoverButton::Leave);
    }
    out.truncate(3);
    if !is_side {
        out.push(CoverButton::More);
    }
    out
}

/// Renders the profile header block (`Info::Profile::Cover`).
pub struct ProfileCover;

impl ProfileCover {
    /// Draws the profile cover using `st::info_profile_cover` metrics, real `st::info_peer_badge`
    /// verified/premium icons, and semibold display name + presence subtitle.
    pub fn show(ui: &mut Ui, peer: &PeerProfile, colors: &dyn Colors) -> Option<CoverAction> {
        Self::show_with_extras(ui, peer, colors, None, None)
    }

    /// Draws the profile cover and overlays an active [`ProfileBirthdayEffect`] confetti burst
    /// when the peer's birthday matches today (`info_profile_birthday_effect.cpp`).
    pub fn show_with_birthday_effect(
        ui: &mut Ui,
        peer: &PeerProfile,
        colors: &dyn Colors,
        birthday_effect: Option<&mut ProfileBirthdayEffect>,
    ) -> Option<CoverAction> {
        Self::show_with_extras(ui, peer, colors, birthday_effect, None)
    }

    /// Draws the profile cover with optional birthday confetti burst and `info_profile_balance_pill`.
    pub fn show_with_extras(
        ui: &mut Ui,
        peer: &PeerProfile,
        colors: &dyn Colors,
        birthday_effect: Option<&mut ProfileBirthdayEffect>,
        balance: Option<&ProfileBalanceInfo>,
    ) -> Option<CoverAction> {
        Self::show_with_extras_and_photo_ref(ui, peer, colors, birthday_effect, balance, false)
    }

    /// Draws the profile cover with optional birthday confetti burst, `info_profile_balance_pill`,
    /// and whether a real server profile-photo reference is currently loaded for photo actions.
    pub fn show_with_extras_and_photo_ref(
        ui: &mut Ui,
        peer: &PeerProfile,
        colors: &dyn Colors,
        birthday_effect: Option<&mut ProfileBirthdayEffect>,
        balance: Option<&ProfileBalanceInfo>,
        has_active_photo_ref: bool,
    ) -> Option<CoverAction> {
        Self::show_with_buttons(
            ui,
            peer,
            colors,
            birthday_effect,
            balance,
            has_active_photo_ref,
            &[],
        )
    }

    /// Draws the 7.4 profile top bar: centered `infoProfileTopBarPhotoSize` avatar, 14 px
    /// semibold name, status, and `buttons` as rounded `TopBarActionButton`s.
    pub fn show_with_buttons(
        ui: &mut Ui,
        peer: &PeerProfile,
        colors: &dyn Colors,
        birthday_effect: Option<&mut ProfileBirthdayEffect>,
        balance: Option<&ProfileBalanceInfo>,
        has_active_photo_ref: bool,
        buttons: &[CoverButton],
    ) -> Option<CoverAction> {
        Self::show_face(
            ui,
            peer,
            colors,
            birthday_effect,
            balance,
            has_active_photo_ref,
            buttons,
            None,
            CornerRadius::ZERO,
        )
    }

    /// [`Self::show_with_buttons`]; `face` is the own account shown as a person, `corners` are
    /// those of the page the cover is the top of.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    pub(super) fn show_face(
        ui: &mut Ui,
        peer: &PeerProfile,
        colors: &dyn Colors,
        birthday_effect: Option<&mut ProfileBirthdayEffect>,
        balance: Option<&ProfileBalanceInfo>,
        has_active_photo_ref: bool,
        buttons: &[CoverButton],
        mut face: Option<CoverFace<'_>>,
        corners: CornerRadius,
    ) -> Option<CoverAction> {
        let is_bookmark = peer.kind == InfoPeerKind::SavedMessages && face.is_none();
        let look = face.as_ref().map(|face| face.look);
        let ink = CoverInk::new(look, colors);
        let mut action = None;
        let width = ui.available_width().max(200.0);
        let buttons_h = px(st::info_profile_top_bar_action_buttons_height);
        let height = px(st::info_profile_top_bar_height_max)
            - if buttons.is_empty() { buttons_h } else { 0.0 };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

        // `TopBar::paintEdges`: without a colour profile the whole top bar (including the strip
        // under the floating Info top bar) is `boxDividerBg`.
        let bg_top = rect
            .top()
            .min(ui.clip_rect().top().max(rect.top() - height));
        ui.painter().rect_filled(
            Rect::from_min_max(Pos2::new(rect.left(), bg_top), rect.max),
            corners,
            ink.edge.unwrap_or_else(|| colors.color("boxDividerBg")),
        );
        let night = is_night(colors);
        if let Some(look) = look {
            paint_background(ui.painter(), (rect, corners), look, night);
        }

        // Avatar (`infoProfileTopBarPhotoSize` at `infoProfileTopBarPhotoTop`, centered).
        let av_size = px(st::info_profile_top_bar_photo_size);
        let av_rect = Rect::from_min_size(
            Pos2::new(
                rect.center().x - av_size * 0.5,
                rect.min.y + px(st::info_profile_top_bar_photo_top),
            ),
            Vec2::splat(av_size),
        );
        let av_resp = ui.interact(
            av_rect,
            ui.make_persistent_id(("info_cover_avatar", peer.id.0)),
            Sense::click(),
        );
        av_resp.widget_info(|| {
            let label = if face.is_some() {
                tr::lng_mediaview_profile_photo()
            } else if peer.can_edit {
                strings::COVER_EDIT_OVERLAY.to_owned()
            } else {
                tg_lang::tr::lng_profile_open_photo()
            };
            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
        });
        if av_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some(look) = look
            && let Some(emoji_id) = look.pattern_emoji_id
        {
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            paint_pattern(&painter, av_rect, emoji_id, look, night);
        }
        let gifts = face.as_ref().map_or(&[][..], |face| face.gifts);
        if let Some(index) = show_gifts(ui, rect, av_rect, gifts) {
            action = Some(CoverAction::Gift(index));
        }
        if is_bookmark {
            EmptyUserpic::paint_saved_messages(ui.painter(), av_rect, colors);
        } else {
            EmptyUserpic::for_color_index(peer.color_index, &peer.title, colors)
                .paint_circle_or_photo(ui.painter(), av_rect, peer.id.0);
        }
        if let Some(video) = face.as_mut().and_then(|face| face.video.as_deref_mut()) {
            let (now_ms, paused) = ui
                .ctx()
                .input(|i| ((i.time * 1000.0).max(0.0) as u64, !i.focused));
            let painter = ui.painter();
            paint_dialog_userpic(ui, painter, av_rect, Some(video), now_ms, paused, |_, _| {});
        }
        let look = face.as_ref().map(|face| face.look);
        if let Some(look) = look {
            paint_ring(ui.painter(), av_rect, look, colors);
        }
        if av_resp.hovered() && peer.can_edit && face.is_none() {
            let corner = tg_ui::userpic_images::userpic_corner(ui.ctx(), peer.id.0, av_size);
            ui.painter().rect_filled(
                av_rect,
                corner.unwrap_or(av_size * 0.5),
                Color32::from_rgba_unmultiplied(0, 0, 0, 72),
            );
            ui.painter().text(
                av_rect.center(),
                Align2::CENTER_CENTER,
                strings::COVER_EDIT_OVERLAY,
                FontId::new(12.0, family_semibold()),
                Color32::WHITE,
            );
        }
        if av_resp.clicked() {
            action = Some(CoverAction::AvatarClicked);
        }
        av_resp.context_menu(|ui| {
            let unavailable_tip = "Profile photo metadata is not loaded yet.";
            if peer.kind == InfoPeerKind::SavedMessages {
                if face.is_some()
                    && has_active_photo_ref
                    && ui.button(tr::lng_profile_open_photo()).clicked()
                {
                    action = Some(CoverAction::OpenPhoto);
                    ui.close();
                }
                let resp = ui.add_enabled(
                    has_active_photo_ref,
                    egui::Button::new("Delete Profile Photo"),
                );
                if resp.on_disabled_hover_text(unavailable_tip).clicked() {
                    action = Some(CoverAction::DeleteOwnProfilePhoto);
                    ui.close();
                }
            } else {
                if peer.kind == InfoPeerKind::User
                    && ui.button(tr::lng_profile_suggest_photo()).clicked()
                {
                    action = Some(CoverAction::SuggestContactPhoto);
                    ui.close();
                }
                let resp = ui.add_enabled(
                    has_active_photo_ref,
                    egui::Button::new("Report Profile Photo"),
                );
                if resp.on_disabled_hover_text(unavailable_tip).clicked() {
                    action = Some(CoverAction::ReportProfilePhoto);
                    ui.close();
                }
            }
            let resp = ui.add_enabled(
                has_active_photo_ref,
                egui::Button::new(tr::lng_stickers_attached_sets()),
            );
            if resp.on_disabled_hover_text(unavailable_tip).clicked() {
                action = Some(CoverAction::ViewAttachedStickers);
                ui.close();
            }
        });

        // Name (`TopBar::_title` uses `infoTopBar.title` = `infoTopBarTitle`, 14 px semibold)
        // centered at `infoProfileTopBarTitleTop`.
        let title_font = FontId::new(
            px(st::info_top_bar_title.style.font.size),
            family_semibold(),
        );
        let bold_fg = ink.title;
        // `Info::Profile::BadgeContentForPeer`: the premium badge shows the emoji status when
        // there is one, else the star for a Premium peer without the verified check.
        let status_badge = peer.emoji_status_id.is_some() || (peer.premium && !peer.verified);
        let badge_space =
            (if peer.verified { 20.0 } else { 0.0 }) + (if status_badge { 20.0 } else { 0.0 });
        let side = px(st::info_profile_top_bar_action_buttons_padding.left);
        let max_title_w = (width - side * 2.0 - badge_space).max(60.0);
        let name_galley =
            ui.painter()
                .layout_no_wrap(peer.title.clone(), title_font.clone(), bold_fg);
        let title_w = name_galley.size().x.min(max_title_w);
        let name_left = rect.center().x - (title_w + badge_space) * 0.5;
        let name_y = rect.min.y + px(st::info_profile_top_bar_title_top);
        let title_clip = Rect::from_min_max(
            Pos2::new(name_left, name_y - 2.0),
            Pos2::new(name_left + title_w, name_y + name_galley.size().y + 2.0),
        );
        ui.painter().with_clip_rect(title_clip).galley(
            Pos2::new(name_left, name_y),
            name_galley.clone(),
            bold_fg,
        );

        let mut badge_x = name_left + title_w + 2.0;
        let badge_cy = name_y + name_galley.size().y * 0.5;
        let resolver = ColorsResolver(colors);
        if peer.verified {
            let icon_rect =
                Rect::from_center_size(Pos2::new(badge_x + 9.0, badge_cy), Vec2::splat(18.0));
            paint_style_icon(
                ui.painter(),
                icon_rect,
                st::info_peer_badge.verified,
                &resolver,
                None,
            );
            paint_style_icon(
                ui.painter(),
                icon_rect,
                st::info_peer_badge.verified_check,
                &resolver,
                None,
            );
            badge_x += 20.0;
        }
        if status_badge {
            let icon_rect =
                Rect::from_center_size(Pos2::new(badge_x + 9.0, badge_cy), Vec2::splat(18.0));
            let painted = peer.emoji_status_id.is_some_and(|document_id| {
                crate::dialogs::emoji_status::paint_status(
                    ui.painter(),
                    ui.make_persistent_id(("info_cover_status", peer.id.0)),
                    document_id,
                    Rect::from_center_size(
                        icon_rect.center(),
                        Vec2::splat(crate::dialogs::emoji_status::CUSTOM_EMOJI_SIZE as f32),
                    ),
                    ink.edge
                        .map_or_else(|| colors.color("profileVerifiedCheckBg"), |_| ink.title),
                    ui.ctx().input(|i| i.time),
                    crate::dialogs::emoji_status::StatusLoops::Forever,
                )
            });
            // Until the status document loads, a Premium peer keeps the star in its place.
            if !painted && peer.premium {
                paint_style_icon(
                    ui.painter(),
                    icon_rect,
                    st::info_peer_badge.premium,
                    &resolver,
                    None,
                );
            }
        }

        // Status (`infoProfileCover.status`) centered at `infoProfileTopBarStatusTop`.
        let status_fg = if peer.is_online && ink.edge.is_none() {
            colors.color("windowActiveTextFg")
        } else {
            ink.status
        };
        let status_text = if is_bookmark {
            String::new()
        } else {
            peer.status.clone()
        };
        let rating = look.and_then(|look| look.rating_level);
        let shift = rating.map_or(0.0, |_| rating_width());
        let status = ui.painter().text(
            Pos2::new(
                rect.center().x + shift / 2.0,
                rect.min.y + px(st::info_profile_top_bar_status_top),
            ),
            Align2::CENTER_TOP,
            status_text,
            FontId::new(font_id_from_style(st::normal_font).size, family_regular()),
            status_fg,
        );
        if let Some(level) = rating {
            let at = Pos2::new(status.left() - shift, status.top());
            let shape = paint_rating(ui.painter(), at, level, ink.edge, colors);
            let id = ui.make_persistent_id(("info_cover_rating", peer.id.0));
            let name = tr::lng_boost_level(i64::from(level));
            let resp = ui.interact(shape, id, Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.on_hover_text(&name).clicked() {
                action = Some(CoverAction::Rating);
            }
        }

        // Action buttons (`infoProfileTopBarActionButtonsPadding`, `...ButtonsSpace`).
        if !buttons.is_empty() {
            let pad = st::info_profile_top_bar_action_buttons_padding;
            let size = px(st::info_profile_top_bar_action_button_size);
            let space = px(st::info_profile_top_bar_action_buttons_space);
            let left = rect.min.x + px(pad.left);
            let avail = (width - px(pad.left) - px(pad.right)).max(60.0);
            let count = buttons.len() as f32;
            let button_w = ((avail - space * (count - 1.0)) / count).floor().max(40.0);
            let top = rect.max.y - px(pad.bottom) - size;
            for (idx, button) in buttons.iter().enumerate() {
                let r = Rect::from_min_size(
                    Pos2::new(left + idx as f32 * (button_w + space), top),
                    Vec2::new(button_w, size),
                );
                let resp =
                    paint_action_button(ui, r, *button, peer.muted, (idx, ink.button), colors);
                if resp.clicked() && *button == CoverButton::More {
                    action = Some(CoverAction::MoreMenu {
                        anchor: r.right_bottom() + Vec2::new(0.0, ACTION_MENU_SKIP),
                    });
                } else if resp.clicked() {
                    action = Some(CoverAction::Button(*button));
                } else if resp.secondary_clicked() && *button == CoverButton::Mute {
                    action = Some(CoverAction::MuteMenu {
                        anchor: Pos2::new(r.min.x, r.max.y + ACTION_MENU_SKIP),
                    });
                }
            }
        }

        if let Some(effect) = birthday_effect
            && effect.is_active()
        {
            effect.paint(
                ui.painter(),
                rect,
                av_rect,
                colors.color("windowActiveTextFg"),
            );
            ui.ctx().request_repaint();
        }

        // `Info::Profile::BalancePill` (`info_profile_balance_pill.cpp`) below the buttons.
        if let Some(bal) = balance
            && (bal.ton_nanos > 0 || bal.stars_balance > 0)
        {
            ui.horizontal(|ui| {
                ui.add_space(px(st::info_profile_top_bar_action_buttons_padding.left));
                if let Some(click) = ProfileBalancePill::show(ui, bal, colors) {
                    action = Some(CoverAction::BalancePillClicked(click));
                }
            });
            ui.add_space(4.0);
        }

        action
    }
}

/// Gap between a button and its menu.
const ACTION_MENU_SKIP: f32 = st::info_profile_top_bar_action_menu_skip.0 as f32;

/// Paints one `TopBarActionButton` (`boxRadius` card, 23 px icon at `IconTop`, 11 px label at
/// `TextTop`): `boxBg` at 84% over the cover, with `infoProfileTopBarActionButtonShadow` in Day
/// only (`TopBar::mapActionStyle`).
fn paint_action_button(
    ui: &mut Ui,
    rect: Rect,
    button: CoverButton,
    muted: bool,
    (idx, over_colors): (usize, Option<(Color32, Color32)>),
    colors: &dyn Colors,
) -> egui::Response {
    let label = button.label(muted);
    let resp = ui.interact(
        rect,
        ui.make_persistent_id(("info_cover_action", idx)),
        Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let radius = px(st::box_radius);
    let window_bg = colors.color("windowBg");
    let night =
        u32::from(window_bg.r()) + u32::from(window_bg.g()) + u32::from(window_bg.b()) < 384;
    if !night && over_colors.is_none() {
        ui.painter().rect_filled(
            rect.expand(1.0),
            CornerRadius::same((radius + 1.0) as u8),
            Color32::from_black_alpha(18),
        );
        ui.painter().rect_filled(
            rect.expand(0.5),
            CornerRadius::same((radius + 0.5) as u8),
            Color32::from_black_alpha(22),
        );
    }
    // `boxBg` at `1 - infoProfileTopBarActionButtonBgOpacity` in both themes, over the plain cover:
    // the shadow is only around the button.
    let bg = over_colors.map_or_else(
        || {
            let opacity = st::info_profile_top_bar_action_button_bg_opacity as f32;
            let cover = colors.color("boxDividerBg");
            colors.color("boxBg").lerp_to_gamma(cover, opacity)
        },
        |(bg, _)| bg,
    );
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius as u8), bg);
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(radius as u8),
            colors.color("windowBgRipple").gamma_multiply(0.5),
        );
    }
    let fg = over_colors.map_or_else(|| colors.color("windowBoldFg"), |(_, fg)| fg);
    let icon_size = px(st::info_profile_top_bar_action_button_icon_size);
    let icon_rect = Rect::from_min_size(
        Pos2::new(
            rect.center().x - icon_size * 0.5,
            rect.min.y + px(st::info_profile_top_bar_action_button_icon_top),
        ),
        Vec2::splat(icon_size),
    );
    paint_style_icon(
        ui.painter(),
        icon_rect,
        button.icon(muted),
        &ColorsResolver(colors),
        Some(fg),
    );
    let label_font = FontId::new(
        px(st::info_profile_top_bar_action_button_font.size),
        family_regular(),
    );
    let pad = px(st::info_profile_top_bar_action_button_text_padding);
    let clip = Rect::from_min_max(
        Pos2::new(rect.min.x + pad, rect.min.y),
        Pos2::new(rect.max.x - pad, rect.max.y),
    );
    ui.painter().with_clip_rect(clip).text(
        Pos2::new(
            rect.center().x,
            rect.min.y + px(st::info_profile_top_bar_action_button_text_top),
        ),
        Align2::CENTER_TOP,
        label,
        label_font,
        fg,
    );
    resp
}
