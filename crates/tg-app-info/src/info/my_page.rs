//! "My Profile" (`Info::Stories::MakeMyProfile`: `info/stories/info_stories_widget.cpp`,
//! `info_stories_inner_widget.cpp`, `info/profile/info_profile_top_bar_my_profile.cpp`): the cover
//! with one's photo and name, what others read about one, gifts, archived posts and the posts with
//! their albums.
//!
//! The own account opened as a person, from a mention or a list of members, is
//! [`InfoSection::Profile`]; its rows that others do not have are here too.

use std::collections::BTreeSet;

use egui::{Color32, CornerRadius, Pos2, Rect, ScrollArea, Sense, Ui, Vec2};
use tg_app_core::core_types::video_userpic::{
    DialogVideoUserpic, VideoUserpicFetch, VideoUserpicState,
};
use tg_app_core::history::backend::ListState;
use tg_app_core::info::own_profile::OwnProfile;
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;
use tg_ui::widgets::menu::MenuItem;

use crate::info::actions::{
    CountRow, DetailOptions, INFO_SECTION_SKIP, ProfileAction, ProfileActionsView, count_row,
    info_multiline_row, info_value_row,
};
use crate::info::backend::{InfoBackend, ProfileStoriesPage, STILL_LOADING};
use crate::info::cover::{CoverAction, CoverButton, CoverFace, ProfileCover};
use crate::info::cover_extras::{CoverGifts, RatingBox};
use crate::info::hours::{HoursNow, hours_now};
use crate::info::media::shared_media_thumb_texture;
use crate::info::peer_gifts::{now_unix, open_deal};
use crate::info::profile_work::Card;
use crate::info::story_acts::{StoryActs, StoryList};
use crate::info::story_grid::{
    AlbumRights, AlbumTabsAction, album_tabs, bottom_button, centered_note, list_note, story_grid,
};
use crate::info::wrap_widget::{
    InfoSection, InfoWrapEvent, InfoWrapWidget, PageExtent, block_separator,
};

/// Stories asked for at once.
pub(super) const STORIES_PAGE: i32 = 50;
/// The next page is asked for this far from the end.
const PRELOAD: f32 = 600.0;
/// `kStoriesAlbumTitleLimit`: letters in the name of an album.
pub(super) const ALBUM_NAME_MAX: usize = 12;

/// The name of an album that is written now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AlbumNameDraft {
    /// The album that gets another name; `None`: a new one.
    pub album: Option<i32>,
    /// The name.
    pub text: String,
    /// Why it was refused.
    pub error: Option<String>,
}

/// Stories that are chosen for an album.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AlbumChoice {
    chosen: BTreeSet<i32>,
    /// What was in the album; `None` until the list is here.
    before: Option<BTreeSet<i32>>,
}

/// What the pages of the own account keep between the frames.
#[derive(Debug, Default)]
pub(super) struct OwnPage {
    /// The album that is shown.
    pub album: Option<i32>,
    /// The album that was just made: the list that is shown may not have it yet.
    pub new_album: Option<i32>,
    /// Pages of stories that are shown.
    pages: usize,
    phone_shown: bool,
    hours_open: bool,
    hours_mine: bool,
    pub choice: AlbumChoice,
    pub album_name: Option<AlbumNameDraft>,
    /// The album that is asked about before it is deleted.
    pub delete_album: Option<i32>,
    /// Why the last change of an album was refused.
    pub card_error: Option<String>,
    /// What is done with the posts and albums.
    pub acts: StoryActs,
    /// Scroll to the posts (`checkHighlightControl("my-profile/posts")`).
    pub show_posts: bool,
    video: DialogVideoUserpic,
    cover_gifts: CoverGifts,
    rating_box: Option<RatingBox>,
    /// There are no posts and no album is open: the page has no button at its bottom.
    is_empty: bool,
}

/// The buttons under the name (`TopBar::setupMyProfileActions`).
const BUTTONS: [CoverButton; 3] = [
    CoverButton::SetPhoto,
    CoverButton::AddStory,
    CoverButton::EditInfo,
];

