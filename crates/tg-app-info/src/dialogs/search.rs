//! Dialogs search state, hashtag normalization, top peers strip, recent searches, and result sections.
//!
//! Port origin: `Telegram/SourceFiles/dialogs/dialogs_search_tags.cpp`,
//! `Telegram/SourceFiles/dialogs/dialogs_search_posts.cpp`,
//! `Telegram/SourceFiles/dialogs/ui/chat_search_in.cpp`,
//! `Telegram/SourceFiles/dialogs/ui/top_peers_strip.cpp`,
//! `Telegram/SourceFiles/dialogs/ui/dialogs_suggestions.cpp`,
//! and the filtered/search sections of `Telegram/SourceFiles/dialogs/dialogs_inner_widget.cpp`.

use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use tg_history::{LocalDateTime, elide_text_right};
use tg_ui::effects::ripple::{RippleMask, update_and_paint_ripple};
use tg_ui::fonts::{family_regular, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Align, PopupMenuStyle, UnreadBadgeStyle};
use tg_ui::style::RippleAnimationStyle;
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::unread_badge::{UnreadBadgeKind, paint_unread_badge, unread_badge_size_for_text_width};

use crate::dialogs::backend::{
    ChatTypeFilter, DialogsBackend, RecentPeerItem, SearchRequest, SearchResults, SearchTab,
    SpecialRowKind, TopPeerItem,
};
use crate::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use crate::dialogs::layout::{
    DialogColors, RowPaintState, SEARCHED_BAR_HEIGHT, measure_text_i32, paint_dialog_row,
    paint_global_peer_row, paint_message_search_row, paint_peer_userpic, paint_section_bar,
    paint_semibold_text, paint_sponsored_peer_row,
};
use crate::dialogs::search_empty::show_empty_recent;
use crate::dialogs::search_in_chat::{InChatSearch, show_in_chat_header};
use crate::dialogs::slider_tabs::{SliderTab, show_slider_tabs};
use crate::dialogs::strings;
use tg_app_core::core_types::dto::contacts_extras::SponsoredPeerInfo;
use tg_app_core::history::backend::ListState;
use tg_app_core::info::later::{read_list, read_or_wait};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::info::backend::{InfoBackend, MediaItem, SharedMediaTab};
use crate::info::global_media::{
    GLOBAL_MEDIA_PAGE_SIZE, GlobalMediaAction, GlobalMediaPage, GlobalMediaSection,
};

/// Minimum query character length before requesting sponsored search peers
/// (`kMinSponsoredQueryLength = 4` in `api/api_peer_search.cpp:19`).
pub const MIN_SPONSORED_QUERY_LEN: usize = 4;

/// Height of a hashtag suggestion row (`st::mentionHeight = 40px`).
pub const HASHTAG_ROW_HEIGHT: f32 = 40.0;
/// Height of a recent peer row (`st::recentPeersItem.height = 56px`).
pub const RECENT_PEER_ROW_HEIGHT: f32 = 56.0;
/// Width of one avatar cell in [`TopPeersStrip`] (`st::topPeers`).
pub const TOP_PEER_CELL_WIDTH: f32 =
    (2 * st::top_peers.photo_left.0 + st::top_peers.photo.0) as f32;
/// Height of one avatar cell in [`TopPeersStrip`].
pub const TOP_PEER_CELL_HEIGHT: f32 = st::top_peers.height.0 as f32;

/// Classification of a hashtag or cashtag search query (`Dialogs::HashOrCashtag`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HashOrCashtag {
    /// Ordinary text search query.
    #[default]
    None,
    /// `#hashtag` query with no internal whitespace.
    Hashtag,
    /// `$CASHTAG` query with no internal whitespace.
    Cashtag,
}

/// Classifies whether `query` is a `#hashtag` or `$cashtag` query.
///
/// Exact port of `IsHashOrCashtagSearchQuery` (`dialogs/ui/chat_search_in.cpp:241-262`).
#[must_use]
pub fn is_hash_or_cashtag_search_query(query: &str) -> HashOrCashtag {
    let trimmed = query.trim();
    let Some(first) = trimmed.chars().next() else {
        return HashOrCashtag::None;
    };
    if trimmed.chars().any(char::is_whitespace) {
        return HashOrCashtag::None;
    }
    match first {
        '#' => HashOrCashtag::Hashtag,
        '$' => HashOrCashtag::Cashtag,
        _ => HashOrCashtag::None,
    }
}

/// Normalizes a hashtag/cashtag query by stripping whitespace and ensuring a single leading sigil.
///
/// Exact port of `FixHashtagSearchQuery` (`dialogs/ui/chat_search_in.cpp:207-239`).
#[must_use]
pub fn fix_hashtag_search_query(query: &str, tag: HashOrCashtag) -> String {
    let first = match tag {
        HashOrCashtag::Cashtag => '$',
        HashOrCashtag::Hashtag | HashOrCashtag::None => '#',
    };
    let mut out = String::with_capacity(query.len() + 1);
    out.push(first);
    for ch in query.chars() {
        if !ch.is_whitespace() && ch != first {
            out.push(ch);
        }
    }
    out
}

/// Events emitted by the search results / suggestions renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchViewAction {
    /// Jump to a date in the chat that is searched.
    JumpToDate(PeerId),
    /// Open a peer conversation (from local chats, global search, top peers, or recent peers).
    OpenPeer(PeerId),
    /// Jump to a specific message inside a peer's history.
    OpenMessage {
        /// Owning peer.
        peer_id: PeerId,
        /// Target message ID.
        msg_id: MsgId,
    },
    /// Autocomplete the search query with the chosen `#hashtag` or `$cashtag`.
    CompleteHashtag(String),
    /// Delete a recent hashtag from history.
    RemoveHashtag(String),
    /// Remove a single peer from recent search peers.
    RemoveRecentPeer(PeerId),
    /// Clear all recent search peers.
    ClearRecentPeers,
    /// Remove a peer from the Top Peers strip.
    RemoveTopPeer(PeerId),
    /// Switch active search tab (`Chats` / `Channels` / `Apps` / `Posts`).
    SetTab(SearchTab),
    /// Cycle or set the message chat-type filter.
    CycleChatTypeFilter,
    /// Toggle a Saved Messages search tag chip.
    ToggleTag(String),
    /// Load more message results (pagination).
    LoadMoreMessages,
    /// Toggle inline disclosure info for a sponsored search peer (`"Ad ⋮"`).
    ToggleSponsoredInfo(PeerId),
}

/// Selectable row key inside search mode for keyboard Up/Down navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchKeyboardItem {
    /// Hashtag completion row at index.
    Hashtag(String),
    /// Local chat hit.
    LocalChat(PeerId),
    /// Sponsored search peer hit (`contacts.getSponsoredPeers`).
    SponsoredPeer(PeerId),
    /// Global search peer hit.
    GlobalPeer(PeerId),
    /// Message search hit.
    Message {
        /// Owning peer.
        peer_id: PeerId,
        /// Matched message ID.
        msg_id: MsgId,
    },
    /// Recent peer hit (when query is empty).
    RecentPeer(PeerId),
}

