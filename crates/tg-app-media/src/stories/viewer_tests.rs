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
    /// Nothing is posted or changed.
    fails: bool,
    uploads: Vec<StoryUploadStatus>,
    /// The edits that were sent.
    edits: Vec<EditStoryRequest>,
    /// Why nobody can post another story.
    no_more_stories: Option<&'static str>,
    /// The time of the server, when it is not that of the computer.
    clock: Option<TimeId>,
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
            fails: false,
            uploads: Vec::new(),
            edits: Vec::new(),
            no_more_stories: None,
            clock: None,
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

    fn can_send_story(&mut self, _: PeerId) -> Result<(), String> {
        let refused = self.with(|server| server.no_more_stories);
        refused.map_or(Ok(()), |error| Err(error.to_owned()))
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

    fn server_now(&self) -> TimeId {
        let clock = self.with(|server| server.clock);
        clock.unwrap_or_else(crate::stories::current_unix_secs)
    }

    fn pending_uploads(&self) -> Vec<StoryUploadStatus> {
        self.with(|server| server.uploads.clone())
    }

    fn post_story(&mut self, id: u64, story: SendStoryRequest, _: TimeId) -> Result<(), String> {
        self.with(|server| {
            server.uploads.retain(|upload| upload.id != id);
            if server.fails {
                server.uploads.push(StoryUploadStatus {
                    id,
                    peer_id: story.peer_id,
                    peer_name: String::new(),
                    progress: 0.0,
                    failed: true,
                });
                return Err("request timed out after 10s".to_owned());
            }
            Ok(())
        })
    }

    fn retry_upload(&mut self, id: u64, _: TimeId) -> Result<(), String> {
        self.with(|server| {
            if server.fails {
                return Err("request timed out after 10s".to_owned());
            }
            server.uploads.retain(|upload| upload.id != id);
            Ok(())
        })
    }

    fn remove_upload(&mut self, id: u64) {
        self.with(|server| server.uploads.retain(|upload| upload.id != id));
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
        edit: EditStoryRequest,
        _: TimeId,
    ) -> Result<(), String> {
        self.with(|server| {
            server.edits.push(edit);
            if server.fails {
                return Err("request timed out after 10s".to_owned());
            }
            Ok(())
        })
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

    fn press_escape(&mut self) {
        let ctx = self.ctx.clone();
        for pressed in [true, false] {
            self.now_ms += 100;
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1_180.0, 760.0))),
                ..egui::RawInput::default()
            };
            input.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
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

#[test]
fn a_story_with_a_new_picture_is_not_drawn_with_the_old_one() {
    let mut screen = Screen::new();
    screen.open(aurora());
    let texture = |screen: &Screen| screen.media.preview_texture(aurora()).map(|t| t.id());
    let before = texture(&screen).expect("the picture");
    let mut story = screen.store.lookup(aurora()).expect("story").clone();
    screen.store.insert_story(story.clone(), NOW);
    screen.frame();
    assert_eq!(texture(&screen), Some(before), "the same picture stays");
    story.media = tg_stories::StoryMedia::Photo(tg_data::PhotoData {
        id: tg_data::PhotoId(4_711),
        ..tg_data::PhotoData::default()
    });
    screen.store.insert_story(story, NOW);
    screen.server.with(|server| server.has_no_media = true);
    screen.frame();
    assert_eq!(texture(&screen), None, "it is on its way");
    screen.server.with(|server| server.has_no_media = false);
    screen.frame();
    assert!(texture(&screen).is_some_and(|now| now != before));
}

/// "View Anonymously" that ends without Stealth Mode shows nothing: the author would see it.
#[test]
fn closing_the_stealth_box_closes_the_story_too() {
    let mut screen = Screen::new();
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
    assert!(screen.viewer.is_open());
    screen.press_escape();
    assert!(!screen.viewer.is_open());
}

fn draw(host: &mut AppStoriesHost, ctx: &egui::Context) {
    let palette = tg_app_core::stand_in::theme::Palette::day();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| host.update_and_render(ui.ctx(), &palette));
    output.textures_delta.clear();
}

/// The composer for a new story of the account; the server has allowed it.
fn open_box(host: &mut AppStoriesHost) {
    host.open_new_composer(mock_peers::SELF);
}

fn press(host: &mut AppStoriesHost, outcome: crate::stories::SendStoryOutcome) {
    let mut composer = host.composer.take().expect("composer");
    // Drafts of a week ago are left out.
    let now = crate::stories::current_unix_secs();
    if host.handle_composer_outcome(outcome, &mut composer, now, 0) {
        host.composer = Some(composer);
    } else {
        host.keep_edit(&composer);
    }
}

