//! Boxes and a slow server: the window goes on, the box shows that it works, and nobody misses the
//! answer.

use tg_data::rights::ChatBannedRights;

use crate::boxes::add_contact::AddContactBoxState;
use crate::boxes::confirm::{ConfirmBoxState, ConfirmTag};
use crate::boxes::create_peer::{
    ChannelVisibility, CreateChannelBoxState, CreateChannelStep, CreateGroupBoxState,
    CreateGroupStep,
};
use crate::boxes::edit_peer::{
    AutoDeleteTimerBoxState, EditAdminRightsBoxState, EditPeerInfoBoxState, EditPermissionsBoxState,
};
use crate::boxes::edit_peer_extras::EditHistoryVisibilityBoxState;
use crate::boxes::edit_peer_switches::Switch;
use crate::boxes::invite_links::{EditInviteLinksBoxState, InviteLinksView};
use crate::boxes::join_requests::JoinRequestsBoxState;
use crate::boxes::language::LanguageBoxState;
use crate::boxes::peer_list::{PeerListBoxState, PeerListPurpose, PeerSelectionMode};
use crate::boxes::peer_tags::EditPeerTagBoxState;
use crate::boxes::username::UsernameBoxState;
use crate::boxes::{BoxEvent, BoxHost, BoxKind};
use crate::info::backend::InfoBackend;
use crate::info::colors::InfoColors;
use crate::info::mock::{MockBackend, mock_peers};
use tg_app_core::user_error;

const NO_ANSWER: &str = "request timed out";
const REFUSAL: &str = "RPC error 400: CHAT_ADMIN_REQUIRED";

/// A window with one box over it.
struct Window {
    ctx: egui::Context,
    host: BoxHost,
    backend: MockBackend,
    events: Vec<BoxEvent>,
}

impl Window {
    fn open(kind: BoxKind) -> Self {
        let mut window = Self {
            ctx: egui::Context::default(),
            host: BoxHost::new(),
            backend: MockBackend::new(),
            events: Vec::new(),
        };
        window.host.push_immediate(kind, &InfoColors::day());
        window.frame();
        window.backend.server.hold();
        window
    }

    fn frame(&mut self) {
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
        let input = egui::RawInput {
            screen_rect: Some(area),
            ..egui::RawInput::default()
        };
        let (host, backend, events) = (&mut self.host, &mut self.backend, &mut self.events);
        let mut output = self.ctx.run_ui(input, |ui| {
            events.extend(host.show(&ui.ctx().clone(), area, backend, &InfoColors::day()));
        });
        output.textures_delta.clear();
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        for pressed in [true, false] {
            let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
            let button = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let input = egui::RawInput {
                screen_rect: Some(area),
                events: vec![egui::Event::PointerMoved(pos), button],
                ..egui::RawInput::default()
            };
            let (host, backend, events) = (&mut self.host, &mut self.backend, &mut self.events);
            let mut output = self.ctx.run_ui(input, |ui| {
                events.extend(host.show(&ui.ctx().clone(), area, backend, &InfoColors::day()));
            });
            output.textures_delta.clear();
        }
        self.frame();
    }

    fn press(&mut self, action: &str) {
        let Some(id) = self.host.stack.last().map(|b| b.id.clone()) else {
            panic!("no box to press {action} in");
        };
        let mut push = None;
        self.host.handle_layer_event(
            &self.ctx,
            &id,
            action,
            &mut self.backend,
            &InfoColors::day(),
            &mut self.events,
            &mut push,
        );
        self.frame();
    }

    fn answer(&mut self) {
        assert!(self.backend.answer_next(), "nothing was asked");
        self.frame();
    }

    fn busy(&self) -> Option<&str> {
        self.host.stack.last().and_then(|b| b.busy.as_deref())
    }

    fn kind(&self) -> &BoxKind {
        self.host.top_kind().expect("the box is open")
    }

    fn editor(&mut self) -> &mut EditPeerInfoBoxState {
        match self.host.top_kind_mut() {
            Some(BoxKind::EditPeerInfo(state)) => state,
            other => panic!("not the editor: {other:?}"),
        }
    }

    fn click(&mut self, switch: Switch) {
        self.editor().click_switch(switch);
        self.frame();
    }