/// Persistent UI state for search tabs, top peers expansion, keyboard selection, and pagination.
#[derive(Debug, Clone)]
pub struct DialogsSearchState {
    /// Active search scope tab (`Chats`, `Channels`, `Apps`, `Posts`).
    pub tab: SearchTab,
    /// Message results chat-type filter (`All`, `Private`, `Groups`, `Channels`).
    pub chat_type_filter: ChatTypeFilter,
    /// Optional peer restriction ("Search in this chat").
    pub in_peer: Option<PeerId>,
    /// The chat the search began in, with what narrows it.
    pub in_chat: Option<InChatSearch>,
    /// True when searching inside the Archive folder.
    pub in_archive: bool,
    /// Currently selected Saved Messages search tag.
    pub selected_tag: Option<String>,
    /// Whether the Top Peers strip is expanded into a multi-row grid.
    pub top_peers_expanded: bool,
    /// Current pagination limit for message search results.
    pub messages_limit: usize,
    /// Keyboard-highlighted flat row index in the current search view.
    pub keyboard_index: Option<usize>,
    /// Last query string sent to `DialogsBackend::sponsored_peers`.
    pub sponsored_query: String,
    /// Cached sponsored search results for [`Self::sponsored_query`].
    pub sponsored_peers: Vec<SponsoredPeerInfo>,
    /// Sponsored peer whose `"Ad ⋮"` disclosure card is currently expanded.
    pub sponsored_info_open: Option<PeerId>,
    /// Active global media tab (`Photos` ... `Voice`); `None` while a scope tab is active.
    pub media_tab: Option<SearchStripMedia>,
    /// Whether they are on their way.
    pub media_state: ListState,
    /// Global media results for [`Self::media_tab`] (`messages.searchGlobal`).
    pub media_results: GlobalMediaPage,
    /// Maximum global media results requested (grows with "Load more").
    pub media_limit: usize,
    media_results_key: Option<(SearchStripMedia, String, usize)>,
    /// Version of the data [`Self::media_results`] were read from.
    media_version: Option<u64>,
    /// How the search is that the shown results are of; `None`: the backend is asked.
    pub(crate) shown_state: Option<ListState>,
    /// People often written to and found before, shown while nothing is typed.
    suggested: SuggestedPeers,
    top_peer_menu: TopPeerMenu,
}

/// The menu of a person in the strip of frequent contacts, and of whom it is.
#[derive(Debug, Clone, Default)]
struct TopPeerMenu {
    menu: EntryMenu,
    peer: Option<PeerId>,
}

/// See [`DialogsSearchState::suggested`].
#[derive(Debug, Clone, Default)]
struct SuggestedPeers {
    /// Version of the data and when it was read.
    read: Option<(u64, f64)>,
    top: Arc<Vec<TopPeerItem>>,
    recent: Arc<Vec<RecentPeerItem>>,
}

impl SuggestedPeers {
    /// Reads both again when the data changed, and once a second: "last seen" goes on.
    fn refresh(&mut self, backend: &dyn DialogsBackend, time: f64) {
        let version = backend.search_version();
        let fresh = self
            .read
            .is_some_and(|(of, at)| of == version && (0.0..1.0).contains(&(time - at)));
        if fresh {
            return;
        }
        self.read = Some((version, time));
        self.top = Arc::new(if backend.top_peers_enabled() {
            backend.top_peers()
        } else {
            Vec::new()
        });
        self.recent = Arc::new(backend.recent_search_peers());
    }
}

impl Default for DialogsSearchState {
    fn default() -> Self {
        Self {
            tab: SearchTab::Chats,
            chat_type_filter: ChatTypeFilter::All,
            in_peer: None,
            in_chat: None,
            in_archive: false,
            selected_tag: None,
            top_peers_expanded: false,
            messages_limit: 40,
            keyboard_index: None,
            sponsored_query: String::new(),
            sponsored_peers: Vec::new(),
            sponsored_info_open: None,
            media_tab: None,
            media_state: ListState::Ready,
            media_results: GlobalMediaPage::default(),
            media_limit: GLOBAL_MEDIA_PAGE_SIZE,
            media_results_key: None,
            media_version: None,
            shown_state: None,
            suggested: SuggestedPeers::default(),
            top_peer_menu: TopPeerMenu::default(),
        }
    }
}

impl DialogsSearchState {
    /// Builds a [`SearchRequest`] from the current query and filter state.
    #[must_use]
    pub fn build_request(&self, query: &str) -> SearchRequest {
        let (place, from) = self.place_and_sender();
        SearchRequest {
            place,
            from,
            query: query.to_owned(),
            tab: self.tab,
            chat_type_filter: self.chat_type_filter,
            in_peer: self.in_peer,
            in_archive: self.in_archive,
            selected_tag: self.selected_tag.clone(),
            messages_offset: 0,
            messages_limit: self.messages_limit,
        }
    }

    /// Resets transient search filters when leaving search mode.
    pub fn reset(&mut self) {
        self.tab = SearchTab::Chats;
        self.chat_type_filter = ChatTypeFilter::All;
        self.in_peer = None;
        self.in_chat = None;
        self.in_archive = false;
        self.selected_tag = None;
        self.top_peers_expanded = false;
        self.messages_limit = 40;
        self.keyboard_index = None;
        self.sponsored_query.clear();
        self.sponsored_peers.clear();
        self.sponsored_info_open = None;
    }

    /// Refreshes [`Self::sponsored_peers`] from `backend.sponsored_peers` when the query
    /// satisfies tdesktop's `Api::PeerSearch::request` rules (`Type::WithSponsored` and
    /// `query.len() >= kMinSponsoredQueryLength = 4`, non-hashtag/cashtag, global Chats tab).
    pub fn sync_sponsored_peers(&mut self, query: &str, backend: &dyn DialogsBackend) {
        self.read_sponsored_peers(
            query,
            |words| backend.sponsored_peers(words).unwrap_or_default(),
            |words| backend.sponsored_peers_loading(words),
        );
    }

    fn read_sponsored_peers(
        &mut self,
        query: &str,
        read: impl Fn(&str) -> Vec<SponsoredPeerInfo>,
        is_loading: impl Fn(&str) -> bool,
    ) {
        let trimmed = query.trim();
        let eligible = should_query_sponsored_peers(self, trimmed);
        if !eligible {
            self.sponsored_query.clear();
            self.sponsored_peers.clear();
            self.sponsored_info_open = None;
            return;
        }
        if self.sponsored_query == trimmed {
            return;
        }
        // Looked at again until they are here; those of the words before do not stay.
        self.sponsored_info_open = None;
        let (peers, waits) = read_or_wait(|| read(trimmed), Vec::is_empty, || is_loading(trimmed));
        self.sponsored_peers = peers;
        if !waits {
            self.sponsored_query = trimmed.to_owned();
        }
    }

