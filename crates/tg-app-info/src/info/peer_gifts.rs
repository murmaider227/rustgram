//! The gifts of a profile (`Info::PeerGifts::InnerWidget`, `info/peer_gifts/info_peer_gifts_widget.cpp`):
//! the whole list page by page, its filter menu, the collections, and the menu of a gift. The boxes
//! are in [`super::peer_gift_box`].
//!
//! The list belongs to one profile and one filter; another one of these starts it again. What the
//! server is asked for goes on when the page is left, and is told when it is there
//! ([`PeerGifts::settle`]).

use std::time::Duration;

use egui::{
    Color32, CornerRadius, CursorIcon, Id, LayerId, Order, Pos2, Rect, Role, ScrollArea, Sense, Ui,
    UiBuilder, Vec2, WidgetInfo,
};
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::info::peer_gifts::{GiftPinned, GiftRights, GiftsSlice, ProfileGifts, with_gifts};
use tg_app_core::payments::backend::ReceivedGiftItem;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_app_core::view_work::ViewWork;
use tg_lang::tr;
use tg_payments::star_gifts::{GiftCollection, PeerGiftsFilter, SavedStarGift, UniqueGift};
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, LinkButtonStyle, PopupMenuStyle, RoundButtonStyle, ToggleStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::{LinkButton, RoundButton};
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

use crate::info::peer_gift_box::{GiftBox, GiftBoxKind, Question, SellBox};
use crate::info::story_grid::centered_note;
use crate::info::wrap_widget::InfoWrapEvent;
use crate::payments::gift_card::{
    GIFT_BOX_GIFT_SKIP, GIFT_BOX_GIFT_SMALL, GIFT_BOX_PADDING, GiftBadge, GiftPrice, colors as ink,
    format_gift_price, gift_box_card_size, gift_card, profile_gift_card_spec,
};

/// `kPreloadPages`: the next part is asked for when so many screens are left.
const PRELOAD_PAGES: f32 = 2.0;
/// The bar under the list.
const BOTTOM_BAR: f32 = 56.0;

/// Something that is loaded, and tried again after a pause when it did not come.
pub(super) struct ListLoad<T> {
    later: Option<Later<Result<T, String>>>,
    fails: ViewWork<()>,
    /// Why it will not come.
    pub(super) refused: Option<String>,
}

impl<T> Default for ListLoad<T> {
    fn default() -> Self {
        Self {
            later: None,
            fails: ViewWork::default(),
            refused: None,
        }
    }
}

impl<T> std::fmt::Debug for ListLoad<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ListLoad")
            .field(&self.later.is_some())
            .finish()
    }
}

impl<T: Send + 'static> ListLoad<T> {
    const KEY: &'static str = "gifts";

    /// Asks when nothing is on its way and the last try is long enough ago.
    pub(super) fn ask(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn InfoBackend,
        work: impl FnOnce(&mut dyn ProfileGifts) -> Result<T, String> + Send + 'static,
    ) {
        if self.later.is_some() {
            return;
        }
        if !self.fails.may_load(Self::KEY) {
            if let Some(wait) = self.fails.due_in(Self::KEY) {
                ctx.request_repaint_after(wait);
            }
            return;
        }
        self.later = Some(Later::ask(backend, None, move |backend| {
            let no_gifts = || Err("This session has no gifts.".to_owned());
            with_gifts(backend, work).unwrap_or_else(no_gifts)
        }));
    }

    /// What came since the last look.
    pub(super) fn take(&mut self, backend: &dyn InfoBackend) -> Option<T> {
        let answer = match self.later.as_ref()?.poll(backend) {
            Progress::Waiting => return None,
            Progress::Done(answer) => answer,
            Progress::Lost => Err("request dropped".to_owned()),
        };
        self.later = None;
        let error = answer.as_ref().err().map(String::as_str);
        self.fails.loaded(Self::KEY, error);
        self.refused = error
            .filter(|raw| !user_error::may_come_later(raw))
            .map(str::to_owned);
        answer.ok()
    }

    /// Whether an answer is on its way.
    pub(super) const fn is_waiting(&self) -> bool {
        self.later.is_some()
    }

    /// Whether the last try failed.
    pub(super) fn has_failed(&self) -> bool {
        self.refused.is_some() || self.fails.due_in(Self::KEY).is_some()
    }

    #[cfg(test)]
    pub(super) fn retry_now(&mut self) {
        self.fails.retry_now(Self::KEY);
    }
}

/// A list of gifts that grows while somebody scrolls down (`InnerWidget::Entries`).
#[derive(Debug, Default)]
pub(super) struct Pager {
    pub(super) filter: PeerGiftsFilter,
    pub(super) gifts: Vec<ReceivedGiftItem>,
    /// `gifts` are those for `filter`; until they came the ones from before stay.
    pub(super) is_fresh: bool,
    /// The last part is here.
    pub(super) is_whole: bool,
    offset: String,
    total: i32,
    pub(super) load: ListLoad<GiftsSlice>,
}

impl Pager {
    /// Starts again, with `filter`.
    pub(super) fn restart(&mut self, filter: PeerGiftsFilter) {
        self.filter = filter;
        self.is_fresh = false;
        self.is_whole = false;
        self.offset.clear();
        self.load = ListLoad::default();
    }

    /// `InnerWidget::loaded`.
    pub(super) fn poll(&mut self, backend: &dyn InfoBackend) {
        let Some(slice) = self.load.take(backend) else {
            return;
        };
        if !std::mem::replace(&mut self.is_fresh, true) {
            self.gifts.clear();
        }
        for item in slice.gifts {
            let key = item.saved.list_key();
            // The list can have moved between two parts.
            if !self.gifts.iter().any(|g| g.saved.list_key() == key) {
                self.gifts.push(item);
            }
        }
        // The same place again would ask for ever.
        let next = slice.next.filter(|next| *next != self.offset);
        self.is_whole = next.is_none();
        self.offset = next.unwrap_or_default();
        self.total = slice.total;
    }

    /// `InnerWidget::loadMore`.
    pub(super) fn load_more(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn InfoBackend,
        owner: PeerId,
    ) {
        if self.is_whole {
            return;
        }
        let (filter, offset) = (self.filter, self.offset.clone());
        self.load.ask(ctx, backend, move |gifts| {
            gifts.gifts_slice(owner, &filter, &offset)
        });
    }

    fn position(&self, key: u64) -> Option<usize> {
        self.gifts.iter().position(|g| g.saved.list_key() == key)
    }

    pub(super) fn find(&self, key: u64) -> Option<&ReceivedGiftItem> {
        self.position(key).map(|index| &self.gifts[index])
    }

    fn change(&mut self, key: u64, change: impl FnOnce(&mut SavedStarGift)) {
        if let Some(index) = self.position(key) {
            change(&mut self.gifts[index].saved);
        }
    }

    fn remove(&mut self, key: u64) {
        if let Some(index) = self.position(key) {
            self.gifts.remove(index);
            self.total = (self.total - 1).max(0);
        }
    }

    /// `InnerWidget::markPinned`.
    fn mark_pinned(&mut self, key: u64) {
        let Some(index) = self.position(key) else {
            return;
        };
        let mut item = self.gifts.remove(index);
        item.saved.pinned = true;
        let place = self.gifts.iter().take_while(|g| g.saved.pinned).count();
        self.gifts.insert(place, item);
    }

    /// `InnerWidget::markUnpinned`: back to its place by date.
    fn mark_unpinned(&mut self, key: u64) {
        let Some(index) = self.position(key) else {
            return;
        };
        let mut item = self.gifts.remove(index);
        item.saved.pinned = false;
        let date = item.saved.date;
        let is_after = |g: &ReceivedGiftItem| !g.saved.pinned && g.saved.date <= date;
        match self.gifts[index..].iter().position(is_after) {
            Some(place) => self.gifts.insert(index + place, item),
            // Its place can be in a part that is not here yet: it comes with that one.
            None if !self.is_whole => {}
            None => self.gifts.push(item),
        }
    }
}

/// What can be done with a gift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GiftAct {
    Pin,
    Unpin,
    CopyLink,
    Share,
    Hide,
    Show,
    Transfer,
    Wear,
    TakeOff,
    Sell,
    Unlist,
    /// The look of a chat (`SetThemeFromUniqueGift`).
    Theme,
    /// An offer for a gift of somebody else.
    Offer,
    Delete,
    /// Opens the list of collections.
    Collections,
    /// Puts it into a collection.
    AddTo(i32),
    /// Takes it out of a collection.
    RemoveFrom(i32),
}

