//! What is clicked in a profile and asks the server: the profile goes on, and the result is told
//! when it is there, also when the profile was closed or shows something else by then
//! ([`InfoWrapWidget::settle`]).
//!
//! The small cards in a profile (a note, a birthday, deleting a contact) work like boxes: the card
//! stays and shows that it works, a second click does nothing, Cancel closes it, and an error keeps
//! it open with what was typed.

use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;

use crate::info::wrap_widget::{InfoSection, InfoWrapEvent, InfoWrapWidget};

/// The cards of a profile; one is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Card {
    Birthday,
    ReportPhoto,
    Note,
    DeleteOwnPhoto,
    ContactPhoto,
    AlbumName,
    DeleteAlbum,
    AlbumStories,
    /// Posts are shown, hidden or deleted.
    Stories,
}

/// What the profile does with an answer.
type End = Box<dyn FnOnce(&mut InfoWrapWidget) -> Vec<InfoWrapEvent> + Send>;

/// What the server was asked for.
#[derive(Default)]
pub(super) struct ProfileWork {
    running: Vec<Later<End>>,
    /// The card that is being saved, and the number of its question.
    busy: Option<(Card, u64)>,
    last_number: u64,
    /// Members on their way out of a group.
    removing: Vec<(PeerId, PeerId)>,
    /// "Show as one chat" of a community as it was clicked, until the server answered.
    collapsed: Option<(PeerId, bool)>,
    /// "Notify me about new gifts" of a channel as it was clicked, until the server answered.
    gift_notes: Option<(PeerId, bool)>,
}

impl std::fmt::Debug for ProfileWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileWork")
            .field("running", &self.running.len())
            .field("busy", &self.busy)
            .finish()
    }
}

fn toast(site: &str, answer: Result<String, String>) -> InfoWrapEvent {
    InfoWrapEvent::Toast(answer.unwrap_or_else(|raw| user_error::toast_error(site, &raw)))
}

impl InfoWrapWidget {
    fn work_mut(&mut self) -> &mut ProfileWork {
        &mut self.work
    }

    fn start(&mut self, later: Later<End>) {
        self.work_mut().running.push(later);
    }

    /// Asks the server; `ask` returns what to tell when it agreed.
    pub(super) fn ask(
        &mut self,
        backend: &mut dyn InfoBackend,
        chat: PeerId,
        site: &'static str,
        ask: impl FnOnce(&mut dyn InfoBackend) -> Result<String, String> + Send + 'static,
    ) {
        let later = Later::ask(backend, Some(chat), move |backend| -> End {
            let answer = ask(backend);
            Box::new(move |_| vec![toast(site, answer)])
        });
        self.start(later);
    }

    /// Suggests a date of birth to `peer`; what came of it is told (`ShowEditBirthday`).
    pub fn suggest_birthday(
        &mut self,
        backend: &mut dyn InfoBackend,
        peer: PeerId,
        date: tg_app_core::info::values::Birthday,
    ) {
        let name = backend.peer_profile(peer).map(|peer| peer.title);
        let done = tg_lang::tr::lng_settings_birthday_suggested(&name.unwrap_or_default());
        self.ask(backend, peer, "suggest birthday", move |backend| {
            backend.suggest_user_birthday(peer, date).map(|()| done)
        });
    }

    /// Asks for a new order that is shown already; `refused` shows the one of the server again.
    pub(super) fn ask_order(
        &mut self,
        backend: &mut dyn InfoBackend,
        chat: PeerId,
        ask: impl FnOnce(&mut dyn InfoBackend) -> Result<(), String> + Send + 'static,
        refused: impl FnOnce(&mut super::story_acts::StoryActs) + Send + 'static,
    ) {
        let later = Later::ask(backend, Some(chat), move |backend| -> End {
            let answer = ask(backend);
            Box::new(move |profile| match answer {
                Ok(()) => Vec::new(),
                Err(raw) => {
                    refused(&mut profile.own.acts);
                    vec![toast("stories", Err(raw))]
                }
            })
        });
        self.start(later);
    }

    /// Saves `card`. Nothing happens while it is being saved already.
    pub(super) fn ask_card(
        &mut self,
        card: Card,
        backend: &mut dyn InfoBackend,
        chat: PeerId,
        ask: impl FnOnce(&mut dyn InfoBackend) -> Result<String, String> + Send + 'static,
    ) {
        let work = self.work_mut();
        if work.busy.is_some() {
            return;
        }
        work.last_number += 1;
        let number = work.last_number;
        work.busy = Some((card, number));
        let later = Later::ask(backend, Some(chat), move |backend| -> End {
            let answer = ask(backend);
            Box::new(move |profile| profile.card_saved(card, number, answer))
        });
        self.start(later);
    }

    fn card_saved(
        &mut self,
        card: Card,
        number: u64,
        answer: Result<String, String>,
    ) -> Vec<InfoWrapEvent> {
        // Closed with Cancel, or another card is open: what was saved is told all the same.
        let is_open = self.work_mut().busy == Some((card, number));
        if is_open {
            self.work_mut().busy = None;
        }
        match answer {
            Err(raw) if is_open => {
                self.set_card_error(card, user_error::box_error("profile", &raw));
                Vec::new()
            }
            answer => {
                if card == Card::Stories {
                    self.stories_changed();
                    // Deleted ones are gone without a word.
                    if answer.as_ref().is_ok_and(String::is_empty) {
                        return Vec::new();
                    }
                }
                if is_open {
                    self.clear_inline_drafts();
                    if card == Card::AlbumStories
                        && matches!(self.current_section(), InfoSection::AlbumStories { .. })
                    {
                        self.go_back();
                    }
                }
                vec![toast("profile", answer)]
            }
        }
    }

