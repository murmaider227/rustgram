//! Boxes that ask the server do not hold up the window (`Ui::GenericBox` with a request in flight:
//! `GroupInfoBox::createGroup`, `EditPeerInfoBox::save`, `AddContactBox::save`).
//!
//! The button runs its action on a copy of the box, on another thread ([`Later`]). Meanwhile the
//! box stays open: the button turns, the fields keep what is being saved, nothing else can be
//! asked, and Cancel and Escape close it. The answer replaces the box with the copy: it closes, or
//! it stays with its contents and the error. When the box was closed before the answer, what was
//! saved counts, and a failure is told.

use std::fmt;

use egui::{Color32, Pos2, Rect, Ui, Vec2};
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::settings::backend::LANGUAGE_QUEUE;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_ui::effects::InfiniteRadialAnimation;
use tg_ui::layers::{BoxButton, BoxModal};
use tg_ui::stand_in::{Colors, InfiniteRadialAnimationStyle, RoundButtonStyle};
use tg_ui::widgets::buttons::RoundButton;

use crate::boxes::confirm::ConfirmTag;
use crate::boxes::peer_list::PeerListPurpose;
use crate::boxes::welcome_messages::WelcomeMessagesBoxState;
use crate::boxes::{BoxEvent, BoxHost, BoxKind, act_on_box};

/// What an action of a box leads to.
#[derive(Default)]
pub(super) struct Outcome {
    pub(super) events: Vec<BoxEvent>,
    /// The box closes.
    pub(super) pop: bool,
    /// The box shows another step.
    pub(super) refresh: bool,
    /// A box to open.
    pub(super) push: Option<BoxKind>,
    /// The photo the box under this one keeps.
    pub(super) parent_photo: Option<Option<Vec<u8>>>,
}

/// Work on a copy of a box: what it does to the box, and what to tell.
type AskFn<S> = Box<dyn FnOnce(&mut S, &mut dyn InfoBackend) -> Vec<BoxEvent> + Send>;

/// What was clicked inside a box and has to ask the server. The box is busy until the answer.
pub struct Asked<S>(Option<AskFn<S>>);

impl<S> Default for Asked<S> {
    fn default() -> Self {
        Self(None)
    }
}

/// A copy of a box has nothing to ask.
impl<S> Clone for Asked<S> {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl<S> fmt::Debug for Asked<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Asked").field(&self.0.is_some()).finish()
    }
}

impl<S> Asked<S> {
    /// Asks the server with `work`, which gets a copy of the box.
    pub fn ask(
        &mut self,
        work: impl FnOnce(&mut S, &mut dyn InfoBackend) -> Vec<BoxEvent> + Send + 'static,
    ) {
        self.0 = Some(Box::new(work));
    }

    /// Takes what was asked.
    pub fn take(&mut self) -> Option<AskFn<S>> {
        self.0.take()
    }
}

/// How a [`SwitchWork`] ends; `None` when its box is closed.
pub type SwitchEnd = Box<dyn FnOnce(Option<&mut BoxKind>) -> Vec<BoxEvent> + Send>;

/// A switch of a box: it shows its new state already, and the box goes on.
pub type SwitchWork = Box<dyn FnOnce(&mut dyn InfoBackend) -> SwitchEnd + Send>;

enum Work {
    /// The box is busy with it; the answer replaces the box.
    Box(Later<(BoxKind, Outcome)>),
    Switch(Later<SwitchEnd>),
}

/// Work the server was asked for.
pub(super) struct Running {
    box_id: String,
    work: Work,
}