fn caption(host: &mut AppStoriesHost) -> &mut String {
    &mut host.composer_mut().expect("composer").caption_text
}

#[test]
fn a_caption_typed_in_an_edit_is_there_when_the_story_is_edited_again() {
    use crate::stories::SendStoryOutcome;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    let was = caption(&mut host).clone();
    "A day at the sea".clone_into(caption(&mut host));
    press(&mut host, SendStoryOutcome::Close);
    assert!(host.open_composer_for_edit(mine(102)));
    draw(&mut host, &ctx);
    assert_ne!(caption(&mut host), "A day at the sea", "another story");
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    assert_eq!(caption(&mut host), "A day at the sea");

    // The server does not take it, and the box is closed meanwhile.
    server.with(|server| server.fails = true);
    let edit = |host: &AppStoriesHost| {
        let edit = host.composer().expect("composer").build_edit_request();
        SendStoryOutcome::SubmitEdit(edit.expect("edit"))
    };
    let request = edit(&host);
    press(&mut host, request);
    host.close_for_passcode_lock();
    server.answer();
    draw(&mut host, &ctx);
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    assert_eq!(caption(&mut host), "A day at the sea");

    press(&mut host, SendStoryOutcome::DiscardEdit);
    assert_eq!(*caption(&mut host), was);
    draw(&mut host, &ctx);
    "Again".clone_into(caption(&mut host));
    server.with(|server| server.fails = false);
    let request = edit(&host);
    press(&mut host, request);
    server.answer();
    draw(&mut host, &ctx);
    assert!(host.composer().is_none(), "saved");
    assert!(host.unsent_edits.is_empty());
}

#[test]
fn a_story_that_was_not_posted_is_tried_again_from_the_menu_of_the_strip() {
    use crate::stories::strip::StoriesStripAction;
    use crate::stories::{SendStoryOutcome, StoryUploadMedia};
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    server.with(|server| server.fails = true);
    open_box(&mut host);
    draw(&mut host, &ctx);
    let composer = host.composer_mut().expect("composer");
    composer.set_media(StoryUploadMedia::Photo {
        bytes: vec![1, 2, 3],
        file_name: "a.jpg".to_owned(),
    });
    let story = composer.build_send_request().expect("story");
    press(&mut host, SendStoryOutcome::SubmitSend(story));
    press(&mut host, SendStoryOutcome::Close);
    server.answer();
    draw(&mut host, &ctx);
    assert_eq!(host.drafts().len(), 1, "nothing is lost");

    let rows = |host: &AppStoriesHost| {
        let rows = host.strip.menu_rows(mock_peers::SELF, &host.store, &server);
        let actions = rows.into_iter().map(|(_, action)| action);
        actions.collect::<Vec<_>>()
    };
    let upload = server.with(|server| server.uploads[0].id);
    let retry = StoriesStripAction::RetryUpload(upload);
    assert!(rows(&host).contains(&retry));
    server.with(|server| server.fails = false);
    host.handle_strip_actions(vec![retry.clone()], NOW, 0);
    // A second click before the answer does nothing.
    host.handle_strip_actions(vec![retry.clone()], NOW, 0);
    assert_eq!(server.with(|server| server.jobs.len()), 1);
    server.answer();
    draw(&mut host, &ctx);
    assert_eq!(
        host.active_toast(),
        Some(tg_lang::tr::lng_story_posted().as_str())
    );
    assert!(host.drafts().is_empty(), "it is posted");
    assert!(!rows(&host).contains(&retry));
}

fn photo_box<'a>(host: &'a mut AppStoriesHost, text: &str) -> &'a mut SendStoryBox {
    let composer = host.composer_mut().expect("composer");
    composer.set_media(crate::stories::StoryUploadMedia::Photo {
        bytes: vec![1, 2, 3],
        file_name: "a.jpg".to_owned(),
    });
    text.clone_into(&mut composer.caption_text);
    composer
}

fn submit(host: &mut AppStoriesHost) {
    let story = host.composer().expect("composer").build_send_request();
    let story = story.expect("story");
    press(host, crate::stories::SendStoryOutcome::SubmitSend(story));
}

fn drafts(host: &AppStoriesHost) -> Vec<String> {
    let mut texts: Vec<String> = host
        .drafts()
        .iter()
        .map(|d| d.caption.text.clone())
        .collect();
    texts.sort();
    texts
}

