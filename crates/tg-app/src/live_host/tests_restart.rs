//! What the live program still knows after a restart.

use tg_api::{ApiCredentials, DcId, InvocationError, RpcClient};
use tg_app_core::chat_helpers::backend::ChatHelpersBackend as _;
use tg_data::UserId;
use tg_session::{SessionRuntimeConfig, WorkingDirOpenOptions};
use tg_tl::RemoteCall;

use super::*;
use crate::notifications::manager::NotificationSystem;
use crate::notifications::settings::{NotificationPreferences, NotifySettingsStore};
use crate::tray::MockTrayPlatform;

#[derive(Clone, Default)]
struct NoServer;

impl RpcClient for NoServer {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, _: &R) -> Result<R::Return, Self::Error> {
        Err(InvocationError::Dropped)
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _: DcId,
        _: &R,
    ) -> Result<R::Return, Self::Error> {
        Err(InvocationError::Dropped)
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _: DcId) {}
}

/// One run of the program over `dir`, with accounts in the slots 0 and 1.
fn start(dir: &std::path::Path) -> LiveActivePhase {
    let creds = ApiCredentials {
        api_id: 24_680,
        api_hash: "0123456789abcdef0123456789abcdef".to_owned(),
    };
    let manager = AccountManager::open_and_unlock(WorkingDirOpenOptions::new(dir, creds), b"")
        .expect("account manager");
    let system = NotificationSystem::headless(
        NotificationPreferences::default(),
        NotifySettingsStore::default(),
        dir.join("userpics"),
    );
    let mut host = MultiAccountWorkspaceHost::new_headless_with_tray(
        ShellSettings::default(),
        dir.join("shell.json"),
        system,
        Box::new(MockTrayPlatform::default()),
    );
    for slot in [1, 0] {
        let user = UserId(42 + slot as u64);
        let runtime = SessionRuntime::start(
            user,
            ErasedRpcClient::new(NoServer),
            SessionRuntimeConfig {
                init_updates_state: false,
                run_get_difference_on_start: false,
                load_initial_dialogs: false,
                fetch_self_user_on_start: false,
                ..SessionRuntimeConfig::default()
            },
        )
        .expect("runtime");
        host.add_account(
            slot,
            user,
            false,
            false,
            Arc::new(runtime),
            None,
            slot == 0,
            false,
        );
        configure_account_workspace_from_tdata(
            &mut host.account_mut(slot).expect("slot").workspace,
            &StoredSessionSettings::default(),
            manager.core_settings(),
            manager.global_config(),
            false,
            None,
            None,
        );
        host.load_downloads(slot, &manager);
    }
    LiveActivePhase::from_existing_host(
        tokio::runtime::Runtime::new().expect("tokio"),
        Arc::new(Mutex::new(Some(manager))),
        host,
    )
}

fn live(phase: &LiveActivePhase, slot: i32) -> LiveSession {
    phase
        .host
        .account(slot)
        .expect("slot")
        .workspace
        .live_session()
        .clone()
}

#[test]
fn recent_emoji_and_skin_tones_are_there_after_a_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let mut run = start(dir.path());
    let mut panel = live(&run, 0);
    let first = panel.recent_emoji();
    let hidden = first[1].clone();
    assert_ne!(first[0], "🦊");
    // Three times: the order goes by how often an emoji is used.
    for _ in 0..3 {
        panel.record_emoji_used("🦊");
        panel.record_emoji_used("❤\u{fe0f}");
    }
    panel.record_emoji_used("🦊");
    panel.hide_recent_emoji(&hidden);
    panel.save_emoji_variant("👋", tg_chat::emoji::SkinTone::Light);
    let recent = panel.recent_emoji();
    let shown = panel.emoji_variants().clone();
    assert_eq!(recent[..2], ["🦊", "❤\u{fe0f}"]);
    assert!(!recent.contains(&hidden));
    run.tick_settings_and_passcode(&ctx);

    // The other account shows the same ones at once.
    let mut other = live(&run, 1);
    assert_eq!(other.recent_emoji(), recent);
    assert_eq!(*other.emoji_variants(), shown);
    drop((panel, other));
    drop(run);

    let run = start(dir.path());
    let mut panel = live(&run, 0);
    assert_eq!(panel.recent_emoji(), recent);
    assert_eq!(*panel.emoji_variants(), shown);
}

