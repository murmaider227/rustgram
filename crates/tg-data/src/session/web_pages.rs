//! Link previews of the session: one page is shown by many messages, and it can come later than
//! they do.
//!
//! Port origin: `Data::Session::processWebpage`, `webpageApplyFields`, `findWebPageItem`
//! (`data/data_session.cpp`), `WebPageData::applyChanges` (`data/data_web_page.cpp`) and the
//! pending pages of `ApiWrap::resolveWebPages` / `gotWebPages` (`apiwrap.cpp`).
//!
//! In Telegram Desktop the messages point to one `WebPageData`. Here every message has its own
//! copy, so a change is written into all of them.

use rustc_hash::FxHashMap;

use super::Session;
use crate::changes::{ChangeEvent, MessageUpdateFlags};
use crate::id::{FullMsgId, TimeId, WebPageId};
use crate::message::{Message, MessageContent, MessageMedia, WebPageData};

/// How many pages are kept that no message shows. The one above the message field is one of them.
const KEPT_PAGES: usize = 512;

/// How long after a failed request a page is asked for again, in seconds.
const ASK_AGAIN: TimeId = 60;

/// What the session knows about pages apart from the messages.
#[derive(Debug, Default)]
pub(super) struct WebPages {
    /// Pages that waited, came by themselves, or are above the message field.
    known: FxHashMap<WebPageId, WebPageData>,
    /// The messages that show a page.
    messages: FxHashMap<WebPageId, Vec<FullMsgId>>,
    /// Reverse of `messages`.
    page_of: FxHashMap<FullMsgId, WebPageId>,
    /// Pending pages the server is asked for right now (`_webPagesPending`).
    asked: Vec<WebPageId>,
}

impl Message {
    /// The link preview of the message.
    #[must_use]
    pub fn web_page(&self) -> Option<&WebPageData> {
        match self.media() {
            Some(MessageMedia::WebPage(page)) => Some(page),
            _ => None,
        }
    }

    fn web_page_mut(&mut self) -> Option<&mut WebPageData> {
        match &mut self.content {
            MessageContent::Regular {
                media: MessageMedia::WebPage(page),
                ..
            } => Some(page),
            _ => None,
        }
    }
}

impl Session {
    /// What is known about a page that waited, came by itself, or is above the message field.
    #[must_use]
    pub fn web_page(&self, id: WebPageId) -> Option<&WebPageData> {
        self.web_pages.known.get(&id)
    }

    /// The messages of chats that show the page.
    #[must_use]
    pub fn messages_with_web_page(&self, id: WebPageId) -> Vec<FullMsgId> {
        let messages = self.web_pages.messages.get(&id).cloned();
        let mut messages = messages.unwrap_or_default();
        for &dirty in &self.media_dirty {
            let page = self.messages.get(&dirty).and_then(Message::web_page);
            if page.is_some_and(|page| page.id == id) && !messages.contains(&dirty) {
                messages.push(dirty);
            }
        }
        messages
    }

    /// The loaded messages that answer one of `ids`, also from another chat.
    #[must_use]
    pub fn answers_to(&self, ids: &[FullMsgId]) -> Vec<FullMsgId> {
        if ids.is_empty() {
            return Vec::new();
        }
        let messages = self.messages.values();
        messages
            .filter(|message| {
                message.reply_to.as_ref().is_some_and(|reply| {
                    let peer = reply.reply_to_peer_id.unwrap_or(message.peer_id);
                    let target = reply.reply_to_msg_id.map(|msg| FullMsgId::new(peer, msg));
                    target.is_some_and(|target| ids.contains(&target))
                })
            })
            .map(Message::full_id)
            .collect()
    }

    /// Takes a page from the server (`processWebpage`) and shows it in every message with it.
    /// Returns whether something changed.
    pub fn apply_web_page(&mut self, page: &WebPageData) -> bool {
        self.flush_media_dirty();
        let id = page.id;
        if id.is_zero() {
            return false;
        }
        if !self.is_web_page_newer(page) {
            // A message has it already: now it is known apart from that one, too.
            if !self.web_pages.known.contains_key(&id)
                && let Some(ready) = self.ready_web_page(id)
            {
                self.remember_web_page(ready);
            }
            return false;
        }
        let page = page.of_page();
        let known = self.web_pages.known.get(&id);
        let mut changed = known.is_none_or(|known| !known.shows_same(&page));
        self.remember_web_page(page.clone());
        changed |= self.write_web_page(&page, None);
        if changed {
            self.tell_web_page(id);
        }
        changed
    }