/// "Try Again" posts one story: the drafts of the others stay, and one that was changed since too.
#[test]
fn a_posted_story_takes_only_its_own_draft_away() {
    use crate::stories::SendStoryOutcome;
    use crate::stories::strip::StoriesStripAction;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    server.with(|server| server.fails = true);
    let mut posts = Vec::new();
    for text in ["one", "two", "three"] {
        open_box(&mut host);
        draw(&mut host, &ctx);
        photo_box(&mut host, text);
        submit(&mut host);
        press(&mut host, SendStoryOutcome::Close);
        server.answer();
        draw(&mut host, &ctx);
        posts.push(server.with(|server| server.uploads.last().expect("failed").id));
    }
    assert_eq!(drafts(&host), ["one", "three", "two"]);
    let id = |host: &AppStoriesHost, text: &str| {
        let draft = host.drafts().iter().find(|d| d.caption.text == text);
        draft.expect("draft").id
    };

    // "two" is changed and saved again; then the first two are tried again.
    let two = id(&host, "two");
    host.resume_draft(two, 0);
    draw(&mut host, &ctx);
    "two and a half".clone_into(caption(&mut host));
    let changed = host.composer().expect("composer").to_draft(two, NOW);
    press(&mut host, SendStoryOutcome::SaveDraft(changed));
    server.with(|server| server.fails = false);
    for upload in &posts[..2] {
        host.handle_strip_actions(vec![StoriesStripAction::RetryUpload(*upload)], NOW, 0);
    }
    // The first one is on its way: it cannot be posted from the drafts too.
    let one = id(&host, "one");
    host.resume_draft(one, 0);
    assert!(host.composer().is_none());
    assert_eq!(host.free_drafts().len(), 2);
    server.answer();
    draw(&mut host, &ctx);
    assert_eq!(drafts(&host), ["three", "two and a half"]);

    // The last one is posted from its draft: no mark is left that would post it once more.
    let three = id(&host, "three");
    host.resume_draft(three, 0);
    submit(&mut host);
    server.answer();
    draw(&mut host, &ctx);
    assert_eq!(drafts(&host), ["two and a half"]);
    assert!(server.pending_uploads().is_empty());
}

/// What nobody touched in an edit comes from the story as it is now, and is not sent.
#[test]
fn a_resumed_edit_changes_only_what_was_typed() {
    use crate::stories::SendStoryOutcome;
    use tg_stories::StoryPrivacy;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    "At the sea".clone_into(caption(&mut host));
    press(&mut host, SendStoryOutcome::Close);
    // Meanwhile the story is made for close friends on another device.
    let mut story = host.store.lookup(mine(101)).expect("story").clone();
    assert_ne!(story.privacy, StoryPrivacy::CloseFriends);
    story.privacy = StoryPrivacy::CloseFriends;
    host.store.insert_story(story, NOW);
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    let composer = host.composer().expect("composer");
    assert_eq!(composer.caption_text, "At the sea");
    let shown = composer.privacy_box.to_input().privacy;
    assert_eq!(shown, StoryPrivacy::CloseFriends);
    let edit = composer.build_edit_request().expect("edit");
    press(&mut host, SendStoryOutcome::SubmitEdit(edit));
    server.answer();
    let sent = server.with(|server| server.edits.remove(0));
    assert_eq!(sent.caption.expect("typed").text, "At the sea");
    assert!(sent.privacy.is_none() && sent.media_areas.is_none());
}

/// "Save Changes" with nothing changed sends nothing: the audience may be a narrower one by now.
#[test]
fn an_edit_without_a_change_does_not_send_the_old_audience() {
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut host, server) = host();
    assert!(host.open_composer_for_edit(mine(101)));
    let palette = tg_app_core::stand_in::theme::Palette::day();
    let mut harness = Harness::builder()
        .with_size(Vec2::new(900.0, 900.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, host: &mut AppStoriesHost| host.update_and_render(ui.ctx(), &palette),
            host,
        );
    harness.run_steps(3);
    harness.get_by_label("Save Changes").click();
    harness.run_steps(3);
    server.answer();
    harness.run_steps(3);
    let sent = server.with(|server| server.edits.len());
    assert_eq!(sent, 0);
    assert!(harness.state().composer().is_none(), "it closes");
}

