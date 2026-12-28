//! The viewer with a server that answers when the test says so, refuses, or sends nothing.

use std::sync::{Arc, Mutex};

use egui::{Pos2, Rect, Vec2};
use tg_app_core::stories::backend::{
    EditStoryRequest, SendStoryRequest, ShareTarget, StoriesJob, StoryMediaAsset,
};
use tg_stories::{ShareCapability, StoriesAction, StoryUploadStatus};

use super::*;
use crate::stories::mock::{MockStoriesBackend, mock_peers};
use crate::stories::{AppStoriesHost, PrivacyPeerListKind, SendStoryBox};

const NOW: TimeId = 1_760_000_000;

struct Server {
    mock: MockStoriesBackend,
    jobs: Vec<StoriesJob>,
    /// Chats that take nothing.
    refuses: Vec<PeerId>,
    has_no_media: bool,
    is_slow_with_stealth: bool,
    shared: Vec<PeerId>,
}

#[derive(Clone)]
struct Later(Arc<Mutex<Server>>);

impl Later {
    fn new() -> (StoriesStore, Self) {
        let mut mock = MockStoriesBackend::new(NOW);
        let mut store = StoriesStore::new(mock.self_peer_id());
        mock.bootstrap_store(&mut store, NOW);
        let server = Server {
            mock,
            jobs: Vec::new(),
            refuses: Vec::new(),
            has_no_media: false,
            is_slow_with_stealth: false,
            shared: Vec::new(),
        };
        (store, Self(Arc::new(Mutex::new(server))))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Server) -> T) -> T {
        f(&mut self.0.lock().expect("server"))
    }

    /// The server answers everything it was asked.
    fn answer(&self) {
        for job in self.with(|server| std::mem::take(&mut server.jobs)) {
            job(&mut self.clone());
        }
    }

    fn takes(&self, peer: PeerId) -> Result<(), String> {
        let refused = self.with(|server| server.refuses.contains(&peer));
        if refused {
            return Err("RPC error 400: CHAT_WRITE_FORBIDDEN".to_owned());
        }
        Ok(())
    }
}

impl StoriesBackend for Later {
    fn run_stories_later(&mut self, job: StoriesJob) -> Option<StoriesJob> {
        self.with(|server| server.jobs.push(job));
        None
    }

    fn answers_later(&self) -> bool {
        true
    }

    fn self_peer_id(&self) -> PeerId {
        self.with(|server| server.mock.self_peer_id())
    }

    fn account_premium(&self) -> bool {
        true
    }

    fn set_account_premium(&mut self, _premium: bool) {}

    fn peer_profile(&self, peer_id: PeerId) -> PeerProfile {
        self.with(|server| server.mock.peer_profile(peer_id))
    }

    fn share_targets(&self) -> Vec<ShareTarget> {
        self.with(|server| server.mock.share_targets())
    }

    fn execute_actions(
        &mut self,
        store: &mut StoriesStore,
        mut actions: Vec<StoriesAction>,
        now_secs: TimeId,
    ) {
        self.with(|server| {
            if server.is_slow_with_stealth {
                actions.retain(|action| !matches!(action, StoriesAction::ActivateStealthMode));
            }
            server.mock.execute_actions(store, actions, now_secs);
        });
    }

    fn load_story_media(&mut self, story_id: FullStoryId) -> Option<StoryMediaAsset> {
        self.with(|server| {
            (!server.has_no_media).then(|| server.mock.load_story_media(story_id))?
        })
    }

    fn send_story_reply(&mut self, story: FullStoryId, _: &str, _: TimeId) -> Result<(), String> {
        self.takes(story.peer)
    }

    fn share_story(&mut self, _: FullStoryId, to: &[PeerId], _: &str) -> Result<(), String> {
        let mut answer = Ok(());
        for &peer in to {
            match self.takes(peer) {
                Ok(()) => self.with(|server| server.shared.push(peer)),
                refused => answer = refused,
            }
        }
        answer
    }

    fn export_story_link(&self, _: FullStoryId) -> Option<String> {
        Some("https://t.me/aurora/s/1".to_owned())
    }