    /// Moves keyboard selection across `total_items` by `delta` (`+1` or `-1`).
    pub fn move_keyboard_selection(&mut self, delta: isize, total_items: usize) {
        if total_items == 0 {
            self.keyboard_index = None;
            return;
        }
        let next = match self.keyboard_index {
            None => {
                if delta >= 0 {
                    0
                } else {
                    total_items - 1
                }
            }
            Some(cur) => {
                let raw = cur as isize + delta;
                raw.clamp(0, (total_items - 1) as isize) as usize
            }
        };
        self.keyboard_index = Some(next);
    }
}

/// Returns `true` when `query` and `state` qualify for a `contacts.getSponsoredPeers` lookup
/// (`Api::PeerSearch::request` in `api/api_peer_search.cpp:40-62`).
#[must_use]
pub fn should_query_sponsored_peers(state: &DialogsSearchState, query: &str) -> bool {
    let trimmed = query.trim();
    state.tab == SearchTab::Chats
        && state.in_peer.is_none()
        && !state.in_archive
        && trimmed.chars().count() >= MIN_SPONSORED_QUERY_LEN
        && is_hash_or_cashtag_search_query(trimmed) == HashOrCashtag::None
}

/// Builds the flat ordered list of keyboard-selectable items for the current search results.
#[must_use]
pub fn collect_search_keyboard_items(
    query: &str,
    results: &SearchResults,
    recent_peers: &[crate::dialogs::backend::RecentPeerItem],
) -> Vec<SearchKeyboardItem> {
    collect_search_keyboard_items_with_sponsored(query, results, &[], recent_peers)
}

/// Builds the flat ordered list of keyboard-selectable items including sponsored search peers.
#[must_use]
pub fn collect_search_keyboard_items_with_sponsored(
    query: &str,
    results: &SearchResults,
    sponsored_peers: &[SponsoredPeerInfo],
    recent_peers: &[crate::dialogs::backend::RecentPeerItem],
) -> Vec<SearchKeyboardItem> {
    if query.trim().is_empty() && results.is_empty() && sponsored_peers.is_empty() {
        return recent_peers
            .iter()
            .map(|r| SearchKeyboardItem::RecentPeer(r.peer_id))
            .collect();
    }
    let mut items = Vec::with_capacity(
        results.hashtags.len()
            + results.local_chats.len()
            + sponsored_peers.len()
            + results.global_peers.len()
            + results.messages.len(),
    );
    for h in &results.hashtags {
        items.push(SearchKeyboardItem::Hashtag(format!("{}{}", h.sigil, h.tag)));
    }
    for c in &results.local_chats {
        items.push(SearchKeyboardItem::LocalChat(c.peer_id));
    }
    for sp in sponsored_peers {
        items.push(SearchKeyboardItem::SponsoredPeer(sp.peer_id));
    }
    for g in &results.global_peers {
        items.push(SearchKeyboardItem::GlobalPeer(g.peer_id));
    }
    for m in &results.messages {
        items.push(SearchKeyboardItem::Message {
            peer_id: m.peer_id,
            msg_id: m.msg_id,
        });
    }
    items
}

/// Height of the search tabs strip (`st::dialogsSearchTabs.height`).
pub const SEARCH_TABS_HEIGHT: f32 = 33.0;

/// One label of the search tabs strip (`Dialogs::Suggestions` tab keys, `dialogs_suggestions.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStripTab {
    /// Chats / Channels / Apps / Posts scope.
    Scope(SearchTab),
    /// Global media list (`Tab::Media`): Photos, Videos, Links, Files, Music, Voice.
    Media(SearchStripMedia),
}

/// Media kinds of the search tabs strip, in tdesktop order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStripMedia {
    /// `lng_all_photos`.
    Photos,
    /// `lng_all_videos`.
    Videos,
    /// `lng_all_links`.
    Links,
    /// `lng_all_files`.
    Files,
    /// `lng_all_music`.
    Music,
    /// `lng_all_voice`.
    Voice,
}

/// All ten search strip tabs in tdesktop order (Downloads only appears with downloads).
pub const SEARCH_STRIP_TABS: [SearchStripTab; 10] = [
    SearchStripTab::Scope(SearchTab::Chats),
    SearchStripTab::Scope(SearchTab::Channels),
    SearchStripTab::Scope(SearchTab::Apps),
    SearchStripTab::Scope(SearchTab::PublicPosts),
    SearchStripTab::Media(SearchStripMedia::Photos),
    SearchStripTab::Media(SearchStripMedia::Videos),
    SearchStripTab::Media(SearchStripMedia::Links),
    SearchStripTab::Media(SearchStripMedia::Files),
    SearchStripTab::Media(SearchStripMedia::Music),
    SearchStripTab::Media(SearchStripMedia::Voice),
];

impl SearchStripTab {
    /// Localized label (`dialogs_suggestions.cpp` `labels`).
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Scope(tab) => tab.label(),
            Self::Media(SearchStripMedia::Photos) => tg_lang::tr::lng_all_photos(),
            Self::Media(SearchStripMedia::Videos) => tg_lang::tr::lng_all_videos(),
            Self::Media(SearchStripMedia::Links) => tg_lang::tr::lng_all_links(),
            Self::Media(SearchStripMedia::Files) => tg_lang::tr::lng_all_files(),
            Self::Media(SearchStripMedia::Music) => tg_lang::tr::lng_all_music(),
            Self::Media(SearchStripMedia::Voice) => tg_lang::tr::lng_all_voice(),
        }
    }
}

/// The strip of tabs in `bar`. Returns the clicked tab; the media tabs switch the column to
/// global media results (`dialogs_search_from_controllers.cpp`).
fn show_search_tabs_strip(
    ui: &mut Ui,
    bar: Rect,
    active: SearchStripTab,
    colors: &DialogColors<'_>,
) -> Option<SearchStripTab> {
    let tabs = SEARCH_STRIP_TABS.map(|tab| {
        let label = tab.label();
        SliderTab {
            spoken: label.clone(),
            label,
            badge: None,
            active: tab == active,
        }
    });
    let clicked = show_slider_tabs(
        ui,
        "tg_search_tabs_strip",
        bar,
        egui::Role::Tab,
        &tabs,
        colors,
    )?;
    SEARCH_STRIP_TABS.get(clicked).copied()
}

impl SearchStripMedia {
    /// Global media section queried for this tab (`Storage::SharedMediaType`); Photos and
    /// Videos share the photo/video section and are split by item kind.
    #[must_use]
    pub const fn shared_media_tab(self) -> SharedMediaTab {
        match self {
            Self::Photos | Self::Videos => SharedMediaTab::PhotosVideos,
            Self::Links => SharedMediaTab::Links,
            Self::Files => SharedMediaTab::Files,
            Self::Music => SharedMediaTab::Music,
            Self::Voice => SharedMediaTab::Voice,
        }
    }

    fn keeps(self, item: &MediaItem) -> bool {
        match self {
            Self::Photos => matches!(item, MediaItem::Photo { .. }),
            Self::Videos => matches!(item, MediaItem::Video { .. }),
            Self::Links | Self::Files | Self::Music | Self::Voice => true,
        }
    }
}