/// The answer to an edit comes when the story is open in the box again: what the server has is not
/// kept as a change that waits, or it would undo a later one from another device.
#[test]
fn an_edit_that_was_saved_meanwhile_does_not_come_back() {
    use crate::stories::SendStoryOutcome;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    photo_box(&mut host, "At the sea");
    let edit = host.composer().expect("composer").build_edit_request();
    press(&mut host, SendStoryOutcome::SubmitEdit(edit.expect("edit")));
    press(&mut host, SendStoryOutcome::Close);
    assert!(host.open_composer_for_edit(mine(101)));
    draw(&mut host, &ctx);
    server.answer();
    draw(&mut host, &ctx);
    host.close_for_passcode_lock();
    assert!(host.unsent_edits.is_empty(), "the server has it");
}

/// The lock, a look at the drafts and a link close the box without a question: a new story in it
/// is a draft then.
#[test]
fn a_new_story_is_a_draft_when_its_box_closes_by_itself() {
    use crate::stories::SendStoryOutcome;
    let (mut host, _server) = host();
    let ctx = egui::Context::default();
    open_box(&mut host);
    draw(&mut host, &ctx);
    photo_box(&mut host, "locked");
    host.close_for_passcode_lock();
    assert_eq!(drafts(&host), ["locked"]);
    open_box(&mut host);
    draw(&mut host, &ctx);
    photo_box(&mut host, "looked");
    press(&mut host, SendStoryOutcome::OpenDrafts);
    assert_eq!(drafts(&host), ["locked", "looked"]);
    // An empty box, and one that was closed on purpose, leave nothing.
    open_box(&mut host);
    draw(&mut host, &ctx);
    host.close_for_passcode_lock();
    open_box(&mut host);
    draw(&mut host, &ctx);
    photo_box(&mut host, "thrown away");
    press(&mut host, SendStoryOutcome::Close);
    assert_eq!(drafts(&host), ["locked", "looked"]);
}

/// Whoever sees a channel sees its stories: nobody is promised "Close Friends" there.
#[test]
fn a_story_of_a_channel_has_no_audience_to_choose() {
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut host, _) = host();
    host.open_new_composer(mock_peers::AURORA);
    let palette = tg_app_core::stand_in::theme::Palette::day();
    let mut harness = Harness::builder()
        .with_size(Vec2::new(900.0, 900.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, host: &mut AppStoriesHost| host.update_and_render(ui.ctx(), &palette),
            host,
        );
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("Edit Privacy").is_none());
    let composer = harness.state_mut().composer_mut().expect("composer");
    composer.privacy_box.privacy = tg_stories::StoryPrivacy::CloseFriends;
    let sent = photo_box(harness.state_mut(), "news").build_send_request();
    let sent = sent.expect("a story").privacy;
    assert_eq!(sent, crate::stories::StoryPrivacyInput::default());
    open_box(harness.state_mut());
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("Edit Privacy").is_some());
}

/// Stealth Mode is over at the server, but not by the clock of the computer.
#[test]
fn a_clock_that_is_behind_does_not_show_a_story_openly() {
    use crate::stories::strip::StoriesStripAction;
    let (mut host, server) = host();
    let here = crate::stories::current_unix_secs();
    server.with(|server| server.clock = Some(here + 3_600));
    host.store.apply_stealth_mode(tg_stories::StealthMode {
        enabled_till: here + 1_800,
        ..tg_stories::StealthMode::default()
    });
    let ctx = egui::Context::default();
    let open = StoriesStripAction::OpenStealth {
        peer_id: mock_peers::AURORA,
        list: tg_stories::StorySourcesList::NotHidden,
    };
    let now = host.backend.server_now();
    host.handle_strip_actions(vec![open], now, 0);
    assert!(host.viewer.modal.is_some(), "it is to be turned on first");
    host.viewer.waits_for_stealth = true;
    for _ in 0..3 {
        draw(&mut host, &ctx);
    }
    assert!(host.viewer.modal.is_some(), "the server has not agreed");
}

/// A new story from the drafts box of a channel is one of the channel.
#[test]
fn a_new_story_from_the_drafts_stays_with_the_channel() {
    use crate::stories::{SendStoryOutcome, StoryDraftsOutcome};
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut host, server) = host();
    host.open_new_composer(mock_peers::AURORA);
    press(&mut host, SendStoryOutcome::OpenDrafts);
    let peer = host.drafts_box().expect("drafts").peer_id;
    host.handle_drafts_outcome(StoryDraftsOutcome::CreateNew, peer, 0);
    server.answer();
    host.take_answers();
    let composer = host.composer().expect("composer");
    assert_eq!(composer.peer_id, mock_peers::AURORA);

    let palette = tg_app_core::stand_in::theme::Palette::day();
    let name = host.backend.peer_profile(mock_peers::AURORA).name;
    let label = format!("{}: {name}", tg_lang::tr::lng_story_post_as());
    let mut harness = Harness::builder()
        .with_size(Vec2::new(900.0, 700.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, host: &mut AppStoriesHost| host.update_and_render(ui.ctx(), &palette),
            host,
        );
    harness.run_steps(3);
    harness.get_by_label(&label);
    open_box(harness.state_mut());
    harness.run_steps(3);
    assert!(harness.query_by_label(&label).is_none(), "the own account");
}

