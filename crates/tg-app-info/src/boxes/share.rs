//! Share / Forward to multiple chats modal box.
//!
//! Sharing a link or files uses the 4-column avatar grid with a comment input
//! (`ShareBox`, `_columnCount = 4`); forwarding messages uses the "Forward to..." recipient list
//! (`ChooseRecipientBoxController` in a `PeerListBox`, `window_peer_menu.cpp`).
//!
//! Port origin: `Telegram/SourceFiles/boxes/share_box.h`,
//! `Telegram/SourceFiles/boxes/share_box.cpp`,
//! and `Telegram/SourceFiles/boxes/peer_list_controllers.cpp`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::layers::{BoxButton, BoxModal};
use tg_ui::stand_in::{Colors, InputFieldStyle, ScrollAreaStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::input_field::InputField;
use tg_ui::widgets::scroll_area::TgScrollArea;

use crate::boxes::strings;
use crate::info::backend::{InfoBackend, InfoPeerKind, PeerProfile};
use tg_app_core::history::backend::ListState;
use tg_app_core::history::sections_model::ForumTopic;
use tg_app_core::history::sections_model::ForwardOptions;
use tg_app_core::info::share_inside::{ShareContent, ShareInside};
use tg_app_core::media::backend::{MediaItemId, MediaRef};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::info::topic_icon::{TopicIconColors, paint_forum_topic_icon};

/// One chat folder tab above the "Forward to..." list (`Ui::AddChatFiltersTabsStrip`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareFolderTab {
    /// Folder id; `0` is the "All" tab that lists every chat.
    pub id: i32,
    /// Tab label (`lng_filters_all_short` for the "All" tab).
    pub title: String,
    /// Chats in this folder (unused for the "All" tab).
    pub peers: Vec<PeerId>,
}

/// State for the Share / Forward modal (`ShareBox`).
#[derive(Debug, Clone)]
pub struct ShareBoxState {
    /// Message IDs being forwarded (may be empty when sharing a link).
    pub message_ids: Vec<i32>,
    /// Optional media viewer item ID when opened from the fullscreen media overlay
    /// (forwarded via [`tg_app_core::media::backend::MediaBackend::forward_item_to`]).
    pub media_item_id: Option<MediaItemId>,
    /// Optional shareable link (`Copy Link` button).
    pub share_link: Option<String>,
    /// The person whose contact is shared (`Window::PeerMenuShareContactBox`).
    pub contact: Option<PeerId>,
    /// Live search query filtering chat tiles.
    pub search_query: String,
    /// Selected destination peer IDs.
    pub selected: Vec<PeerId>,
    /// Optional accompanying comment sent with forwarded messages.
    pub comment: String,
    /// Validation error message.
    pub error: Option<String>,
    /// Chat the forwarded messages come from; always set when there are [`Self::message_ids`].
    pub from_peer: Option<PeerId>,
    /// Chat folder tabs shown above the forward list when there is more than one.
    pub folder_tabs: Vec<ShareFolderTab>,
    /// Active folder tab id (`0` = "All").
    pub active_folder: i32,
    /// Chat picked with a plain click while nothing is selected (`singleChosen`): the caller
    /// opens it with the forward bar instead of sending at once.
    pub chosen_single: Option<PeerId>,
    /// What the forwarded messages say about their senders ("Change Recipient" keeps it).
    pub options: ForwardOptions,
    /// The topic that was chosen in a forum of [`Self::selected`], with its name.
    pub topics: HashMap<PeerId, (MsgId, String)>,
    /// The forum or the community that is open now, the inner one last.
    opened: Vec<OpenedChat>,
}

/// A chat whose topics or chats are shown instead of all chats (`ShareTopicGrid`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenedChat {
    peer: PeerId,
    title: String,
    /// A community; a forum otherwise.
    is_community: bool,
    /// What was searched before.
    query: String,
}

impl ShareBoxState {
    /// Creates a new [`ShareBoxState`].
    #[must_use]
    pub fn new(message_ids: Vec<i32>, share_link: Option<String>) -> Self {
        Self {
            message_ids,
            media_item_id: None,
            share_link,
            contact: None,
            search_query: String::new(),
            selected: Vec::new(),
            comment: String::new(),
            error: None,
            from_peer: None,
            folder_tabs: Vec::new(),
            active_folder: 0,
            chosen_single: None,
            options: ForwardOptions::default(),
            topics: HashMap::new(),
            opened: Vec::new(),
        }
    }

    /// Goes back from the topics of a forum or the chats of a community; `false` when none is open.
    pub fn go_back(&mut self) -> bool {
        let Some(opened) = self.opened.pop() else {
            return false;
        };
        self.search_query = opened.query;
        true
    }

    fn open(&mut self, peer: PeerId, title: &str, is_community: bool) {
        self.opened.push(OpenedChat {
            peer,
            title: title.to_owned(),
            is_community,
            query: std::mem::take(&mut self.search_query),
        });
    }