/// What a menu is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuOf {
    /// A gift in the list.
    Gift(u64),
    /// The collections of a gift.
    Collections(u64),
    /// The gift of the open box.
    Boxed,
    /// A tab.
    Tab(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabAct {
    AddGifts,
    Share,
    Rename,
    /// The collections can be dragged from now on.
    Reorder,
    /// Not any more.
    EndReorder,
    Delete,
}

/// What the page does with an answer.
type End = Box<dyn FnOnce(&mut PeerGifts) -> Vec<InfoWrapEvent> + Send>;

struct Running {
    number: u64,
    /// The gift it is about: one thing at a time is done with it.
    gift: Option<u64>,
    /// Without an answer nobody knows whether it happened.
    pays: bool,
    later: Later<End>,
}

/// The page with the gifts of a profile.
#[derive(Default)]
pub(super) struct PeerGifts {
    /// Whose gifts, and in which account.
    pub(super) of: Option<(u64, PeerId)>,
    pub(super) pager: Pager,
    pub(super) collections: Vec<GiftCollection>,
    collections_load: ListLoad<Vec<GiftCollection>>,
    has_collections: bool,
    pub(super) rights: GiftRights,
    menu: PopupMenuState,
    menu_of: Option<MenuOf>,
    menu_at: Pos2,
    pub(super) boxes: Vec<GiftBox>,
    running: Vec<Running>,
    last_number: u64,
    /// The frame the page was shown in last.
    last_frame: u64,
    to_top: bool,
    /// The gift that is dragged.
    drag: Option<Drag>,
    /// The collections can be dragged (`SubTabs::reorderEnabled`).
    reorders_tabs: bool,
    /// The collection that is dragged.
    tab_drag: Option<Drag>,
}

/// Something of a list that is dragged to another place in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Drag {
    pub(super) from: usize,
    pub(super) to: usize,
    /// From the corner of the thing to the pointer.
    pub(super) grip: Vec2,
}

impl Drag {
    /// Where the thing `index` is drawn meanwhile.
    pub(super) const fn place_of(self, index: usize) -> usize {
        if index == self.from {
            self.to
        } else if self.from < index && index <= self.to {
            index - 1
        } else if self.to <= index && index < self.from {
            index + 1
        } else {
            index
        }
    }
}

pub(super) fn move_to<T>(list: &mut Vec<T>, drag: Drag) {
    if drag.from < list.len() {
        let moved = list.remove(drag.from);
        list.insert(drag.to.min(list.len()), moved);
    }
}

impl std::fmt::Debug for PeerGifts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeerGifts")
            .field("of", &self.of)
            .field("gifts", &self.pager.gifts.len())
            .field("running", &self.running.len())
            .finish_non_exhaustive()
    }
}

/// What the page wants from the profile around it.
#[derive(Debug, Default)]
pub(super) struct PageOut {
    pub(super) events: Vec<InfoWrapEvent>,
    /// "Notify About New Gifts" was clicked.
    pub(super) notify: Option<bool>,
}

fn toast(text: String) -> InfoWrapEvent {
    InfoWrapEvent::Toast(text.replace("**", ""))
}

/// `UniqueGiftName` of a gift that has one.
pub(super) fn unique_of(item: &ReceivedGiftItem) -> Option<&UniqueGift> {
    item.saved.info.unique.as_ref()
}

/// The filter after a click on a line of its menu (`InnerWidget::fillMenu`); lines that would leave
/// nothing switch another one on again.
#[must_use]
pub(super) fn filter_after(mut filter: PeerGiftsFilter, line: &str) -> Option<PeerGiftsFilter> {
    let nothing_left = |f: &PeerGiftsFilter| {
        f.skip_upgradable && f.skip_unlimited && f.skip_limited && f.skip_unique
    };
    match line {
        "gifts:by_date" => filter.sort_by_value = false,
        "gifts:by_value" => filter.sort_by_value = true,
        "gifts:unlimited" => {
            filter.skip_unlimited = !filter.skip_unlimited;
            if filter.skip_unlimited && filter.skip_limited && filter.skip_unique {
                filter.skip_limited = false;
            }
        }
        "gifts:limited" => {
            filter.skip_limited = !filter.skip_limited;
            if nothing_left(&filter) {
                filter.skip_unlimited = false;
            }
        }
        "gifts:upgradable" => {
            filter.skip_upgradable = !filter.skip_upgradable;
            if nothing_left(&filter) {
                filter.skip_unlimited = false;
            }
        }
        "gifts:unique" => {
            filter.skip_unique = !filter.skip_unique;
            if nothing_left(&filter) {
                filter.skip_unlimited = false;
            }
        }
        "gifts:saved" => {
            filter.skip_saved = !filter.skip_saved;
            if filter.skip_saved && filter.skip_unsaved {
                filter.skip_unsaved = false;
            }
        }
        "gifts:unsaved" => {
            filter.skip_unsaved = !filter.skip_unsaved;
            if filter.skip_saved && filter.skip_unsaved {
                filter.skip_saved = false;
            }
        }
        _ => return None,
    }
    Some(filter)
}

/// The lines about the filter, with their check marks. `adding`: gifts are chosen for a collection.
pub(super) fn filter_menu(filter: PeerGiftsFilter, manage: bool) -> Vec<MenuItem> {
    let line = |id: &str, text: String, skips: bool| {
        let item = MenuItem::action(id, text);
        if skips {
            item
        } else {
            item.with_style_icon(st::media_player_menu_check)
        }
    };
    let f = filter;
    let mut items = vec![
        line(
            "gifts:unlimited",
            tr::lng_peer_gifts_filter_unlimited(),
            f.skip_unlimited,
        ),
        line(
            "gifts:limited",
            tr::lng_peer_gifts_filter_limited(),
            f.skip_limited,
        ),
        line(
            "gifts:upgradable",
            tr::lng_peer_gifts_filter_upgradable(),
            f.skip_upgradable,
        ),
        line(
            "gifts:unique",
            tr::lng_peer_gifts_filter_unique(),
            f.skip_unique,
        ),
    ];
    if manage {
        items.push(MenuItem::Separator);
        items.push(line(
            "gifts:saved",
            tr::lng_peer_gifts_filter_saved(),
            f.skip_saved,
        ));
        items.push(line(
            "gifts:unsaved",
            tr::lng_peer_gifts_filter_unsaved(),
            f.skip_unsaved,
        ));
    }
    items
}

/// "Sort by …" of the menu: the order that is not there now.
pub(super) fn sort_item(filter: PeerGiftsFilter) -> MenuItem {
    if filter.sort_by_value {
        MenuItem::action("gifts:by_date", tr::lng_peer_gifts_filter_by_date())
            .with_style_icon(st::menu_icon_schedule)
    } else {
        MenuItem::action("gifts:by_value", tr::lng_peer_gifts_filter_by_value())
            .with_style_icon(st::menu_icon_earn)
    }
}

impl PeerGifts {
    pub(super) fn owner(&self) -> PeerId {
        self.of.map_or(PeerId::ZERO, |(_, owner)| owner)
    }

    fn collection(&self) -> Option<i32> {
        self.pager.filter.collection_id
    }

    /// The menu in the top bar (`InnerWidget::fillMenu`).
    pub(super) fn top_menu(&self) -> Vec<MenuItem> {
        let filter = self.pager.filter;
        let manage = self.rights.manage;
        let mut items = Vec::new();
        if self.collection().is_none() {
            items.push(sort_item(filter));
            if manage {
                let add = MenuItem::action("gifts:new_collection", tr::lng_gift_collection_add());
                items.push(add.with_style_icon(st::menu_icon_add_to_folder));
            }
        } else if manage {
            let add = MenuItem::action("gifts:add", tr::lng_gift_collection_add_button());
            items.push(add.with_style_icon(st::menu_icon_gift_premium));
            let delete =
                MenuItem::action("gifts:delete_collection", tr::lng_gift_collection_delete());
            items.push(delete.with_style_icon(st::menu_icon_delete).attention());
        }
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.extend(filter_menu(filter, manage));
        items
    }

    /// A line of [`Self::top_menu`] was clicked.
    pub(super) fn top_command(&mut self, line: &str) {
        if let Some(filter) = filter_after(self.pager.filter, line) {
            self.show_filter(filter);
            return;
        }
        match (line, self.collection()) {
            ("gifts:new_collection", _) => self.open(GiftBoxKind::new_collection(None)),
            ("gifts:add", Some(id)) => self.open(GiftBoxKind::fill(id)),
            ("gifts:delete_collection", Some(id)) => {
                self.open(GiftBoxKind::Ask(Question::DeleteCollection(id)));
            }
            _ => {}
        }
    }

    pub(super) fn show_filter(&mut self, filter: PeerGiftsFilter) {
        if self.pager.filter != filter {
            self.pager.restart(filter);
            self.to_top = true;
        }
    }