/// The box opens when the server has said that one more story is allowed.
#[test]
fn a_story_that_would_be_refused_has_no_box() {
    use crate::stories::StoryDraftsOutcome;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    server.with(|server| server.no_more_stories = Some("RPC error 400: STORIES_TOO_MUCH"));
    host.open_composer();
    host.open_composer();
    draw(&mut host, &ctx);
    assert!(host.composer().is_none(), "the server was only asked");
    assert_eq!(server.with(|server| server.jobs.len()), 1, "once");
    server.answer();
    draw(&mut host, &ctx);
    assert!(host.composer().is_none());
    let told = host.active_toast().expect("why").to_owned();
    assert!(told.contains("100"), "{told}");

    // The same for a draft.
    open_box(&mut host);
    draw(&mut host, &ctx);
    photo_box(&mut host, "later");
    host.close_for_passcode_lock();
    let draft = StoryDraftsOutcome::ResumeDraft(host.drafts()[0].id);
    host.handle_drafts_outcome(draft, None, 0);
    server.answer();
    draw(&mut host, &ctx);
    assert!(host.composer().is_none());
    server.with(|server| server.no_more_stories = None);
    host.handle_drafts_outcome(draft, None, 0);
    server.answer();
    draw(&mut host, &ctx);
    assert_eq!(host.composer().expect("composer").caption_text, "later");
}

#[test]
fn the_box_of_a_story_does_not_take_the_place_of_what_was_opened_since() {
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    host.open_composer();
    assert!(host.open_composer_for_edit(mine(101)));
    server.answer();
    draw(&mut host, &ctx);
    let composer = host.composer().expect("composer");
    assert_eq!(composer.editing_story_id, Some(mine(101)));
}

/// Two changes of one text within seconds: the second waits for the answer to the first.
#[test]
fn a_newer_caption_never_overtakes_an_older_one() {
    use crate::stories::SendStoryOutcome;
    let (mut host, server) = host();
    let ctx = egui::Context::default();
    let save = |host: &mut AppStoriesHost, id, text: &str| {
        assert!(host.open_composer_for_edit(mine(id)));
        draw(host, &ctx);
        text.clone_into(caption(host));
        let edit = host.composer().expect("composer").build_edit_request();
        press(host, SendStoryOutcome::SubmitEdit(edit.expect("edit")));
        press(host, SendStoryOutcome::Close);
    };
    save(&mut host, 101, "one");
    save(&mut host, 101, "two");
    save(&mut host, 102, "another story");
    save(&mut host, 101, "three");
    let sent = || {
        let texts = |server: &mut Server| {
            let edits = server.edits.drain(..);
            edits
                .map(|edit| edit.caption.expect("caption").text)
                .collect::<Vec<_>>()
        };
        server.with(texts)
    };
    let mut ways = Vec::new();
    for _ in 0..4 {
        server.answer();
        ways.push(sent());
        host.take_answers();
    }
    assert_eq!(ways[0], ["one", "another story"]);
    assert_eq!(ways[1..], [vec!["two"], vec!["three"], vec![]]);
    assert!(host.unsent_edits.is_empty(), "all of it is saved");
    assert!(host.uploads.is_empty());
}

/// A story that forbids forwarding was in every screenshot and recording (TGB-3433).
#[test]
fn a_story_that_forbids_forwarding_keeps_the_window_out_of_captures() {
    let (mut host, _server) = host();
    assert!(!host.needs_screenshot_protection(), "nothing is open");
    let forbid = |host: &mut AppStoriesHost, no_forwards| {
        let mut story = host.store.lookup(aurora()).expect("story").clone();
        story.no_forwards = no_forwards;
        host.store.insert_story(story, NOW);
    };
    forbid(&mut host, false);
    assert!(host.open_story_by_id(aurora().peer, Some(aurora().story)));
    assert!(!host.needs_screenshot_protection());
    forbid(&mut host, true);
    assert!(host.needs_screenshot_protection());
    assert!(
        hides_preview(&host.store, aurora(), true),
        "nor beside another"
    );
    assert!(!hides_preview(&host.store, aurora(), false));
    host.close_for_passcode_lock();
    assert!(!host.needs_screenshot_protection());
}