    /// Where the messages go: whole chats, and topics.
    #[must_use]
    pub fn targets(&self) -> (Vec<PeerId>, Vec<(PeerId, MsgId)>) {
        let topic = |peer: &PeerId| self.topics.get(peer).map(|(root, _)| (*peer, *root));
        let chats = self.selected.iter().filter(|peer| topic(peer).is_none());
        let topics = self.selected.iter().filter_map(topic);
        (chats.copied().collect(), topics.collect())
    }

    /// Creates the "Forward to..." box for `message_ids` from `from_peer` with the chat folder
    /// tabs (`Window::ShowForwardMessagesBox`).
    #[must_use]
    pub fn for_forward(
        from_peer: PeerId,
        message_ids: Vec<i32>,
        folder_tabs: Vec<ShareFolderTab>,
    ) -> Self {
        Self {
            from_peer: Some(from_peer),
            folder_tabs,
            ..Self::new(message_ids, None)
        }
    }

    /// The box «Share this contact» about `person`.
    #[must_use]
    pub fn for_contact(person: PeerId, folder_tabs: Vec<ShareFolderTab>) -> Self {
        Self {
            contact: Some(person),
            folder_tabs,
            ..Self::new(Vec::new(), None)
        }
    }

    /// The media viewer item this box forwards, with the message it is in.
    #[must_use]
    pub fn media_item(&self) -> Option<MediaRef> {
        let peer = self.from_peer?;
        let msg_id = *self.message_ids.first()?;
        Some(MediaRef::new(peer.0, msg_id, self.media_item_id?))
    }

    /// Takes the chat picked with a plain click, if any.
    pub fn take_chosen_single(&mut self) -> Option<PeerId> {
        self.chosen_single.take()
    }

    /// Creates a [`ShareBoxState`] for forwarding a media viewer item to chosen chats via
    /// [`tg_app_core::media::backend::MediaBackend::forward_item_to`].
    #[must_use]
    pub fn for_media_item(item: MediaRef) -> Self {
        Self {
            media_item_id: Some(item.id),
            ..Self::for_forward(PeerId(item.peer_id), vec![item.msg_id], Vec::new())
        }
    }

    /// Toggles selection of a target chat.
    pub fn toggle_target(&mut self, peer_id: PeerId) {
        self.topics.remove(&peer_id);
        if let Some(pos) = self.selected.iter().position(|&id| id == peer_id) {
            self.selected.remove(pos);
        } else {
            self.selected.push(peer_id);
        }
        self.error = None;
    }

    /// Submits the forward operation to `backend`.
    pub fn submit(&mut self, backend: &mut dyn InfoBackend) -> Result<usize, String> {
        if self.selected.is_empty() {
            let msg = strings::SHARE_SELECT_ONE_ERROR.to_owned();
            self.error = Some(msg.clone());
            return Err(msg);
        }
        let (chats, topics) = self.targets();
        let mut done = Ok(0);
        // `ShareBox` with a link: the message is the link, then the comment on its own line.
        // (A `tg://msg_url` link already has its URL in the comment field.)
        let text = match self.share_link.as_deref() {
            Some(link) if !self.comment.split_whitespace().any(|word| word == link) => {
                format!("{link}\n{}", self.comment.trim())
            }
            _ => self.comment.clone(),
        };
        if !chats.is_empty() {
            done = match self.contact {
                Some(person) => backend
                    .share_contact(person, &chats, self.comment.trim())
                    .map(|()| chats.len()),
                None => backend.forward_messages_with(
                    self.from_peer,
                    &chats,
                    &self.message_ids,
                    text.trim(),
                    self.options,
                ),
            };
        }
        let content = ShareContent {
            from_peer: self.from_peer,
            message_ids: self.message_ids.clone(),
            contact: self.contact,
            text,
            options: self.options,
        };
        for (peer, topic) in topics {
            done = done.and_then(|sent| {
                let more = backend.share_into_topic(peer, topic, &content)?;
                Ok(sent + more)
            });
        }
        self.error = done
            .as_ref()
            .err()
            .map(|err| tg_app_core::user_error::box_error("share", err));
        done
    }

    /// Whether this box forwards messages through the "Forward to..." recipient list
    /// (no link, files or contact to share).
    #[must_use]
    pub fn is_forward_list(&self) -> bool {
        self.share_link.is_none() && self.contact.is_none()
    }