    /// Shows a collection, or all gifts.
    pub(super) fn show_collection(&mut self, collection_id: Option<i32>) {
        self.show_filter(PeerGiftsFilter {
            collection_id,
            ..self.pager.filter
        });
    }

    pub(super) fn open(&mut self, kind: GiftBoxKind) {
        self.last_number += 1;
        self.boxes.push(GiftBox::new(self.last_number, kind));
    }

    /// Another profile, or the page is opened again: everything is asked for anew. Of the same
    /// profile the gifts stay until the new ones are here.
    fn begin(&mut self, account: u64, owner: PeerId) {
        if self.of != Some((account, owner)) {
            let running = std::mem::take(&mut self.running);
            *self = Self {
                of: Some((account, owner)),
                running,
                last_number: self.last_number,
                last_frame: self.last_frame,
                ..Self::default()
            };
        }
        self.pager.restart(self.pager.filter);
        self.to_top = true;
        self.collections_load = ListLoad::default();
        self.has_collections = false;
        self.boxes.clear();
        self.menu.close();
        (self.drag, self.tab_drag) = (None, None);
        self.reorders_tabs = false;
    }

    /// How many gifts from the first one on can be dragged (`canDrag`): the pinned ones, or all of
    /// a collection that is shown in its own order.
    fn draggable(&self) -> usize {
        let list = &self.pager.gifts;
        if !self.rights.manage || !self.pager.is_fresh {
            return 0;
        }
        let count = if self.collection().is_some() {
            let filter = self.pager.filter;
            if filter.skips_something() || filter.sort_by_value {
                0
            } else {
                list.len()
            }
        } else {
            list.iter().take_while(|item| item.saved.pinned).count()
        };
        if count > 1 { count } else { 0 }
    }

    /// `InnerWidget::requestReorder`: a gift was dropped at its new place.
    fn dropped(&mut self, drag: Drag, backend: &mut dyn InfoBackend) {
        let count = self.draggable();
        if drag.from == drag.to || drag.from.max(drag.to) >= count {
            return;
        }
        move_to(&mut self.pager.gifts, drag);
        let owner = self.owner();
        let order = self.pager.gifts[..count].iter();
        let order: Vec<SavedStarGift> = order.map(|item| item.saved.clone()).collect();
        let collection = self.collection();
        self.ask_order(
            backend,
            move |gifts| match collection {
                Some(id) => gifts.reorder_collection_gifts(owner, id, &order).map(Some),
                None => gifts.reorder_pinned_gifts(owner, &order).map(|()| None),
            },
            Self::reload,
        );
    }

    /// `InnerWidget::reorderCollections`.
    fn tab_dropped(&mut self, drag: Drag, backend: &mut dyn InfoBackend) {
        if drag.from == drag.to {
            return;
        }
        move_to(&mut self.collections, drag);
        let owner = self.owner();
        let order: Vec<i32> = self.collections.iter().map(|known| known.id).collect();
        self.ask_order(
            backend,
            move |gifts| gifts.reorder_gift_collections(owner, &order).map(|()| None),
            |page| page.has_collections = false,
        );
    }

    /// Asks for a new order that is shown already; `refused` shows the one of the server again.
    fn ask_order(
        &mut self,
        backend: &mut dyn InfoBackend,
        work: impl FnOnce(&mut dyn ProfileGifts) -> Result<Option<GiftCollection>, String>
        + Send
        + 'static,
        refused: impl FnOnce(&mut Self) + Send + 'static,
    ) {
        self.ask(
            backend,
            (None, false, false),
            move |gifts| Ok(work(gifts)),
            move |page, answer, _| match answer {
                Ok(changed) => {
                    if let Some(collection) = changed {
                        page.collection_changed(collection);
                    }
                    Vec::new()
                }
                Err(raw) => {
                    refused(page);
                    vec![toast(user_error::gift_refused(&raw))]
                }
            },
        );
    }

