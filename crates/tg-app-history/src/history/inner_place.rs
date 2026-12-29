//! A list that shows a place other than the open chat: a topic, comments, one chat of Saved
//! Messages, direct messages of a channel, scheduled messages, or a chat in a window of its own
//! (`HistoryView::ListWidget` with the `ListDelegate` of its section).
//!
//! The list of the main view hears what changed (`HistoryBackend::drain_history_updates`), and
//! only one listener can. A list of a place compares instead: when the version of the place moves,
//! it asks for the messages it holds ([`HistoryBackend::place_now`]) and takes over the
//! difference, like `ListWidget::refreshRows` does with every new `Data::MessagesSlice`.

use super::*;
use tg_app_core::history::backend::SendPlace;
use tg_app_core::history::places::{COMMENTS_DIVIDER_ID, HeldRange, PageAt};
use tg_history::ScrollTopState;

use crate::history::monoforum::{
    SUGGEST_CARD_HEIGHT, SuggestCardAction, paint_suggested_post_card,
};
use crate::history::sections_model::ThreadKey;

/// The menu of a scheduled message (`FillContextMenu` with `Context::History` of a
/// `ScheduledWidget`: `AddSendNowAction`, `AddRescheduleAction`, `AddDeleteAction`).
pub(super) fn scheduled_menu_items(msg: &HistoryMessage, peer: &HistoryPeerInfo) -> Vec<MenuItem> {
    if msg.id.is_local() {
        return build_context_menu_items(msg, peer, false);
    }
    let mut items = Vec::new();
    // While the server is asked about it, it can only be copied.
    if !msg.is_sending {
        items.push(
            MenuItem::action("send_now", tg_lang::tr::lng_context_send_now_msg())
                .with_icon(IconKind::Send),
        );
        items.push(MenuItem::action(
            "reschedule",
            tg_lang::tr::lng_context_reschedule(),
        ));
    }
    if !msg.text.is_empty() {
        items.push(MenuItem::action(
            "copy_text",
            tg_lang::tr::lng_context_copy_text(),
        ));
    }
    if !msg.is_sending {
        items.push(MenuItem::action(
            "delete",
            tg_lang::tr::lng_context_delete_msg(),
        ));
        items.push(MenuItem::action(
            "select",
            tg_lang::tr::lng_context_select_msg(),
        ));
    }
    items
}

/// The date above scheduled messages (`lng_scheduled_date`).
pub(super) fn scheduled_date_label(msg: &HistoryMessage, now_unix: i64) -> String {
    use tg_app_core::history::sections_model::ScheduleTarget;
    let at = msg.extra.scheduled_date.unwrap_or(msg.date_unix);
    if ScheduleTarget::from_time_id(at) == ScheduleTarget::WhenOnline {
        return tg_lang::tr::lng_scheduled_date_until_online();
    }
    tg_lang::tr::lng_scheduled_date(&format_date_separator(at, now_unix))
}

/// Between a bubble and the offer under it.
const OFFER_SKIP: i32 = 4;

/// The offer under a suggested post, along its bubble.
pub(super) fn paint_offer(
    ui: &mut Ui,
    msg: &HistoryMessage,
    offer: &tg_app_core::core_types::dto::monoforum::SuggestedPostData,
    to_us: bool,
    row: Rect,
    bubble: Option<Rect>,
    colors: &HistoryColors,
) -> Option<SuggestCardAction> {
    let bubble = bubble.unwrap_or(row);
    let bottom = row.bottom() - MSG_MARGIN.bottom as f32;
    let width = bubble.width().clamp(260.0, 360.0).min(row.width() - 24.0);
    let left = if msg.outgoing {
        (bubble.right() - width).max(row.left() + 12.0)
    } else {
        bubble.left()
    };
    let rect = Rect::from_min_max(
        Pos2::new(left, bottom - SUGGEST_CARD_HEIGHT),
        Pos2::new(left + width, bottom),
    );
    // The card is made for a plain background; here the wallpaper is behind it.
    let radius = CornerRadius::same(8);
    ui.painter().rect_filled(rect, radius, colors.msg_in_bg);
    // The server does not know an offer that is still being sent.
    paint_suggested_post_card(ui, msg.id, offer, to_us, rect, colors).filter(|_| !msg.is_sending)
}