    /// Builds the `tg-ui` [`BoxModal`] descriptor.
    #[must_use]
    pub fn to_modal(&self, id: &str) -> BoxModal {
        let send_base = tr::lng_share_confirm();
        let send_label = if self.selected.is_empty() {
            send_base.clone()
        } else {
            format!("{send_base} ({})", self.selected.len())
        };
        if self.is_forward_list() {
            // Only Cancel until a chat is selected with Ctrl+click (`ShowForwardMessagesBox`
            // adds Send once `hasSelected()`).
            let modal = BoxModal::new(id, tr::lng_forward_choose())
                .width(st::box_wide_width.0 as f32)
                .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()));
            return if self.selected.is_empty() {
                modal
            } else {
                modal.add_button(BoxButton::default_btn("send", send_label))
            };
        }
        // `ShareBox::createButtons`: "Copy Link" gives way to "Send" when a chat is chosen.
        let opened = self.opened.last();
        let title = if let Some(opened) = opened {
            opened.title.clone()
        } else if self.contact.is_some() {
            tr::lng_info_share_contact()
        } else {
            tr::lng_share_title()
        };
        let leave = if opened.is_some() {
            BoxButton::default_btn("back", tr::lng_create_group_back())
        } else {
            BoxButton::default_btn("cancel", tr::lng_cancel())
        };
        let mut modal = BoxModal::new(id, title)
            .width(st::box_wide_width.0 as f32)
            .add_button(leave);
        modal.show_close_button = false;
        if opened.is_some_and(|opened| !opened.is_community) {
            modal
        } else if !self.selected.is_empty() {
            modal.add_button(BoxButton::default_btn("send", send_base))
        } else if self.share_link.is_some() {
            modal.add_button(BoxButton::default_btn(
                "copy_link",
                tr::lng_share_copy_link(),
            ))
        } else {
            modal
        }
    }

    /// Renders the box between its title and its buttons.
    pub fn show_body(
        &mut self,
        ui: &mut Ui,
        backend: &dyn InfoBackend,
        peers: &[PeerProfile],
        colors: &dyn Colors,
    ) {
        if self.is_forward_list() {
            self.show_forward_list(ui, peers, colors);
        } else {
            self.show_grid(ui, backend, peers, colors);
        }
    }

    /// `ShareBox`: the chosen chats with the search, the folders, the chats in four columns, and
    /// the comment under them once a chat is chosen.
    fn show_grid(
        &mut self,
        ui: &mut Ui,
        backend: &dyn InfoBackend,
        peers: &[PeerProfile],
        colors: &dyn Colors,
    ) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let top = ui.cursor().top();
        self.show_select(ui, peers, colors);
        let query = self.search_query.trim().to_lowercase();
        if self.folder_tabs.len() > 1
            && query.is_empty()
            && self.opened.is_empty()
            && let Some(id) =
                show_folder_tabs(ui, &self.folder_tabs, self.active_folder, 9.0, colors)
        {
            self.active_folder = id;
        }
        // The topics of a forum have the box for themselves (`getBottomScrollSkip`).
        let in_forum = self
            .opened
            .last()
            .is_some_and(|opened| !opened.is_community);
        let has_comment = !self.selected.is_empty() && !in_forum;
        let comment_style = InputFieldStyle::from_tg(&st::share_comment, colors);
        let pad = st::share_comment_padding.top.0 as f32;
        let mut below = 0.0;
        if has_comment {
            below += comment_style.height_min + 2.0 * pad;
        }
        if self.error.is_some() {
            below += ERROR_HEIGHT;
        }
        let height = st::box_max_list_height.0 as f32 - (ui.cursor().top() - top) - below;

        let chosen_folder = self.active_folder;
        let folder = (query.is_empty() && chosen_folder != 0)
            .then(|| self.folder_tabs.iter().find(|tab| tab.id == chosen_folder))
            .flatten();
        let mut shown: Vec<&PeerProfile> = peers
            .iter()
            .filter(|peer| folder.is_none_or(|tab| tab.peers.contains(&peer.id)))
            .filter(|peer| is_found(peer, &query))
            // `Data::CanSend(thread, ChatRestriction::SendOther)`.
            .filter(|peer| backend.can_share_into(peer.id) || backend.is_community(peer.id))
            .collect();
        // Saved Messages come first; the sort keeps the order of the others.
        shown.sort_by_key(|peer| peer.kind != InfoPeerKind::SavedMessages);

        let mut clicked = None;
        let size = Vec2::new(
            ui.available_width(),
            height.max(st::share_row_height.0 as f32),
        );
        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_size(size);
            // Every opened chat has a place of its own in the list.
            let inside = self.opened.last().map_or(0, |opened| opened.peer.0);
            let id = format!("share_box_grid {inside}");
            TgScrollArea::new(&id, ScrollAreaStyle::solid(colors))
                .max_height(size.y)
                .show_shadows(true)
                .show(ui, |ui| {
                    clicked = match self.opened.last().cloned() {
                        Some(opened) => {
                            self.show_inside(ui, &opened, backend, peers, &query, colors)
                        }
                        None => self.show_cells(ui, &shown, &query, colors),
                    }
                });
        });
        if let Some(chosen) = clicked {
            self.click(chosen, peers, backend);
        }
        if has_comment {
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(pad as i8))
                .show(ui, |ui| {
                    let hint = tr::lng_photos_comment();
                    InputField::multi_line(
                        "share_box_comment",
                        &mut self.comment,
                        &hint,
                        comment_style,
                    )
                    .show(ui);
                });
        }
        if let Some(error) = &self.error {
            let size = Vec2::new(ui.available_width(), ERROR_HEIGHT);
            ui.allocate_ui(size, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(st::box_padding.left.0 as f32);
                    ui.label(
                        egui::RichText::new(error)
                            .font(font_id_from_style(st::normal_font))
                            .color(colors.color("boxTextFgError")),
                    );
                });
            });
        }
    }

    /// `ShareBox::Inner::selectActive`, `ShareTopicGrid::choose`.
    fn click(&mut self, chosen: Chosen, peers: &[PeerProfile], backend: &dyn InfoBackend) {
        let in_community = self.opened.last().is_some_and(|opened| opened.is_community);
        match chosen {
            Chosen::Topic(peer, root, title) => {
                self.toggle_target(peer);
                self.topics.insert(peer, (root, title));
                // The chats of the community, or all of them without a search.
                self.go_back();
                if self.opened.is_empty() {
                    self.search_query.clear();
                }
            }
            Chosen::Chat(peer) => {
                let is_chosen = self.selected.contains(&peer);
                let inside = (!is_chosen).then(|| backend.share_inside(peer)).flatten();
                if backend.is_community(peer) || inside.is_some() {
                    let title = peers.iter().find(|known| known.id == peer);
                    let title = title.map_or_else(String::new, select_name);
                    self.open(peer, &title, backend.is_community(peer));
                    return;
                }
                self.toggle_target(peer);
                // `ShareBox::Inner::changeCheckState` with a search: the search ends.
                if !in_community {
                    self.search_query.clear();
                }
            }
        }
    }

    /// The topics of a forum, or the chats of a community (`ShareTopicGrid`).
    fn show_inside(
        &self,
        ui: &mut Ui,
        opened: &OpenedChat,
        backend: &dyn InfoBackend,
        peers: &[PeerProfile],
        query: &str,
        colors: &dyn Colors,
    ) -> Option<Chosen> {
        let (state, is_empty, chosen) = match backend.share_inside(opened.peer)? {
            ShareInside::Community(chats, state) => {
                let chats = chats.iter();
                let known = chats.filter_map(|id| peers.iter().find(|peer| peer.id == *id));
                let shown: Vec<&PeerProfile> = known
                    .filter(|peer| backend.can_share_into(peer.id) || peer.is_forum)
                    .filter(|peer| select_name(peer).to_lowercase().contains(query))
                    .collect();
                if shown.is_empty() {
                    (state, true, None)
                } else {
                    (state, false, self.show_cells(ui, &shown, query, colors))
                }
            }
            ShareInside::Topics(mut topics, state) => {
                topics.retain(|topic| topic.title.to_lowercase().contains(query));
                let chosen = show_topics(ui, &topics, colors);
                let chosen = chosen.map(|at| {
                    let topic = &topics[at];
                    Chosen::Topic(opened.peer, topic.root_id, topic.title.clone())
                });
                (state, topics.is_empty(), chosen)
            }
        };
        if is_empty {
            let size = Vec2::new(ui.available_width(), st::no_contacts_height.0 as f32);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            if state == ListState::Loading {
                super::waits::paint_waiting(ui, rect.center(), colors);
            } else {
                let text = match (state, opened.is_community) {
                    (ListState::Failed, _) => tg_app_core::user_error::no_answer_text(),
                    (_, true) => tr::lng_bot_chats_not_found(),
                    (_, false) => tr::lng_topics_not_found(),
                };
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    font_id_from_style(st::normal_font),
                    colors.color("windowSubTextFg"),
                );
            }
        }
        chosen
    }

    /// What a chosen chat is called: its topic, when one was chosen (`updateChatName`).
    fn shown_name(&self, peer: &PeerProfile) -> String {
        match self.topics.get(&peer.id) {
            Some((_, title)) => title.clone(),
            None => select_name(peer),
        }
    }

    /// `Ui::MultiSelect`: a chip for every chosen chat, and the search after them.
    fn show_select(&mut self, ui: &mut Ui, peers: &[PeerProfile], colors: &dyn Colors) {
        let look = &st::default_multi_select;
        let item = &look.item;
        let pad = Vec2::new(look.padding.left.0 as f32, look.padding.top.0 as f32);
        let width = ui.available_width();
        let line = item.height.0 as f32;
        let font = font_id_from_style(item.style.font);
        // Where every chip goes.
        let (mut x, mut y) = (pad.x, pad.y);
        let mut chips = Vec::new();
        for id in &self.selected {
            let Some(peer) = peers.iter().find(|peer| peer.id == *id) else {
                continue;
            };
            let name = self.shown_name(peer);
            let room = item.max_width.0 as f32;
            let name = tg_ui::elide::elide_end(ui.painter(), &name, &font, room);
            let text = ui
                .painter()
                .layout_no_wrap(name, font.clone(), Color32::PLACEHOLDER);
            let (left, right) = (item.padding.left.0 as f32, item.padding.right.0 as f32);
            let chip = line + left + text.size().x + right;
            if x + chip > width - pad.x && x > pad.x {
                (x, y) = (pad.x, y + line + look.item_skip.0 as f32);
            }
            chips.push((
                peer,
                text,
                Rect::from_min_size(Pos2::new(x, y), Vec2::new(chip, line)),
            ));
            x += chip + look.item_skip.0 as f32;
        }
        let icon_room = look.field_icon_skip.0 as f32;
        let has_icon = chips.is_empty();
        if width - pad.x - x < icon_room + look.field_min_width.0 as f32 {
            (x, y) = (pad.x, y + line + look.item_skip.0 as f32);
        }
        let size = Vec2::new(width, y + line + look.padding.bottom.0 as f32);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let at = rect.min.to_vec2();
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::ZERO,
            tg_ui::theme::resolve_color_ref(look.bg, colors),
        );
        let mut removed = None;
        for (peer, text, chip) in chips {
            let chip = chip.translate(at);
            let resp = ui.interact(
                chip,
                ui.make_persistent_id(("share_chip", peer.id.0)),
                Sense::click(),
            );
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, self.shown_name(peer))
            });
            let back = tg_ui::theme::resolve_color_ref(item.text_bg, colors);
            ui.painter()
                .rect_filled(chip, egui::CornerRadius::same((line / 2.0) as u8), back);
            paint_photo(
                ui,
                Rect::from_min_size(chip.min, Vec2::splat(line)),
                peer,
                colors,
            );
            let place =
                chip.min + Vec2::new(line + item.padding.left.0 as f32, item.padding.top.0 as f32);
            let ink = tg_ui::theme::resolve_color_ref(item.text_fg, colors);
            ui.painter().galley(place, text, ink);
            if resp.clicked() {
                removed = Some(peer.id);
            }
        }
        let mut left = x;
        if has_icon {
            let size = look
                .field_icon
                .scaled_size()
                .map_or(Vec2::splat(line), |size| {
                    Vec2::new(size.width as f32, size.height as f32)
                });
            let icon = Rect::from_min_size(Pos2::new(x, y) + at, size);
            paint_style_icon(
                ui.painter(),
                icon,
                look.field_icon,
                &ColorsResolver(colors),
                None,
            );
            left += icon_room;
        }
        let field = Rect::from_min_max(
            Pos2::new(left, y) + at,
            Pos2::new(width - pad.x, y + line) + at,
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field));
        let hint = tr::lng_participant_filter();
        let mut style = InputFieldStyle::from_tg(&look.field, colors);
        // The line stands at the upper margin, not in the middle of what the margins leave.
        style.text_margins.bottom = style.text_margins.top;
        InputField::single_line("share_box_search", &mut self.search_query, &hint, style)
            .main_field()
            .show(&mut child);
        if let Some(peer) = removed {
            self.toggle_target(peer);
        }
    }

    /// The chats (`ShareBox::Inner::paintChat`); the one that was clicked.
    fn show_cells(
        &self,
        ui: &mut Ui,
        shown: &[&PeerProfile],
        query: &str,
        colors: &dyn Colors,
    ) -> Option<Chosen> {
        if shown.is_empty() {
            let text = if query.is_empty() {
                tr::lng_bot_no_chats()
            } else {
                tr::lng_bot_chats_not_found()
            };
            let size = Vec2::new(ui.available_width(), st::no_contacts_height.0 as f32);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                font_id_from_style(st::no_contacts_font),
                colors.color("windowSubTextFg"),
            );
            return None;
        }
        let item = &st::share_box_list_item;
        let photo = item.checkbox.image_radius.0 as f32 * 2.0;
        let small = item.checkbox.image_small_radius.0 as f32;
        let width = ui.available_width();
        let skip = (width - COLUMNS as f32 * photo) / (COLUMNS as f32 + 1.0);
        let step = photo + skip;
        let row_height = st::share_row_height.0 as f32;
        let name_width = step.floor() - st::share_column_skip.0 as f32;
        ui.add_space(st::share_rows_top.0 as f32);
        let mut clicked = None;
        for row in shown.chunks(COLUMNS) {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            for (column, peer) in row.iter().enumerate() {
                let left = (skip / 2.0).floor() + (column as f32 * step).floor();
                let cell = Rect::from_min_size(
                    rect.min + Vec2::new(left, 0.0),
                    Vec2::new(step.floor(), row_height),
                );
                let id = ui.make_persistent_id(("share_tile", peer.id.0));
                let resp = ui.interact(cell, id, Sense::click());
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                let is_chosen = self.selected.contains(&peer.id);
                let name = self.shown_name(peer);
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, is_chosen, &name)
                });
                let area = Rect::from_min_size(
                    Pos2::new(
                        cell.left() + ((step.floor() - photo) / 2.0).floor(),
                        cell.top() + st::share_photo_top.0 as f32,
                    ),
                    Vec2::splat(photo),
                );
                if is_chosen {
                    paint_photo(ui, area.shrink(photo / 2.0 - small), peer, colors);
                    paint_chosen(ui, area, colors);
                } else {
                    paint_photo(ui, area, peer, colors);
                }
                let ink = if resp.hovered() {
                    item.name_fg_checked
                } else {
                    item.name_fg
                };
                let font = font_id_from_style(item.name_style.font);
                let mut job = egui::text::LayoutJob::simple(
                    name,
                    font,
                    tg_ui::theme::resolve_color_ref(ink, colors),
                    name_width,
                );
                job.wrap.max_rows = 2;
                job.halign = egui::Align::Center;
                let galley = ui.painter().layout_job(job);
                let at = Pos2::new(
                    cell.left() + step.floor() / 2.0,
                    area.bottom() + st::share_name_top.0 as f32,
                );
                ui.painter().galley(at, galley, Color32::PLACEHOLDER);
                if resp.clicked() {
                    clicked = Some(Chosen::Chat(peer.id));
                }
            }
        }
        clicked
    }
}