    fn report_story(&mut self, _: FullStoryId, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn set_viewer_stories_blocked(&mut self, _: PeerId, _: bool) {}

    fn is_viewer_stories_blocked(&self, _: PeerId) -> bool {
        false
    }

    fn pending_uploads(&self) -> Vec<StoryUploadStatus> {
        Vec::new()
    }

    fn send_story(
        &mut self,
        _: Option<&mut StoriesStore>,
        _: SendStoryRequest,
        _: TimeId,
    ) -> Result<i32, String> {
        Ok(1)
    }

    fn edit_story(
        &mut self,
        _: Option<&mut StoriesStore>,
        _: EditStoryRequest,
        _: TimeId,
    ) -> Result<(), String> {
        Ok(())
    }
}

struct Screen {
    ctx: egui::Context,
    store: StoriesStore,
    server: Later,
    media: StoryMediaCache,
    viewer: StoryViewerOverlay,
    now_ms: i64,
}

impl Screen {
    fn new() -> Self {
        let (store, server) = Later::new();
        Self {
            ctx: egui::Context::default(),
            store,
            server,
            media: StoryMediaCache::new(),
            viewer: StoryViewerOverlay::new(),
            now_ms: 1_000,
        }
    }

    fn open(&mut self, story: FullStoryId) {
        assert!(self.viewer.open_story(
            &mut self.store,
            &mut self.server.clone(),
            story,
            StoriesContext::Peer,
            NOW,
            self.now_ms,
        ));
        self.frame();
    }

    fn frame(&mut self) {
        self.now_ms += 100;
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1_180.0, 760.0));
        let input = egui::RawInput {
            screen_rect: Some(rect),
            ..egui::RawInput::default()
        };
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(input, |ui| {
            self.viewer.show(
                ui.ctx(),
                &mut self.store,
                &mut self.server.clone(),
                &mut self.media,
                NOW,
                self.now_ms,
            );
        });
        output.textures_delta.clear();
    }

    /// The button of the open box; returns whether the box stays.
    fn click(&mut self, outcome: StoryModalOutcome) -> bool {
        let modal = self.viewer.modal.clone().expect("a box");
        let stays = self.viewer.handle_modal_outcome(
            outcome,
            &modal,
            &mut self.store,
            &mut self.server.clone(),
            NOW,
            self.now_ms,
        );
        if !stays {
            self.viewer.close_box(self.now_ms);
        }
        stays
    }
}

fn mine(id: i32) -> FullStoryId {
    FullStoryId::new(mock_peers::SELF, id)
}

fn aurora() -> FullStoryId {
    FullStoryId::new(mock_peers::AURORA, 201)
}

fn cedar(screen: &Screen) -> FullStoryId {
    let source = screen.store.source(mock_peers::CEDAR).expect("stories");
    FullStoryId::new(mock_peers::CEDAR, source.ids.first().expect("a story").id)
}

#[test]
fn delete_takes_the_story_of_the_box_when_the_viewer_went_on() {
    let mut screen = Screen::new();
    screen.open(mine(101));
    screen.viewer.modal = Some(StoryModalBox::ConfirmDelete {
        story_id: mine(101),
    });
    // The next story, which was asked for before the box was opened, is here now.
    let cfg = screen
        .viewer
        .viewer_config_for(&screen.server, mine(102).peer);
    screen.viewer.controller.show(
        &mut screen.store,
        mine(102),
        StoriesContext::Peer,
        cfg,
        NOW,
        screen.now_ms,
    );
    screen.click(StoryModalOutcome::ConfirmDelete(mine(101)));
    assert!(
        screen.store.lookup(mine(102)).is_ok(),
        "nobody asked about it"
    );
    assert!(screen.store.lookup(mine(101)).is_err());
}

#[test]
fn a_story_is_shared_again_only_with_the_chats_that_did_not_take_it() {
    let mut screen = Screen::new();
    screen.open(aurora());
    let targets = vec![mock_peers::SELF, mock_peers::CEDAR];
    screen
        .server
        .with(|server| server.refuses = vec![mock_peers::CEDAR]);
    screen.viewer.modal = Some(StoryModalBox::Share {
        capability: ShareCapability::ShareStory {
            story_id: aurora(),
            can_copy_link: true,
        },
        selected: targets.iter().copied().collect(),
        search: String::new(),
        comment: String::new(),
    });
    let share = |targets| StoryModalOutcome::SubmitShare {
        story_id: aurora(),
        targets,
        comment: String::new(),
    };
    assert!(screen.click(share(targets)), "the box waits");
    screen.server.answer();
    screen.frame();
    let Some(StoryModalBox::Share { selected, .. }) = &screen.viewer.modal else {
        panic!("the box is gone");
    };
    assert_eq!(
        selected.iter().copied().collect::<Vec<_>>(),
        [mock_peers::CEDAR]
    );
}