#[test]
fn finished_downloads_are_in_the_list_after_a_restart_while_their_file_is_there() {
    use tg_app_core::info::backend::{DownloadStatus, InfoBackend as _};
    use tg_app_core::media::backend::{MediaBackend as _, MediaItemId, MediaRef};
    use tg_app_core::media::transfers::FileTarget;
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let mut run = start(dir.path());
    let me = live(&run, 0);
    let peer = tg_data::PeerId::from_user(UserId(77));
    for (id, name) in [(5_u64, "first.pdf"), (6, "second.exe"), (7, "third.txt")] {
        let empty = tg_data::TextWithEntities::default;
        let id_of = tg_data::MsgId(id as i64);
        let mut message =
            tg_data::Message::new_text(peer, id_of, Some(peer), 1_750_000_000, empty());
        let document = tg_data::DocumentData {
            id: tg_data::DocumentId(id),
            file_name: name.to_owned(),
            size: 4,
            dc_id: 2,
            ..tg_data::DocumentData::default()
        };
        message.content = tg_data::MessageContent::Regular {
            text: empty(),
            media: tg_data::MessageMedia::Document(Box::new(document)),
        };
        me.write_session(|session| session.insert_message(message));
        // It is loaded already: there is no server here.
        let key = crate::live::media_cache::document_cache_key(2, id);
        let tag = crate::live::media_cache::MediaCacheTag::Document;
        me.media_cache()
            .put_blob(&key, tag, b"file")
            .expect("cache");
        let item = MediaRef::new(peer.0, id as i32, MediaItemId(id));
        let target = FileTarget::Save(dir.path().join(name));
        assert!(me.start_file_transfer(item, target).is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !me.transfers().is_empty() || !dir.path().join(name).exists() {
            assert!(std::time::Instant::now() < deadline, "{name} is not saved");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    let names = |live: &LiveSession| -> Vec<(String, bool)> {
        let list = live.downloads_list("");
        list.into_iter()
            .map(|e| (e.file_name, e.status == DownloadStatus::Completed))
            .collect()
    };
    let all = names(&me);
    assert_eq!(all.len(), 3);
    run.tick_settings_and_passcode(&ctx);
    drop(me);
    drop(run);

    // One file is changed by hand meanwhile.
    std::fs::write(dir.path().join("third.txt"), "longer now").expect("write");
    let mut run = start(dir.path());
    let me = live(&run, 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while names(&me).is_empty() {
        assert!(std::time::Instant::now() < deadline, "the list stays empty");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(
        names(&me),
        all[1..],
        "newest first, without the changed file"
    );
    let first = &me.downloads_list("")[0];
    assert_eq!((first.peer_id.0, first.msg_id), (peer.0, 6));
    // Windows may give the folder of the test under its short name.
    let saved = dir.path().join("second.exe").canonicalize().expect("saved");
    let listed = first.local_path.as_deref().expect("a path");
    assert_eq!(
        std::path::Path::new(listed).canonicalize().expect("listed"),
        saved
    );
    assert!(names(&live(&run, 1)).is_empty(), "each account has its own");

    let mut me = me;
    me.clear_completed_downloads().expect("clear");
    run.tick_settings_and_passcode(&ctx);
    drop(me);
    drop(run);
    let run = start(dir.path());
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(names(&live(&run, 0)).is_empty());
}

#[test]
fn story_drafts_are_there_after_a_restart_and_go_with_the_account() {
    use tg_app_media::stories::{StoryDraft, StoryUploadMedia};
    let dir = tempfile::tempdir().expect("dir");
    let mut run = start(dir.path());
    let stories = |run: &mut LiveActivePhase| {
        let account = run.host.account_mut(0).expect("slot");
        let host = account.workspace.stories_host_mut();
        host.open_composer();
        host.drafts()
            .iter()
            .map(|draft| draft.id)
            .collect::<Vec<_>>()
    };
    assert!(stories(&mut run).is_empty());
    let account = run.host.account_mut(0).expect("slot");
    let host = account.workspace.stories_host_mut();
    let composer = host.composer_mut().expect("composer");
    composer.set_media(StoryUploadMedia::Photo {
        bytes: vec![1, 2, 3],
        file_name: "a.jpg".to_owned(),
    });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = i32::try_from(now.expect("now").as_secs()).expect("i32");
    let draft: StoryDraft = composer.to_draft(0, now);
    let id = host.save_draft(draft).expect("saved");
    drop(run);

    let mut run = start(dir.path());
    assert_eq!(stories(&mut run), [id]);
    run.host.remove_account(0);
    drop(run);
    let mut run = start(dir.path());
    assert!(stories(&mut run).is_empty(), "a log out removes them");
}