/// The menu of the page.
pub(super) fn menu(has_photo_ref: bool) -> Vec<MenuItem> {
    let action = |id: &str, text: String| MenuItem::action(id, text);
    let mut delete = action(
        "profile:delete_own_photo",
        "Delete Profile Photo".to_owned(),
    );
    if !has_photo_ref {
        delete = delete.disabled();
    }
    vec![
        action("own:edit", tr::lng_profile_action_short_edit_info()),
        action("own:photo", tr::lng_profile_set_photo_for()),
        action("emoji_userpic", tr::lng_attach_profile_emoji()),
        action("own:color", tr::lng_settings_theme_name_color()),
        action("own:channel", tr::lng_info_personal_channel_label()),
        action("own:status", tr::lng_menu_set_status()),
        action("edit_username", tr::lng_username_title()),
        action("qr_code", tr::lng_group_invite_context_qr()),
        action("share_peer", crate::info::strings::MENU_SHARE.to_owned()),
        MenuItem::Separator,
        action(
            "profile:saved_music",
            tg_lang::tr::lng_settings_saved_music_privacy(),
        ),
        action("own:archive", tr::lng_stories_profile_archive_button()),
        MenuItem::Separator,
        delete.attention(),
    ]
}

/// Where a click on the address goes (`LocationClickHandler::Url`).
fn map_link(lat: f64, lon: f64) -> String {
    format!("https://maps.google.com/maps?q={lat},{lon}&ll={lat},{lon}&z=16")
}

/// The clock of the reader: seconds since Monday 0:00 and the offset from UTC.
fn local_week_time() -> (i32, i32) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let offset = tg_history::datetime::local_utc_offset_secs(now);
    // 1970-01-01 was a Thursday.
    let week = (now + i64::from(offset) + 3 * 86_400).rem_euclid(7 * 86_400);
    (i32::try_from(week).unwrap_or(0), offset)
}

impl InfoWrapWidget {
    /// Shows "My Profile" as the first page.
    pub fn show_my_profile_root(&mut self, peer_id: PeerId) {
        self.set_root(InfoSection::MyProfile { peer_id });
    }

    /// Shows the page of Saved Messages as the first one.
    pub fn show_saved_messages_root(&mut self, peer_id: PeerId) {
        self.set_root(InfoSection::SavedMessages { peer_id });
    }

    /// Goes to a part of "My Profile" (`tg://settings/my-profile/…`).
    pub fn open_my_profile_part(&mut self, part: MyProfilePart) {
        let peer_id = self.current_section().peer_id();
        match part {
            MyProfilePart::Posts => self.own.show_posts = true,
            MyProfilePart::NewAlbum => {
                self.own.show_posts = true;
                self.clear_inline_drafts();
                self.own.album_name = Some(AlbumNameDraft::default());
            }
            MyProfilePart::Archive => self.push_section(InfoSection::Stories {
                peer_id,
                archive: true,
            }),
            MyProfilePart::Gifts => self.push_section(InfoSection::PeerGifts { peer_id }),
        }
    }