type TopicEmoji = Arc<Mutex<tg_emoji::EmojiTextureCache>>;

/// What was clicked among the chats and topics.
enum Chosen {
    Chat(PeerId),
    Topic(PeerId, MsgId, String),
}

/// `ShareTopicGrid::paintCell` for topics (`Ui::PaintPickerTile`); the number of the clicked one.
fn show_topics(ui: &mut Ui, topics: &[ForumTopic], colors: &dyn Colors) -> Option<usize> {
    let item = &st::share_box_list_item;
    let photo = item.checkbox.image_radius.0 as f32 * 2.0;
    let width = ui.available_width();
    let step = (width / COLUMNS as f32).floor();
    let row_height = st::share_row_height.0 as f32;
    let look = TopicIconColors {
        text: colors.color("windowFg"),
        general: colors.color("windowSubTextFg"),
        general_bg: colors.color("windowBgOver"),
    };
    ui.add_space(st::share_rows_top.0 as f32);
    let mut clicked = None;
    let cache = egui::Id::unique("share_topic_emoji");
    let cache = ui.data_mut(|d| d.get_temp_mut_or_default::<TopicEmoji>(cache).clone());
    let mut emoji = cache.lock().unwrap_or_else(PoisonError::into_inner);
    for (row, some) in topics.chunks(COLUMNS).enumerate() {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        for (column, topic) in some.iter().enumerate() {
            let corner = rect.min + Vec2::new(column as f32 * step, 0.0);
            let cell = Rect::from_min_size(corner, Vec2::new(step, row_height));
            let id = ui.make_persistent_id(("share_topic", topic.root_id.0));
            let resp = ui.interact(cell, id, Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &topic.title));
            let top = cell.top() + st::share_photo_top.0 as f32;
            let icon = Pos2::new(cell.center().x - photo / 2.0, top);
            let icon = Rect::from_min_size(icon, Vec2::splat(photo));
            let ctx = ui.ctx().clone();
            paint_forum_topic_icon(ui.painter(), &ctx, &mut emoji, topic, icon, look);
            let ink = if resp.hovered() {
                item.name_fg_checked
            } else {
                item.name_fg
            };
            let mut job = egui::text::LayoutJob::simple(
                topic.title.clone(),
                font_id_from_style(item.name_style.font),
                tg_ui::theme::resolve_color_ref(ink, colors),
                step - st::share_column_skip.0 as f32,
            );
            job.wrap.max_rows = 2;
            job.halign = egui::Align::Center;
            let galley = ui.painter().layout_job(job);
            let at = Pos2::new(cell.center().x, icon.bottom() + st::share_name_top.0 as f32);
            ui.painter().galley(at, galley, Color32::PLACEHOLDER);
            if resp.clicked() {
                clicked = Some(row * COLUMNS + column);
            }
        }
    }
    clicked
}