    /// Everything the person was told, and what the box says.
    fn told(&self) -> Vec<String> {
        let told = self.events.iter().filter_map(|e| match e {
            BoxEvent::Toast(text) => Some(text.clone()),
            BoxEvent::Refused(error) => error.clone().into_text(),
            _ => None,
        });
        let shown = self.host.top_kind().and_then(BoxKind::error_text);
        told.chain(shown.map(str::to_owned)).collect()
    }
}

fn group() -> crate::info::backend::PeerProfile {
    MockBackend::new()
        .peer_profile(mock_peers::GROUP_CORE)
        .expect("the group")
}

fn channel_box() -> CreateChannelBoxState {
    let mut state = CreateChannelBoxState::new();
    state.name = "News".to_owned();
    state.visibility = ChannelVisibility::Private;
    state.step = CreateChannelStep::ChannelType;
    state
}

/// A box for each way to save, with the button that saves.
fn boxes() -> Vec<(&'static str, BoxKind, &'static str)> {
    let group = group();
    let backend = MockBackend::new();
    let member = backend
        .peer_members(group.id, "")
        .into_iter()
        .find(|m| m.peer_id == mock_peers::USER_KAELEN)
        .expect("a member");
    let mut new_group = CreateGroupBoxState::new();
    new_group.name = "Cats".to_owned();
    new_group.step = CreateGroupStep::AddMembers;
    let mut links = EditInviteLinksBoxState::new(group.id, "Core");
    links.loaded = true;
    links.open_create_form();
    let mut permissions = EditPermissionsBoxState::from_profile(&group);
    permissions.banned_rights = ChatBannedRights::SEND_POLLS;
    let list = |purpose, selected| {
        let mode = PeerSelectionMode::Multi;
        let list = PeerListBoxState::new("People", "Add", mode, purpose);
        BoxKind::PeerList(list.with_selected(vec![selected]))
    };
    let (group_id, channel_id) = (group.id, mock_peers::CHANNEL_RELEASES);
    vec![
        ("group", BoxKind::CreateGroup(new_group), "create"),
        ("channel", BoxKind::CreateChannel(channel_box()), "save"),
        (
            "contact",
            BoxKind::AddContact(AddContactBoxState::with_prefill(
                "Ann",
                "Lee",
                "+15550100123",
            )),
            "create",
        ),
        (
            "edit group",
            BoxKind::EditPeerInfo(EditPeerInfoBoxState::from_profile(&group)),
            "save",
        ),
        ("permissions", BoxKind::EditPermissions(permissions), "save"),
        (
            "admin",
            BoxKind::EditAdminRights(EditAdminRightsBoxState::from_member(&group, &member)),
            "save",
        ),
        (
            "member tag",
            BoxKind::EditPeerTag(EditPeerTagBoxState::from_member(
                &group, &member, None, false,
            )),
            "save",
        ),
        (
            "timer",
            BoxKind::AutoDeleteTimer(AutoDeleteTimerBoxState::new(group_id, 86_400)),
            "save",
        ),
        (
            "members",
            list(
                PeerListPurpose::AddMembers { group_id },
                mock_peers::USER_PRIYA,
            ),
            "confirm",
        ),
        (
            "discussion",
            list(PeerListPurpose::LinkDiscussion { channel_id }, group_id),
            "confirm",
        ),
        ("invite link", BoxKind::EditInviteLinks(links), "save_link"),
        (
            "history",
            BoxKind::EditHistoryVisibility(EditHistoryVisibilityBoxState::new(
                group_id, false, false,
            )),
            "save",
        ),
        (
            "gigagroup",
            BoxKind::Confirm(ConfirmBoxState::new(
                "Sure?",
                "",
                "Convert",
                ConfirmTag::ConvertToGigagroup(group_id),
            )),
            "confirm",
        ),
    ]
}

/// Boxes that show another view instead of closing.
fn stays_open(name: &str) -> bool {
    name == "invite link"
}

fn assert_plain(texts: &[String]) {
    for text in texts {
        for technical in ["RPC", "timed out", "request", "dropped", "error 4"] {
            assert!(!text.contains(technical), "{technical:?} in {text:?}");
        }
    }
}