    /// Asks the server to change something. `gift`: nothing else is done with it meanwhile. With
    /// `boxed` the open box turns until the answer, stays with the error or closes.
    pub(super) fn ask<T: Send + 'static>(
        &mut self,
        backend: &mut dyn InfoBackend,
        (gift, pays, boxed): (Option<u64>, bool, bool),
        work: impl FnOnce(&mut dyn ProfileGifts) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, bool) -> Vec<InfoWrapEvent> + Send + 'static,
    ) {
        let under_way = gift.is_some() && self.running.iter().any(|r| r.gift == gift);
        let top_is_busy = self.boxes.last().is_some_and(|b| b.busy.is_some());
        if boxed {
            if top_is_busy {
                return;
            }
            if under_way {
                // Its first box was closed; what became of it is not known yet.
                if let Some(top) = self.boxes.last_mut() {
                    top.error = Some(user_error::payment_unknown_text());
                }
                return;
            }
        } else if under_way {
            // A second click.
            return;
        }
        self.last_number += 1;
        let number = self.last_number;
        if boxed && let Some(top) = self.boxes.last_mut() {
            top.busy = Some(number);
            top.error = None;
        }
        // A payment can take minutes: other changes in this profile do not wait for it.
        let queue = (!pays).then(|| self.owner());
        let of = self.of;
        let later = Later::ask(backend, queue, move |backend| -> End {
            let no_gifts = || Err("This session has no gifts.".to_owned());
            let answer = with_gifts(backend, work).unwrap_or_else(no_gifts);
            Box::new(move |page| page.answered(number, of, pays, answer, done))
        });
        self.running.push(Running {
            number,
            gift,
            pays,
            later,
        });
    }

    fn answered<T>(
        &mut self,
        number: u64,
        of: Option<(u64, PeerId)>,
        pays: bool,
        answer: Result<T, String>,
        done: impl FnOnce(&mut Self, T, bool) -> Vec<InfoWrapEvent>,
    ) -> Vec<InfoWrapEvent> {
        let place = self.boxes.iter().position(|b| b.busy == Some(number));
        let is_here = self.of == of;
        match answer {
            Ok(answer) => {
                if let Some(place) = place {
                    self.boxes.truncate(place);
                }
                if is_here {
                    done(self, answer, place.is_some())
                } else {
                    // The page shows another profile: only the words are for the person.
                    let mut elsewhere = Self::default();
                    let mut events = done(&mut elsewhere, answer, false);
                    events.retain(|event| matches!(event, InfoWrapEvent::Toast(_)));
                    events
                }
            }
            Err(raw) => {
                let is_unknown = pays && raw == user_error::payment_unknown_text();
                if is_here && is_unknown {
                    // The gift can be another one, or somebody else's, by now.
                    self.pager.restart(self.pager.filter);
                }
                let text = user_error::gift_refused(&raw);
                match place {
                    Some(place) => {
                        self.boxes[place].failed(text, !is_unknown);
                        Vec::new()
                    }
                    None => vec![toast(text)],
                }
            }
        }
    }

    /// What the server answered since the last call. It is called in every frame, also while the
    /// page is not shown.
    pub(super) fn settle(&mut self, backend: &dyn InfoBackend) -> Vec<InfoWrapEvent> {
        let mut events = Vec::new();
        for running in std::mem::take(&mut self.running) {
            match running.later.poll(backend) {
                Progress::Waiting => self.running.push(running),
                Progress::Done(end) => events.extend(end(self)),
                Progress::Lost => {
                    let text = if running.pays {
                        user_error::payment_unknown_text()
                    } else {
                        user_error::no_answer_text()
                    };
                    let number = Some(running.number);
                    match self.boxes.iter_mut().find(|b| b.busy == number) {
                        Some(open) => open.failed(text, false),
                        None => events.push(toast(text)),
                    }
                }
            }
        }
        events
    }

    /// Whether something is on its way to the server.
    #[cfg(test)]
    pub(super) fn is_waiting(&self) -> bool {
        !self.running.is_empty()
    }

    /// The gift is not here any more (`GiftUpdate::Action::Transfer`, `Convert`, `Delete`).
    pub(super) fn gone(&mut self, key: u64) {
        self.pager.remove(key);
        self.boxes.retain(|b| b.kind.gift() != Some(key));
    }

    /// Whether the gift can be shown, hidden and pinned (`canToggle`).
    pub(super) fn can_toggle(&self, item: &ReceivedGiftItem) -> bool {
        let gift = &item.saved;
        gift.manage_id.is_some() && self.rights.manage && !gift.refunded
    }

    /// `FillUniqueGiftMenu`. `boxed`: the menu of the open box.
    pub(super) fn gift_menu(
        &self,
        item: &ReceivedGiftItem,
        boxed: bool,
    ) -> Vec<(GiftAct, MenuItem)> {
        let gift = &item.saved;
        let rights = &self.rights;
        let can_toggle = self.can_toggle(item);
        let mut items = Vec::new();
        let mut add = |act: GiftAct, text: String, icon| {
            let item = MenuItem::action(format!("{act:?}"), text).with_style_icon(icon);
            items.push((act, item));
        };
        if !boxed && rights.manage && gift.manage_id.is_some() && !self.collections.is_empty() {
            let icon = st::menu_icon_add_to_folder;
            add(GiftAct::Collections, tr::lng_gift_collection_add_to(), icon);
        }
        let unique = unique_of(item);
        if unique.is_some() && can_toggle && !gift.hidden && self.collection().is_none() {
            if gift.pinned {
                let icon = st::menu_icon_unpin;
                add(GiftAct::Unpin, tr::lng_context_unpin_from_top(), icon);
            } else {
                let icon = st::menu_icon_pin;
                add(GiftAct::Pin, tr::lng_context_pin_to_top(), icon);
            }
        }
        if unique.is_some_and(|unique| !unique.slug.is_empty()) {
            let icon = st::menu_icon_link;
            add(GiftAct::CopyLink, tr::lng_context_copy_link(), icon);
            let icon = st::menu_icon_share;
            add(GiftAct::Share, tr::lng_chat_link_share(), icon);
        }
        if can_toggle && !boxed {
            if gift.hidden {
                let icon = st::menu_icon_show_in_chat;
                add(GiftAct::Show, tr::lng_gift_menu_show(), icon);
            } else {
                let icon = st::menu_icon_stealth;
                add(GiftAct::Hide, tr::lng_gift_menu_hide(), icon);
            }
        }
        if unique.is_some_and(|unique| unique.can_be_theme && !unique.slug.is_empty()) {
            let icon = st::menu_icon_change_colors;
            add(GiftAct::Theme, tr::lng_gift_transfer_set_theme(), icon);
        }
        if let Some(unique) = unique {
            // One without an owner is held by an address: that is for the wallet.
            let has_owner = unique.owner_id.0 != 0 && gift.manage_id.is_some();
            if has_owner && rights.transfer && unique.stars_for_transfer >= 0 {
                let icon = st::menu_icon_replace;
                add(GiftAct::Transfer, tr::lng_gift_transfer_button(), icon);
            }
            if rights.wear && gift.manage_id.is_some() {
                if rights.worn == Some(unique.id) {
                    let icon = st::menu_icon_nft_take_off;
                    add(GiftAct::TakeOff, tr::lng_gift_transfer_take_off(), icon);
                } else {
                    let icon = st::menu_icon_nft_wear;
                    add(GiftAct::Wear, tr::lng_gift_transfer_wear(), icon);
                }
            }
            // Gifts of channels are not sold (`ShowResellButton`).
            if rights.is_self && gift.mine && has_owner {
                let listed = unique.is_for_resale();
                let text = if listed {
                    tr::lng_gift_transfer_update()
                } else {
                    tr::lng_gift_transfer_sell()
                };
                add(GiftAct::Sell, text, st::menu_icon_tag_sell);
                if listed {
                    let icon = st::menu_icon_tag_remove;
                    add(GiftAct::Unlist, tr::lng_gift_transfer_unlist(), icon);
                }
            }
        }
        if self.can_offer(item) {
            let icon = st::menu_icon_earn;
            add(GiftAct::Offer, tr::lng_gift_offer_button(), icon);
        }
        if boxed && self.can_delete(item) {
            let icon = st::menu_icon_delete;
            add(GiftAct::Delete, tr::lng_gift_menu_delete(), icon);
        }
        if let Some(id) = self.collection()
            && !boxed
            && rights.manage
            && gift.collection_ids.contains(&id)
        {
            let text = tr::lng_gift_collection_remove_from();
            add(GiftAct::RemoveFrom(id), text, st::menu_icon_delete);
        }
        let is_red = |act| matches!(act, GiftAct::Delete | GiftAct::RemoveFrom(_));
        let items = items.into_iter();
        items
            .map(|(act, item)| (act, if is_red(act) { item.attention() } else { item }))
            .collect()
    }

    /// Whether a unique gift of somebody else can be bought here, and for what (`canBuyResold`).
    pub(super) fn buys(&self, item: &ReceivedGiftItem) -> bool {
        let unique = unique_of(item);
        !self.rights.is_self && unique.is_some_and(|u| u.is_for_resale() && !u.slug.is_empty())
    }

    /// `ShowOfferBuyButton`; one that is on sale is bought instead.
    fn can_offer(&self, item: &ReceivedGiftItem) -> bool {
        let rights = &self.rights;
        let is_offered = |unique: &UniqueGift| {
            let has_owner = unique.owner_id.0 != 0 && !unique.slug.is_empty();
            has_owner && unique.stars_min_offer > 0 && !unique.is_for_resale() && !unique.burned
        };
        !rights.is_self && !rights.is_channel && unique_of(item).is_some_and(is_offered)
    }

    /// `CanDeleteSavedStarGift`.
    fn can_delete(&self, item: &ReceivedGiftItem) -> bool {
        let gift = &item.saved;
        let info = &gift.info;
        gift.manage_id.is_some()
            && info.unique.is_none()
            && info.limited_count == 0
            && !info.is_auction()
            && !gift.refunded
            && self.rights.transfer
    }

    /// `InnerWidget::fillCollectionsMenu`.
    fn collections_menu(&self, item: &ReceivedGiftItem) -> Vec<(GiftAct, MenuItem)> {
        let lines = self.collections.iter().map(|collection| {
            let is_in = item.saved.collection_ids.contains(&collection.id);
            let act = if is_in {
                GiftAct::RemoveFrom(collection.id)
            } else {
                GiftAct::AddTo(collection.id)
            };
            let line = MenuItem::action(format!("{act:?}"), collection.title.clone());
            let line = if is_in {
                line.with_style_icon(st::media_player_menu_check)
            } else {
                line
            };
            (act, line)
        });
        lines.collect()
    }

    /// Does what was chosen in a menu or a box.
    pub(super) fn act(
        &mut self,
        ctx: &egui::Context,
        act: GiftAct,
        item: &ReceivedGiftItem,
        backend: &mut dyn InfoBackend,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let key = item.saved.list_key();
        let unique = unique_of(item);
        let now = now_unix();
        match act {
            GiftAct::Pin => self.pin(item, None, backend),
            GiftAct::Unpin => {
                let (owner, gift) = (self.owner(), item.saved.clone());
                self.ask(
                    backend,
                    (Some(key), false, false),
                    move |gifts| gifts.unpin_gift(owner, &gift),
                    move |page, (), _| {
                        page.pager.mark_unpinned(key);
                        Vec::new()
                    },
                );
            }
            GiftAct::CopyLink => {
                if let Some(unique) = unique {
                    ctx.copy_text(gift_link(unique));
                    events.push(toast(tr::lng_channel_public_link_copied()));
                }
            }
            // The box of the link asks for the price, the text and whether it is meant.
            GiftAct::Offer => events.extend(open_deal(item)),
            GiftAct::Share => {
                if let Some(unique) = unique {
                    events.push(share(gift_link(unique)));
                }
            }
            GiftAct::Hide | GiftAct::Show => {
                self.hide(item, act == GiftAct::Hide, false, backend);
            }
            GiftAct::Transfer => {
                let Some(unique) = unique else {
                    return;
                };
                let wait = i64::from(unique.can_transfer_at) - now;
                if wait > 0 {
                    events.push(toast(user_error::gift_locked_for(true, wait)));
                } else {
                    backend.request_contacts();
                    self.open(GiftBoxKind::recipient(item, false));
                }
            }
            GiftAct::Theme => {
                backend.request_contacts();
                self.open(GiftBoxKind::recipient(item, true));
            }
            GiftAct::Wear => self.open(GiftBoxKind::Wear(item.clone())),
            GiftAct::TakeOff => self.wear(item, false, false, backend),
            GiftAct::Sell => {
                let Some(unique) = unique else {
                    return;
                };
                let wait = i64::from(unique.can_resell_at) - now;
                if wait > 0 {
                    events.push(toast(user_error::gift_locked_for(false, wait)));
                } else {
                    let sell = SellBox::new(item.clone(), &self.rights.limits);
                    self.open(GiftBoxKind::Sell(sell));
                }
            }
            GiftAct::Unlist => self.open(GiftBoxKind::Ask(Question::Unlist(item.clone()))),
            GiftAct::Delete => self.open(GiftBoxKind::Ask(Question::Delete(item.clone()))),
            GiftAct::Collections => {}
            GiftAct::AddTo(id) | GiftAct::RemoveFrom(id) => {
                let add = matches!(act, GiftAct::AddTo(_));
                let (owner, gift) = (self.owner(), vec![item.saved.clone()]);
                self.ask(
                    backend,
                    (Some(key), false, false),
                    move |gifts| {
                        let (add, remove) = if add { (gift, vec![]) } else { (vec![], gift) };
                        gifts.change_gift_collection(owner, id, None, &add, &remove)
                    },
                    move |page, collection, _| {
                        page.collected(key, id, add);
                        page.collection_changed(collection);
                        Vec::new()
                    },
                );
            }
        }
    }

    /// The gift is in the collection `id` now, or not any more.
    fn collected(&mut self, key: u64, id: i32, is_in: bool) {
        self.pager.change(key, |gift| {
            gift.collection_ids.retain(|known| *known != id);
            if is_in {
                gift.collection_ids.push(id);
            }
        });
        if self.collection() == Some(id) && !is_in {
            self.pager.remove(key);
        }
    }

    pub(super) fn collection_changed(&mut self, collection: GiftCollection) {
        let mut known = self.collections.iter_mut();
        match known.find(|known| known.id == collection.id) {
            Some(known) => *known = collection,
            None => self.collections.push(collection),
        }
    }

    /// `InnerWidget::collectionRemoved`.
    pub(super) fn collection_deleted(&mut self, id: i32) {
        self.collections.retain(|known| known.id != id);
        for item in &mut self.pager.gifts {
            item.saved.collection_ids.retain(|known| *known != id);
        }
        if self.collection() == Some(id) {
            self.show_collection(None);
        }
    }

    /// `RecentSharedMediaGifts::togglePinned`; with too many pins the person chooses one to go.
    pub(super) fn pin(
        &mut self,
        item: &ReceivedGiftItem,
        instead_of: Option<ReceivedGiftItem>,
        backend: &mut dyn InfoBackend,
    ) {
        let key = item.saved.list_key();
        let (owner, gift) = (self.owner(), item.clone());
        let saved = item.saved.clone();
        let boxed = instead_of.is_some();
        let old = instead_of.as_ref().map(|old| old.saved.clone());
        self.ask(
            backend,
            (Some(key), false, boxed),
            move |gifts| gifts.pin_gift(owner, &saved, old.as_ref()),
            move |page, pinned, _| {
                if let GiftPinned::TooMany(pinned) = pinned {
                    let chosen = None;
                    page.open(GiftBoxKind::TooMany {
                        item: gift,
                        pinned,
                        chosen,
                    });
                    return Vec::new();
                }
                page.pager.mark_pinned(key);
                let text = match &instead_of {
                    Some(old) => {
                        page.pager.mark_unpinned(old.saved.list_key());
                        tr::lng_gift_pinned_done_replaced(&old.title)
                    }
                    None => tr::lng_gift_pinned_done(),
                };
                page.to_top = true;
                let title = tr::lng_gift_pinned_done_title(&gift.title);
                vec![toast(format!("{title}\n{text}"))]
            },
        );
    }

    /// `ToggleStarGiftSaved`.
    pub(super) fn hide(
        &mut self,
        item: &ReceivedGiftItem,
        hidden: bool,
        boxed: bool,
        backend: &mut dyn InfoBackend,
    ) {
        let key = item.saved.list_key();
        let gift = item.saved.clone();
        let in_channel = self.rights.is_channel;
        self.ask(
            backend,
            (Some(key), false, boxed),
            move |gifts| gifts.set_gift_hidden(&gift, hidden),
            move |page, (), _| {
                let mut was_pinned = false;
                page.pager.change(key, |gift| {
                    gift.hidden = hidden;
                    was_pinned = gift.pinned;
                });
                if hidden && was_pinned {
                    page.pager.mark_unpinned(key);
                }
                vec![toast(match (hidden, in_channel) {
                    (false, false) => tr::lng_gift_display_done(),
                    (false, true) => tr::lng_gift_display_done_channel(),
                    (true, false) => tr::lng_gift_display_done_hide(),
                    (true, true) => tr::lng_gift_display_done_hide_channel(),
                })]
            },
        );
    }

    /// Wears the gift, or takes it off.
    pub(super) fn wear(
        &mut self,
        item: &ReceivedGiftItem,
        on: bool,
        boxed: bool,
        backend: &mut dyn InfoBackend,
    ) {
        let Some(unique) = unique_of(item).cloned() else {
            return;
        };
        let owner = self.owner();
        let name = unique.display_name();
        self.ask(
            backend,
            (Some(item.saved.list_key()), false, boxed),
            move |gifts| gifts.wear_gift(owner, on.then_some(&unique)),
            move |_, (), _| {
                vec![toast(if on {
                    tr::lng_gift_wear_start_toast(&name)
                } else {
                    tr::lng_gift_wear_end_toast(&name)
                })]
            },
        );
    }

    /// Offers the gift for another price, or not any more when it is empty (`UpdateGiftSellPrice`).
    pub(super) fn set_price(
        &mut self,
        item: &ReceivedGiftItem,
        price: tg_payments::credits::CreditsAmount,
        backend: &mut dyn InfoBackend,
    ) {
        let key = item.saved.list_key();
        let (gift, name) = (item.saved.clone(), item.title.clone());
        let was_listed = unique_of(item).is_some_and(UniqueGift::is_for_resale);
        self.ask(
            backend,
            (Some(key), false, true),
            move |gifts| gifts.set_gift_price(&gift, price),
            move |page, (), _| {
                page.pager.change(key, |gift| {
                    if let Some(unique) = &mut gift.info.unique {
                        let nanos = price.whole() * 1_000_000_000 + price.nano();
                        unique.only_accept_ton = price.is_ton();
                        unique.stars_for_resale = if price.is_ton() { 0 } else { price.whole() };
                        unique.nano_ton_for_resale = if price.is_ton() { nanos } else { 0 };
                    }
                });
                // What a box shows of the gift is from before.
                page.boxes.retain(|b| b.kind.gift() != Some(key));
                vec![toast(if price.is_empty() {
                    tr::lng_gift_sell_removed(&name)
                } else if was_listed {
                    tr::lng_gift_sell_updated(&name)
                } else {
                    tr::lng_gift_sell_toast(&name)
                })]
            },
        );
    }

    /// The gift became a unique one: the list is asked for again (`GiftUpdate::Action::Upgraded`).
    pub(super) fn upgraded(&mut self, key: u64) {
        self.boxes.retain(|b| b.kind.gift() != Some(key));
        let filter = PeerGiftsFilter {
            collection_id: self.collection(),
            ..PeerGiftsFilter::default()
        };
        self.pager.restart(filter);
        self.to_top = true;
    }

    /// Everything that is on screen for the filter is asked for again.
    pub(super) fn reload(&mut self) {
        self.pager.restart(self.pager.filter);
    }

    /// Draws the page.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        (owner, username, short_name): (PeerId, Option<&str>, &str),
        notify: Option<bool>,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) -> PageOut {
        let mut out = PageOut::default();
        let ctx = ui.ctx().clone();
        let frame = ctx.cumulative_frame_nr();
        let was_away = self.last_frame + 1 < frame;
        self.last_frame = frame;
        let account = backend.account_number();
        if was_away || self.of != Some((account, owner)) {
            self.begin(account, owner);
        }
        self.rights = with_gifts(backend, |gifts| gifts.gift_rights(owner)).unwrap_or_default();
        self.pager.poll(&*backend);
        if let Some(collections) = self.collections_load.take(&*backend) {
            self.collections = collections;
            self.has_collections = true;
        }
        if !self.has_collections {
            let ask = move |gifts: &mut dyn ProfileGifts| gifts.gift_collections(owner);
            self.collections_load.ask(&ctx, backend, ask);
        }

        let area = ui.available_rect_before_wrap();
        ui.painter()
            .rect_filled(area, CornerRadius::ZERO, colors.color("boxDividerBg"));
        // `Widget::refreshBottom`.
        let adds_gifts = self
            .collection()
            .filter(|_| self.rights.manage && !self.pager.gifts.is_empty());
        let has_bar = adds_gifts.is_some() || notify.is_some();
        let bar = Rect::from_min_max(Pos2::new(area.left(), area.bottom() - BOTTOM_BAR), area.max);
        let list = if has_bar {
            Rect::from_min_max(area.min, bar.right_top())
        } else {
            area
        };
        let mut clicked = None;
        let (mut dropped, mut tab_dropped) = (None, None);
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            let mut scroll = ScrollArea::vertical()
                .id_salt(("tg_peer_gifts", owner.0))
                .auto_shrink([false, false]);
            if std::mem::take(&mut self.to_top) {
                scroll = scroll.vertical_scroll_offset(0.0);
            }
            scroll.show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                tab_dropped = self.show_tabs(ui, colors);
                let count = self.draggable();
                let drag = (count > 0).then_some((count, &mut self.drag));
                let grid = draggable_grid(ui, owner, &self.pager.gifts, drag, colors);
                (clicked, dropped) = grid;
                self.show_about(ui, short_name, colors);
                // A list that was started again does not wait until somebody scrolls.
                let is_due = !self.pager.is_fresh || is_near_end(ui);
                if self.pager.load.refused.is_none() && is_due {
                    self.pager.load_more(&ctx, backend, owner);
                }
            });
        });
        if has_bar {
            ui.painter()
                .rect_filled(bar, CornerRadius::ZERO, colors.color("windowBg"));
            ui.scope_builder(UiBuilder::new().max_rect(bar.shrink(10.0)), |ui| {
                if let Some(id) = adds_gifts {
                    let text = tr::lng_gift_collection_add_button();
                    let button = RoundButton::new(&text, RoundButtonStyle::default_active(colors));
                    if button.full_width(ui.available_width()).show(ui).clicked() {
                        self.open(GiftBoxKind::fill(id));
                    }
                } else if let Some(mut on) = notify {
                    let (check, mark) = super::peer_gift_box::check_styles(colors);
                    let text = tr::lng_peer_gifts_notify();
                    ui.vertical_centered(|ui| {
                        let shown =
                            tg_ui::widgets::checkbox::Checkbox::new(&mut on, &text, check, mark);
                        if shown.show(ui).changed() {
                            out.notify = Some(on);
                        }
                    });
                }
            });
        }
        ui.advance_cursor_after_rect(area);
        if let Some(drag) = dropped {
            self.dropped(drag, backend);
        }
        if let Some(drag) = tab_dropped {
            self.tab_dropped(drag, backend);
        }

        if let Some((key, is_menu)) = clicked
            && let Some(item) = self.pager.find(key).cloned()
        {
            if is_menu {
                let items = self.gift_menu(&item, false);
                if !items.is_empty() {
                    self.open_menu(&ctx, MenuOf::Gift(key), None, colors);
                }
            } else {
                self.open(GiftBoxKind::Detail(item));
            }
        }
        self.show_menu(&ctx, username, backend, colors, &mut out.events);
        self.show_boxes(&ctx, backend, colors, &mut out.events);
        out
    }

    fn open_menu(
        &mut self,
        ctx: &egui::Context,
        of: MenuOf,
        at: Option<Pos2>,
        colors: &dyn Colors,
    ) {
        self.menu_of = Some(of);
        let at = at.or_else(|| ctx.pointer_interact_pos());
        self.menu_at = at.unwrap_or(self.menu_at);
        self.menu
            .open_at(ctx, self.menu_at, &PopupMenuStyle::default_popup(colors));
        // Over the box it was opened from.
        let layer = LayerId::new(Order::Foreground, menu_id().with("_tg_popup_area"));
        ctx.move_to_top(layer);
    }

    /// The menu of the open box.
    pub(super) fn open_box_menu(&mut self, ctx: &egui::Context, at: Pos2, colors: &dyn Colors) {
        self.open_menu(ctx, MenuOf::Boxed, Some(at), colors);
    }

    fn show_menu(
        &mut self,
        ctx: &egui::Context,
        username: Option<&str>,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let Some(of) = self.menu_of.filter(|_| self.menu.is_open()) else {
            return;
        };
        if let MenuOf::Tab(id) = of {
            let lines = tab_menu(username.is_some(), self.reorders_tabs);
            let items: Vec<MenuItem> = lines.iter().map(|(_, item)| item.clone()).collect();
            let picked = self.pick(ctx, &items, colors);
            let act = lines
                .iter()
                .find(|(act, _)| picked == Some(format!("{act:?}")));
            match act.map(|(act, _)| *act) {
                Some(TabAct::AddGifts) => self.open(GiftBoxKind::fill(id)),
                Some(TabAct::Share) => {
                    let name = username.unwrap_or_default();
                    events.push(share(format!("https://t.me/{name}/c/{id}")));
                }
                Some(TabAct::Rename) => {
                    let title = self.collections.iter().find(|c| c.id == id);
                    let title = title.map(|c| c.title.clone()).unwrap_or_default();
                    self.open(GiftBoxKind::rename(id, title));
                }
                Some(act @ (TabAct::Reorder | TabAct::EndReorder)) => {
                    self.reorders_tabs = act == TabAct::Reorder;
                }
                Some(TabAct::Delete) => {
                    self.open(GiftBoxKind::Ask(Question::DeleteCollection(id)));
                }
                None => {}
            }
            return;
        }
        let item = match of {
            MenuOf::Gift(key) | MenuOf::Collections(key) => self.pager.find(key).cloned(),
            MenuOf::Boxed => self.boxes.last().and_then(|b| match &b.kind {
                GiftBoxKind::Detail(item) => Some(item.clone()),
                _ => None,
            }),
            MenuOf::Tab(_) => None,
        };
        let Some(item) = item else {
            self.menu.close();
            return;
        };
        let lines = match of {
            MenuOf::Collections(_) => self.collections_menu(&item),
            _ => self.gift_menu(&item, of == MenuOf::Boxed),
        };
        let items: Vec<MenuItem> = lines.iter().map(|(_, item)| item.clone()).collect();
        let picked = self.pick(ctx, &items, colors);
        let act = lines
            .iter()
            .find(|(act, _)| picked == Some(format!("{act:?}")));
        match act.map(|(act, _)| *act) {
            Some(GiftAct::Collections) => {
                let of = MenuOf::Collections(item.saved.list_key());
                self.open_menu(ctx, of, Some(self.menu_at), colors);
            }
            Some(act) => self.act(ctx, act, &item, backend, events),
            None => {}
        }
    }

    fn pick(
        &mut self,
        ctx: &egui::Context,
        items: &[MenuItem],
        colors: &dyn Colors,
    ) -> Option<String> {
        self.menu.show(
            ctx,
            menu_id(),
            items,
            &PopupMenuStyle::default_popup(colors),
            &ToggleStyle::default_toggle(colors),
        )
    }

    /// `InnerWidget::refreshCollectionsTabs`: all gifts, the collections, and a new one.
    fn show_tabs(&mut self, ui: &mut Ui, colors: &dyn Colors) -> Option<Drag> {
        // `giftBoxTabsMargin`, `giftBoxTabPadding`, `giftBoxTabSkip`.
        const MARGIN: Vec2 = Vec2::new(20.0, 11.0);
        const PADDING: Vec2 = Vec2::new(8.0, 2.0);
        const SKIP: f32 = 2.0;
        const HEIGHT: f32 = 46.0;
        if self.collections.is_empty() {
            ui.add_space(GIFT_BOX_PADDING[3] / 2.0);
            return None;
        }
        // What the tab shows; what it says to a screen reader; the collection.
        let mut tabs = vec![(
            tr::lng_gift_collection_all(),
            tr::lng_gift_collection_all(),
            Some(None),
        )];
        tabs.extend(self.collections.iter().map(|c| {
            let said = format!("{} ({})", c.title, c.count);
            (c.title.clone(), said, Some(Some(c.id)))
        }));
        if self.rights.manage {
            let add = format!("+{}", tr::lng_gift_collection_add());
            tabs.push((add.clone(), add, None));
        }
        let width = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::hover());
        let font = font_id_from_style(st::semibold_font);
        let galleys: Vec<_> = tabs
            .iter()
            .map(|(text, ..)| {
                let text = text.clone();
                ui.painter()
                    .layout_no_wrap(text, font.clone(), Color32::PLACEHOLDER)
            })
            .collect();
        let sizes = galleys.iter().map(|g| g.size().x + 2.0 * PADDING.x + SKIP);
        let full = sizes.sum::<f32>() - SKIP;
        let mut clicked = None;
        let mut dropped = None;
        let count = self.collections.len();
        let reorders = self.reorders_tabs && self.rights.manage && count > 1;
        let mut tab_drag = self.tab_drag.take().filter(|_| reorders);
        let mut child = ui.new_child(UiBuilder::new().max_rect(bar));
        ScrollArea::horizontal()
            .id_salt("gift_collection_tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                let content = (full + 2.0 * MARGIN.x).max(width);
                let size = Vec2::new(content, HEIGHT);
                let (row, _) = ui.allocate_exact_size(size, Sense::hover());
                let widths: Vec<f32> = galleys
                    .iter()
                    .map(|galley| galley.size().x + 2.0 * PADDING.x)
                    .collect();
                // The first tab, "All gifts", and the last one, "Add", stay.
                let of_tab = |at: usize| at.checked_sub(1).filter(|at| *at < count);
                let now = tab_drag;
                let place = |at: usize| match (now, of_tab(at)) {
                    (Some(drag), Some(collection)) => drag.place_of(collection) + 1,
                    _ => at,
                };
                let first = row.left() + (content - full) / 2.0;
                let left_of = |at: usize| {
                    let before = (0..widths.len()).filter(|other| place(*other) < place(at));
                    first + before.map(|other| widths[other] + SKIP).sum::<f32>()
                };
                for (at, ((_, said, collection), galley)) in tabs.iter().zip(galleys).enumerate() {
                    let size = Vec2::new(widths[at], HEIGHT - 2.0 * MARGIN.y);
                    let x = left_of(at);
                    let mut rect = Rect::from_min_size(Pos2::new(x, row.top() + MARGIN.y), size);
                    let is_active = *collection == Some(self.collection());
                    let id = ui.make_persistent_id(("gift_collection_tab", collection));
                    let dragged = of_tab(at).filter(|_| reorders);
                    let is_dragged = |drag: &Drag| Some(drag.from) == dragged;
                    if let Some(drag) = now.filter(is_dragged)
                        && let Some(pointer) = ui.ctx().pointer_latest_pos()
                    {
                        rect = Rect::from_min_size(
                            Pos2::new(pointer.x - drag.grip.x, rect.top()),
                            size,
                        );
                    }
                    let sense = if dragged.is_some() {
                        Sense::click_and_drag()
                    } else {
                        Sense::click()
                    };
                    let resp = ui
                        .interact(rect, id, sense)
                        .on_hover_cursor(CursorIcon::PointingHand);
                    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_active, said));
                    let ink = if is_active || resp.hovered() {
                        colors.color("windowBoldFg")
                    } else {
                        colors.color("windowSubTextFg")
                    };
                    if is_active {
                        let radius = CornerRadius::same((size.y / 2.0) as u8);
                        ui.painter()
                            .rect_filled(rect, radius, colors.color("windowBgRipple"));
                    }
                    let galley_at = rect.center() - galley.size() / 2.0;
                    ui.painter().galley(galley_at, galley, ink);
                    if resp.clicked() || resp.secondary_clicked() {
                        clicked = Some((*collection, resp.secondary_clicked()));
                    }
                    let Some(from) = dragged else {
                        continue;
                    };
                    if resp.drag_started()
                        && let Some(pressed) = ui.input(|i| i.pointer.press_origin())
                    {
                        let grip = pressed - rect.min;
                        tab_drag = Some(Drag {
                            from,
                            to: from,
                            grip,
                        });
                    }
                    if resp.dragged()
                        && let Some(drag) = &mut tab_drag
                        && let Some(pointer) = resp.interact_pointer_pos()
                    {
                        // Past the middle of another tab, in the order they had before.
                        let middle = |other: usize| {
                            let before = widths[..=other].iter().map(|w| w + SKIP).sum::<f32>();
                            first + before + widths[other + 1] / 2.0
                        };
                        let moved = pointer.x - drag.grip.x + size.x / 2.0;
                        let before =
                            (0..count).filter(|other| *other < from && middle(*other) > moved);
                        let after =
                            (0..count).filter(|other| *other > from && middle(*other) < moved);
                        drag.to = from - before.count() + after.count();
                    }
                    if resp.drag_stopped() {
                        dropped = tab_drag.take();
                    }
                }
            });
        self.tab_drag = tab_drag;
        match clicked {
            Some((Some(collection), false)) => self.show_collection(collection),
            Some((None, false)) => self.open(GiftBoxKind::new_collection(None)),
            Some((Some(Some(id)), true)) if self.rights.manage => {
                self.open_menu(ui.ctx(), MenuOf::Tab(id), None, colors);
            }
            _ => {}
        }
        dropped
    }

    /// `InnerWidget::refreshAbout`: what stands under the gifts, or in their place.
    fn show_about(&mut self, ui: &mut Ui, short_name: &str, colors: &dyn Colors) {
        let pager = &self.pager;
        if !pager.is_fresh || (pager.gifts.is_empty() && !pager.is_whole) {
            let text = match &pager.load.refused {
                Some(raw) => user_error::gift_refused(raw),
                None if pager.load.has_failed() => user_error::no_answer_text(),
                None => tr::lng_contacts_loading(),
            };
            centered_note(ui, &text, colors);
            return;
        }
        let is_empty = pager.gifts.is_empty();
        if is_empty && pager.filter.skips_something() {
            centered_note(ui, &tr::lng_peer_gifts_empty_search(), colors);
            let text = tr::lng_peer_gifts_view_all();
            let all = ui.vertical_centered(|ui| {
                let link = LinkButton::new(&text, LinkButtonStyle::default_link(colors));
                link.show(ui).clicked()
            });
            if all.inner {
                let collection_id = self.collection();
                self.show_filter(PeerGiftsFilter {
                    collection_id,
                    ..PeerGiftsFilter::default()
                });
            }
            return;
        }
        if let Some(id) = self.collection().filter(|_| is_empty && self.rights.manage) {
            ui.add_space(24.0);
            let title = tr::lng_gift_collection_empty_title();
            super::peer_gift_box::text(ui, &title, "windowBoldFg", true, colors);
            let about = tr::lng_gift_collection_empty_text();
            super::peer_gift_box::text(ui, &about, "windowSubTextFg", true, colors);
            ui.add_space(12.0);
            let add = tr::lng_gift_collection_add_button();
            let clicked = ui.vertical_centered(|ui| {
                let style = RoundButtonStyle::default_active(colors);
                RoundButton::new(&add, style).show(ui).clicked()
            });
            if clicked.inner {
                self.open(GiftBoxKind::fill(id));
            }
            return;
        }
        if !pager.is_whole {
            // The next part is on its way.
            let text = if pager.load.has_failed() {
                user_error::no_answer_text()
            } else {
                tr::lng_contacts_loading()
            };
            centered_note(ui, &text, colors);
        } else if is_empty
            || (self.collection().is_none() && (self.rights.is_self || !self.rights.manage))
        {
            let text = if self.rights.is_self {
                tr::lng_peer_gifts_about_mine()
            } else {
                tr::lng_peer_gifts_about(short_name)
            };
            centered_note(ui, &text, colors);
        } else {
            ui.add_space(GIFT_BOX_PADDING[3]);
        }
    }

    #[cfg(test)]
    pub(super) fn retry_now(&mut self) {
        self.pager.load.retry_now();
        self.collections_load.retry_now();
    }
}