/// `ShareBox::Inner::_columnCount`.
const COLUMNS: usize = 4;
/// The line with what the server refused.
const ERROR_HEIGHT: f32 = 26.0;

/// `peer->isSelf() ? tr::lng_saved_messages : peer->name()`.
fn select_name(peer: &PeerProfile) -> String {
    if peer.kind == InfoPeerKind::SavedMessages {
        tr::lng_saved_messages()
    } else {
        peer.title.clone()
    }
}

/// Whether the name or the username of `peer` has `query` in it.
fn is_found(peer: &PeerProfile, query: &str) -> bool {
    query.is_empty()
        || select_name(peer).to_lowercase().contains(query)
        || peer
            .primary_username()
            .is_some_and(|name| name.to_lowercase().contains(query))
}

fn paint_photo(ui: &Ui, area: Rect, peer: &PeerProfile, colors: &dyn Colors) {
    if peer.kind == InfoPeerKind::SavedMessages {
        EmptyUserpic::paint_saved_messages(ui.painter(), area, colors);
    } else {
        EmptyUserpic::for_color_index(peer.color_index, &peer.title, colors).paint_circle_or_photo(
            ui.painter(),
            area,
            peer.id.0,
        );
    }
}

/// `Ui::RoundImageCheckbox` of a chosen chat: the ring around `area` and the check on it.
fn paint_chosen(ui: &Ui, area: Rect, colors: &dyn Colors) {
    let look = &st::share_box_list_item.checkbox;
    let line = look.select_width.0 as f32;
    ui.painter().circle_stroke(
        area.center(),
        (area.width() - line) / 2.0,
        Stroke::new(
            line,
            tg_ui::theme::resolve_color_ref(look.select_fg, colors),
        ),
    );
    let radius = look.check.size.0 as f32 / 2.0;
    let center = area.max - Vec2::splat(radius);
    let border = tg_ui::theme::resolve_color_ref(look.check.border, colors);
    ui.painter().circle_filled(center, radius, border);
    let back = tg_ui::theme::resolve_color_ref(look.check.bg_active, colors);
    ui.painter()
        .circle_filled(center, radius - look.check.width.0 as f32, back);
    paint_style_icon(
        ui.painter(),
        Rect::from_center_size(center, Vec2::splat(radius * 2.0)),
        look.check.check,
        &ColorsResolver(colors),
        None,
    );
}