    /// The server has nothing for this page (`webPageEmpty`). One that waited is given up.
    pub fn give_up_web_page(&mut self, id: WebPageId) -> bool {
        let waited = self
            .web_pages
            .known
            .get(&id)
            .filter(|page| page.is_pending() && !page.is_failed());
        let Some(mut page) = waited.cloned() else {
            return false;
        };
        page.pending_till = 0;
        self.flush_media_dirty();
        self.web_pages.known.insert(id, page.clone());
        self.write_web_page(&page, None);
        self.tell_web_page(id);
        true
    }

    /// The pages whose time is over by `now`, each with one message to ask for. They are asked
    /// for once: [`Self::web_pages_answered`] ends it.
    pub fn take_due_web_pages(&mut self, now: TimeId) -> Vec<(WebPageId, FullMsgId)> {
        self.flush_media_dirty();
        let waiting = self.waiting_web_pages();
        let due: Vec<_> = waiting
            .filter(|(page, _)| page.pending_till <= now)
            .map(|(page, message)| (page.id, message))
            .collect();
        self.web_pages
            .asked
            .extend(due.iter().map(|(page, _)| *page));
        due
    }

    /// When the next page has to be asked for.
    #[must_use]
    pub fn next_due_web_page(&self) -> Option<TimeId> {
        self.waiting_web_pages()
            .map(|(page, _)| page.pending_till)
            .min()
    }

    /// The server answered for these pages, and what it brought is applied. What still waits is
    /// given up (`ApiWrap::gotWebPages`). `came == false`: the request itself failed.
    pub fn web_pages_answered(&mut self, ids: &[WebPageId], came: bool, now: TimeId) {
        self.web_pages.asked.retain(|id| !ids.contains(id));
        for &id in ids {
            if came {
                self.give_up_web_page(id);
            } else if let Some(page) = self.web_pages.known.get_mut(&id)
                && page.is_pending()
                && !page.is_failed()
            {
                page.pending_till = now.saturating_add(ASK_AGAIN);
            }
        }
    }

    fn waiting_web_pages(&self) -> impl Iterator<Item = (&WebPageData, FullMsgId)> {
        let pages = self.web_pages.known.values();
        pages
            .filter(|page| page.is_pending() && !page.is_failed())
            .filter(|page| !self.web_pages.asked.contains(&page.id))
            .filter_map(|page| {
                let messages = self.web_pages.messages.get(&page.id)?;
                // `Session::findWebPageItem`: one the server has.
                let regular = |id: &&FullMsgId| self.message(**id).is_some_and(Message::is_regular);
                Some((page, *messages.iter().find(regular)?))
            })
    }

    /// The first condition of `WebPageData::applyChanges`: "being made" says nothing new about a
    /// page that is here or was given up.
    fn is_web_page_newer(&self, page: &WebPageData) -> bool {
        if !page.is_pending() {
            return true;
        }
        if let Some(known) = self.web_pages.known.get(&page.id) {
            return known.is_pending()
                && !known.is_failed()
                && known.pending_till != page.pending_till;
        }
        self.ready_web_page(page.id).is_none()
    }

    /// The page as one of its messages has it.
    fn ready_web_page(&self, id: WebPageId) -> Option<WebPageData> {
        let holders = self.web_pages.messages.get(&id)?;
        let mut pages = holders
            .iter()
            .filter_map(|id| self.message(*id).and_then(Message::web_page));
        pages
            .find(|page| !page.is_pending())
            .map(WebPageData::of_page)
    }

    fn remember_web_page(&mut self, page: WebPageData) {
        let pages = &mut self.web_pages;
        if pages.known.len() >= KEPT_PAGES && !pages.known.contains_key(&page.id) {
            let shown = &pages.messages;
            pages
                .known
                .retain(|id, page| page.is_pending() && shown.contains_key(id));
        }
        pages.known.insert(page.id, page);
    }