fn menu_id() -> Id {
    Id::unique("tg_peer_gifts_menu")
}

/// `InnerWidget::showMenuForCollection`.
fn tab_menu(has_link: bool, reorders: bool) -> Vec<(TabAct, MenuItem)> {
    let line = |act: TabAct, text: String, icon| {
        let item = MenuItem::action(format!("{act:?}"), text).with_style_icon(icon);
        (act, item)
    };
    if reorders {
        let text = tr::lng_gift_collection_reorder_exit();
        return vec![line(TabAct::EndReorder, text, st::menu_icon_reorder)];
    }
    let add = tr::lng_gift_collection_add_button();
    let mut items = vec![line(TabAct::AddGifts, add, st::menu_icon_gift_premium)];
    if has_link {
        let text = tr::lng_gift_collection_share();
        items.push(line(TabAct::Share, text, st::menu_icon_share));
    }
    let text = tr::lng_gift_collection_edit();
    items.push(line(TabAct::Rename, text, st::menu_icon_edit));
    let text = tr::lng_gift_collection_reorder();
    items.push(line(TabAct::Reorder, text, st::menu_icon_reorder));
    let text = tr::lng_gift_collection_delete();
    let (act, item) = line(TabAct::Delete, text, st::menu_icon_delete);
    items.push((act, item.attention()));
    items
}