    /// The whole page under its floating top bar.
    pub(super) fn show_my_profile(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let Some(own) = backend.own_profile() else {
            list_note(ui, STILL_LOADING, "", colors);
            return;
        };
        let area = ui.max_rect();
        let depth = self.back_stack_len();
        let mut end_of_list = false;
        let out = ScrollArea::vertical()
            .id_salt(("tg_info_my_profile", peer_id.0, depth))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.own_cover(ui, &own, &BUTTONS, backend, colors, events);
                self.show_cards(ui, backend, colors, events);
                let blocks_top = ui.cursor().min.y;
                self.own_details(ui, &own, backend, colors, events);
                self.own_buttons(ui, &own, blocks_top, backend, colors, events);
                end_of_list = self.own_posts(ui, &own, backend, colors, events);
            });
        self.extent = Some(PageExtent {
            height: out.content_size.y,
            scrolled: out.state.clamped_offset().y,
        });
        let rest = out.content_size.y - out.state.clamped_offset().y - out.inner_rect.height();
        if rest < PRELOAD && !end_of_list {
            self.own.pages += 1;
        }
        // `Widget::refreshBottom`: for all stories "Add a post", for an album "Add Stories".
        let reveal = tg_ui::style::px(st::stories_bottom_button_reveal_after);
        let is_near = rest <= reveal && !self.is_card_open() && !self.own.is_empty;
        let text = if self.own.album.is_some() {
            tr::lng_stories_album_add_button()
        } else {
            tr::lng_stories_profile_add_post()
        };
        if bottom_button(ui, area, &text, is_near, colors) {
            match self.own.album {
                Some(album) => self.choose_stories(peer_id, album),
                None => events.push(InfoWrapEvent::ComposeStory),
            }
        }
    }

    /// The cover with the own photo, colours and ring.
    pub(super) fn own_cover(
        &mut self,
        ui: &mut Ui,
        own: &OwnProfile,
        buttons: &[CoverButton],
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let peer = &own.profile;
        let photo = self.resolve_active_profile_photo_ref(&*backend, peer.id);
        let balance = backend.peer_profile_balance(peer.id);
        self.sync_own_video(own, &*backend);
        self.own.cover_gifts.sync(ui.ctx(), peer.id, backend);
        let mut effect = self.take_birthday_effect(ui, peer);
        let corners = self.top_corners();
        let face = CoverFace {
            look: &own.look,
            video: Some(&mut self.own.video),
            gifts: &self.own.cover_gifts.gifts,
        };
        let action = ProfileCover::show_face(
            ui,
            peer,
            colors,
            effect.as_mut(),
            balance.as_ref(),
            photo.is_some(),
            buttons,
            Some(face),
            corners,
        );
        self.put_birthday_effect(effect);
        if let Some(rating) = &mut self.own.rating_box
            && !rating.show(ui.ctx(), now_unix() as i32, colors)
        {
            self.own.rating_box = None;
        }
        let Some(action) = action else {
            return;
        };
        match action {
            CoverAction::AvatarClicked if !own.look.story_ring.is_empty() => {
                events.push(InfoWrapEvent::OpenPeerStories(peer.id));
            }
            CoverAction::AvatarClicked | CoverAction::OpenPhoto if own.has_photo => {
                events.push(InfoWrapEvent::OpenProfilePhoto(peer.id));
            }
            CoverAction::AvatarClicked => events.push(InfoWrapEvent::OpenPhotoCrop(peer.id)),
            CoverAction::Rating => self.own.rating_box = own.look.rating.map(RatingBox::new),
            CoverAction::Gift(index) => {
                let gift = self.own.cover_gifts.gifts.get(index);
                events.extend(gift.and_then(open_deal));
            }
            action => self.handle_cover_action(action, peer, photo, backend, events),
        }
    }

    /// `TopBar::updateVideoUserpic`.
    fn sync_own_video(&mut self, own: &OwnProfile, backend: &dyn InfoBackend) {
        let video = &mut self.own.video;
        video.sync_photo_id(own.look.video_photo_id);
        let Some(photo_id) = own.look.video_photo_id else {
            return;
        };
        if video.state() == VideoUserpicState::Loading {
            match backend.profile_video_frames(own.profile.id, photo_id) {
                VideoUserpicFetch::Pending => {}
                VideoUserpicFetch::Ready(frames) => video.set_decoded_frames(frames),
                VideoUserpicFetch::Failed => video.mark_bad(),
            }
        }
    }

    /// The personal channel and the lines about oneself (`DetailsFiller::buildBlocks`): phone, bio,
    /// usernames, birthday, business hours, note and address.
    pub(super) fn own_details(
        &mut self,
        ui: &mut Ui,
        own: &OwnProfile,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let peer = &own.profile;
        match own.state {
            ListState::Ready => {}
            ListState::Loading => list_note(ui, STILL_LOADING, "", colors),
            ListState::Failed => list_note(ui, "", "Your profile could not be loaded.", colors),
        }
        // Without a channel there is no row: the menu opens the choice.
        if self.personal_channel_picker_open || backend.personal_channel(peer.id).is_some() {
            self.show_personal_channel(ui, peer, backend, colors, events);
        }
        let has_phone = peer.phone.as_deref().is_some_and(|phone| !phone.is_empty());
        let options = DetailOptions {
            phone_covered: own.phone_hidden && !self.own.phone_shown,
            phone_hidden: Some(own.phone_hidden),
            username_qr: true,
            // `phoneQr`: without a username the code has the phone.
            phone_qr: has_phone && peer.primary_username().is_none(),
            view_channel: false,
        };
        let today = self.today();
        match ProfileActionsView::show_details(ui, peer, &options, today, colors) {
            Some(ProfileAction::ShowPhone) => self.own.phone_shown = true,
            Some(ProfileAction::CoverPhone(covered)) => {
                self.own.phone_shown = false;
                backend.cover_own_phone(covered);
            }
            Some(action) => self.handle_profile_action(action, peer, backend, events),
            None => {}
        }
        let (now, offset) = local_week_time();
        let hours = own.hours.as_ref();
        if let Some(hours) = hours.and_then(|h| hours_now(h, now, offset, self.own.hours_mine)) {
            self.show_hours(ui, &hours, colors);
            // It opens and closes while the page is open.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(30));
        }
        if !own.note.trim().is_empty() {
            let label = tr::lng_info_notes_label();
            info_multiline_row(ui, &own.note, &label, colors);
        }
        if let Some(place) = own.location.as_ref().filter(|place| place.is_set()) {
            let address = place
                .address
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let label = tr::lng_info_location_label();
            let is_link = place.point.is_some();
            if info_value_row(ui, &address, &label, is_link, colors)
                && let Some(point) = &place.point
            {
                events.push(InfoWrapEvent::OpenUrl(map_link(point.lat, point.lon)));
            }
        }
    }

    /// `CreateWorkingHours`: one line, and the week after a click.
    fn show_hours(&mut self, ui: &mut Ui, hours: &HoursNow, colors: &dyn Colors) {
        // `infoProfileLabeledPadding`, `infoHoursDaySkip`.
        const LEFT: f32 = 23.0;
        const RIGHT: f32 = 20.0;
        const LINE: f32 = 19.0;
        const DAY_SKIP: f32 = 6.0;
        let font = font_id_from_style(st::normal_font);
        let week: &[(String, String)] = if self.own.hours_open {
            &hours.week
        } else {
            &[]
        };
        let lines = |text: &str| text.lines().count().max(1) as f32;
        let first = if self.own.hours_open {
            &hours.today
        } else {
            &hours.when
        };
        let days: f32 = week.iter().map(|(_, h)| lines(h) * LINE + DAY_SKIP).sum();
        let height = 9.0 + lines(first) * LINE + 2.0 + LINE + days + 7.0;
        let size = Vec2::new(ui.available_width(), height);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let (state, ink) = if hours.is_open {
            (tr::lng_info_work_open(), "boxTextFgGood")
        } else {
            (tr::lng_info_work_closed(), "boxTextFgError")
        };
        let label = tr::lng_info_hours_label();
        resp.widget_info(|| {
            let name = format!("{label}: {state}, {first}");
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        if resp.hovered() {
            let over = colors.color("windowBgOver");
            ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
        }
        let painter = ui.painter();
        let (left, right) = (rect.left() + LEFT, rect.right() - RIGHT);
        let (dark, grey) = (colors.color("windowFg"), colors.color("windowSubTextFg"));
        let mut top = rect.top() + 9.0;
        let line = |top: f32, name: &str, text: &str, ink: Color32, edge: f32| {
            let at = Pos2::new(left, top);
            painter.text(at, egui::Align2::LEFT_TOP, name, font.clone(), ink);
            for (i, part) in text.lines().enumerate() {
                let at = Pos2::new(edge, top + i as f32 * LINE);
                painter.text(at, egui::Align2::RIGHT_TOP, part, font.clone(), dark);
            }
        };
        line(top, &state, first, colors.color(ink), right - 16.0);
        let arrow = Pos2::new(right - 5.0, top + LINE / 2.0);
        let turn = if self.own.hours_open { -1.0 } else { 1.0 };
        let points = [(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)];
        let points = points.map(|(x, y)| arrow + Vec2::new(x, y * turn)).to_vec();
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, dark)));
        top += lines(first) * LINE + 2.0;
        line(top, &label, "", grey, right);
        let label_top = top;
        top += LINE;
        for (day, text) in week {
            top += DAY_SKIP;
            line(top, day, text, dark, right - 16.0);
            top += lines(text) * LINE;
        }
        let mut switched = false;
        if hours.can_switch {
            let text = if self.own.hours_mine {
                tr::lng_info_hours_my_time()
            } else {
                tr::lng_info_hours_local_time()
            };
            let blue = colors.color("windowActiveTextFg");
            let galley = painter.layout_no_wrap(text.clone(), font.clone(), blue);
            let at = Pos2::new(right - galley.size().x, label_top);
            let link = Rect::from_min_size(at, galley.size());
            painter.galley(at, galley, blue);
            let id = ui.make_persistent_id("own_hours_time");
            let link = ui.interact(link, id, Sense::click());
            link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
            switched = link.clicked();
        }
        if switched {
            self.own.hours_mine = !self.own.hours_mine;
            self.own.hours_open = true;
        } else if resp.clicked() {
            self.own.hours_open = !self.own.hours_open;
        }
    }

    /// Gifts, archived posts and the active stories (`InnerWidget::createProfileTop`).
    fn own_buttons(
        &mut self,
        ui: &mut Ui,
        own: &OwnProfile,
        blocks_top: f32,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let peer_id = own.profile.id;
        let archived = backend.peer_stories_archive(peer_id, 0, STORIES_PAGE);
        let archived = archived.map_or(0, |page| page.total_count.max(0));
        if own.gifts_count == 0 && archived == 0 && own.active_stories.is_empty() {
            ui.add_space(INFO_SECTION_SKIP);
            return;
        }
        block_separator(ui, blocks_top, colors);
        let row = |ui: &mut Ui, icon, label: String, count: i32| {
            let count = (count > 0).then(|| count.to_string());
            let row = CountRow {
                icon,
                label: &label,
                count: count.as_deref(),
            };
            count_row(ui, &row, colors)
        };
        let gifts = i32::try_from(own.gifts_count).unwrap_or(i32::MAX);
        let gift_icon = st::info_icon_media_gifts;
        if gifts > 0 && row(ui, gift_icon, tr::lng_peer_gifts_title(), gifts).clicked() {
            self.push_section(InfoSection::PeerGifts { peer_id });
        }
        let archive_icon = st::info_icon_media_stories_archive;
        let archive_text = tr::lng_stories_profile_archive_button();
        if archived > 0 && row(ui, archive_icon, archive_text, archived).clicked() {
            self.push_section(InfoSection::Stories {
                peer_id,
                archive: true,
            });
        }
        if !own.active_stories.is_empty() {
            let icon = st::info_icon_media_stories_recent;
            let resp = row(ui, icon, tr::lng_stories_profile_recent_button(), 0);
            paint_recent(ui, resp.rect, peer_id, &own.active_stories, backend, colors);
            if resp.clicked() {
                events.push(InfoWrapEvent::OpenPeerStories(peer_id));
            }
        }
        ui.add_space(INFO_SECTION_SKIP);
    }

    /// The albums and the posts. Returns whether all of them are shown.
    fn own_posts(
        &mut self,
        ui: &mut Ui,
        own: &OwnProfile,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) -> bool {
        let peer_id = own.profile.id;
        let albums = backend.peer_story_albums(peer_id);
        if let (Some(id), Ok(albums)) = (self.own.album, &albums) {
            let is_new = self.own.new_album == Some(id);
            match albums.iter().any(|a| a.album_id == id) {
                true if is_new => self.own.new_album = None,
                // It was deleted, here or on another device.
                false if !is_new => self.own.album = None,
                _ => {}
            }
        }
        let mut albums = albums.unwrap_or_default();
        self.own.acts.sort_albums(&mut albums);
        let archive = backend.peer_stories_archive(peer_id, 0, STORIES_PAGE);
        let can_add = archive.is_ok_and(|page| page.total_count > 0);
        let top = ui.cursor().min;
        if std::mem::take(&mut self.own.show_posts) {
            let line = Rect::from_min_size(top, Vec2::new(ui.available_width(), 1.0));
            ui.scroll_to_rect(line, Some(egui::Align::TOP));
        }
        let selected = self.own.album;
        let username = own.profile.primary_username().map(str::to_owned);
        let can = AlbumRights {
            edit: true,
            add: can_add,
            share: username.is_some(),
            reorder: self.own.acts.reorders_albums,
        };
        let mut drag = self.own.acts.album_drag.take();
        let clicked = album_tabs(ui, &albums, selected, can, &mut drag, colors);
        self.own.acts.album_drag = drag;
        match clicked {
            Some(AlbumTabsAction::Share(album)) => {
                let name = username.unwrap_or_default();
                events.push(InfoWrapEvent::OpenShare {
                    from_peer: None,
                    message_ids: Vec::new(),
                    share_link: Some(format!("https://t.me/{name}/a/{album}")),
                });
            }
            Some(AlbumTabsAction::Reorder(on)) => self.own.acts.reorders_albums = on,
            Some(AlbumTabsAction::Dropped(drag)) => {
                self.album_dropped(drag, &albums, peer_id, backend);
            }
            Some(AlbumTabsAction::Select(album)) => {
                self.own.album = album;
                self.own.pages = 1;
            }
            Some(AlbumTabsAction::Add) => {
                self.clear_inline_drafts();
                self.own.album_name = Some(AlbumNameDraft::default());
            }
            Some(AlbumTabsAction::Rename(album)) => {
                self.clear_inline_drafts();
                let old = albums.iter().find(|a| a.album_id == album);
                self.own.album_name = Some(AlbumNameDraft {
                    album: Some(album),
                    text: old.map(|a| a.title.clone()).unwrap_or_default(),
                    error: None,
                });
            }
            Some(AlbumTabsAction::Delete(album)) => {
                self.clear_inline_drafts();
                self.own.delete_album = Some(album);
            }
            Some(AlbumTabsAction::AddStories(album)) => self.choose_stories(peer_id, album),
            None => {}
        }
        self.show_album_cards(ui, peer_id, backend, colors);
        let album = self.own.album;
        let page = self.loaded_stories(|offset, last| match album {
            Some(album) => backend.peer_album_stories(peer_id, album, offset, STORIES_PAGE),
            None => backend.peer_pinned_stories(peer_id, last, STORIES_PAGE),
        });
        let (page, is_whole) = match page {
            Ok(page) => page,
            Err(why) => {
                list_note(ui, &why, "The stories could not be loaded.", colors);
                return true;
            }
        };
        self.own.is_empty = page.stories.is_empty() && album.is_none();
        if self.own.is_empty {
            centered_note(ui, &tr::lng_stories_empty(), colors);
            return true;
        }
        if page.stories.is_empty() {
            if let Some(album) = album {
                self.empty_album(ui, peer_id, album, can_add, colors);
            }
            // Room for the button.
            ui.add_space(64.0);
            return true;
        }
        ui.add_space(2.0);
        let list = album.map_or(StoryList::Posts, StoryList::Album);
        self.show_stories(ui, peer_id, list, page.stories, backend, colors, events);
        ui.add_space(64.0);
        is_whole
    }

    /// The pages that are here one after another, and whether that is all. `ask` gets the number of
    /// stories before the page and the last id of them.
    fn loaded_stories(
        &mut self,
        ask: impl Fn(i32, i32) -> Result<ProfileStoriesPage, String>,
    ) -> Result<(ProfileStoriesPage, bool), String> {
        self.own.pages = self.own.pages.max(1);
        let mut all = ask(0, 0)?;
        let mut asked = 1;
        loop {
            let have = i32::try_from(all.stories.len()).unwrap_or(i32::MAX);
            if have >= all.total_count {
                self.own.pages = asked;
                return Ok((all, true));
            }
            if asked >= self.own.pages {
                return Ok((all, false));
            }
            let last = all.stories.last().map_or(0, |story| story.id);
            let Ok(next) = ask(have, last) else {
                // On its way; the next frame asks for the same page.
                self.own.pages = asked;
                return Ok((all, false));
            };
            let known: BTreeSet<i32> = all.stories.iter().map(|story| story.id).collect();
            let fresh = next.stories.into_iter().filter(|s| !known.contains(&s.id));
            let before = all.stories.len();
            all.stories.extend(fresh);
            asked += 1;
            if all.stories.len() == before {
                self.own.pages = asked;
                return Ok((all, true));
            }
        }
    }

    /// `InnerWidget::refreshEmpty` for an album.
    fn empty_album(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        album: i32,
        can_add: bool,
        colors: &dyn Colors,
    ) {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            let title = egui::RichText::new(tr::lng_stories_album_empty_title())
                .font(font_id_from_style(st::semibold_font))
                .color(colors.color("windowBoldFg"));
            ui.label(title);
            ui.add_space(8.0);
            let text = egui::RichText::new(tr::lng_stories_album_empty_text())
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowSubTextFg"));
            ui.label(text);
            ui.add_space(24.0);
            let text = tr::lng_stories_album_add_button();
            if can_add && ui.button(text).clicked() {
                self.choose_stories(peer_id, album);
            }
        });
    }

    /// Opens the archive to choose stories for `album` (`InnerWidget::editAlbumStories`).
    fn choose_stories(&mut self, peer_id: PeerId, album_id: i32) {
        self.clear_inline_drafts();
        self.own.choice = AlbumChoice::default();
        self.push_section(InfoSection::AlbumStories { peer_id, album_id });
    }

    /// The archive with marks (`EditAlbumBox`), and what saves them.
    pub(super) fn show_album_choice(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        album: i32,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) {
        let page = self
            .loaded_stories(|_, last| backend.peer_stories_archive(peer_id, last, STORIES_PAGE));
        let (page, _) = match page {
            Ok(page) => page,
            Err(why) => {
                list_note(ui, &why, "The stories could not be loaded.", colors);
                return;
            }
        };
        let choice = &mut self.own.choice;
        let known = choice.before.get_or_insert_with(|| {
            let of_album = page.stories.iter().filter(|s| s.album_ids.contains(&album));
            let before: BTreeSet<i32> = of_album.map(|story| story.id).collect();
            choice.chosen.clone_from(&before);
            before
        });
        // Stories of a later page that are in the album.
        for story in &page.stories {
            if story.album_ids.contains(&album) && known.insert(story.id) {
                choice.chosen.insert(story.id);
            }
        }
        let add: Vec<i32> = choice.chosen.difference(known).copied().collect();
        let remove: Vec<i32> = known.difference(&choice.chosen).copied().collect();
        let is_busy = self.is_card_busy();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            let text = if !add.is_empty() && remove.is_empty() {
                tr::lng_stories_album_add_button()
            } else {
                tr::lng_settings_save()
            };
            let has_changes = !add.is_empty() || !remove.is_empty();
            let button = egui::Button::new(text);
            if ui.add_enabled(has_changes && !is_busy, button).clicked() {
                self.save_album_choice(peer_id, album, add, remove, backend);
            }
            if is_busy {
                ui.spinner();
            }
        });
        if let Some(error) = self.own.card_error.clone() {
            let ink = colors.color("boxTextFgError");
            ui.colored_label(ink, error);
        }
        ui.add_space(8.0);
        let chosen = self.own.choice.chosen.clone();
        let stories = &page.stories;
        let clicked = story_grid(ui, peer_id, stories, Some(&chosen), &*backend, colors);
        if let Some(id) = clicked.filter(|_| !is_busy)
            && !self.own.choice.chosen.remove(&id)
        {
            self.own.choice.chosen.insert(id);
        }
        ui.add_space(16.0);
        let left = ui.clip_rect().bottom() - ui.cursor().min.y;
        if left > -PRELOAD {
            self.own.pages += 1;
        }
    }
}

