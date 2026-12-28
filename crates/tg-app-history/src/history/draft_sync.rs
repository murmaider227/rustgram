//! Keeps the field and the chat's stored draft in step while the chat is open.
//!
//! Port of `HistoryWidget::applyDraft`, `saveDraftIfNeeded` and `applyLocalDraftAddition`
//! (`history/history_widget.cpp`): a draft written on another device replaces a field the user has
//! not touched, an untouched field is never saved over it, and text typed in a notification is
//! added to the draft of its own chat.

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::sections_model::{DraftPage, ThreadKey};
use tg_app_core::stand_in::types::PeerId;

/// How often the stored draft of the open chat is looked at.
const CHECK_INTERVAL_MS: u64 = 500;

#[derive(Default)]
pub(crate) struct DraftSync {
    /// The field right after a draft was loaded into it or saved from it.
    shown: Option<RichThreadDraft>,
    /// The stored draft as last seen.
    stored: Option<RichThreadDraft>,
    next_check_ms: u64,
    next_unsaved_check_ms: u64,
    /// Text typed in a notification, waiting for its chat to open.
    typed_in_notification: Option<(PeerId, String)>,
}

impl DraftSync {
    /// `stored` was just loaded and the field now holds `shown`.
    pub(crate) fn loaded(
        &mut self,
        stored: Option<RichThreadDraft>,
        shown: Option<RichThreadDraft>,
    ) {
        self.stored = stored;
        self.shown = shown;
        self.next_check_ms = 0;
    }

    /// The field was just saved.
    pub(crate) fn saved(&mut self, shown: Option<RichThreadDraft>) {
        self.shown = shown;
    }

    /// Whether the user changed the field since it was loaded or saved. The page of a link that
    /// came by itself is no change; one that was chosen is.
    pub(crate) fn is_changed(&self, current: &Option<RichThreadDraft>) -> bool {
        match (&self.shown, current) {
            (Some(shown), Some(current)) => {
                fn chosen(draft: &RichThreadDraft) -> Option<&DraftPage> {
                    draft.page.as_ref().filter(|page| page.manual)
                }
                shown.text != current.text
                    || shown.reply_to != current.reply_to
                    || shown.reply_quote != current.reply_quote
                    || shown.no_webpage != current.no_webpage
                    || shown.suggest != current.suggest
                    || chosen(shown) != chosen(current)
            }
            (shown, current) => shown != current,
        }
    }

    /// Whether the field changed without the save timer knowing (a sent, returned or restored text,
    /// a reply that was opened or closed). Looks as often as [`Self::incoming`].
    pub(crate) fn has_unsaved_change(
        &mut self,
        now_ms: u64,
        current: impl FnOnce() -> Option<RichThreadDraft>,
    ) -> bool {
        if now_ms < self.next_unsaved_check_ms {
            return false;
        }
        self.next_unsaved_check_ms = now_ms + CHECK_INTERVAL_MS;
        self.is_changed(&current())
    }

    /// The draft to put into the field when another device changed it (`Some(None)` empties the
    /// field), or `None` to leave the field alone.
    pub(crate) fn incoming(
        &mut self,
        now_ms: u64,
        current: impl FnOnce() -> Option<RichThreadDraft>,
        load: impl FnOnce() -> Option<RichThreadDraft>,
    ) -> Option<Option<RichThreadDraft>> {
        if now_ms < self.next_check_ms {
            return None;
        }
        self.next_check_ms = now_ms + CHECK_INTERVAL_MS;
        let stored = load();
        if stored == self.stored {
            return None;
        }
        self.stored.clone_from(&stored);
        let current = current();
        (!self.is_changed(&current) && !same_content(&stored, &current)).then_some(stored)
    }

    pub(crate) fn add_when_open(&mut self, peer_id: PeerId, text: String) {
        if !text.is_empty() {
            self.typed_in_notification = Some((peer_id, text));
        }
    }

    pub(crate) fn take_typed_for(&mut self, peer_id: PeerId) -> Option<String> {
        self.typed_in_notification
            .take_if(|(peer, _)| *peer == peer_id)
            .map(|(_, text)| text)
    }
}

/// The unsent text of the basic group the supergroup `peer_id` came from goes on in the supergroup,
/// once (`History::takeLocalDraft`): a reply stays behind, and a text already there wins.
pub(crate) fn take_migrated_draft(peer_id: PeerId, backend: &mut dyn HistoryBackend) {
    let Some(from) = backend.migrated_from(peer_id).map(ThreadKey::Main) else {
        return;
    };
    let Some(old) = backend.load_rich_draft(from) else {
        return;
    };
    let to = ThreadKey::Main(peer_id);
    if !old.text.text.trim().is_empty() && backend.load_rich_draft(to).is_none() {
        let moved = RichThreadDraft {
            text: old.text,
            no_webpage: old.no_webpage,
            page: old.page,
            ..RichThreadDraft::default()
        };
        backend.save_rich_draft(to, Some(moved));
    }
    backend.save_rich_draft(from, None);
}