/// Whether the end of what was drawn in a scroll area is less than [`PRELOAD_PAGES`] away.
pub(super) fn is_near_end(ui: &Ui) -> bool {
    let seen = ui.clip_rect();
    ui.min_rect().bottom() <= seen.bottom() + seen.height() * PRELOAD_PAGES
}

/// The cards of a list, as many in a row as there is room for (`InnerWidget::resizeGetHeight`).
/// With `chosen` they have marks. Returns the clicked gift and whether its menu was asked for.
pub(crate) fn gift_grid(
    ui: &mut Ui,
    owner: PeerId,
    gifts: &[ReceivedGiftItem],
    chosen: Option<&dyn Fn(&SavedStarGift) -> bool>,
    colors: &dyn Colors,
) -> Option<(u64, bool)> {
    grid(ui, owner, gifts, chosen, None, colors).0
}

/// [`gift_grid`] without marks. So many gifts from the first one on can be dragged; one that was
/// dropped is told too.
fn draggable_grid(
    ui: &mut Ui,
    owner: PeerId,
    gifts: &[ReceivedGiftItem],
    drag: Option<(usize, &mut Option<Drag>)>,
    colors: &dyn Colors,
) -> (Option<(u64, bool)>, Option<Drag>) {
    grid(ui, owner, gifts, None, drag, colors)
}

