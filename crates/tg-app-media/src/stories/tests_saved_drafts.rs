//! Story drafts over a restart and the data of a chosen video.

use std::path::Path;

use tg_data::{FullMsgId, PeerId, ReactionId, TimeId};
use tg_stories::{
    ChannelPost, StoriesStore, StoryArea, StoryPrivacy, SuggestedReaction, UrlArea, WeatherArea,
};
use tg_text::{EntityInText, EntityType};

use super::*;
use crate::media::generate_test_mp4;

fn host(dir: &Path) -> AppStoriesHost {
    let backend = MockStoriesBackend::new(1_760_000_000);
    let store = StoriesStore::new(backend.self_peer_id());
    let mut host = AppStoriesHost::with_backend(store, Box::new(backend));
    host.keep_drafts_in(dir);
    host
}

fn full_draft() -> StoryDraft {
    let user = |id| PeerId::from_user(tg_data::UserId(id));
    let area = StoryArea::from_tl_coords(50.0, 25.0, 20.0, 10.0, 0.0, None);
    let channel = PeerId::from_channel(tg_data::ChannelId(77));
    StoryDraft {
        id: 0,
        peer_id: user(100),
        created_at: current_unix_secs(),
        media: Some(StoryUploadMedia::Photo {
            bytes: b"the bytes of a photo".to_vec(),
            file_name: "../sunset.PNG".to_owned(),
        }),
        caption: tg_text::TextWithEntities {
            text: "🌅 at the sea".to_owned(),
            entities: vec![EntityInText::new(EntityType::Bold, 3, 2)],
        },
        privacy: StoryPrivacyInput {
            privacy: StoryPrivacy::Contacts,
            allow_peers: Vec::new(),
            disallow_peers: vec![user(5), user(6)],
        },
        period: 12 * 3600,
        pinned: true,
        noforwards: true,
        areas: StoryMediaAreasInput {
            suggested_reactions: vec![SuggestedReaction {
                area,
                reaction: ReactionId::Emoji("🔥".to_owned()),
                count: 0,
                flipped: false,
                dark: true,
            }],
            channel_posts: vec![ChannelPost {
                area,
                item_id: FullMsgId::new(channel, tg_data::MsgId(9)),
            }],
            url_areas: vec![UrlArea {
                area,
                url: "https://telegram.org".to_owned(),
            }],
            weather_areas: vec![WeatherArea {
                area,
                emoji: "☀".to_owned(),
                color: 0xEB_FF_A7_26,
                millicelsius: 21_000,
            }],
            ..StoryMediaAreasInput::default()
        },
    }
}

fn files(dir: &Path) -> Vec<String> {
    let user = MockStoriesBackend::new(1).self_peer_id();
    let user = user.to_user().expect("user").0.to_string();
    let folder = dir.join("tdata/story_drafts").join(user);
    let list = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut list: Vec<String> = list
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .collect();
    list.sort();
    list
}

#[test]
fn story_drafts_are_there_after_a_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let mut run = host(dir.path());
    let mut draft = full_draft();
    draft.id = run.save_draft(draft.clone()).expect("saved");

    let mut run = host(dir.path());
    run.open_composer();
    assert_eq!(run.drafts().len(), 1);
    run.resume_draft(draft.id, 0);
    let composer = run.composer().expect("composer");
    assert_eq!(composer.to_draft(draft.id, draft.created_at), draft);

    // Another video in its place takes the photo away.
    let video = dir.path().join("clip.mp4");
    generate_test_mp4(&video, 160, 90, 1, false).expect("mp4");
    draft.media = Some(load_story_media_from_path(&video).expect("video"));
    draft.areas = StoryMediaAreasInput::default();
    assert_eq!(run.save_draft(draft.clone()), Some(draft.id));
    let id = draft.id;
    let expected = [format!("{id}.mp4"), format!("{id}_thumb.jpg")];
    assert_eq!(files(dir.path())[..2], expected);

    let mut run = host(dir.path());
    run.open_drafts(true);
    run.resume_draft(id, 0);
    let composer = run.composer().expect("composer");
    assert_eq!(composer.to_draft(id, draft.created_at), draft);

    assert!(run.delete_draft(id));
    assert_eq!(files(dir.path()), ["index.json"]);
    let mut run = host(dir.path());
    run.open_drafts(true);
    assert!(run.drafts().is_empty());
}