/// The parts of "My Profile" a link opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MyProfilePart {
    /// `my-profile/posts`.
    Posts,
    /// `my-profile/posts/add-album`.
    NewAlbum,
    /// `my-profile/archived-posts`.
    Archive,
    /// `my-profile/gifts`.
    Gifts,
}

/// The little round previews of the active stories (`InnerWidget::makeRecentButton`).
fn paint_recent(
    ui: &Ui,
    row: Rect,
    peer_id: PeerId,
    stories: &[i32],
    backend: &dyn InfoBackend,
    colors: &dyn Colors,
) {
    const SHOWN: usize = 3;
    const SIDE: f32 = 20.0;
    const STEP: f32 = 14.0;
    let shown = stories.len().min(SHOWN);
    let from = row.right() - 22.0 - SIDE / 2.0 - STEP * (shown - 1) as f32;
    // The newest one is on the left, over the others.
    for (i, id) in stories.iter().rev().take(shown).enumerate().rev() {
        let center = Pos2::new(from + i as f32 * STEP, row.center().y);
        let painter = ui.painter();
        painter.circle_filled(center, SIDE / 2.0 + 2.0, colors.color("windowBg"));
        let thumb = backend.story_thumb(peer_id, *id);
        let side = Vec2::splat(SIDE);
        let circle = Rect::from_center_size(center, side);
        if let Some((texture, uv)) = shared_media_thumb_texture(ui.ctx(), *id, &thumb) {
            let round = CornerRadius::same((SIDE / 2.0) as u8);
            let shape = egui::epaint::RectShape::filled(circle, round, Color32::WHITE)
                .with_texture(texture, uv);
            painter.add(shape);
        } else {
            let grey = colors.color("windowBgRipple");
            painter.circle_filled(center, SIDE / 2.0, grey);
        }
    }
}