/// Whether the action of a button waits for the server. Actions that are not here only change the
/// box, or are done by the window.
pub(super) fn asks_server(kind: &BoxKind, action: &str) -> bool {
    match kind {
        BoxKind::Confirm(s) => {
            action == "confirm"
                && matches!(
                    s.tag,
                    ConfirmTag::ConvertToGigagroup(_)
                        | ConfirmTag::DeactivateAllUsernames(_)
                        | ConfirmTag::AddBot { .. }
                        | ConfirmTag::DeleteContact(_)
                        | ConfirmTag::ResetContactPhoto(_)
                )
        }
        BoxKind::AddContact(_) | BoxKind::CreateGroup(_) | BoxKind::CreateCommunity(_) => {
            action == "create"
        }
        BoxKind::EditContact(s) => action == "save" && s.can_save(),
        BoxKind::CreateChannel(_)
        | BoxKind::EditPeerInfo(_)
        | BoxKind::EditPermissions(_)
        | BoxKind::EditPeerTag(_)
        | BoxKind::Username(_)
        | BoxKind::ManageCommunity(_)
        | BoxKind::EditHistoryVisibility(_) => action == "save",
        BoxKind::EditAdminRights(_) => matches!(action, "save" | "dismiss"),
        BoxKind::AutoDeleteTimer(_) => matches!(action, "save" | "disable"),
        BoxKind::EditGroupStickers(_) => matches!(action, "save" | "clear_stickers"),
        BoxKind::PeerList(s) => {
            action == "confirm"
                && matches!(
                    s.purpose,
                    PeerListPurpose::AddMembers { .. } | PeerListPurpose::LinkDiscussion { .. }
                )
        }
        BoxKind::Share(s) => action == "send" && s.media_item().is_none(),
        BoxKind::Report(_) => action == "report",
        BoxKind::DeleteMessages(s) => action == "delete" && s.deletes_group(),
        BoxKind::TermsOfService(_) => action == "accept",
        BoxKind::EditInviteLinks(_) => action == "save_link",
        BoxKind::JoinRequests(_) | BoxKind::CommunityPendingRequests(_) => {
            matches!(action, "approve_all" | "dismiss_all" | "reject_all")
        }
        BoxKind::EditPeerColor(_) => matches!(action, "reset_profile_color" | "apply_color"),
        BoxKind::OwnershipTransfer(_) => action == "transfer_submit",
        BoxKind::ChatImport(_) => action == "import_start",
        BoxKind::EmojiUserpic(_) => action == "save_emoji_userpic",
        BoxKind::EditPeerReactions(_) => action == "save_reactions",
        BoxKind::VerifyPeers(_) => action == "verify_submit",
        BoxKind::AddToCommunity(_) => action == "add",
        BoxKind::CreateManagedBot(_) => action == "create_bot",
        BoxKind::EditBotInfo(_) => action == "save_bot_info",
        BoxKind::TranslateBotInfo(_) => matches!(action, "translate_start" | "translate_save"),
        BoxKind::ModerateMessages(_) => action == "moderate_confirm",
        _ => false,
    }
}

/// What a box asks the server, and the box and the outcome that come back.
type BoxWork = Box<dyn FnOnce(&mut dyn InfoBackend) -> (BoxKind, Outcome) + Send>;

/// Runs `ask` on a copy of `state` and makes a box of it again.
fn on_copy<S: Clone + Send + 'static>(
    state: &S,
    ask: AskFn<S>,
    into_kind: fn(S) -> BoxKind,
) -> BoxWork {
    let mut copy = state.clone();
    Box::new(move |backend| {
        let events = ask(&mut copy, backend);
        let outcome = Outcome {
            events,
            refresh: true,
            ..Outcome::default()
        };
        (into_kind(copy), outcome)
    })
}

impl BoxKind {
    /// What was clicked inside the box and has to ask the server.
    fn take_asked(&mut self) -> Option<BoxWork> {
        macro_rules! asked {
            ($($kind:ident),* $(,)?) => {
                match self {
                    $(Self::$kind(s) => {
                        let ask = s.asked.take()?;
                        Some(on_copy(s, ask, Self::$kind))
                    })*
                    _ => None,
                }
            };
        }
        if let Self::WelcomeMessages(s) = self {
            let ask = s.section.asked.take()?;
            return Some(on_copy(&s.section, ask, |section| {
                Self::WelcomeMessages(WelcomeMessagesBoxState { section })
            }));
        }
        asked!(
            Username,
            EditInviteLinks,
            JoinRequests,
            Community,
            ManageCommunity,
            CommunityPendingRequests,
            EditBotInfo,
            PeerQr,
            ChatImport,
        )
    }