#[test]
fn a_box_stays_open_and_busy_until_the_server_agreed() {
    for (name, kind, save) in boxes() {
        let mut window = Window::open(kind);
        window.press(save);
        assert_eq!(window.busy(), Some(save), "{name}");
        assert_eq!(window.told(), Vec::<String>::new(), "{name}");
        window.answer();
        assert_eq!(window.busy(), None, "{name}");
        assert_eq!(window.host.is_empty(), !stays_open(name), "{name}");
        assert!(!window.told().is_empty(), "{name} says that it is done");
        assert!(!window.host.is_waiting(), "{name}");
    }
}

#[test]
fn a_second_click_asks_nothing() {
    for (name, kind, save) in boxes() {
        let mut window = Window::open(kind);
        window.press(save);
        window.press(save);
        assert_eq!(window.backend.server.waiting(), 1, "{name}");
        window.answer();
        let done = window.told();
        assert_eq!(done.len(), 1, "{name}: {done:?}");
    }
}

#[test]
fn a_refused_box_stays_with_its_contents_and_says_why() {
    for (name, kind, save) in boxes() {
        for refusal in [REFUSAL, NO_ANSWER] {
            let mut window = Window::open(kind.clone());
            window.press(save);
            window.backend.server.refusal = Some(refusal.to_owned());
            window.answer();
            assert_eq!(window.host.len(), 1, "{name} is open");
            assert_eq!(window.busy(), None, "{name}");
            let told = window.told();
            assert!(!told.is_empty(), "{name} says why");
            assert_plain(&told);
            // It can be saved again.
            window.backend.server.refusal = None;
            window.events.clear();
            window.press(save);
            window.answer();
            assert_eq!(window.host.is_empty(), !stays_open(name), "{name}");
        }
    }
}

#[test]
fn the_contents_are_there_after_a_refusal() {
    let mut window = Window::open(BoxKind::CreateChannel(channel_box()));
    window.press("save");
    window.backend.server.refusal = Some(NO_ANSWER.to_owned());
    window.answer();
    let BoxKind::CreateChannel(state) = window.kind() else {
        panic!("another box");
    };
    assert_eq!(state.name, "News");
    assert_eq!(state.error, Some(user_error::no_answer_text()));
}

#[test]
fn a_box_closed_too_early_still_counts_and_tells() {
    for (name, kind, save) in boxes() {
        let mut window = Window::open(kind.clone());
        window.press(save);
        window.press("cancel");
        assert!(window.host.is_empty(), "{name}: Cancel works");
        window.answer();
        assert!(window.host.is_empty(), "{name}");
        assert!(!window.told().is_empty(), "{name} tells that it is done");
        let moved = |e: &BoxEvent| matches!(e, BoxEvent::PeerCreated(_));
        assert!(!window.events.iter().any(moved), "{name} opens no chat");

        let mut window = Window::open(kind);
        window.press(save);
        window.press("__close__");
        window.backend.server.refusal = Some(NO_ANSWER.to_owned());
        window.answer();
        let told = window.told();
        assert_eq!(told.len(), 1, "{name}: {told:?}");
        assert_plain(&told);
    }
}

#[test]
fn another_account_gets_nothing_of_it() {
    for (name, kind, save) in boxes() {
        let mut window = Window::open(kind);
        window.press(save);
        window.press("cancel");
        assert!(window.backend.answer_next());
        window.backend.server.account = 7;
        window.frame();
        assert_eq!(window.events, [], "{name}");
        window.backend.server.account = 0;
        window.frame();
        assert!(!window.told().is_empty(), "{name} is told at home");
    }
}

#[test]
fn a_channel_whose_link_was_refused_is_not_created_twice() {
    let mut window = Window::open(BoxKind::CreateChannel(channel_box()));
    let news = |window: &Window| {
        let peers = window.backend.all_peers();
        peers.iter().filter(|p| p.title == "News").count()
    };
    window.backend.server.refuse_channel_settings = true;
    window.press("save");
    window.answer();
    assert_eq!(news(&window), 1, "it is there");
    assert_eq!(window.host.len(), 1, "but the box says what is missing");
    assert!(!window.told().is_empty());
    window.backend.server.refuse_channel_settings = false;
    window.press("save");
    window.answer();
    assert_eq!(news(&window), 1);
    assert!(window.host.is_empty());
}

fn topics(on: bool) -> Switch {
    Switch::Forum {
        on,
        tabs: false,
        linked: false,
    }
}