/// Loads global media results for the active media tab and `query` through
/// `InfoBackend::global_media` (`messages.searchGlobal` in live mode), refreshing only when
/// the tab, query or limit changed, or what is known changed while the results are not here:
/// `version` is [`DialogsBackend::search_version`]. Call once per frame before rendering the
/// search column.
pub fn sync_global_media(
    state: &mut DialogsSearchState,
    query: &str,
    backend: &dyn InfoBackend,
    version: u64,
) {
    read_global_media(
        state,
        query,
        version,
        |tab, query, limit| backend.global_media(tab, query, limit),
        |tab, query| backend.global_media_state(tab, query),
    );
}

fn read_global_media(
    state: &mut DialogsSearchState,
    query: &str,
    version: u64,
    read: impl Fn(SharedMediaTab, &str, usize) -> GlobalMediaPage,
    list_state: impl Fn(SharedMediaTab, &str) -> ListState,
) {
    let Some(media) = state.media_tab else {
        state.media_results_key = None;
        return;
    };
    let key = (media, query.trim().to_owned(), state.media_limit);
    let same_data = state.media_version == Some(version);
    if state.media_results_key.as_ref() == Some(&key)
        && (state.media_state == ListState::Ready || same_data)
    {
        return;
    }
    state.media_version = Some(version);
    let tab = media.shared_media_tab();
    // The answer can come between the two questions: what was read before it is not the end then.
    let (mut page, media_state) = read_list(
        || read(tab, &key.1, state.media_limit),
        |_| true,
        || list_state(tab, &key.1),
    );
    state.media_state = media_state;
    page.entries.retain(|e| media.keeps(&e.item));
    state.media_results = page;
    state.media_results_key = Some(key);
}

/// What is said about a search that is still on its way, or did not come.
pub(crate) fn search_note(state: ListState) -> Option<String> {
    match state {
        ListState::Ready => None,
        ListState::Loading => Some(tg_lang::tr::lng_contacts_loading()),
        ListState::Failed => Some("The search failed.\nTrying again soon.".to_owned()),
    }
}

fn show_global_media_results(
    ui: &mut Ui,
    state: &mut DialogsSearchState,
    media: SearchStripMedia,
    palette: &Palette,
) -> Option<SearchViewAction> {
    let selected = std::collections::HashSet::new();
    let dialog_colors = DialogColors::new(palette);
    let colors: &dyn tg_ui::stand_in::Colors = &dialog_colors;
    if state.media_results.entries.is_empty() {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            let note = search_note(state.media_state);
            ui.label(
                egui::RichText::new(note.unwrap_or_else(tg_lang::tr::lng_search_tab_no_results))
                    .font(FontId::new(13.0, family_regular()))
                    .color(colors.color("windowSubTextFg")),
            );
        });
        return None;
    }
    match GlobalMediaSection::show_entries(
        ui,
        media.shared_media_tab(),
        &state.media_results,
        &selected,
        colors,
    )? {
        GlobalMediaAction::OpenMedia {
            peer_id, item_id, ..
        } => Some(SearchViewAction::OpenMessage {
            peer_id,
            msg_id: MsgId(item_id),
        }),
        GlobalMediaAction::OpenSourceChat { peer_id, msg_id } => {
            Some(SearchViewAction::OpenMessage { peer_id, msg_id })
        }
        GlobalMediaAction::LoadMore => {
            state.media_limit += GLOBAL_MEDIA_PAGE_SIZE;
            None
        }
        _ => None,
    }
}

/// Renders the search scope tab strip and optional search tags. A search that began in a chat has
/// its own strip instead ([`super::search_in_chat`]).
pub fn show_search_header_tabs(
    ui: &mut Ui,
    query: &str,
    state: &mut DialogsSearchState,
    backend: &dyn DialogsBackend,
    palette: &Palette,
) -> Option<SearchViewAction> {
    if state.in_chat.is_some() {
        let action = show_in_chat_header(ui, query, state, backend, palette);
        return action.or(show_search_tags(ui, state, backend, palette));
    }
    let colors = DialogColors::new(palette);
    let mut action = None;
    let width = ui.available_width();
    let (_, tab_bar) = ui.allocate_space(Vec2::new(width, SEARCH_TABS_HEIGHT));
    let active = state
        .media_tab
        .map_or(SearchStripTab::Scope(state.tab), SearchStripTab::Media);
    match show_search_tabs_strip(ui, tab_bar, active, &colors) {
        Some(SearchStripTab::Scope(tab)) => {
            state.media_tab = None;
            action = Some(SearchViewAction::SetTab(tab));
        }
        Some(SearchStripTab::Media(media)) => {
            if state.media_tab != Some(media) {
                state.media_limit = GLOBAL_MEDIA_PAGE_SIZE;
            }
            state.media_tab = Some(media);
            state.keyboard_index = None;
        }
        None => {}
    }
    action.or(show_search_tags(ui, state, backend, palette))
}

/// Optional Saved Messages / tag filter strip (`dialogs_search_tags.cpp`).
fn show_search_tags(
    ui: &mut Ui,
    state: &DialogsSearchState,
    backend: &dyn DialogsBackend,
    palette: &Palette,
) -> Option<SearchViewAction> {
    let mut action = None;
    let in_saved =
        state.in_peer.is_some() && state.in_peer == Some(backend.saved_messages_peer_id());
    let tags = if in_saved {
        backend.search_tags()
    } else {
        Vec::new()
    };
    if !tags.is_empty() {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(10.0);
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            for tag in &tags {
                let selected = state.selected_tag.as_deref() == Some(tag.id.as_str());
                let label = format!("#{} {}", tag.label, tag.count);
                let fill = if selected {
                    palette.window_bg_active
                } else {
                    palette.input_bg
                };
                let fg = if selected {
                    Color32::WHITE
                } else {
                    palette.window_bold_fg
                };
                let resp = ui.add(
                    egui::Button::new(egui::RichText::new(label).size(11.5).color(fg))
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(11)),
                );
                if resp.clicked() {
                    action = Some(SearchViewAction::ToggleTag(tag.id.clone()));
                }
            }
        });
        ui.add_space(4.0);
    }

    action
}