/// The place a list belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    pub place: SendPlace,
    /// Version of the place the messages were last compared at.
    pub seen: Option<u64>,
    /// How many messages the place has, as far as known.
    pub total: usize,
    /// Something was sent from here: the list goes to its end.
    pub to_end: bool,
}

impl HistoryInnerWidget {
    /// A list of `place`; its messages come with [`Self::follow_place`].
    #[must_use]
    pub fn for_place(place: SendPlace) -> Self {
        Self {
            owner: Some(Owner {
                place,
                seen: None,
                total: 0,
                to_end: false,
            }),
            ..Self::new()
        }
    }

    /// The place this list belongs to; `None` for the list of the main chat view.
    #[must_use]
    pub fn place(&self) -> Option<SendPlace> {
        self.owner.map(|owner| owner.place)
    }

    /// Whether the menu of a message is open.
    pub(crate) const fn is_menu_open(&self) -> bool {
        self.context_menu.is_open()
    }

    /// Closes the menu of a message; `false` when none is open.
    pub(crate) fn close_menu(&mut self) -> bool {
        let open = self.context_menu.is_open();
        self.context_menu.close();
        open
    }

    /// How many messages the place has, loaded or not.
    #[must_use]
    pub fn total_count(&self) -> usize {
        self.owner
            .map_or(0, |owner| owner.total)
            .max(self.messages.len())
    }

    /// Whether the messages are scheduled ones: their numbers mean nothing outside their list.
    /// The message `id`, if it is in the list.
    pub(in crate::history) fn message(&self, id: MsgId) -> Option<&HistoryMessage> {
        self.index_of(id).map(|index| &self.messages[index])
    }

    /// Whether all selected scheduled messages can be sent now (`SelectedItem::canSendNow`).
    pub(in crate::history) fn selected_can_be_sent_now(&self) -> bool {
        self.selected_msg_ids()
            .iter()
            .filter_map(|&id| self.message(id))
            .all(|msg| !msg.id.is_local() && !msg.is_sending)
    }

    pub(crate) fn is_scheduled(&self) -> bool {
        self.owner.is_some_and(|owner| owner.place.scheduled)
    }

    /// What tells apart the widgets of lists that show the same chat at the same time.
    pub(super) fn id_salt(&self) -> (i64, Option<SendPlace>) {
        (self.peer_id.0, self.place())
    }

    /// Takes the preferences and the visibility of the main view over, once per frame.
    pub fn share_settings_of(&mut self, main: &Self) {
        self.set_large_emoji(main.large_emoji);
        self.chat_quick_action = main.chat_quick_action;
        self.corner_reply = main.corner_reply;
        self.corner_reaction = main.corner_reaction;
        self.translate_button = main.translate_button;
        self.reduced_motion = main.reduced_motion;
        if self.quick_reaction_emoji != main.quick_reaction_emoji {
            self.quick_reaction_emoji
                .clone_from(&main.quick_reaction_emoji);
        }
        if self.is_scheduled() {
            // Nothing can be answered or reacted to before it is sent.
            self.chat_quick_action = tg_core::settings::DoubleClickQuickAction::None;
            self.corner_reply = false;
            self.corner_reaction = false;
        }
        self.marking_as_read = main.marking_as_read;
        self.host_overlay_open = main.host_overlay_open;
        self.media_runtime
            .policy
            .clone_from(&main.media_runtime.policy);
    }

    /// The AI summary of a message of this list.
    pub(super) fn summary_of(
        &self,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
    ) -> Option<MessageSummaryEntry> {
        if self.is_scheduled() {
            return None;
        }
        backend.message_summary(self.peer_id, msg_id)
    }