/// Our own save can come back with small differences (a server date, a normalized quote): only the
/// text, the reply and what was chosen for the page count.
fn same_content(a: &Option<RichThreadDraft>, b: &Option<RichThreadDraft>) -> bool {
    let page = |d: &RichThreadDraft| {
        let chosen = d.page.as_ref().filter(|page| page.manual);
        // Its address can come back written in another way.
        (d.no_webpage, chosen.map(|page| (page.large, page.above)))
    };
    let key = |d: &Option<RichThreadDraft>| {
        d.as_ref()
            .map(|d| (d.text.text.trim().to_owned(), d.reply_to, page(d)))
            .filter(|(text, reply, _)| !text.is_empty() || reply.is_some())
    };
    key(a) == key(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_text::TextWithEntities;

    fn draft(text: &str) -> Option<RichThreadDraft> {
        Some(RichThreadDraft {
            text: TextWithEntities::simple(text),
            ..RichThreadDraft::default()
        })
    }

    #[test]
    fn a_draft_from_another_device_fills_an_untouched_field_once() {
        let mut sync = DraftSync::default();
        sync.loaded(None, None);
        assert_eq!(
            sync.incoming(0, || None, || draft("phone")),
            Some(draft("phone"))
        );
        sync.loaded(draft("phone"), draft("phone"));
        assert_eq!(
            sync.incoming(1000, || draft("phone"), || draft("phone")),
            None
        );
        assert_eq!(sync.incoming(2000, || draft("phone"), || None), Some(None));
    }

    #[test]
    fn a_page_that_came_by_itself_is_not_typed_and_a_chosen_one_is() {
        let link = |manual, above| {
            draft("example.org").map(|draft| RichThreadDraft {
                page: Some(DraftPage {
                    url: "https://example.org".to_owned(),
                    large: None,
                    above,
                    manual,
                }),
                ..draft
            })
        };
        let mut sync = DraftSync::default();
        sync.loaded(draft("example.org"), draft("example.org"));
        assert!(!sync.is_changed(&link(false, false)), "nobody typed");
        assert!(sync.is_changed(&link(true, true)), "someone moved it");
        // The field is not saved for it, and another device still changes it.
        assert!(!sync.has_unsaved_change(1000, || link(false, false)));
        assert_eq!(
            sync.incoming(1000, || link(false, false), || link(true, true)),
            Some(link(true, true))
        );
    }

    #[test]
    fn typed_text_is_never_replaced() {
        let mut sync = DraftSync::default();
        sync.loaded(None, None);
        assert_eq!(sync.incoming(0, || draft("typed"), || draft("phone")), None);
        assert!(sync.is_changed(&draft("typed")));
    }

    #[test]
    fn an_untouched_field_is_not_saved_over_the_other_draft() {
        let mut sync = DraftSync::default();
        sync.loaded(None, None);
        assert!(!sync.is_changed(&None));
        sync.loaded(draft("old"), draft("old"));
        assert!(!sync.is_changed(&draft("old")));
        assert!(sync.is_changed(&None), "an emptied field must be saved");
    }

    #[test]
    fn our_own_save_does_not_come_back_into_the_field() {
        let mut sync = DraftSync::default();
        sync.loaded(None, None);
        sync.saved(draft("mine "));
        assert_eq!(sync.incoming(0, || draft("mine "), || draft("mine")), None);
    }

    #[test]
    fn a_stale_store_does_not_bring_back_a_sent_message() {
        let mut sync = DraftSync::default();
        sync.loaded(draft("sent"), draft("sent"));
        sync.saved(None);
        assert_eq!(sync.incoming(0, || None, || draft("sent")), None);
    }

    #[test]
    fn a_change_the_save_timer_missed_is_found_until_it_is_saved() {
        let mut sync = DraftSync::default();
        sync.loaded(draft("old"), draft("old"));
        assert!(!sync.has_unsaved_change(0, || draft("old")));
        assert!(sync.has_unsaved_change(1000, || draft("given back")));
        sync.saved(draft("given back"));
        assert!(!sync.has_unsaved_change(2000, || draft("given back")));
    }

    #[test]
    fn notification_text_waits_for_its_own_chat() {
        let mut sync = DraftSync::default();
        sync.add_when_open(PeerId(7), "hi".to_owned());
        assert_eq!(sync.take_typed_for(PeerId(8)), None);
        assert_eq!(sync.take_typed_for(PeerId(7)).as_deref(), Some("hi"));
        assert_eq!(sync.take_typed_for(PeerId(7)), None);
    }
}