impl ShareBoxState {
    /// Renders the "Forward to..." recipient list: search field, then Saved Messages and chats
    /// as `st::defaultPeerListItem` rows with their status line.
    fn show_forward_list(&mut self, ui: &mut Ui, peers: &[PeerProfile], colors: &dyn Colors) {
        InputField::single_line(
            "share_box_search",
            &mut self.search_query,
            &tr::lng_participant_filter(),
            InputFieldStyle::rounded_search(colors),
        )
        .main_field()
        .show(ui);
        ui.add_space(6.0);

        let q = self.search_query.trim().to_lowercase();
        // A query searches every chat, like `applyFilter(box, hasQuery ? 0 : lastFilterId)`.
        if self.folder_tabs.len() > 1 && q.is_empty() {
            if let Some(id) =
                show_folder_tabs(ui, &self.folder_tabs, self.active_folder, 0.0, colors)
            {
                self.active_folder = id;
            }
            ui.add_space(4.0);
        }
        let folder_peers = (q.is_empty() && self.active_folder != 0)
            .then(|| {
                self.folder_tabs
                    .iter()
                    .find(|t| t.id == self.active_folder)
                    .map(|t| t.peers.as_slice())
            })
            .flatten();
        let mut ordered: Vec<&PeerProfile> = peers
            .iter()
            .filter(|p| p.kind == InfoPeerKind::SavedMessages)
            .chain(
                peers
                    .iter()
                    .filter(|p| p.kind != InfoPeerKind::SavedMessages),
            )
            .filter(|p| {
                q.is_empty()
                    || p.title.to_lowercase().contains(&q)
                    || p.primary_username()
                        .is_some_and(|u| u.to_lowercase().contains(&q))
            })
            .filter(|p| folder_peers.is_none_or(|ids| ids.contains(&p.id)))
            .collect();
        ordered.dedup_by_key(|p| p.id);

        let width = ui.available_width().max(260.0);
        let resolver = ColorsResolver(colors);
        for peer in ordered {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(width, FORWARD_ROW_HEIGHT), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, peer.title.clone())
            });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().rect_filled(
                    rect,
                    egui::CornerRadius::ZERO,
                    colors.color("windowBgOver"),
                );
            }
            let selected = self.selected.contains(&peer.id);
            let av_rect = Rect::from_min_size(
                Pos2::new(
                    rect.min.x + FORWARD_PHOTO_LEFT,
                    rect.min.y + FORWARD_PHOTO_TOP,
                ),
                Vec2::splat(FORWARD_PHOTO_SIZE),
            );
            if peer.kind == InfoPeerKind::SavedMessages {
                EmptyUserpic::paint_saved_messages(ui.painter(), av_rect, colors);
            } else {
                EmptyUserpic::for_color_index(peer.color_index, &peer.title, colors)
                    .paint_circle_or_photo(ui.painter(), av_rect, peer.id.0);
            }
            if selected {
                let badge_c = Pos2::new(av_rect.max.x - 4.0, av_rect.max.y - 4.0);
                ui.painter()
                    .circle_filled(badge_c, 9.5, colors.color("windowBg"));
                ui.painter()
                    .circle_filled(badge_c, 8.0, colors.color("windowBgActive"));
                paint_style_icon(
                    ui.painter(),
                    Rect::from_center_size(badge_c, Vec2::splat(12.0)),
                    st::default_checkbox_icon,
                    &resolver,
                    Some(Color32::WHITE),
                );
            }
            let text_left = rect.min.x + FORWARD_NAME_LEFT;
            let clip = Rect::from_min_max(
                Pos2::new(text_left, rect.min.y),
                Pos2::new(rect.max.x - 12.0, rect.max.y),
            );
            let painter = ui.painter().with_clip_rect(clip);
            let (title, status, status_active) = forward_row_texts(peer);
            painter.text(
                Pos2::new(text_left, rect.min.y + FORWARD_NAME_TOP),
                Align2::LEFT_TOP,
                title,
                FontId::new(
                    font_id_from_style(st::semibold_font).size,
                    tg_ui::fonts::family_semibold(),
                ),
                colors.color("windowBoldFg"),
            );
            painter.text(
                Pos2::new(text_left, rect.min.y + FORWARD_STATUS_TOP),
                Align2::LEFT_TOP,
                status,
                font_id_from_style(st::normal_font),
                if status_active {
                    colors.color("windowActiveTextFg")
                } else {
                    colors.color("windowSubTextFg")
                },
            );
            if resp.clicked() {
                // A plain click with nothing selected picks that chat (`singleChosen`); Ctrl+click
                // or an existing selection toggles multi-selection for "Send".
                let ctrl = ui.input(|i| i.modifiers.command);
                if self.selected.is_empty() && !ctrl {
                    self.chosen_single = Some(peer.id);
                } else {
                    self.toggle_target(peer.id);
                }
            }
        }

        if let Some(ref err) = self.error {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(err)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("boxTextFgError")),
            );
        }
    }
}