    /// A page of `peer_id`'s history or of the place of this list.
    pub(super) fn page(
        &self,
        peer_id: PeerId,
        at: PageAt,
        before: usize,
        after: usize,
        backend: &dyn HistoryBackend,
    ) -> Loadable<HistorySlice> {
        if let Some(owner) = self.owner {
            return backend.place_page(owner.place, at, before, after);
        }
        match at {
            PageAt::Around(id) => backend.try_load_slice_around(peer_id, id, before, after),
            PageAt::Before(id) => backend.try_load_slice_before(peer_id, id, before),
            PageAt::After(id) => backend.try_load_slice_after(peer_id, id, after),
        }
    }

    /// Inline media of a message of this list.
    pub(super) fn media_of(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
    ) -> Option<tg_app_core::core_types::dto::inline_media::InlineMediaDescriptor> {
        match self.owner {
            Some(owner) => backend.place_media_descriptor(owner.place, msg_id),
            None => backend.inline_media_descriptor(peer_id, msg_id),
        }
    }

    /// Opens the place, or brings its messages up to date. Call every frame before the list is
    /// shown; `peer_id` is [`HistoryBackend::place_peer`].
    pub fn follow_place(
        &mut self,
        peer_id: PeerId,
        backend: &dyn HistoryBackend,
        peer_kind: PeerKind,
    ) {
        let Some(owner) = self.owner else {
            return;
        };
        if let Some(owner) = &mut self.owner
            && std::mem::take(&mut owner.to_end)
        {
            self.load_peer(peer_id, MsgId::SHOW_AT_END, backend, peer_kind);
            return;
        }
        let version = backend.place_version(owner.place);
        if self.peer_id != peer_id {
            // The next frame compares, and learns how many messages there are.
            self.load_peer(peer_id, MsgId::SHOW_AT_UNREAD, backend, peer_kind);
            return;
        }
        if self.is_loading_peer() || (owner.seen == Some(version) && !self.first_page_missing()) {
            return;
        }
        self.set_seen(version);
        self.read_offers(backend);
        // Before the first page there is nothing to compare; ask for the page again.
        if self.first_page_missing() {
            self.load_peer(peer_id, MsgId::SHOW_AT_UNREAD, backend, peer_kind);
            return;
        }
        let server = |m: &&HistoryMessage| m.id.is_regular();
        let held = HeldRange {
            count: self.messages.len(),
            first: self.messages.iter().find(server).map_or(MsgId(1), |m| m.id),
            last: if self.list.loaded_at_bottom {
                None
            } else {
                self.messages.iter().rfind(server).map(|m| m.id)
            },
        };
        if let Some(now) = backend.place_now(owner.place, held) {
            self.take_over(now, backend, peer_kind);
            self.read_offers(backend);
        } else if self.messages.is_empty() {
            // Nothing to keep: the first page is asked for again.
            self.list.loaded_at_bottom = false;
            self.look_again();
        }
    }

    /// Nothing is shown and nobody said that there is nothing: the first page is on its way, or it
    /// could not be loaded.
    pub(crate) fn first_page_missing(&self) -> bool {
        self.messages.is_empty() && !self.list.loaded_at_bottom
    }

    /// Reads the offers of suggested posts among the messages of a channel's direct messages.
    fn read_offers(&mut self, backend: &dyn HistoryBackend) {
        let direct = self.owner.is_some_and(|owner| {
            matches!(owner.place.thread, ThreadKey::SavedSublist { .. }) && !owner.place.scheduled
        });
        let Some(extras) = backend.as_layer233_extras().filter(|_| direct) else {
            return;
        };
        let offers: HashMap<_, _> = self
            .messages
            .iter()
            .filter_map(|m| {
                let offer = extras.suggested_post_for(self.peer_id, m.id)?;
                Some((m.id, offer))
            })
            .collect();
        for m in &self.messages {
            if self.offers.contains_key(&m.id) != offers.contains_key(&m.id) {
                self.layout_cache.remove(&m.id);
            }
        }
        self.offers = offers;
    }