/// Renders either the empty-query Search Suggestions (`TopPeersStrip` + `Recent` peers)
/// or the live grouped Search Results (`Hashtags`, `Chats`, `Global Search`, `Messages`).
#[allow(clippy::too_many_arguments)]
pub fn show_search_body(
    ui: &mut Ui,
    query: &str,
    state: &mut DialogsSearchState,
    results: &SearchResults,
    backend: &dyn DialogsBackend,
    active_peer: PeerId,
    now: LocalDateTime,
    palette: &Palette,
) -> Option<SearchViewAction> {
    let colors = DialogColors::new(palette);
    let width = ui.available_width();

    if let Some(media) = state.media_tab {
        return show_global_media_results(ui, state, media, palette);
    }

    let (_, sender) = state.place_and_sender();
    let nothing_asked = query.trim().is_empty() && state.selected_tag.is_none() && sender.is_none();
    if nothing_asked && state.in_peer.is_some() && state.in_chat.is_some() {
        // `SearchEmpty`: nothing is suggested in a chat.
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(tg_lang::tr::lng_dlg_search_for_messages())
                    .font(FontId::new(13.0, family_regular()))
                    .color(colors.sub_text_fg()),
            );
        });
        return None;
    }
    if nothing_asked {
        if state.tab == SearchTab::PublicPosts {
            show_public_posts_intro(ui, width, results.posts_flood.as_ref(), &colors);
            return None;
        }
        return show_search_suggestions(ui, width, state, backend, &colors);
    }

    let mut action = None;
    let mut flat_idx = 0usize;

    if state.tab == SearchTab::PublicPosts
        && let Some(ref flood) = results.posts_flood
    {
        show_public_posts_flood_banner(ui, width, flood, &colors);
    }

    // 1. Hashtags / cashtags section (`dialogs_inner_widget.cpp:1551-1604`).
    if !results.hashtags.is_empty() {
        let typed_prefix = query.trim().trim_start_matches(['#', '$']);
        for h in &results.hashtags {
            let full_tag = format!("{}{}", h.sigil, h.tag);
            let (row_rect, resp) =
                ui.allocate_exact_size(Vec2::new(width, HASHTAG_ROW_HEIGHT), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(flat_idx);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let bg = if selected {
                colors.color("dialogsBgOver")
            } else {
                colors.window_bg()
            };
            ui.painter().rect_filled(row_rect, CornerRadius::ZERO, bg);

            // Split prefix (highlighted in accent blue) + suffix (`dialogs_inner_widget.cpp:1576-1597`).
            let font = font_id_from_style(st::dialogs_text_font);
            let match_len = typed_prefix.len().min(h.tag.len());
            let (first, second) = if match_len > 0 && h.tag.is_char_boundary(match_len) {
                (
                    format!("{}{}", h.sigil, &h.tag[..match_len]),
                    h.tag[match_len..].to_owned(),
                )
            } else {
                (String::new(), full_tag.clone())
            };

            let mut x = row_rect.left() + 14.0;
            if !first.is_empty() {
                let g = ui
                    .painter()
                    .layout_no_wrap(first, font.clone(), colors.active_text_fg());
                let w = g.size().x;
                ui.painter().galley(
                    Pos2::new(x, row_rect.center().y - g.size().y * 0.5),
                    g,
                    colors.active_text_fg(),
                );
                x += w;
            }
            if !second.is_empty() {
                ui.painter().text(
                    Pos2::new(x, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    second,
                    font,
                    colors.bold_fg(),
                );
            }

            // Hover close `x` to remove recent hashtag.
            let mut removed_clicked = false;
            if selected {
                let close_rect = Rect::from_center_size(
                    Pos2::new(row_rect.right() - 20.0, row_rect.center().y),
                    Vec2::splat(20.0),
                );
                let close_resp = ui.interact(
                    close_rect,
                    ui.scope_id().with(("htag_rm", flat_idx)),
                    Sense::click(),
                );
                paint_style_icon(
                    ui.painter(),
                    close_rect,
                    st::box_title_close_icon,
                    &colors,
                    Some(colors.sub_text_fg()),
                );
                if close_resp.clicked() {
                    action = Some(SearchViewAction::RemoveHashtag(h.tag.clone()));
                    removed_clicked = true;
                }
            }
            if !removed_clicked && resp.clicked() {
                action = Some(SearchViewAction::CompleteHashtag(full_tag));
            }
            flat_idx += 1;
        }
    }

    // 2. Local chats & contacts (`_filterResults` in `dialogs_inner_widget.cpp:1605-1621`).
    if !results.local_chats.is_empty() {
        let row_h = st::dialogs_row_height.0 as f32;
        for item in &results.local_chats {
            let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(flat_idx);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let paint_state = RowPaintState {
                active: item.peer_id == active_peer,
                selected,
                narrow: false,
                dragging: false,
                show_folder_tags: false,
                anim_time_secs: ui.ctx().input(|i| i.time),
            };
            paint_dialog_row(
                ui.painter(),
                row_rect,
                item,
                now,
                paint_state,
                palette,
                &colors,
            );
            if resp.clicked() {
                action = Some(SearchViewAction::OpenPeer(item.peer_id));
            }
            flat_idx += 1;
        }
    }

    // 3. Global search section (`_peerSearchResults`, `lng_search_global_results`),
    //    with sponsored peers (`contacts.getSponsoredPeers`) listed first as in tdesktop.
    if !state.sponsored_peers.is_empty() || !results.global_peers.is_empty() {
        let (_, bar_rect) = ui.allocate_space(Vec2::new(width, SEARCHED_BAR_HEIGHT));
        paint_section_bar(
            ui.painter(),
            bar_rect,
            &tg_lang::tr::lng_search_global_results(),
            None,
            &colors,
        );

        let row_h = st::dialogs_row_height.0 as f32;
        for peer in &state.sponsored_peers {
            let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(flat_idx);
            let hover_pos = ui.ctx().pointer_hover_pos();
            let approx_badge_hovered = hover_pos.is_some_and(|p| {
                row_rect.contains(p) && p.x > row_rect.right() - 62.0 && p.y < row_rect.top() + 34.0
            });
            let row_aria = format!("{} (Sponsored)", peer.title);
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, row_aria.clone())
            });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let ad_rect = paint_sponsored_peer_row(
                ui.painter(),
                row_rect,
                peer,
                peer.peer_id == active_peer,
                selected,
                approx_badge_hovered,
                palette,
                &colors,
            );
            let ad_resp = ui.interact(
                ad_rect,
                ui.scope_id().with(("sponsored_ad_btn", peer.peer_id.0)),
                Sense::click(),
            );
            ad_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("About sponsored result {}", peer.title),
                )
            });
            if ad_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if ad_resp.clicked() {
                action = Some(SearchViewAction::ToggleSponsoredInfo(peer.peer_id));
            } else if resp.clicked() {
                action = Some(SearchViewAction::OpenPeer(peer.peer_id));
            }

            if state.sponsored_info_open == Some(peer.peer_id) {
                let info_line = peer
                    .sponsor_info
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(peer.additional_info.as_deref().filter(|s| !s.is_empty()))
                    .unwrap_or("Sponsored search result shown based on your search query.");
                let (info_rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
                ui.painter().rect_filled(
                    info_rect,
                    CornerRadius::ZERO,
                    colors.color("windowBgRipple"),
                );
                let info_font = font_id_from_style(st::searched_bar_font);
                let info_left = info_rect.left() + 14.0;
                let info_max_w = (info_rect.right() - info_left - 12.0).max(24.0) as i32;
                let elided = elide_text_right(info_line, info_max_w, |s| {
                    measure_text_i32(ui.painter(), s, info_font.clone())
                });
                ui.painter().text(
                    Pos2::new(info_left, info_rect.center().y),
                    Align2::LEFT_CENTER,
                    elided,
                    info_font,
                    colors.sub_text_fg(),
                );
            }
            flat_idx += 1;
        }

        for peer in &results.global_peers {
            let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(flat_idx);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            paint_global_peer_row(
                ui.painter(),
                row_rect,
                peer,
                peer.peer_id == active_peer,
                selected,
                palette,
                &colors,
            );
            if resp.clicked() {
                action = Some(SearchViewAction::OpenPeer(peer.peer_id));
            }
            flat_idx += 1;
        }
    }

    // 4. Messages / Public Posts section with highlighted query (`_searchResults`).
    if !results.messages.is_empty() {
        let (_, bar_rect) = ui.allocate_space(Vec2::new(width, SEARCHED_BAR_HEIGHT));
        let heading = if state.tab == SearchTab::PublicPosts {
            if results.total_messages == 1 {
                "Found 1 public post".to_owned()
            } else {
                format!("Found {} public posts", results.total_messages)
            }
        } else {
            strings::search_found_results(results.total_messages as i64)
        };
        let filter_label = state.chat_type_filter.label();
        let show_chat_filter = state.tab != SearchTab::PublicPosts && state.in_peer.is_none();
        let filter_hovered = show_chat_filter
            && ui
                .ctx()
                .pointer_hover_pos()
                .is_some_and(|p| bar_rect.contains(p) && p.x > bar_rect.right() - 90.0);
        if let Some(filter_rect) = paint_section_bar(
            ui.painter(),
            bar_rect,
            &heading,
            show_chat_filter.then_some((filter_label.as_str(), filter_hovered)),
            &colors,
        ) {
            let f_resp = ui.interact(
                filter_rect,
                ui.scope_id().with("msg_chat_type_filter"),
                Sense::click(),
            );
            if f_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if f_resp.clicked() {
                action = Some(SearchViewAction::CycleChatTypeFilter);
            }
        }

        let row_h = st::dialogs_row_height.0 as f32;
        for msg in &results.messages {
            let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(flat_idx);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if !ui.is_rect_visible(row_rect) {
                flat_idx += 1;
                continue;
            }
            let in_chat = state.in_peer.is_some().then(|| msg.in_its_chat());
            paint_message_search_row(
                ui.painter(),
                row_rect,
                in_chat.as_ref().unwrap_or(msg),
                query,
                now,
                false,
                selected,
                palette,
                &colors,
            );
            if resp.clicked() {
                action = Some(SearchViewAction::OpenMessage {
                    peer_id: msg.peer_id,
                    msg_id: msg.msg_id,
                });
            }
            flat_idx += 1;
        }

        if results.has_more_messages {
            ui.add_space(6.0);
            let more_label = if state.tab == SearchTab::PublicPosts {
                "Load more posts"
            } else {
                strings::LOAD_MORE_MESSAGES
            };
            ui.vertical_centered(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(more_label)
                                .font(font_id_from_style(st::searched_bar_font))
                                .color(colors.active_text_fg()),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                    )
                    .clicked()
                {
                    action = Some(SearchViewAction::LoadMoreMessages);
                }
            });
            ui.add_space(6.0);
        }
    }

    let search_state = state
        .shown_state
        .unwrap_or_else(|| backend.search_state(&state.build_request(query)));
    if let Some(note) = search_note(search_state) {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(note)
                    .font(font_id_from_style(st::searched_bar_font))
                    .color(colors.sub_text_fg()),
            );
        });
        ui.add_space(12.0);
    } else if results.is_empty() && state.sponsored_peers.is_empty() {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(tg_lang::tr::lng_search_tab_no_results())
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.bold_fg()),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tg_lang::tr::lng_search_tab_no_results_text(query.trim()))
                    .font(font_id_from_style(st::searched_bar_font))
                    .color(colors.sub_text_fg()),
            );
        });
    }

    action
}