#[test]
fn old_story_drafts_and_drafts_without_their_file_are_left_out() {
    let dir = tempfile::tempdir().expect("dir");
    let mut run = host(dir.path());
    let day: TimeId = 86_400;
    let mut old = full_draft();
    old.created_at -= 8 * day;
    let mut lost = full_draft();
    lost.created_at -= 6 * day;
    let lost = run.save_draft(lost).expect("saved");
    let kept = run.save_draft(full_draft()).expect("saved");
    let _ = run.save_draft(old).expect("saved");
    assert_eq!(files(dir.path()).len(), 3, "the old one is gone already");
    let user = run.backend.self_peer_id();
    let folder = saved_drafts::DraftsFolder::new(dir.path(), user);
    let lost = run.drafts.iter().find(|draft| draft.id == lost);
    folder.remove_files(lost.expect("draft"));

    let mut run = host(dir.path());
    run.open_drafts(true);
    let ids: Vec<u64> = run.drafts().iter().map(|draft| draft.id).collect();
    assert_eq!(ids, [kept]);
}

#[test]
fn a_chosen_video_has_its_real_size_length_and_sound() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 320, 180, 2, false).expect("mp4");
    let media = load_story_media_from_path(&path).expect("video");
    let StoryUploadMedia::Video {
        width,
        height,
        duration_secs,
        has_audio,
        thumb_bytes,
        ..
    } = media
    else {
        panic!("a video");
    };
    assert_eq!((width, height, has_audio), (320, 180, false));
    assert!((duration_secs - 2.0).abs() < 0.1, "{duration_secs}");
    let thumb = thumb_bytes.expect("thumb");
    let (thumb, _) = decode_photo_via_tg_media(&thumb).expect("a picture");
    assert_eq!((thumb.width, thumb.height), (320, 180));

    std::fs::write(&path, b"not a video").expect("write");
    assert!(load_story_media_from_path(&path).is_err());
}

/// What was ticked in "Hide My Stories From" and "Close Friends" and not saved is not shown as if
/// it counted, and an old copy of the list is not saved over a newer one.
#[test]
fn the_privacy_box_shows_the_saved_lists() {
    use egui_kittest::{Harness, kittest::Queryable};
    struct Privacy {
        shown: StoryPrivacyBox,
        backend: MockStoriesBackend,
        saved: Vec<PeerId>,
    }
    let mut backend = MockStoriesBackend::new(1_760_000_000);
    let people = backend.contacts_for_privacy();
    let (first, second) = (people[0].peer_id, people[1].clone());
    backend.save_stories_blocklist(&[first]).expect("saved");
    let friends = backend.close_friends();
    let count = friends.len();
    let state = Privacy {
        shown: StoryPrivacyBox::from_input(&StoryPrivacyInput::default(), &friends),
        backend,
        saved: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(420.0, 700.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, state: &mut Privacy| {
                let outcome = state.shown.show(ui, &state.backend);
                if let StoryPrivacyOutcome::SaveStoriesBlocklist(peers) = outcome {
                    state.saved = peers;
                }
            },
            state,
        );
    let press = |harness: &mut Harness<'_, Privacy>, label: &str| {
        harness.get_by_label(label).click();
        harness.run_steps(3);
    };
    harness.run_steps(3);
    press(&mut harness, "Manage Blocklist...");
    press(&mut harness, &second.name);
    assert_eq!(harness.state().shown.blocked_peers.len(), 2);
    press(&mut harness, "Back");
    let hidden = &harness.state().shown.blocked_peers;
    assert_eq!(hidden.iter().copied().collect::<Vec<_>>(), [first]);

    // The list got longer elsewhere, for example in a box that was cancelled after it was saved.
    let both = [first, second.peer_id];
    let backend = &mut harness.state_mut().backend;
    backend.save_stories_blocklist(&both).expect("saved");
    harness.run_steps(3);
    press(&mut harness, "Manage Blocklist...");
    press(&mut harness, "Save Blocklist");
    let mut saved = harness.state().saved.clone();
    saved.sort_by_key(|peer| both.iter().position(|one| one == peer));
    assert_eq!(saved, both);

    press(&mut harness, "Edit list...");
    press(&mut harness, &second.name);
    assert_ne!(harness.state().shown.close_friends.len(), count);
    press(&mut harness, "Back");
    assert_eq!(harness.state().shown.close_friends.len(), count);
}