/// Paints the `st::chatsFiltersTabs` slider (same metrics as `st::dialogsSearchTabs`) and
/// returns a clicked folder id.
fn show_folder_tabs(
    ui: &mut Ui,
    tabs: &[ShareFolderTab],
    active: i32,
    indent: f32,
    colors: &dyn Colors,
) -> Option<i32> {
    const HEIGHT: f32 = 33.0;
    const PADDING: f32 = 9.0;
    const SKIP: f32 = 18.0;
    const LABEL_TOP: f32 = 7.0;
    const BAR_TOP: f32 = 30.0;
    /// `barStroke / 2`: the bar is wider than the words (`barSnapToLabel`).
    const BAR_OUT: f32 = 3.0;
    let font = FontId::new(
        font_id_from_style(st::semibold_font).size,
        tg_ui::fonts::family_semibold(),
    );
    let width = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::hover());
    let painter = ui.painter().with_clip_rect(bar);
    let mut clicked = None;
    let mut x = bar.left() + PADDING + indent;
    for tab in tabs {
        let galley = painter.layout_no_wrap(tab.title.clone(), font.clone(), Color32::PLACEHOLDER);
        let w = galley.size().x;
        let hit = Rect::from_min_size(
            Pos2::new(x - SKIP * 0.5, bar.top()),
            Vec2::new(w + SKIP, bar.height()),
        );
        let is_active = tab.id == active;
        let resp = ui.interact(
            hit.intersect(bar),
            ui.scope_id().with(("share_folder_tab", tab.id)),
            Sense::click(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, tab.title.clone())
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            clicked = Some(tab.id);
        }
        let fg = if is_active {
            colors.color("lightButtonFg")
        } else {
            colors.color("windowSubTextFg")
        };
        painter.text(
            Pos2::new(x, bar.top() + LABEL_TOP),
            Align2::LEFT_TOP,
            &tab.title,
            font.clone(),
            fg,
        );
        if is_active {
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x - BAR_OUT, bar.top() + BAR_TOP),
                    Pos2::new(x + w + BAR_OUT, bar.bottom()),
                ),
                egui::CornerRadius {
                    nw: 2,
                    ne: 2,
                    sw: 0,
                    se: 0,
                },
                colors.color("lightButtonFg"),
            );
        }
        x += w + SKIP;
    }
    painter.line_segment(
        [
            Pos2::new(bar.left(), bar.bottom() - 0.5),
            Pos2::new(bar.right(), bar.bottom() - 0.5),
        ],
        Stroke::new(1.0, colors.color("shadowFg")),
    );
    clicked
}