    /// Blocks or unblocks `peer`. A second click before the answer is about the same, not about the
    /// opposite.
    pub(super) fn ask_block(
        &mut self,
        backend: &mut dyn InfoBackend,
        peer: PeerId,
        title: &str,
        block: bool,
    ) {
        let title = title.to_owned();
        self.ask(backend, peer, "contacts.block", move |backend| {
            let is_blocked = backend.peer_profile(peer).is_some_and(|p| p.is_blocked);
            if is_blocked != block {
                backend.toggle_block_user(peer)?;
            }
            Ok(if block {
                tg_lang::tr::lng_new_contact_block_done(&title)
            } else {
                format!("{} unblocked", tg_lang::bidi::isolate(&title))
            })
        });
    }

    /// Removes a member; they stay in the list until the answer, and a second click does nothing.
    pub(super) fn ask_remove_member(
        &mut self,
        backend: &mut dyn InfoBackend,
        group: PeerId,
        user: PeerId,
    ) {
        if self.work.removing.contains(&(group, user)) {
            return;
        }
        self.work_mut().removing.push((group, user));
        let later = Later::ask(backend, Some(group), move |backend| -> End {
            let answer = backend.remove_member(group, user);
            Box::new(move |profile| {
                profile
                    .work_mut()
                    .removing
                    .retain(|&who| who != (group, user));
                let done = || crate::info::strings::TOAST_MEMBER_REMOVED.to_owned();
                vec![toast("members", answer.map(|()| done()))]
            })
        });
        self.start(later);
    }

    /// Makes an album and shows it (`InnerWidget::albumAdded`).
    pub(super) fn ask_new_album(
        &mut self,
        backend: &mut dyn InfoBackend,
        peer: PeerId,
        name: String,
    ) {
        let work = self.work_mut();
        if work.busy.is_some() {
            return;
        }
        work.last_number += 1;
        let number = work.last_number;
        work.busy = Some((Card::AlbumName, number));
        let later = Later::ask(backend, Some(peer), move |backend| -> End {
            let answer = backend.create_story_album(peer, &name);
            Box::new(move |profile| {
                if let Ok(album) = answer {
                    profile.own.album = Some(album);
                    profile.own.new_album = Some(album);
                }
                let answer = answer.map(|_| format!("Album \"{name}\" created"));
                profile.card_saved(Card::AlbumName, number, answer)
            })
        });
        self.start(later);
    }

    /// Whether `card` is being saved.
    pub(super) fn is_card_busy(&self) -> bool {
        self.work.busy.is_some()
    }

    /// The page with the stories of an album was left while they are saved: the answer is told.
    pub(super) fn album_stories_closed(&mut self) {
        if matches!(self.work.busy, Some((Card::AlbumStories, _))) {
            self.card_closed();
        }
    }

    /// The card was closed.
    pub(super) fn card_closed(&mut self) {
        self.work_mut().busy = None;
    }

    /// Switches "Show as one chat" of a community.
    pub(super) fn ask_collapsed(
        &mut self,
        backend: &mut dyn InfoBackend,
        community: PeerId,
        collapsed: bool,
    ) {
        self.work_mut().collapsed = Some((community, collapsed));
        let later = Later::ask(backend, Some(community), move |backend| -> End {
            let answer = backend
                .toggle_community_collapsed_in_dialogs(community, collapsed)
                .map(|()| {
                    if collapsed {
                        "Community chats grouped into one row".to_owned()
                    } else {
                        "Community chats shown individually".to_owned()
                    }
                });
            Box::new(move |profile| {
                let work = profile.work_mut();
                if work.collapsed == Some((community, collapsed)) {
                    work.collapsed = None;
                }
                vec![toast("community", answer)]
            })
        });
        self.start(later);
    }

    /// Switches the notifications about new gifts of a channel.
    pub(super) fn ask_gift_notes(
        &mut self,
        backend: &mut dyn InfoBackend,
        channel: PeerId,
        enabled: bool,
    ) {
        self.work_mut().gift_notes = Some((channel, enabled));
        let later = Later::ask(backend, Some(channel), move |backend| -> End {
            let answer = backend.toggle_chat_star_gift_notifications(channel, enabled);
            let answer = answer.map(|enabled| {
                if enabled {
                    tg_lang::tr::lng_peer_gifts_notify_enabled()
                } else {
                    "Channel gift notifications disabled".to_owned()
                }
            });
            Box::new(move |profile| {
                let work = profile.work_mut();
                if work.gift_notes == Some((channel, enabled)) {
                    work.gift_notes = None;
                }
                vec![toast("gifts", answer)]
            })
        });
        self.start(later);
    }

    /// The notifications about gifts as they were clicked last.
    pub(super) fn clicked_gift_notes(&self, channel: PeerId) -> Option<bool> {
        let (id, enabled) = self.work.gift_notes?;
        (id == channel).then_some(enabled)
    }

    /// "Show as one chat" as it was clicked last.
    pub(super) fn clicked_collapsed(&self, community: PeerId) -> Option<bool> {
        let (id, collapsed) = self.work.collapsed?;
        (id == community).then_some(collapsed)
    }

    /// What the server answered since the last call. The window calls it in every frame, also while
    /// no profile is open.
    pub fn settle(&mut self, backend: &dyn InfoBackend) -> Vec<InfoWrapEvent> {
        let mut events = self.gifts.settle(backend);
        for later in std::mem::take(&mut self.work_mut().running) {
            match later.poll(backend) {
                Progress::Waiting => self.work_mut().running.push(later),
                Progress::Done(end) => events.extend(end(self)),
                Progress::Lost => {
                    self.card_closed();
                    events.push(InfoWrapEvent::Toast(user_error::no_answer_text()));
                }
            }
        }
        events
    }
}