/// The composer closes only when the draft will be there after a restart, and nothing of a draft
/// that was not saved stays on the disk.
#[test]
fn a_draft_whose_list_cannot_be_written_is_not_saved() {
    let dir = tempfile::tempdir().expect("dir");
    let mut run = host(dir.path());
    let id = run.save_draft(full_draft()).expect("saved");
    assert!(run.delete_draft(id));
    let user = run.backend.self_peer_id().to_user().expect("user").0;
    let folder = dir.path().join("tdata/story_drafts").join(user.to_string());
    std::fs::remove_file(folder.join("index.json")).expect("remove");
    std::fs::create_dir_all(folder.join("index.json").join("busy")).expect("dir");
    assert_eq!(run.save_draft(full_draft()), None);
    assert!(run.drafts().is_empty());
    assert_eq!(files(dir.path()), ["index.json"]);
}

/// `RestoreStoryPrivacy`: also after a restart, and never for a channel.
#[test]
fn a_new_story_starts_with_the_audience_of_the_last_one() {
    use egui_kittest::{Harness, kittest::Queryable};
    let dir = tempfile::tempdir().expect("dir");
    let palette = tg_app_core::stand_in::theme::Palette::day();
    let shown = |host: AppStoriesHost| {
        let mut harness = Harness::builder()
            .with_size(egui::Vec2::new(900.0, 900.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(
                move |ui, host: &mut AppStoriesHost| host.update_and_render(ui.ctx(), &palette),
                host,
            );
        harness.run_steps(3);
        harness
    };
    let audience = |host: &AppStoriesHost| {
        let composer = host.composer().expect("composer");
        composer.privacy_box.to_input()
    };
    let contacts = |disallow_peers| StoryPrivacyInput {
        privacy: StoryPrivacy::Contacts,
        allow_peers: Vec::new(),
        disallow_peers,
    };

    // A confirmed list of people is enough (`choose`).
    let mut run = host(dir.path());
    run.open_composer();
    let mut harness = shown(run);
    let composer = harness.state_mut().composer_mut().expect("composer");
    composer.show_privacy_editor = true;
    composer.privacy_box.privacy = StoryPrivacy::Contacts;
    composer
        .privacy_box
        .excluded_contacts
        .insert(mock_peers::CEDAR);
    composer.privacy_box.editing_list = Some(PrivacyPeerListKind::ExcludedContacts);
    harness.run_steps(3);
    // "Cancel" would still take it back.
    for button in ["Done", "Save Privacy"] {
        let mut now = host(dir.path());
        now.open_composer();
        assert_eq!(audience(&now), StoryPrivacyInput::default());
        let button = harness.get_by_label(button).rect().center();
        harness.event(egui::Event::PointerMoved(button));
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(2);
        }
    }
    let mut run = host(dir.path());
    run.open_composer();
    assert_eq!(audience(&run), contacts(vec![mock_peers::CEDAR]));

    // So is a posted story.
    let mut composer = run.composer.take().expect("composer");
    composer.privacy_box.privacy = StoryPrivacy::CloseFriends;
    composer.media = full_draft().media;
    let story = composer.build_send_request().expect("a story");
    let post = SendStoryOutcome::SubmitSend(story);
    run.handle_composer_outcome(post, &mut composer, 1_760_000_000, 0);
    let mut run = host(dir.path());
    run.open_composer();
    assert_eq!(audience(&run).privacy, StoryPrivacy::CloseFriends);

    // Everybody sees the story of a channel, and that says nothing of the next own one.
    run.open_composer_as(mock_peers::AURORA);
    assert_eq!(audience(&run), StoryPrivacyInput::default());
    let mut composer = run.composer.take().expect("composer");
    composer.media = full_draft().media;
    let story = composer.build_send_request().expect("a story");
    let post = SendStoryOutcome::SubmitSend(story);
    run.handle_composer_outcome(post, &mut composer, 1_760_000_000, 0);
    run.open_composer();
    assert_eq!(audience(&run).privacy, StoryPrivacy::CloseFriends);
}

/// Before, only the last one was seen.
#[test]
fn notes_of_one_moment_are_shown_one_after_the_other() {
    let dir = tempfile::tempdir().expect("dir");
    let mut run = host(dir.path());
    run.show_toast("The first story was not posted.", 1_000);
    run.show_toast("The second story was not posted.", 1_000);
    let at = |run: &mut AppStoriesHost, now_ms: i64| {
        let now = now_ms as f64 / 1000.0;
        run.notes.at(now).map(str::to_owned)
    };
    let first = at(&mut run, 1_100).expect("a note");
    assert_eq!(first, "The first story was not posted.");
    let second = at(&mut run, 1_100 + (NOTE_SECS * 1000.0) as i64 + 200);
    assert_eq!(second.as_deref(), Some("The second story was not posted."));
}

/// A draft whose audience cannot be read is not for everybody.
#[test]
fn a_draft_with_a_broken_audience_is_for_nobody() {
    let dir = tempfile::tempdir().expect("dir");
    let mut run = host(dir.path());
    let id = run.save_draft(full_draft()).expect("saved");
    let user = run.backend.self_peer_id().to_user().expect("user").0;
    let index = dir
        .path()
        .join(format!("tdata/story_drafts/{user}/index.json"));
    let text = std::fs::read_to_string(&index).expect("index");
    let broken = text.replace("\"contacts\"", "\"some friends\"");
    assert_ne!(broken, text);
    std::fs::write(&index, broken).expect("index");
    let mut run = host(dir.path());
    run.open_drafts(true);
    let draft = run.drafts().iter().find(|d| d.id == id).expect("draft");
    assert_eq!(draft.privacy.privacy, StoryPrivacy::SelectedContacts);
    assert!(draft.privacy.allow_peers.is_empty());

    // So is a new story after a last one that cannot be read.
    std::fs::write(index.with_file_name("audience.json"), "{").expect("audience");
    let mut run = host(dir.path());
    run.open_composer();
    let next = run.composer().expect("composer").privacy_box.to_input();
    assert_eq!(next, for_nobody());
}

fn for_nobody() -> StoryPrivacyInput {
    StoryPrivacyInput {
        privacy: StoryPrivacy::SelectedContacts,
        ..StoryPrivacyInput::default()
    }
}

/// What was typed in an edit and not saved is there after a restart, with the new picture.
#[test]
fn a_kept_edit_of_a_story_is_there_after_a_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let start = || {
        let mut backend = MockStoriesBackend::new(1_760_000_000);
        let mut store = StoriesStore::new(backend.self_peer_id());
        backend.bootstrap_store(&mut store, 1_760_000_000);
        let mut host = AppStoriesHost::with_backend(store, Box::new(backend));
        host.keep_drafts_in(dir.path());
        host
    };
    let story = FullStoryId::new(mock_peers::SELF, 101);
    let draw = |run: &mut AppStoriesHost| {
        let palette = Palette::day();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            run.update_and_render(ui.ctx(), &palette);
        });
        output.textures_delta.clear();
    };
    let photo = StoryUploadMedia::Photo {
        bytes: b"another photo".to_vec(),
        file_name: "b.jpg".to_owned(),
    };
    let mut run = start();
    assert!(run.open_composer_for_edit(story));
    draw(&mut run);
    let composer = run.composer_mut().expect("composer");
    "At the sea".clone_into(&mut composer.caption_text);
    composer.media = Some(photo.clone());
    // The program ends with the box open.
    run.on_exit();
    assert_eq!(files(dir.path()).len(), 2);

    let mut run = start();
    assert!(run.open_composer_for_edit(story));
    draw(&mut run);
    let composer = run.composer().expect("composer");
    assert_eq!(composer.caption_text, "At the sea");
    assert_eq!(composer.media, Some(photo));
    let edit = composer.build_edit_request().expect("edit");
    let mut composer = run.composer.take().expect("composer");
    assert!(!run.handle_composer_outcome(
        SendStoryOutcome::SubmitEdit(edit),
        &mut composer,
        1_760_000_000,
        0,
    ));
    run.keep_edit(&composer);
    assert!(files(dir.path()).is_empty(), "it is saved: nothing stays");

    let mut run = start();
    assert!(run.open_composer_for_edit(story));
    assert_ne!(run.composer().expect("composer").caption_text, "At the sea");
}