/// Renders the empty-query Public Posts intro & daily quota notice (`dialogs_search_posts.cpp`).
fn show_public_posts_intro(
    ui: &mut Ui,
    width: f32,
    flood: Option<&crate::dialogs::backend::PostsSearchFloodInfo>,
    colors: &DialogColors<'_>,
) {
    if let Some(info) = flood {
        show_public_posts_flood_banner(ui, width, info, colors);
    }
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new("Search Public Posts")
                .font(font_id_from_style(st::semibold_font))
                .color(colors.bold_fg()),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "Enter keywords or a #hashtag to search posts across all public Telegram channels.",
            )
            .font(font_id_from_style(st::searched_bar_font))
            .color(colors.sub_text_fg()),
        );
    });
}

/// Renders the daily free-search quota / Stars status bar for `channels.searchPosts`.
fn show_public_posts_flood_banner(
    ui: &mut Ui,
    width: f32,
    flood: &crate::dialogs::backend::PostsSearchFloodInfo,
    colors: &DialogColors<'_>,
) {
    let text = if flood.query_is_free || flood.remains > 0 {
        if flood.total_daily > 0 {
            format!(
                "Public posts search: {}/{} free searches remaining today",
                flood.remains.max(0),
                flood.total_daily
            )
        } else {
            "Public posts search: free search available".to_owned()
        }
    } else if flood.stars_amount > 0 {
        format!(
            "Daily free searches used · Extra search costs {} Stars",
            flood.stars_amount
        )
    } else {
        "Daily free public posts search limit reached".to_owned()
    };
    let (_, bar_rect) = ui.allocate_space(Vec2::new(width, SEARCHED_BAR_HEIGHT));
    paint_section_bar(ui.painter(), bar_rect, &text, None, colors);
}