/// The cards about albums.
impl InfoWrapWidget {
    /// The name of an album (`NewAlbumBox`, `EditAlbumNameBox`), and the question before one is
    /// deleted.
    fn show_album_cards(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) {
        let is_busy = self.is_card_busy();
        let frame = || {
            egui::Frame::NONE
                .fill(colors.color("windowBgOver"))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(12))
                .outer_margin(egui::Margin::symmetric(12, 6))
        };
        let bold = |text: String| {
            egui::RichText::new(text)
                .font(font_id_from_style(st::semibold_font))
                .color(colors.color("windowBoldFg"))
        };
        let plain = |text: String| {
            egui::RichText::new(text)
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowSubTextFg"))
        };
        if let Some(mut draft) = self.own.album_name.take() {
            let (mut save, mut cancel) = (false, false);
            frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let is_new = draft.album.is_none();
                ui.label(bold(if is_new {
                    tr::lng_stories_album_new_title()
                } else {
                    tr::lng_stories_album_edit()
                }));
                if is_new {
                    ui.label(plain(tr::lng_stories_album_new_text()));
                }
                let field = egui::TextEdit::singleline(&mut draft.text)
                    .hint_text(tr::lng_stories_album_new_ph())
                    .char_limit(ALBUM_NAME_MAX)
                    .desired_width(f32::INFINITY);
                let resp = ui.add_enabled(!is_busy, field);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if let Some(error) = &draft.error {
                    ui.colored_label(colors.color("boxTextFgError"), error);
                }
                ui.horizontal(|ui| {
                    let text = if is_new {
                        tr::lng_stories_album_new_create()
                    } else {
                        tr::lng_settings_save()
                    };
                    let can_save = !draft.text.trim().is_empty() && !is_busy;
                    let button = ui.add_enabled(can_save, egui::Button::new(text));
                    save = button.clicked() || (enter && can_save);
                    cancel = ui.button(tr::lng_cancel()).clicked();
                    if is_busy {
                        ui.spinner();
                    }
                });
            });
            let name = draft.text.trim().to_owned();
            let album = draft.album;
            if cancel {
                self.card_closed();
            } else {
                self.own.album_name = Some(draft);
            }
            if save {
                match album {
                    None => self.ask_new_album(backend, peer_id, name),
                    Some(album) => {
                        self.ask_card(Card::AlbumName, backend, peer_id, move |backend| {
                            backend
                                .update_story_album(peer_id, album, Some(&name), &[], &[])
                                .map(|()| format!("Album renamed to \"{name}\""))
                        });
                    }
                }
            }
        }
        if let Some(album) = self.own.delete_album {
            let (mut delete, mut cancel) = (false, false);
            frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(bold(tr::lng_stories_album_delete()));
                ui.label(plain(tr::lng_stories_album_delete_sure()));
                if let Some(error) = &self.own.card_error {
                    ui.colored_label(colors.color("boxTextFgError"), error);
                }
                ui.horizontal(|ui| {
                    let text = tr::lng_stories_album_delete_button();
                    let text = egui::RichText::new(text).color(colors.color("attentionButtonFg"));
                    delete = ui.add_enabled(!is_busy, egui::Button::new(text)).clicked();
                    cancel = ui.button(tr::lng_cancel()).clicked();
                });
            });
            if cancel {
                self.card_closed();
                self.own.delete_album = None;
            } else if delete {
                self.ask_card(Card::DeleteAlbum, backend, peer_id, move |backend| {
                    let answer = backend.delete_story_album(peer_id, album);
                    answer.map(|()| "Album deleted".to_owned())
                });
            }
        }
    }

    fn save_album_choice(
        &mut self,
        peer_id: PeerId,
        album: i32,
        add: Vec<i32>,
        remove: Vec<i32>,
        backend: &mut dyn InfoBackend,
    ) {
        self.ask_card(Card::AlbumStories, backend, peer_id, move |backend| {
            backend
                .update_story_album(peer_id, album, None, &add, &remove)
                .map(|()| "Album saved".to_owned())
        });
    }
}