/// Row height of the recipient list (`st::defaultPeerListItem.height`).
const FORWARD_ROW_HEIGHT: f32 = 56.0;
/// Userpic diameter (`st::defaultPeerListItem.photoSize`).
const FORWARD_PHOTO_SIZE: f32 = 42.0;
const FORWARD_PHOTO_LEFT: f32 = 14.0;
const FORWARD_PHOTO_TOP: f32 = 7.0;
const FORWARD_NAME_LEFT: f32 = 70.0;
const FORWARD_NAME_TOP: f32 = 10.0;
const FORWARD_STATUS_TOP: f32 = 30.0;

/// Title, status line and whether the status is drawn in the active (online) color
/// (`ChooseRecipientBoxController::createRow`, `PeerListRow::refreshStatus`).
fn forward_row_texts(peer: &PeerProfile) -> (String, String, bool) {
    match peer.kind {
        InfoPeerKind::SavedMessages => (
            tr::lng_saved_messages(),
            tr::lng_saved_forward_here(),
            false,
        ),
        InfoPeerKind::Bot => (peer.title.clone(), tr::lng_status_bot(), false),
        InfoPeerKind::Channel => (peer.title.clone(), tr::lng_channel_status(), false),
        InfoPeerKind::Group | InfoPeerKind::Supergroup => (
            peer.title.clone(),
            tr::lng_chat_status_members(i64::from(peer.members_count.max(1))),
            false,
        ),
        InfoPeerKind::User => {
            if peer.is_online {
                (peer.title.clone(), tr::lng_status_online(), true)
            } else {
                (peer.title.clone(), peer.status.clone(), false)
            }
        }
    }
}