fn editor() -> Window {
    Window::open(BoxKind::EditPeerInfo(EditPeerInfoBoxState::from_profile(
        &group(),
    )))
}

#[test]
fn a_switch_shows_its_new_state_at_once() {
    let mut window = editor();
    window.click(topics(true));
    assert!(window.editor().mgmt.is_forum);
    assert_eq!(window.busy(), None, "the box goes on");
    window.answer();
    assert!(window.editor().mgmt.is_forum);
    assert_eq!(window.told(), Vec::<String>::new());
}

#[test]
fn a_refused_switch_goes_back_and_says_so() {
    for refusal in [REFUSAL, NO_ANSWER] {
        let mut window = editor();
        window.click(topics(true));
        window.backend.server.refusal = Some(refusal.to_owned());
        window.answer();
        assert!(!window.editor().mgmt.is_forum);
        let told = window.told();
        assert_eq!(told.len(), 1, "{told:?}");
        assert_plain(&told);
    }
}

#[test]
fn quick_clicks_on_a_switch_end_in_the_last_state() {
    let mut window = editor();
    let clicks = [
        Switch::ViewAsMessages(true),
        Switch::ViewAsMessages(false),
        Switch::ViewAsMessages(true),
    ];
    for click in clicks {
        window.click(click);
    }
    for _ in clicks {
        window.answer();
    }
    assert!(window.editor().mgmt.view_forum_as_messages);
    // None of them was sent when the next one came.
    let sent = window
        .backend
        .channel_management_state(mock_peers::GROUP_CORE)
        .expect("state");
    assert!(sent.view_forum_as_messages);
}

#[test]
fn a_switch_refused_after_another_click_leaves_the_later_one_alone() {
    let mut window = editor();
    window.click(Switch::MembersHidden(true));
    window.backend.server.refusal = Some(REFUSAL.to_owned());
    // On its way already: the next click cannot take its place.
    assert!(window.backend.answer_next());
    window.backend.server.refusal = None;
    window.editor().click_switch(Switch::MembersHidden(true));
    window.frame();
    assert_eq!(window.told(), Vec::<String>::new());
    assert!(window.editor().mgmt.participants_hidden);
    window.answer();
    assert!(window.editor().mgmt.participants_hidden);
}

#[test]
fn a_switch_of_a_closed_box_is_told_when_it_was_refused() {
    let mut window = editor();
    window.click(topics(true));
    window.press("cancel");
    window.backend.server.refusal = Some(NO_ANSWER.to_owned());
    window.answer();
    assert_eq!(window.told(), [user_error::no_answer_text()]);
}

#[test]
fn what_is_typed_survives_a_switch() {
    let mut window = editor();
    window.click(topics(true));
    window.editor().title = "Typed meanwhile".to_owned();
    window.answer();
    assert_eq!(window.editor().title, "Typed meanwhile");
}

#[test]
fn lists_load_while_the_box_is_open() {
    let links = EditInviteLinksBoxState::new(mock_peers::GROUP_CORE, "Core");
    let mut window = Window::open(BoxKind::EditInviteLinks(links.clone()));
    assert!(matches!(window.kind(), BoxKind::EditInviteLinks(s) if s.loaded));

    let mut slow = Window::open(BoxKind::About(crate::boxes::about::AboutBoxState::new()));
    slow.host
        .push_immediate(BoxKind::EditInviteLinks(links), &InfoColors::day());
    slow.frame();
    slow.frame();
    assert_eq!(slow.backend.server.waiting(), 1, "asked once");
    assert!(matches!(slow.kind(), BoxKind::EditInviteLinks(s) if !s.loaded));
    slow.answer();
    let BoxKind::EditInviteLinks(state) = slow.kind() else {
        panic!("another box");
    };
    assert!(state.loaded && !state.active_links.is_empty());
    assert!(matches!(state.view, InviteLinksView::List));
    window.press("close");
}

#[test]
fn a_list_that_does_not_load_says_so_and_is_not_asked_for_in_every_frame() {
    let mut window = Window::open(BoxKind::About(crate::boxes::about::AboutBoxState::new()));
    let requests = JoinRequestsBoxState::new(mock_peers::GROUP_CORE, true);
    window
        .host
        .push_immediate(BoxKind::JoinRequests(requests), &InfoColors::day());
    window.frame();
    window.backend.server.refusal = Some(NO_ANSWER.to_owned());
    window.answer();
    window.frame();
    assert_eq!(window.told(), [user_error::no_answer_text()]);
    assert_eq!(window.backend.server.waiting(), 0);
}