#[test]
fn a_reply_that_was_typed_does_not_go_to_the_next_person() {
    let mut screen = Screen::new();
    screen.open(aurora());
    screen.viewer.reply_draft = "Love you".to_owned();
    let next = cedar(&screen);
    let cfg = screen.viewer.viewer_config_for(&screen.server, next.peer);
    screen.viewer.controller.show(
        &mut screen.store,
        next,
        StoriesContext::Peer,
        cfg,
        NOW,
        screen.now_ms,
    );
    screen.frame();
    assert_eq!(screen.viewer.controller.shown_id(), Some(next));
    assert_eq!(screen.viewer.reply_draft, "");
}

#[test]
fn a_reply_that_was_refused_later_is_in_the_field_of_its_story() {
    let mut screen = Screen::new();
    screen.open(aurora());
    screen
        .server
        .with(|server| server.refuses = vec![mock_peers::AURORA]);
    let mut server = screen.server.clone();
    let now_ms = screen.now_ms;
    let text = "Love you".to_owned();
    screen
        .viewer
        .send_reply(&mut server, aurora(), text, NOW, now_ms);
    let next = cedar(&screen);
    screen.open(next);
    screen.server.answer();
    screen.frame();
    assert_eq!(screen.viewer.reply_draft, "");
    screen.open(aurora());
    assert_eq!(screen.viewer.reply_draft, "Love you");
}

#[test]
fn a_story_does_not_play_before_stealth_mode_is_on() {
    let mut screen = Screen::new();
    screen
        .server
        .with(|server| server.is_slow_with_stealth = true);
    let mut server = screen.server.clone();
    screen.viewer.open_stealth_prompt(
        &mut screen.store,
        &mut server,
        mock_peers::AURORA,
        StoriesContext::Peer,
        NOW,
        screen.now_ms,
    );
    screen.frame();
    screen.click(StoryModalOutcome::ActivateStealthMode {
        pending_open_peer: Some(mock_peers::AURORA),
    });
    screen.frame();
    assert!(screen.viewer.modal.is_some(), "the server has not agreed");
    assert!(!screen.viewer.controller.playing_allowed());
}

#[test]
fn a_picture_that_did_not_come_is_not_seen_and_not_left() {
    let mut screen = Screen::new();
    screen.server.with(|server| server.has_no_media = true);
    screen.open(aurora());
    for _ in 0..200 {
        screen.frame();
    }
    assert_eq!(screen.viewer.controller.shown_id(), Some(aurora()));
    assert!(!screen.viewer.controller.playing_allowed());
    // It comes: now its five seconds start.
    screen.server.with(|server| server.has_no_media = false);
    screen.frame();
    assert!(screen.viewer.controller.playing_allowed());
    assert_eq!(screen.viewer.controller.shown_id(), Some(aurora()));
}

#[test]
fn a_story_plays_after_the_viewer_was_closed_under_a_box() {
    let mut screen = Screen::new();
    screen.open(aurora());
    screen
        .viewer
        .controller
        .set_layer_shown(true, screen.now_ms);
    screen.viewer.controller.set_menu_shown(true, screen.now_ms);
    screen.viewer.close(&mut screen.store, &mut screen.media);
    screen.open(aurora());
    assert!(screen.viewer.controller.playing_allowed());
}

fn host() -> (AppStoriesHost, Later) {
    let (store, server) = Later::new();
    (
        AppStoriesHost::with_backend(store, Box::new(server.clone())),
        server,
    )
}

#[test]
fn a_link_that_comes_after_the_viewer_was_closed_is_copied_then_and_not_later() {
    let (mut host, server) = host();
    host.viewer
        .copy_link(&mut server.clone(), aurora(), 0, |link| {
            format!("Copied {link}")
        });
    server.answer();
    let palette = tg_app_core::stand_in::theme::Palette::day();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        host.update_and_render(ui.ctx(), &palette);
    });
    output.textures_delta.clear();
    let copied =
        |command: &egui::OutputCommand| matches!(command, egui::OutputCommand::CopyText(_));
    assert!(output.platform_output.commands.iter().any(copied));
    assert!(host.viewer.copy_requested.is_none());
}

#[test]
fn two_lists_of_people_are_both_saved() {
    let (mut host, server) = host();
    let mut composer = SendStoryBox::new(mock_peers::SELF, &[]);
    for kind in [
        PrivacyPeerListKind::CloseFriends,
        PrivacyPeerListKind::StoriesBlocklist,
    ] {
        host.save_list(&mut composer, kind, |_| Ok(true), "Saved");
    }
    assert_eq!(server.with(|server| server.jobs.len()), 2);
}