    /// Whose offers the list shows: those a channel of the person got, or their own.
    pub fn set_offers_to_us(&mut self, to_us: bool) {
        self.offers_to_us = to_us;
    }

    /// Room under the bubble of `msg_id`.
    pub(super) fn footer_height(&self, msg_id: MsgId) -> i32 {
        if self.offers.contains_key(&msg_id) {
            SUGGEST_CARD_HEIGHT as i32 + OFFER_SKIP
        } else {
            0
        }
    }

    fn set_seen(&mut self, version: u64) {
        if let Some(owner) = &mut self.owner {
            owner.seen = Some(version);
        }
    }

    /// Compares again on the next frame: something was done to a message of this list.
    pub fn look_again(&mut self) {
        if let Some(owner) = &mut self.owner {
            owner.seen = None;
        }
    }

    /// A message went out from this place: it is shown, also when the list is at old messages
    /// (`ChatWidget::finishSending`: `showAtEnd`).
    pub fn show_what_was_sent(&mut self) {
        self.look_again();
        if let Some(owner) = &mut self.owner {
            owner.to_end = !self.list.loaded_at_bottom;
        }
    }

    /// The first message in view that `stays` holds, as a scroll anchor.
    pub(super) fn surviving_anchor(&self, stays: impl Fn(MsgId) -> bool) -> ScrollTopState {
        let top = self.effective_scroll_top().round() as i32;
        let items_top = self.list.items_top();
        self.list
            .items()
            .iter()
            .zip(&self.messages)
            .find(|(item, m)| {
                !item.attach_meta.is_hidden && items_top + item.y + item.height > top && stays(m.id)
            })
            .map_or_else(ScrollTopState::default, |(item, _)| ScrollTopState {
                item: item.position,
                shift: top - (items_top + item.y),
            })
    }