#[test]
fn only_the_last_name_someone_types_is_asked_for() {
    use crate::boxes::username_check::UsernameCheck;
    use crate::info::values::UsernameAvailability as Known;
    let mut backend = MockBackend::new();
    backend.server.hold();
    let mut check = UsernameCheck::default();
    for name in ["catsa", "catsab", "admin"] {
        assert_eq!(check.ask(name, None, &backend), Known::Empty, "{name}");
    }
    assert_eq!(backend.server.waiting(), 1);
    assert!(backend.answer_next());
    // The answer about the first name is not shown for the last one.
    assert_eq!(check.answer("admin", None, &backend), None);
    assert!(backend.answer_next());
    assert_eq!(check.answer("admin", None, &backend), Some(Known::Occupied));
    assert_eq!(check.answer("admin", None, &backend), None);
    assert_eq!(backend.server.waiting(), 0, "asked twice in all");
    assert_eq!(check.ask("a", None, &backend), Known::TooShort);
}

#[test]
fn a_name_is_saved_in_the_background_too() {
    let me = MockBackend::new()
        .peer_profile(mock_peers::SAVED_MESSAGES)
        .expect("own profile");
    let mut state = UsernameBoxState::from_profile(&me);
    state.draft = "a_new_name".to_owned();
    let mut window = Window::open(BoxKind::Username(state));
    window.press("save");
    assert_eq!(window.busy(), Some("save"));
    window.backend.server.refusal = Some(REFUSAL.to_owned());
    window.answer();
    assert!(matches!(window.kind(), BoxKind::Username(s) if s.draft == "a_new_name"));
    assert_plain(&window.told());
}

#[test]
fn the_button_that_works_turns_and_cancel_is_there() {
    let mut window = Window::open(BoxKind::CreateChannel(channel_box()));
    window.press("save");
    let modal = window.kind().to_modal("box");
    assert!(!super::waits::turns_in_title(&modal, window.busy()));
    // A click on a row of a list has no button: the circle turns in the title.
    assert!(super::waits::turns_in_title(&modal, Some("")));
}

#[test]
fn a_refused_removal_keeps_what_the_box_shows() {
    let admin = boxes().into_iter().find(|b| b.0 == "admin").expect("admin");
    let mut window = Window::open(admin.1);
    let shown = |window: &Window| match window.kind() {
        BoxKind::EditAdminRights(s) => (s.rights, s.custom_title.clone()),
        other => panic!("another box: {other:?}"),
    };
    let before = shown(&window);
    assert!(!before.0.is_empty());
    window.press("dismiss");
    window.backend.server.refusal = Some(REFUSAL.to_owned());
    window.answer();
    // "Save" would remove the administrator with empty rights.
    assert_eq!(shown(&window), before);

    let timer = AutoDeleteTimerBoxState::new(group().id, 86_400);
    let mut window = Window::open(BoxKind::AutoDeleteTimer(timer));
    window.press("disable");
    window.backend.server.refusal = Some(NO_ANSWER.to_owned());
    window.answer();
    assert!(matches!(window.kind(), BoxKind::AutoDeleteTimer(s) if s.selected_ttl == 86_400));
}

#[test]
fn rights_are_not_edited_from_an_old_list() {
    use crate::boxes::edit_peer::AdminsListBoxState;
    let group = mock_peers::GROUP_CORE;
    let mut window = Window::open(BoxKind::PeerList(
        PeerListBoxState::new(
            "Add",
            "Continue",
            PeerSelectionMode::Single,
            PeerListPurpose::PickAdmin { peer_id: group },
        )
        .with_selected(vec![mock_peers::USER_KAELEN]),
    ));
    window.backend.server.members_are_old = true;
    window.press("confirm");
    assert!(matches!(window.kind(), BoxKind::PeerList(_)), "not yet");
    window.backend.server.members_are_old = false;
    window.press("confirm");
    assert!(window.host.is_empty(), "the rights are next");

    // A click on each height of the box, some of them on a row.
    let opens_rights = |members_are_old: bool| {
        (60..640).step_by(20).any(|y| {
            let list = BoxKind::AdminsList(AdminsListBoxState::new(group));
            let mut window = Window::open(list);
            window.backend.server.members_are_old = members_are_old;
            window.frame();
            window.click_at(egui::pos2(450.0, y as f32));
            matches!(window.host.top_kind(), Some(BoxKind::EditAdminRights(_)))
        })
    };
    assert!(opens_rights(false));
    assert!(!opens_rights(true), "a row of the old list was clicked");
}