/// Renders the focused-empty search view: `TopPeersStrip` ("Frequent contacts") + `Recent` peers list.
fn show_search_suggestions(
    ui: &mut Ui,
    width: f32,
    state: &mut DialogsSearchState,
    backend: &dyn DialogsBackend,
    colors: &DialogColors<'_>,
) -> Option<SearchViewAction> {
    let mut action = None;
    let time = ui.input(|i| i.time);
    let view = ui.clip_rect().height();
    let from = ui.cursor().top();
    state.suggested.refresh(backend, time);
    let top_peers = Arc::clone(&state.suggested.top);
    if !top_peers.is_empty() {
        let (_, bar_rect) = ui.allocate_space(Vec2::new(width, SEARCHED_BAR_HEIGHT));
        // `TopPeersStrip::setupHeader`.
        let can_expand = top_peers.len() as f32 * TOP_PEER_CELL_WIDTH
            > width + (TOP_PEER_CELL_WIDTH * 2.0 / 3.0).floor();
        let toggle_label = if !can_expand {
            None
        } else if state.top_peers_expanded {
            Some(tg_lang::tr::lng_recent_frequent_collapse())
        } else {
            Some(tg_lang::tr::lng_recent_frequent_all())
        };
        let hovered_toggle = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|p| bar_rect.contains(p) && p.x > bar_rect.right() - 80.0);
        if let Some(toggle_rect) = paint_section_bar(
            ui.painter(),
            bar_rect,
            &tg_lang::tr::lng_recent_frequent(),
            toggle_label.as_deref().map(|l| (l, hovered_toggle)),
            colors,
        ) {
            let resp = ui.interact(
                toggle_rect,
                ui.scope_id().with("top_peers_toggle"),
                Sense::click(),
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                state.top_peers_expanded = !state.top_peers_expanded;
            }
        }

        if let Some(act) = show_top_peers_strip(
            ui,
            width,
            &top_peers,
            state.top_peers_expanded && can_expand,
            backend.saved_messages_peer_id(),
            &mut state.top_peer_menu,
            colors,
        ) {
            action = Some(act);
        }
    }

    // Recent search peers section (`RecentsController` in `dialogs_suggestions.cpp`).
    let recent = Arc::clone(&state.suggested.recent);
    if recent.is_empty() {
        let left = view - (ui.cursor().top() - from);
        show_empty_recent(ui, left, colors);
    } else {
        let (_, bar_rect) = ui.allocate_space(Vec2::new(width, SEARCHED_BAR_HEIGHT));
        let clear_hovered = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|p| bar_rect.contains(p) && p.x > bar_rect.right() - 80.0);
        let clear_all = tg_lang::tr::lng_recent_clear();
        if let Some(clear_rect) = paint_section_bar(
            ui.painter(),
            bar_rect,
            &tg_lang::tr::lng_recent_title(),
            Some((clear_all.as_str(), clear_hovered)),
            colors,
        ) {
            let resp = ui.interact(
                clear_rect,
                ui.scope_id().with("recent_clear_all"),
                Sense::click(),
            );
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Link, true, clear_all.as_str())
            });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                action = Some(SearchViewAction::ClearRecentPeers);
            }
        }

        for (idx, item) in recent.iter().enumerate() {
            let (row_rect, resp) =
                ui.allocate_exact_size(Vec2::new(width, RECENT_PEER_ROW_HEIGHT), Sense::click());
            let selected = resp.hovered() || state.keyboard_index == Some(idx);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.painter().rect_filled(
                row_rect,
                CornerRadius::ZERO,
                if selected {
                    colors.color("dialogsBgOver")
                } else {
                    colors.window_bg()
                },
            );

            let photo_rect = Rect::from_min_size(
                row_rect.min
                    + Vec2::new(
                        st::recent_peers_item.photo_position.x.0 as f32,
                        st::recent_peers_item.photo_position.y.0 as f32,
                    ),
                Vec2::splat(st::recent_peers_item.photo_size.0 as f32),
            );
            paint_peer_userpic(
                ui.painter(),
                photo_rect,
                item.peer_id,
                item.special,
                item.color_index,
                &item.title,
                colors,
            );

            let text_left = row_rect.left() + st::recent_peers_item.name_position.x.0 as f32;
            let right_edge = row_rect.right() - if selected { 34.0 } else { 12.0 };

            let name_font = font_id_from_style(st::semibold_font);
            let title = elide_text_right(
                &item.title,
                (right_edge - text_left).max(16.0) as i32,
                |s| measure_text_i32(ui.painter(), s, name_font.clone()),
            );
            paint_semibold_text(
                ui.painter(),
                Pos2::new(
                    text_left,
                    row_rect.top() + st::recent_peers_item.name_position.y.0 as f32 + 9.0,
                ),
                Align2::LEFT_CENTER,
                &title,
                name_font,
                colors.bold_fg(),
            );

            let status_fg = if item.status == tg_lang::tr::lng_status_online() {
                colors.active_text_fg()
            } else {
                colors.sub_text_fg()
            };
            ui.painter().text(
                Pos2::new(
                    text_left,
                    row_rect.top() + st::recent_peers_item.status_position.y.0 as f32 + 9.0,
                ),
                Align2::LEFT_CENTER,
                &item.status,
                font_id_from_style(st::dialogs_text_font),
                status_fg,
            );

            if !selected && item.unread_count > 0 {
                let badge_st = UnreadBadgeStyle {
                    muted: item.muted,
                    align: Align::Right,
                    ..UnreadBadgeStyle::default()
                };
                paint_unread_badge(
                    ui.painter(),
                    &item.unread_count.to_string(),
                    Pos2::new(row_rect.right() - 12.0, row_rect.center().y - 9.5),
                    &badge_st,
                    UnreadBadgeKind::Dialogs,
                    0,
                    colors,
                );
            }

            let mut rm_clicked = false;
            if selected {
                let rm_rect = Rect::from_center_size(
                    Pos2::new(row_rect.right() - 20.0, row_rect.center().y),
                    Vec2::splat(20.0),
                );
                let rm_resp = ui.interact(
                    rm_rect,
                    ui.scope_id().with(("recent_rm", item.peer_id.0)),
                    Sense::click(),
                );
                paint_style_icon(
                    ui.painter(),
                    rm_rect,
                    st::box_title_close_icon,
                    colors,
                    Some(colors.sub_text_fg()),
                );
                if rm_resp.clicked() {
                    action = Some(SearchViewAction::RemoveRecentPeer(item.peer_id));
                    rm_clicked = true;
                }
            }

            if !rm_clicked && resp.clicked() {
                action = Some(SearchViewAction::OpenPeer(item.peer_id));
            }
        }
    }

    action
}

fn show_top_peers_strip(
    ui: &mut Ui,
    width: f32,
    peers: &[TopPeerItem],
    expanded: bool,
    saved_messages: PeerId,
    menu: &mut TopPeerMenu,
    colors: &DialogColors<'_>,
) -> Option<SearchViewAction> {
    let mut action = None;
    let in_row = (width / TOP_PEER_CELL_WIDTH).floor().max(1.0) as usize;
    let mut show_row = |ui: &mut Ui, row: &[TopPeerItem]| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for peer in row {
                let contexted = menu.peer == Some(peer.peer_id);
                let special = if peer.peer_id == saved_messages {
                    SpecialRowKind::SavedMessages
                } else {
                    SpecialRowKind::None
                };
                let resp = show_top_peer_cell(ui, peer, special, contexted, colors);
                if resp.clicked() {
                    action = Some(SearchViewAction::OpenPeer(peer.peer_id));
                } else if resp.secondary_clicked() {
                    menu.peer = Some(peer.peer_id);
                    let at = resp.interact_pointer_pos().unwrap_or(resp.rect.center());
                    menu.menu.open_at(ui.ctx(), at);
                }
            }
        });
    };

    if expanded {
        for row in peers.chunks(in_row) {
            show_row(ui, row);
        }
    } else {
        ScrollArea::horizontal()
            .id_salt("tg_top_peers_strip")
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| show_row(ui, peers));
    }

    // `Suggestions::setupChats`, `showMenuRequests`.
    if let Some(peer) = menu.peer {
        let rows = [EntryMenuRow::attention(
            "remove",
            tg_lang::tr::lng_recent_remove(),
            Some(st::menu_icon_delete_attention),
        )];
        let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, colors);
        let id = ui.scope_id().with("tg_top_peer_menu");
        if menu
            .menu
            .show(ui.ctx(), id, &rows, &style, colors)
            .is_some()
        {
            action = Some(SearchViewAction::RemoveTopPeer(peer));
        }
        if !menu.menu.is_open() {
            menu.peer = None;
        }
    }
    action
}