    /// The switches that were clicked.
    fn take_switches(&mut self) -> Vec<SwitchWork> {
        match self {
            Self::EditPeerInfo(s) => s.take_switches(),
            _ => Vec::new(),
        }
    }

    /// The chat whose requests go out one after another; `None` when it is about no chat.
    fn chat_in_question(&mut self) -> Option<PeerId> {
        match self {
            Self::EditPeerInfo(s) => Some(s.peer_id),
            Self::EditContact(s) => Some(s.peer_id),
            Self::Username(s) => Some(s.peer_id),
            Self::ModerateMessages(s) => Some(s.peer_id),
            Self::DeleteMessages(s) => Some(s.peer_id),
            Self::Community(s) => Some(s.community_id),
            Self::ManageCommunity(s) => Some(s.community_id),
            Self::CommunityPendingRequests(s) => Some(s.community_id),
            Self::AddToCommunity(s) => Some(s.community_id),
            Self::PeerList(s) => match s.purpose {
                PeerListPurpose::LinkDiscussion { channel_id } => Some(channel_id),
                _ => self.edited_peer_mut().copied(),
            },
            Self::Confirm(s) => match s.tag {
                ConfirmTag::AddBot { chat: peer, .. }
                | ConfirmTag::ConvertToGigagroup(peer)
                | ConfirmTag::DeactivateAllUsernames(peer)
                | ConfirmTag::DeleteContact(peer)
                | ConfirmTag::ResetContactPhoto(peer) => Some(peer),
                _ => None,
            },
            _ => self.edited_peer_mut().copied(),
        }
    }

    /// The error the box shows.
    pub(super) fn error_text(&self) -> Option<&str> {
        let error = match self {
            Self::AddContact(s) => &s.error,
            Self::EditContact(s) => &s.error,
            Self::CreateGroup(s) => &s.error,
            Self::CreateChannel(s) => &s.error,
            Self::EditPeerInfo(s) => &s.error,
            Self::EditAdminRights(s) => &s.error,
            Self::EditPeerTag(s) => &s.error,
            Self::Share(s) => &s.error,
            Self::Report(s) => &s.error,
            Self::Username(s) => &s.error,
            Self::TermsOfService(s) => &s.error,
            Self::EditInviteLinks(s) => &s.error,
            Self::JoinRequests(s) => &s.error,
            Self::EditPeerColor(s) => &s.error,
            Self::OwnershipTransfer(s) => &s.error,
            Self::ChatImport(s) => &s.error,
            Self::EmojiUserpic(s) => &s.error,
            Self::EditPeerReactions(s) => &s.error,
            Self::VerifyPeers(s) => &s.error,
            Self::Community(s) => &s.error,
            Self::CreateCommunity(s) => &s.error,
            Self::ManageCommunity(s) => &s.error,
            Self::CommunityPendingRequests(s) => &s.error,
            Self::AddToCommunity(s) => &s.error,
            Self::CreateManagedBot(s) => &s.error,
            Self::EditBotInfo(s) => &s.error,
            Self::TranslateBotInfo(s) => &s.error,
            Self::ModerateMessages(s) => &s.error,
            Self::EditHistoryVisibility(s) => &s.error,
            Self::EditGroupStickers(s) => &s.error,
            Self::WelcomeMessages(s) => &s.section.error,
            _ => return None,
        };
        error.as_deref()
    }
}

/// What a box that was closed meanwhile still has to tell: that something was saved, and every
/// failure. It does not move the person to another chat.
fn told_without_box(kind: &BoxKind, outcome: Outcome) -> Vec<BoxEvent> {
    let mut events = outcome.events;
    for event in &mut events {
        if let BoxEvent::PeerCreated(peer) = *event {
            *event = BoxEvent::PeerUpdated(peer);
        }
    }
    let told = events
        .iter()
        .any(|e| matches!(e, BoxEvent::Refused(_) | BoxEvent::Toast(_)));
    if !told && let Some(shown) = kind.error_text() {
        events.push(BoxEvent::Toast(shown.to_owned()));
    }
    events
}