#[test]
fn a_switch_refused_while_the_box_was_saved_goes_back() {
    let mut window = editor();
    let before = window.editor().mgmt.participants_hidden;
    window.click(Switch::MembersHidden(!before));
    window.press("save");
    window.backend.server.refusal = Some(REFUSAL.to_owned());
    window.answer();
    window.answer();
    assert_eq!(window.busy(), None);
    assert_eq!(window.editor().mgmt.participants_hidden, before);
    // The next click is about what the server has.
    window.backend.server.refusal = None;
    window.click(Switch::MembersHidden(!before));
    window.answer();
    assert_eq!(window.editor().mgmt.participants_hidden, !before);
}

/// The full info of a chat comes after its editor was opened.
#[test]
fn what_the_server_tells_later_is_not_overwritten_with_nothing() {
    let known = group();
    assert!(!known.bio.is_empty());
    let mut early = known.clone();
    early.bio.clear();
    early.no_forwards = !known.no_forwards;
    let mut window = Window::open(BoxKind::EditPeerInfo(EditPeerInfoBoxState::from_profile(
        &early,
    )));
    window.editor().title = "Typed".to_owned();
    window.frame();
    window.press("save");
    window.answer();
    let saved = window.backend.peer_profile(known.id).expect("the group");
    assert_eq!(saved.title, "Typed");
    assert_eq!(saved.bio, known.bio, "the description is still there");
    assert_eq!(saved.no_forwards, known.no_forwards);
}

#[test]
fn the_switches_follow_what_the_server_tells_later() {
    let mut window = editor();
    let before = window.editor().mgmt.participants_hidden;
    let id = window.editor().peer_id;
    window
        .backend
        .toggle_participants_hidden(id, !before)
        .expect("another administrator");
    window
        .backend
        .toggle_channel_anti_spam(id, true)
        .expect("another administrator");
    window.frame();
    assert_eq!(window.editor().mgmt.participants_hidden, !before);
    assert!(window.editor().anti_spam_enabled);
}

#[test]
fn permissions_another_administrator_changed_meanwhile_stay() {
    let known = group();
    let mut early = known.clone();
    early.default_banned_rights = ChatBannedRights::empty();
    early.slowmode_seconds = 0;
    assert_ne!(known.slowmode_seconds, 0);
    let mut window = Window::open(BoxKind::EditPermissions(
        EditPermissionsBoxState::from_profile(&early),
    ));
    let Some(BoxKind::EditPermissions(state)) = window.host.top_kind_mut() else {
        panic!("another box");
    };
    state.banned_rights.insert(ChatBannedRights::SEND_POLLS);
    window.frame();
    window.press("save");
    window.answer();
    let saved = window.backend.peer_profile(known.id).expect("the group");
    let wanted = known.default_banned_rights | ChatBannedRights::SEND_POLLS;
    assert_eq!(saved.default_banned_rights, wanted);
    assert_eq!(saved.slowmode_seconds, known.slowmode_seconds);
}

fn links() -> Window {
    let mut links = EditInviteLinksBoxState::new(mock_peers::GROUP_CORE, "Core");
    links.reload(&MockBackend::new());
    Window::open(BoxKind::EditInviteLinks(links))
}

/// The links of the box: active, revoked.
fn shown_links(window: &Window) -> (Vec<String>, Vec<String>) {
    let BoxKind::EditInviteLinks(state) = window.kind() else {
        panic!("another box");
    };
    let urls = |links: &[crate::info::backend::InviteLinkInfo]| {
        links.iter().map(|l| l.link.clone()).collect()
    };
    (urls(&state.active_links), urls(&state.revoked_links))
}