    /// Writes `page` into the messages with it, but not into `except`.
    fn write_web_page(&mut self, page: &WebPageData, except: Option<FullMsgId>) -> bool {
        let mut changed = false;
        let holders = self.web_pages.messages.get(&page.id);
        for id in holders.cloned().unwrap_or_default() {
            let shown = self.messages.get_mut(&id).and_then(Message::web_page_mut);
            let Some(shown) = shown.filter(|shown| Some(id) != except && !shown.shows_same(page))
            else {
                continue;
            };
            shown.take_page(page);
            changed = true;
            self.changes.message_updated(
                id,
                MessageUpdateFlags::EDITED | MessageUpdateFlags::DIALOG_ROW_REPAINT,
            );
        }
        let scheduled = self.scheduled_messages.messages_mut();
        for message in scheduled.chain(self.shortcut_messages.messages_mut()) {
            if let Some(shown) = message.web_page_mut()
                && shown.id == page.id
                && !shown.shows_same(page)
            {
                shown.take_page(page);
                changed = true;
            }
        }
        changed
    }

    fn tell_web_page(&self, page_id: WebPageId) {
        self.changes.send(ChangeEvent::WebPageUpdated { page_id });
    }

    /// A message comes with a page that may be older than what the session has: the update with the
    /// page can overtake the answer to the message that asked for it.
    pub(super) fn take_known_web_page(&mut self, message: &mut Message) {
        let Some(page) = message.web_page_mut().filter(|page| !page.id.is_zero()) else {
            return;
        };
        if !page.is_pending() {
            return;
        }
        if let Some(known) = self.web_pages.known.get(&page.id) {
            page.take_page(known);
            // The first message with it: now there is something to ask for.
            if known.is_pending() && !self.web_pages.messages.contains_key(&known.id) {
                self.tell_web_page(known.id);
            }
            return;
        }
        if let Some(ready) = self.ready_web_page(page.id) {
            page.take_page(&ready);
        } else {
            let page = page.of_page();
            let id = page.id;
            self.remember_web_page(page);
            // Who waits for the time of the pages counts again.
            self.tell_web_page(id);
        }
    }

    /// [`Self::take_known_web_page`] for a stored message that got its media just now.
    pub fn web_page_of_message_changed(&mut self, id: FullMsgId) {
        let Some(mut message) = self.messages.get(&id).cloned() else {
            return;
        };
        self.flush_media_dirty();
        self.take_known_web_page(&mut message);
        self.messages.insert(id, message);
        self.spread_web_page_of(id);
    }

    /// The other messages get the page this one brought.
    pub(super) fn spread_web_page_of(&mut self, id: FullMsgId) {
        let Some(page_id) = self.web_pages.page_of.get(&id).copied() else {
            return;
        };
        let alone = self
            .web_pages
            .messages
            .get(&page_id)
            .is_none_or(|holders| holders.len() < 2);
        let known = self.web_pages.known.get(&page_id);
        if alone && known.is_none() {
            return;
        }
        let page = self.messages.get(&id).and_then(Message::web_page);
        let Some(page) = page.filter(|page| !page.is_pending()) else {
            return;
        };
        let page = page.of_page();
        let mut changed = false;
        if known.is_some_and(|known| !known.shows_same(&page)) {
            self.web_pages.known.insert(page_id, page.clone());
            changed = true;
        }
        if self.write_web_page(&page, Some(id)) || changed {
            self.tell_web_page(page_id);
        }
    }

    /// Notes which page a message shows; `None`: none any more.
    pub(super) fn index_web_page(&mut self, id: FullMsgId, page: Option<WebPageId>) {
        let page = page.filter(|page| !page.is_zero());
        let pages = &mut self.web_pages;
        if pages.page_of.get(&id).copied() == page {
            return;
        }
        if let Some(before) = pages.page_of.remove(&id)
            && let Some(holders) = pages.messages.get_mut(&before)
        {
            holders.retain(|holder| *holder != id);
            if holders.is_empty() {
                pages.messages.remove(&before);
            }
        }
        if let Some(page) = page {
            pages.page_of.insert(id, page);
            pages.messages.entry(page).or_default().push(id);
        }
    }
}