impl BoxHost {
    /// Runs the action of a button of the topmost box in the background.
    pub(super) fn start_action(
        &mut self,
        ctx: &egui::Context,
        action: &str,
        backend: &mut dyn InfoBackend,
    ) {
        let Some(top) = self.stack.last_mut() else {
            return;
        };
        let mut copy = top.kind.clone();
        let chat = top.kind.chat_in_question();
        top.busy = Some(action.to_owned());
        let action = action.to_owned();
        let ctx = ctx.clone();
        let later = Later::ask(backend, chat, move |backend| {
            let outcome = act_on_box(&mut copy, &action, &ctx, backend);
            (copy, outcome)
        });
        self.running.push(Running {
            box_id: top.id.clone(),
            work: Work::Box(later),
        });
    }

    /// Asks the server for what was clicked inside the boxes in this frame. Without a server the
    /// answers are there at once.
    pub(super) fn start_body_work(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<BoxEvent>,
        push: &mut Option<BoxKind>,
    ) {
        for entry in &mut self.stack {
            for switch in entry.kind.take_switches() {
                let chat = entry.kind.chat_in_question();
                self.running.push(Running {
                    box_id: entry.id.clone(),
                    work: Work::Switch(Later::ask(backend, chat, switch)),
                });
            }
            if entry.busy.is_none()
                && let Some(ask) = entry.kind.take_asked()
            {
                let chat = entry.kind.chat_in_question();
                entry.busy = Some(String::new());
                self.running.push(Running {
                    box_id: entry.id.clone(),
                    work: Work::Box(Later::ask(backend, chat, ask)),
                });
            }
        }
        self.settle(ctx, backend, colors, events, push);
    }

    /// Switches to the language chosen in its box, which shows the old one again when the server
    /// did not agree.
    pub(super) fn switch_language(&mut self, backend: &mut dyn InfoBackend, code: String) {
        let Some(top) = self.stack.last() else {
            return;
        };
        let work = move |backend: &mut dyn InfoBackend| -> SwitchEnd {
            let answer = backend.set_language(&code);
            let active = backend.active_language();
            Box::new(move |open| {
                let Err(raw) = answer else {
                    return vec![BoxEvent::LanguageChanged(code)];
                };
                if let Some(BoxKind::Language(open)) = open
                    && open.selected_lang_id == code
                {
                    open.selected_lang_id = active;
                }
                let text = user_error::switch_language(&raw).into_text();
                let text = text.unwrap_or_else(|| user_error::toast_error("language", &raw));
                vec![BoxEvent::Toast(text)]
            })
        };
        self.running.push(Running {
            box_id: top.id.clone(),
            work: Work::Switch(Later::ask(backend, Some(LANGUAGE_QUEUE), work)),
        });
    }

    /// Takes the answers that came since the last frame.
    pub(super) fn settle_running(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<BoxEvent>,
    ) {
        let mut push = None;
        self.settle(ctx, backend, colors, events, &mut push);
        if let Some(next) = push {
            self.push(ctx, next, colors);
        }
    }

    /// The answers that are there, each given to its box.
    pub(super) fn settle(
        &mut self,
        ctx: &egui::Context,
        backend: &dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<BoxEvent>,
        push: &mut Option<BoxKind>,
    ) {
        let lost = || BoxEvent::Toast(user_error::no_answer_text());
        for running in std::mem::take(&mut self.running) {
            let entry = self.stack.iter_mut().find(|e| e.id == running.box_id);
            match &running.work {
                Work::Switch(later) => match later.poll(backend) {
                    Progress::Waiting => self.running.push(running),
                    Progress::Done(end) => events.extend(end(entry.map(|e| &mut e.kind))),
                    Progress::Lost => events.push(lost()),
                },
                Work::Box(later) => match (later.poll(backend), entry) {
                    (Progress::Waiting, _) => self.running.push(running),
                    (Progress::Done((kind, outcome)), Some(entry)) => {
                        let shown = std::mem::replace(&mut entry.kind, kind);
                        if let (BoxKind::EditPeerInfo(saved), BoxKind::EditPeerInfo(shown)) =
                            (&mut entry.kind, shown)
                        {
                            saved.keep_switches_of(shown);
                        }
                        entry.busy = None;
                        self.apply_outcome(ctx, &running.box_id, outcome, colors, events, push);
                    }
                    (Progress::Done((kind, outcome)), None) => {
                        events.extend(told_without_box(&kind, outcome));
                    }
                    (Progress::Lost, entry) => {
                        if let Some(entry) = entry {
                            entry.busy = None;
                        }
                        events.push(lost());
                    }
                },
            }
        }
    }