/// The server does what was asked, and does not answer the question for the new list.
#[test]
fn a_changed_link_is_shown_as_it_is_when_the_list_does_not_load() {
    let mut window = links();
    let (active, _) = shown_links(&window);
    let url = active[0].clone();
    window.backend.server.refuse_lists = true;
    let Some(BoxKind::EditInviteLinks(state)) = window.host.top_kind_mut() else {
        panic!("another box");
    };
    let revoked = url.clone();
    state.asked.ask(move |state, backend| {
        state.revoke_link(&revoked, backend).expect("revoked");
        Vec::new()
    });
    window.frame();
    window.answer();
    let (active, revoked) = shown_links(&window);
    assert!(!active.contains(&url), "a revoked link is not given away");
    assert!(revoked.contains(&url));
    assert_eq!(window.told(), Vec::<String>::new(), "it was done");

    let Some(BoxKind::EditInviteLinks(state)) = window.host.top_kind_mut() else {
        panic!("another box");
    };
    state.open_create_form();
    window.press("save_link");
    window.answer();
    let (now, _) = shown_links(&window);
    assert_eq!(now.len(), active.len() + 1, "nobody creates it again");
}

#[test]
fn a_channel_whose_link_was_refused_has_its_photo() {
    let mut state = channel_box();
    state.has_custom_photo = true;
    state.photo = Some(vec![1, 2, 3]);
    let mut window = Window::open(BoxKind::CreateChannel(state));
    window.backend.server.refuse_channel_settings = true;
    window.press("save");
    window.answer();
    // Whoever closes the box now has a channel all the same.
    window.press("cancel");
    assert_eq!(window.backend.set_photos.len(), 1);
}

fn leave_box() -> Window {
    let mut own = group();
    own.can_manage_admins = true;
    let state = crate::boxes::delete_chat::DeleteChatBoxState::new(&own, false, None, false);
    let mut window = Window::open(BoxKind::DeleteChat(state));
    window.backend.server.next_owner = crate::info::mock::NextOwner::Loading;
    window.frame();
    window
}

fn leaves(window: &Window) -> bool {
    let left = |e: &BoxEvent| matches!(e, BoxEvent::ConversationDeleteConfirmed { .. });
    window.events.iter().any(left)
}

#[test]
fn an_owner_who_leaves_at_once_still_sees_who_gets_the_group() {
    use crate::info::mock::NextOwner;
    let mut window = leave_box();
    window.press("delete");
    window.frame();
    assert!(!leaves(&window), "nobody knows yet who gets the group");
    let next = tg_app_core::history::backend::FutureChatCreatorInfo {
        user_id: mock_peers::USER_MIRA,
        name: "Mira".to_owned(),
        username: None,
    };
    window.backend.server.next_owner = NextOwner::Known(next);
    window.frame();
    assert!(!leaves(&window));
    assert!(matches!(window.kind(), BoxKind::DeleteMessages(s) if s.future_creator.is_some()));

    // Nobody gets it: the click counts when that is known.
    let mut window = leave_box();
    window.press("delete");
    window.backend.server.next_owner = NextOwner::Nobody;
    window.frame();
    assert!(leaves(&window) && window.host.is_empty());

    // Cancel is Cancel.
    let mut window = leave_box();
    window.press("delete");
    window.press("cancel");
    window.backend.server.next_owner = NextOwner::Nobody;
    window.frame();
    assert!(!leaves(&window));
}

/// The box said nothing about a refusal and went on showing the language that was not taken.
#[test]
fn a_language_is_switched_later_and_a_refusal_is_told() {
    let mut window = Window::open(BoxKind::Language(LanguageBoxState::new("en")));
    let choose = |window: &mut Window| {
        if let Some(BoxKind::Language(open)) = window.host.top_kind_mut() {
            open.selected_lang_id = "de".to_owned();
        }
        let backend = &mut window.backend;
        window.host.switch_language(backend, "de".to_owned());
        window.frame();
        assert_eq!(window.backend.active_language(), "en", "nobody waits");
    };
    window.backend.server.refusal = Some(NO_ANSWER.to_owned());
    choose(&mut window);
    window.answer();
    assert_eq!(window.told().len(), 1);
    let BoxKind::Language(open) = window.kind() else {
        panic!("{:?}", window.kind());
    };
    assert_eq!(open.selected_lang_id, "en");

    window.backend.server.refusal = None;
    choose(&mut window);
    window.answer();
    let is_switched = |e: &BoxEvent| matches!(e, BoxEvent::LanguageChanged(code) if code == "de");
    assert!(window.events.iter().any(is_switched));
}