    /// Replaces the messages with `now`, the same part of the place at a later moment. What did
    /// not change keeps its layout, its selection and its place on screen.
    fn take_over(&mut self, now: HistorySlice, backend: &dyn HistoryBackend, peer_kind: PeerKind) {
        if now.unread_count > 0
            && let Some(first_unread) = now.first_unread_id
        {
            self.expect_unread_from(first_unread);
        }
        self.unread_count = now.unread_count;
        if let Some(owner) = &mut self.owner {
            owner.total = now.total_count;
        }
        // Messages after the last one were skipped (a long pause): the next page has them.
        self.list.loaded_at_bottom &= now.loaded_at_bottom;
        if now.messages == self.messages {
            return;
        }
        // The last page can end before what this list has: then its own end stays.
        self.list.loaded_at_bottom |= now.loaded_at_bottom && self.messages.is_empty();
        self.list.loaded_at_top |= now.loaded_at_top;

        let staying: HashSet<MsgId> = now.messages.iter().map(|m| m.id).collect();
        let was_at_bottom = !self.scrolled_up && self.list.loaded_at_bottom;
        let anchor = self.surviving_anchor(|id| staying.contains(&id));
        let bar_of = self
            .list
            .unread_bar_index
            .and_then(|index| self.messages.get(index))
            .map(|m| m.id);
        let newest_before = self.messages.iter().map(|m| m.id.0).max().unwrap_or(0);

        let before = std::mem::replace(&mut self.messages, now.messages);
        let before: HashMap<MsgId, (&HistoryMessage, HistoryListItem)> = before
            .iter()
            .zip(self.list.items().iter().cloned())
            .map(|(m, item)| (m.id, (m, item)))
            .collect();
        let is_group = matches!(peer_kind, PeerKind::Group);
        let mut media_of = Vec::new();
        let mut items = Vec::with_capacity(self.messages.len());
        for m in &self.messages {
            let mut item = build_list_item(m, is_group, self.large_emoji, self.layout_wide);
            match before.get(&m.id) {
                Some((was, was_item)) => {
                    item.height = was_item.height;
                    if *was != m {
                        self.layout_cache.remove(&m.id);
                        if was.media != m.media {
                            media_of.push(m.id);
                        }
                    }
                }
                None => media_of.push(m.id),
            }
            items.push(item);
        }
        let gone: Vec<MsgId> = before
            .keys()
            .copied()
            .filter(|id| !staying.contains(id))
            .collect();
        self.media_runtime.stop_deleted(&gone, self.is_scheduled());
        for id in &gone {
            self.layout_cache.remove(id);
            self.last_painted_bubble_rects.remove(id);
            self.media_backlog.remove(id);
        }
        self.list
            .selection
            .selected_items
            .retain(|id| staying.contains(&MsgId(id.msg.0 as i32)));
        if self
            .context_menu_msg
            .is_some_and(|id| !staying.contains(&id))
        {
            self.context_menu.close();
            self.context_menu_msg = None;
        }
        self.list.set_items(items);
        // The hidden parts of an album are no neighbours.
        self.refresh_albums();
        // A neighbour that came or went changes the name, the tail or the date of a message.
        for item in self.list.items() {
            let id = MsgId(item.id.msg.0 as i32);
            if before
                .get(&id)
                .is_some_and(|(_, was)| was.attach_state != item.attach_state)
            {
                self.layout_cache.remove(&id);
            }
        }

        let arrived = |m: &&HistoryMessage| {
            !before.contains_key(&m.id)
                && m.id != COMMENTS_DIVIDER_ID
                && (m.id.is_local() || m.id.0 > newest_before)
        };
        let own = self
            .messages
            .iter()
            .filter(arrived)
            .any(|m| m.outgoing && (m.id.is_local() || !before.keys().any(|id| id.is_local())));
        let first_unread = self
            .messages
            .iter()
            .filter(arrived)
            .find(|m| !m.outgoing && m.id.is_regular())
            .map(|m| m.id);
        let bar = if own || (was_at_bottom && first_unread.is_some()) {
            None
        } else {
            bar_of.or(first_unread)
        };
        if bar != bar_of {
            for id in [bar, bar_of].into_iter().flatten() {
                self.layout_cache.remove(&id);
            }
        }
        self.list
            .set_unread_bar(bar.and_then(|id| self.index_of(id)));

        drop(before);
        self.media_watch.dirty = true;
        self.update_date_and_unread_heights();
        if own || was_at_bottom {
            if self.messages.len() > MAX_LOADED_AT_BOTTOM {
                self.unload_oldest_messages(KEEP_LOADED_AFTER_UNLOAD);
            }
            self.pending_scroll_to_bottom = true;
        } else {
            self.restore_scroll_state(anchor);
        }
        for id in media_of {
            self.request_media_descriptor(self.peer_id, id, backend);
        }
        self.media_runtime
            .sync_peer_audio_tracks(self.peer_id, &self.messages);
    }
}

#[cfg(test)]
mod tests {
    use super::super::context_menu_icon;
    use super::*;
    use tg_app_core::history::backend::HistoryBackend;
    use tg_app_core::stand_in::types::{MsgId, PeerId};

    #[test]
    fn every_row_in_the_menu_of_a_scheduled_message_has_an_icon() {
        let chat = PeerId::from_user(1001);
        let store = crate::history::mock::MockHistoryStore::new();
        let info = store.peer_info(chat).expect("the chat");
        let message = HistoryMessage {
            id: MsgId(7),
            peer_id: chat,
            text: tg_text::TextWithEntities::simple("later"),
            ..HistoryMessage::default()
        };
        let items = scheduled_menu_items(&message, &info);
        assert_eq!(items.len(), 5);
        for item in items {
            if let MenuItem::Action {
                id, label, icon, ..
            } = item
            {
                assert!(context_menu_icon(&id, icon).is_some(), "{label}");
            }
        }
    }
}