    /// Does to the boxes what an action led to.
    pub(super) fn apply_outcome(
        &mut self,
        ctx: &egui::Context,
        box_id: &str,
        outcome: Outcome,
        colors: &dyn Colors,
        events: &mut Vec<BoxEvent>,
        push: &mut Option<BoxKind>,
    ) {
        events.extend(outcome.events);
        if outcome.push.is_some() {
            *push = outcome.push;
        }
        let Some(at) = self.stack.iter().position(|e| e.id == box_id) else {
            return;
        };
        if outcome.pop {
            if let Some(photo) = outcome.parent_photo
                && let Some(parent) = at.checked_sub(1).and_then(|at| self.stack.get_mut(at))
            {
                match &mut parent.kind {
                    BoxKind::CreateGroup(g) => {
                        g.has_custom_photo = true;
                        g.photo = photo;
                    }
                    BoxKind::CreateChannel(c) => {
                        c.has_custom_photo = true;
                        c.photo = photo;
                    }
                    BoxKind::EditPeerInfo(e) => e.has_custom_photo = true,
                    _ => {}
                }
            }
            if at + 1 == self.stack.len() {
                self.pop(ctx, colors);
            } else {
                // Another box was opened over it meanwhile.
                self.stack.remove(at);
            }
        } else if outcome.refresh && at + 1 == self.stack.len() {
            self.refresh_top_modal(ctx, colors);
        }
    }

    /// Whether a box, open or closed, waits for the server.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.running.is_empty()
    }
}

/// Whether the box works on something none of its buttons stands for.
pub(super) fn turns_in_title(modal: &BoxModal, busy: Option<&str>) -> bool {
    let is_busy = |b: &BoxButton| Some(b.id.as_str()) == busy;
    busy.is_some()
        && !modal.buttons.iter().any(is_busy)
        && !modal.left_button.as_ref().is_some_and(is_busy)
}

/// Paints the turning circle around `center`.
pub(crate) fn paint_waiting(ui: &Ui, center: Pos2, colors: &dyn Colors) {
    let style = InfiniteRadialAnimationStyle::box_loading(colors);
    let rect = Rect::from_center_size(center, Vec2::new(style.size.width, style.size.height));
    InfiniteRadialAnimation::new(style).paint(ui.ctx(), ui.painter(), rect);
}

/// A turning circle in the place of a list that is still loading.
pub fn show_loading(ui: &mut Ui, colors: &dyn Colors) {
    let size = Vec2::new(ui.available_width(), 60.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_waiting(ui, rect.center(), colors);
}

/// A turning circle in the place of a small button.
pub fn show_waiting_button(ui: &mut Ui, colors: &dyn Colors) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::hover());
    paint_waiting(ui, rect.center(), colors);
}

/// A button in the footer of a box; `true` when it was clicked. While the box is `busy` the button
/// it is busy with turns, and only the ones that close the box work.
pub(crate) fn box_button(
    ui: &mut Ui,
    button: &BoxButton,
    style: RoundButtonStyle,
    busy: Option<&str>,
    colors: &dyn Colors,
) -> bool {
    let turns = busy == Some(button.id.as_str());
    let closes = matches!(button.id.as_str(), "cancel" | "close");
    if !turns {
        let enabled = busy.is_none() || closes;
        let response = RoundButton::new(&button.label, style)
            .enabled(enabled)
            .show(ui);
        return enabled && response.clicked();
    }
    // `AddRoundButtonLoading`: the text gives way to the circle, the size stays.
    let mut hidden = style;
    hidden.text_fg = Color32::TRANSPARENT;
    hidden.text_fg_over = Color32::TRANSPARENT;
    let response = RoundButton::new(&button.label, hidden)
        .enabled(false)
        .show(ui);
    paint_waiting(ui, response.rect.center(), colors);
    false
}