fn grid(
    ui: &mut Ui,
    owner: PeerId,
    gifts: &[ReceivedGiftItem],
    chosen: Option<&dyn Fn(&SavedStarGift) -> bool>,
    drag: Option<(usize, &mut Option<Drag>)>,
    colors: &dyn Colors,
) -> (Option<(u64, bool)>, Option<Drag>) {
    let width = ui.available_width();
    let single = gift_box_card_size(true).x;
    let skip = GIFT_BOX_GIFT_SKIP;
    let available = width - GIFT_BOX_PADDING[0] - GIFT_BOX_PADDING[2];
    let in_row = ((available + skip.x) / (single + skip.x)).floor().max(1.0);
    let in_row = in_row.min(gifts.len().max(1) as f32);
    let card_width = ((available + skip.x) / in_row - skip.x)
        .min(2.0 * single)
        .floor();
    let full = in_row * (card_width + skip.x) - skip.x;
    let card_bg = colors.color("windowBg");
    let mut clicked = None;
    let mut dropped = None;
    let in_row = in_row as usize;
    let height = GIFT_BOX_GIFT_SMALL + skip.y;
    let rows = gifts.len().div_ceil(in_row);
    let size = Vec2::new(width, rows as f32 * height);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let left = area.left() + (width - full) / 2.0;
    let size = Vec2::new(card_width, GIFT_BOX_GIFT_SMALL);
    let slot = |place: usize| {
        let (row, column) = (place / in_row, place % in_row);
        let x = (left + column as f32 * (card_width + skip.x)).round();
        Rect::from_min_size(Pos2::new(x, area.top() + row as f32 * height), size)
    };
    let (count, mut state) = match drag {
        Some((count, state)) => (count, Some(state)),
        None => (0, None),
    };
    let now = state.as_ref().and_then(|state| **state);
    // The dragged one last: it lies over the others.
    let others = (0..gifts.len()).filter(|index| now.is_none_or(|drag| drag.from != *index));
    let order: Vec<usize> = others.chain(now.map(|drag| drag.from)).collect();
    for index in order {
        let Some(item) = gifts.get(index) else {
            continue;
        };
        let is_dragged = now.is_some_and(|drag| drag.from == index);
        let mut card = slot(now.map_or(index, |drag| drag.place_of(index)));
        // Lists of thousands are only laid out.
        if !is_dragged && !ui.is_rect_visible(card.expand2(Vec2::new(0.0, height))) {
            continue;
        }
        let key = item.saved.list_key();
        let id = ui.make_persistent_id(("peer_gift_card", owner.0, key));
        if index < count {
            // `_shiftAnimations`.
            let time = if now.is_some() { 0.15 } else { 0.0 };
            let at = card.min - area.min;
            let slide = |axis: &str, to: f32| {
                let id = id.with(axis);
                ui.ctx().animate_value_with_time(id, to, time)
            };
            let at = Vec2::new(slide("x", at.x), slide("y", at.y));
            card = Rect::from_min_size(area.min + at, size);
        }
        if is_dragged
            && let Some(drag) = now
            && let Some(pointer) = ui.ctx().pointer_latest_pos()
        {
            card = Rect::from_min_size(pointer - drag.grip, size);
        }
        let resp = profile_card(ui, card, id, item, card_bg);
        if let Some(chosen) = chosen {
            let on = chosen(&item.saved);
            let name = profile_gift_card_spec(item).label;
            resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, &name));
            paint_mark(ui, card, on, colors);
        } else if item.saved.pinned {
            let place = Rect::from_min_size(card.min + Vec2::splat(4.0), Vec2::splat(20.0));
            let resolver = tg_ui::tg_style::DefaultPaletteResolver;
            let icon = st::menu_icon_pin;
            let white = Some(Color32::WHITE);
            tg_ui::icons::paint_style_icon(ui.painter(), place, icon, &resolver, white);
        }
        if resp.clicked() {
            clicked = Some((key, false));
        } else if resp.secondary_clicked() && chosen.is_none() {
            clicked = Some((key, true));
        }
        let Some(state) = state.as_mut().filter(|_| index < count) else {
            continue;
        };
        let resp = resp.interact(Sense::drag());
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(pressed) = ui.input(|i| i.pointer.press_origin())
        {
            let grip = pressed - card.min;
            **state = Some(Drag {
                from: index,
                to: index,
                grip,
            });
        }
        if let Some(drag) = state.as_mut().filter(|_| resp.dragged())
            && let Some(pointer) = resp.interact_pointer_pos()
        {
            // The place under the pointer.
            let over = (0..count).find(|place| slot(*place).expand2(skip / 2.0).contains(pointer));
            let is_below = pointer.y > slot(count - 1).bottom();
            drag.to = over.or(is_below.then_some(count - 1)).unwrap_or(drag.to);
            scroll_at_edge(ui, pointer);
        }
        if resp.drag_stopped() {
            dropped = state.take();
        }
    }
    (clicked, dropped)
}