/// One person of `TopPeersStrip::paintStrip`.
fn show_top_peer_cell(
    ui: &mut Ui,
    peer: &TopPeerItem,
    special: SpecialRowKind,
    contexted: bool,
    colors: &DialogColors<'_>,
) -> egui::Response {
    let style = &st::top_peers;
    let (cell_rect, resp) = ui.allocate_exact_size(
        Vec2::new(TOP_PEER_CELL_WIDTH, TOP_PEER_CELL_HEIGHT),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, peer.full_title.as_str())
    });
    let selected = resp.hovered() || contexted;
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let margin = st::top_peers_margin;
    let inner = Rect::from_min_max(
        cell_rect.min + Vec2::new(margin.left.0 as f32, margin.top.0 as f32),
        cell_rect.max - Vec2::new(margin.right.0 as f32, margin.bottom.0 as f32),
    );
    let radius = st::top_peers_radius.0 as f32;
    if selected {
        ui.painter()
            .rect_filled(inner, radius, colors.color("windowBgOver"));
    }
    update_and_paint_ripple(
        ui.painter(),
        resp.id,
        inner,
        RippleMask::RoundRect(radius),
        &RippleAnimationStyle::default_ripple(colors),
        resp.is_pointer_button_down_on(),
        None,
    );

    let photo_rect = Rect::from_min_size(
        cell_rect.min + Vec2::new(style.photo_left.0 as f32, style.photo_top.0 as f32),
        Vec2::splat(style.photo.0 as f32),
    );
    paint_peer_userpic(
        ui.painter(),
        photo_rect,
        peer.peer_id,
        special,
        peer.color_index,
        &peer.full_title,
        colors,
    );

    // What lies over the userpic has a gap around it (`TopPeersStrip::paintUserpic`).
    let behind = if selected {
        colors.color("windowBgOver")
    } else {
        colors.window_bg()
    };
    if peer.online {
        let size = st::dialogs_online_badge_size.0 as f32;
        let skip = st::dialogs_online_badge_skip;
        let dot =
            photo_rect.max - Vec2::new(skip.x.0 as f32 + size / 2.0, skip.y.0 as f32 + size / 2.0);
        let stroke = st::dialogs_online_badge_stroke.0 as f32 / 2.0;
        ui.painter().circle_filled(dot, size / 2.0 + stroke, behind);
        ui.painter()
            .circle_filled(dot, size / 2.0 - stroke, colors.online_badge_fg(false));
    }
    if peer.unread_count > 0 {
        let badge_st = UnreadBadgeStyle {
            muted: peer.muted,
            selected,
            align: Align::Right,
            ..UnreadBadgeStyle::default()
        };
        let text = tg_history::format_unread_counter_short(
            i32::try_from(peer.unread_count).unwrap_or(i32::MAX),
        );
        let text_w = measure_text_i32(ui.painter(), &text, badge_st.font.font_id());
        let size = unread_badge_size_for_text_width(text_w as f32, &badge_st);
        let badge = Rect::from_min_size(photo_rect.right_top() - Vec2::new(size.x, 0.0), size);
        ui.painter()
            .rect_filled(badge.expand(1.5), size.y / 2.0 + 1.5, behind);
        paint_unread_badge(
            ui.painter(),
            &text,
            photo_rect.right_top(),
            &badge_st,
            UnreadBadgeKind::Dialogs,
            0,
            colors,
        );
    }

    let name_font = font_id_from_style(style.name_style.font);
    let name_w = TOP_PEER_CELL_WIDTH - 2.0 * style.name_left.0 as f32;
    let name = if special == SpecialRowKind::SavedMessages {
        tg_lang::tr::lng_saved_messages()
    } else {
        peer.short_name.clone()
    };
    let label = elide_text_right(&name, name_w as i32, |s| {
        measure_text_i32(ui.painter(), s, name_font.clone())
    });
    ui.painter().text(
        Pos2::new(
            cell_rect.center().x,
            cell_rect.top() + style.name_top.0 as f32,
        ),
        Align2::CENTER_TOP,
        label,
        name_font,
        colors.color("dialogsNameFg"),
    );
    resp
}

/// Renders a chip pill for an active search scope restriction (e.g. searching inside Archive or a peer).
pub fn paint_search_scope_chip(ui: &mut Ui, label: &str, palette: &Palette) -> bool {
    let colors = DialogColors::new(palette);
    let accent = colors.color("windowBgActive");
    let active_fg = colors.active_text_fg();
    let font = FontId::new(11.5, family_regular());
    let g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), active_fg);
    let size = Vec2::new(g.size().x + 26.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(11),
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(11),
        Stroke::new(1.0, accent),
        StrokeKind::Inside,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        active_fg,
    );
    let x_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 10.0, rect.center().y),
        Vec2::splat(10.0),
    );
    paint_style_icon(
        ui.painter(),
        x_rect,
        st::box_title_close_icon,
        &colors,
        Some(active_fg),
    );
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer comes after the page was read and before the state is: the results show, also
    /// the next page of a list that shows its first one.
    #[test]
    fn found_media_that_come_between_two_questions_are_shown() {
        let mut state = DialogsSearchState {
            media_tab: Some(SearchStripMedia::Files),
            ..DialogsSearchState::default()
        };
        let reads = std::cell::Cell::new(0);
        let page = |total| GlobalMediaPage {
            total_count: total,
            ..GlobalMediaPage::default()
        };
        let read = |_: SharedMediaTab, _: &str, _: usize| {
            reads.set(reads.get() + 1);
            page(if reads.get() > 1 { 40 } else { 20 })
        };
        for _ in 0..3 {
            read_global_media(&mut state, "cats", 1, read, |_, _| ListState::Ready);
        }
        assert_eq!(state.media_results.total_count, 40);
        assert_eq!(state.media_state, ListState::Ready);
        assert_eq!(reads.get(), 2, "not in every frame");
    }

    fn sponsored() -> SponsoredPeerInfo {
        SponsoredPeerInfo {
            peer_id: PeerId(5),
            random_id: vec![1],
            title: "An ad".to_owned(),
            username: None,
            sponsor_info: None,
            additional_info: None,
            color_index: 0,
            premium: false,
            verified: false,
        }
    }

    #[test]
    fn a_sponsored_chat_that_comes_between_two_questions_is_shown() {
        let mut state = DialogsSearchState::default();
        let reads = std::cell::Cell::new(0);
        let read = |_: &str| {
            reads.set(reads.get() + 1);
            let is_here = reads.get() > 1;
            is_here.then(sponsored).into_iter().collect()
        };
        for _ in 0..3 {
            state.read_sponsored_peers("rustgram", read, |_| false);
        }
        assert_eq!(state.sponsored_peers.len(), 1);
        assert_eq!(reads.get(), 2, "not in every frame");
    }
}