/// The rows for posts and gifts on the own profile that is opened as a person
/// (`SetupSharedMediaClassic`).
impl InfoWrapWidget {
    pub(super) fn own_shared_rows(
        &mut self,
        ui: &mut Ui,
        own: &OwnProfile,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) {
        let peer_id = own.profile.id;
        let posts = backend.peer_pinned_stories(peer_id, 0, STORIES_PAGE);
        let posts = posts.map_or(0, |page| page.total_count.max(0));
        let row = |ui: &mut Ui, icon, label: String| {
            let row = CountRow {
                icon,
                label: &label,
                count: None,
            };
            count_row(ui, &row, colors).clicked()
        };
        let posts_text = tr::lng_profile_saved_stories(i64::from(posts));
        if posts > 0 && row(ui, st::info_icon_media_stories, posts_text) {
            self.own.album = None;
            self.push_section(InfoSection::Stories {
                peer_id,
                archive: false,
            });
        }
        let gifts_text = tr::lng_profile_peer_gifts(i64::from(own.gifts_count));
        if own.gifts_count > 0 && row(ui, st::info_icon_media_gifts, gifts_text) {
            self.push_section(InfoSection::PeerGifts { peer_id });
        }
    }

    /// The archive (`InnerWidget::createAboutArchive` and its list).
    pub(super) fn show_own_archive(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let padding = st::info_stories_about_archive_padding;
        let width = ui.available_width() - tg_ui::style::px(padding.left) * 2.0;
        let grey = colors.color("windowSubTextFg");
        let font = font_id_from_style(st::normal_font);
        let about = tr::lng_stories_archive_about();
        let galley = ui.painter().layout(about.clone(), font, grey, width);
        let height = galley.size().y + 24.0;
        let size = Vec2::new(ui.available_width(), height);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &about));
        let back = colors.color("boxDividerBg");
        ui.painter().rect_filled(rect, CornerRadius::ZERO, back);
        let at = rect.left_top() + Vec2::new(tg_ui::style::px(padding.left), 12.0);
        ui.painter().galley(at, galley, grey);
        let page = self
            .loaded_stories(|_, last| backend.peer_stories_archive(peer_id, last, STORIES_PAGE));
        match page {
            Err(why) => list_note(ui, &why, "The stories could not be loaded.", colors),
            Ok((page, _)) if page.stories.is_empty() => {
                centered_note(ui, &tr::lng_stories_empty(), colors);
            }
            Ok((page, is_whole)) => {
                ui.add_space(2.0);
                let list = StoryList::Archive;
                self.show_stories(ui, peer_id, list, page.stories, backend, colors, events);
                let left = ui.clip_rect().bottom() - ui.cursor().min.y;
                if !is_whole && left > -PRELOAD {
                    self.own.pages += 1;
                }
            }
        }
    }
}