/// `checkForScrollAnimation`: the list moves while something is held at its edge.
pub(super) fn scroll_at_edge(ui: &Ui, pointer: Pos2) {
    const EDGE: f32 = 40.0;
    const STEP: f32 = 12.0;
    let seen = ui.clip_rect();
    let step = if pointer.y < seen.top() + EDGE {
        STEP
    } else if pointer.y > seen.bottom() - EDGE {
        -STEP
    } else {
        return;
    };
    ui.scroll_with_delta(Vec2::new(0.0, step));
    ui.ctx().request_repaint();
}

/// The card of a gift in a profile (`GiftButtonMode::Minimal`).
fn profile_card(
    ui: &mut Ui,
    card: Rect,
    id: Id,
    item: &ReceivedGiftItem,
    card_bg: Color32,
) -> egui::Response {
    let mut spec = profile_gift_card_spec(item);
    if let Some(unique) = unique_of(item).filter(|unique| unique.is_for_resale()) {
        // `GiftButton::setDescriptor` of a gift that is for sale.
        spec.badge = Some(GiftBadge {
            text: tr::lng_gift_stars_on_sale(),
            bg: ink::BOX_TEXT_FG_GOOD,
            fg: Color32::WHITE,
        });
        spec.price = if unique.only_accept_ton {
            GiftPrice::Text(super::peer_gift_box::grams(unique.nano_ton_for_resale))
        } else {
            GiftPrice::Stars(format_gift_price(unique.stars_for_resale))
        };
    }
    gift_card(ui, card, id, &spec, card_bg)
}

/// The mark of a gift that is chosen (`GiftSelectionMode::Check`).
fn paint_mark(ui: &Ui, card: Rect, on: bool, colors: &dyn Colors) {
    let at = card.left_top() + Vec2::splat(16.0);
    let painter = ui.painter();
    painter.circle_filled(at, 10.0, colors.color("windowBg"));
    if on {
        painter.circle_filled(at, 9.0, colors.color("windowBgActive"));
        let place = Rect::from_center_size(at, Vec2::splat(13.0));
        let resolver = tg_ui::tg_style::DefaultPaletteResolver;
        let icon = st::default_checkbox_icon;
        tg_ui::icons::paint_style_icon(painter, place, icon, &resolver, Some(Color32::WHITE));
        let edge = egui::Stroke::new(2.0, colors.color("windowBgActive"));
        let radius = CornerRadius::same(12);
        painter.rect_stroke(card, radius, edge, egui::StrokeKind::Inside);
    } else {
        let edge = egui::Stroke::new(1.5, colors.color("checkboxFg"));
        painter.circle_stroke(at, 9.0, edge);
    }
}

/// `UniqueGift` on the web (`createInternalLinkFull("nft/…")`).
fn gift_link(gift: &UniqueGift) -> String {
    format!("https://t.me/nft/{}", gift.slug)
}

/// The box where a gift of somebody else is bought or an offer is made for it: that of its link.
pub(super) fn open_deal(item: &ReceivedGiftItem) -> Option<InfoWrapEvent> {
    Some(InfoWrapEvent::OpenLink(gift_link(unique_of(item)?)))
}

/// `FastShareLink`.
fn share(link: String) -> InfoWrapEvent {
    InfoWrapEvent::OpenShare {
        from_peer: None,
        message_ids: Vec::new(),
        share_link: Some(link),
    }
}

pub(super) fn now_unix() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now: Duration| now.as_secs() as i64)
}
