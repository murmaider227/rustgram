//! Security review #3 (SEC3-D) regression tests for account slots and local storage.

use super::passcode_and_settings_tests::{synthetic_user, test_creds};
use super::*;
use tempfile::TempDir;
use tg_storage::cache::media_cache::{MediaCacheIndex, MediaCacheTag};

fn user_with_id(id: i64) -> tl_types::User {
    let mut user = synthetic_user();
    user.id = id;
    user
}

/// D1: a cleanup queued for a slot must never delete data of a newer account in that slot.
#[test]
fn sec3_d1_pending_cleanup_never_deletes_new_account_in_reused_slot() {
    let tmp = TempDir::new().expect("tempdir");
    let opts = WorkingDirOpenOptions::new(tmp.path(), test_creds());
    let mut mgr = AccountManager::open_and_unlock(opts, b"").expect("open");
    let tdata = tmp.path().join("tdata");
    let file_part = mgr.account_key_file_part(0);
    mgr.complete_login(0, &user_with_id(777_001))
        .expect("first login");

    // The first account's logout could not delete two folders: one queued by this build
    // (tagged live path) and one queued by an older build (untagged live path).
    let webview = tdata.join("webview_profiles").join(&file_part);
    record_pending_cleanup(&tdata, &webview);
    let mut queue = read_pending_queue(&tdata);
    queue.push(file_part.clone());
    write_pending_queue(&tdata, &queue);

    // A different account signs in to the same slot and creates its own data there.
    mgr.complete_login(0, &user_with_id(777_002))
        .expect("second login");
    fs::create_dir_all(&webview).expect("mkdir webview");
    fs::write(webview.join("cookies"), b"new-account").expect("seed webview");
    let map_dir = tdata.join(&file_part);
    assert!(map_dir.is_dir(), "the new account's map folder exists");

    process_pending_cleanups(&tdata);

    assert!(
        webview.join("cookies").is_file(),
        "a queued retry must not delete the new account's webview profile"
    );
    assert!(
        map_dir.is_dir(),
        "an untagged entry from an older build must not delete the new account's folder"
    );
    assert!(
        !tdata.join(PENDING_CLEANUP_FILENAME).exists(),
        "cancelled and untagged entries leave the queue"
    );
}

/// D1: tombstones are deleted on the next retry, and tagged live paths of a slot nobody signed
/// in to since the logout are still removed.
#[test]
fn sec3_d1_queue_retries_tombstones_and_unclaimed_live_paths() {
    let tmp = TempDir::new().expect("tempdir");
    let tdata = tmp.path().join("tdata");
    let tombstone = tdata
        .join("media_cache")
        .join("ABCDEF.deleted-0123456789ab");
    let live = tdata.join("webview_profiles").join("0011223344556677");
    for dir in [&tombstone, &live] {
        fs::create_dir_all(dir).expect("mkdir");
        fs::write(dir.join("f"), b"old").expect("seed");
    }
    record_pending_cleanup(&tdata, &tombstone);
    record_pending_cleanup(&tdata, &live);
    assert_eq!(
        read_pending_queue(&tdata),
        vec![
            "media_cache/ABCDEF.deleted-0123456789ab".to_owned(),
            "live:webview_profiles/0011223344556677".to_owned(),
        ]
    );

    assert_eq!(process_pending_cleanups(&tdata), 2);
    assert!(!tombstone.exists());
    assert!(!live.exists());
    assert!(!tdata.join(PENDING_CLEANUP_FILENAME).exists());

    // A tombstone that never made it into the queue is swept as well.
    let orphan = tdata.join("0011223344556677.deleted-aabbccddeeff");
    fs::create_dir_all(&orphan).expect("mkdir orphan");
    assert_eq!(process_pending_cleanups(&tdata), 1);
    assert!(!orphan.exists());
}

/// D1: the media cache folder and key are bound to a per-login generation, so an account that
/// takes over a slot whose old cache could not be deleted neither opens nor decrypts it.
#[test]
fn sec3_d1_new_login_in_reused_slot_gets_fresh_cache_dir_and_key() {
    let tmp = TempDir::new().expect("tempdir");
    let opts = WorkingDirOpenOptions::new(tmp.path(), test_creds());
    let mut mgr = AccountManager::open_and_unlock(opts, b"").expect("open");
    let tdata = tmp.path().join("tdata");

    mgr.complete_login(0, &user_with_id(777_001))
        .expect("first login");
    let dir_a = mgr.account_media_cache_dir(0);
    let key_a = mgr.account_cache_key(0).expect("key a");
    assert_ne!(
        dir_a,
        tdata.join("media_cache").join(mgr.account_key_file_part(0)),
        "a login made by this build uses a generation-bound folder"
    );

    // Logout wipes the slot, but the cache folder is held open and survives.
    mgr.wipe_account_files_for(0, Some(UserId(777_001)), true);
    {
        let cache = MediaCacheIndex::open_with_key(&dir_a, key_a.clone()).expect("open a");
        cache
            .put_blob("photo:1:1:m", MediaCacheTag::Photo, b"first-account-photo")
            .expect("put");
    }
    assert!(dir_a.is_dir());

    mgr.complete_login(0, &user_with_id(777_002))
        .expect("second login");
    let dir_b = mgr.account_media_cache_dir(0);
    let key_b = mgr.account_cache_key(0).expect("key b");
    assert_ne!(
        dir_b, dir_a,
        "new login must not reuse the old cache folder"
    );
    assert_ne!(
        key_b.as_bytes(),
        key_a.as_bytes(),
        "new login must not reuse the old cache key"
    );
    assert!(
        !dir_a.exists(),
        "the unlocked leftover cache is removed at the new login"
    );

    // The host resolves the same folder and key through the free functions.
    let data_name = mgr.domain.storage().data_name().to_owned();
    assert_eq!(
        account_media_cache_dir_for_tdata(&tdata, &data_name, 0),
        dir_b
    );
    assert_eq!(
        resolve_account_cache_key_for_tdata(&tdata, &data_name, 0).map(|k| k.as_bytes().to_vec()),
        Some(key_b.as_bytes().to_vec())
    );
}

/// What Mini Apps kept for an account is gone after its logout: also when a folder was locked then
/// and the same person signs in again before the next start.
#[test]
fn locked_bot_data_does_not_come_back_with_the_next_login_of_the_same_person() {
    let tmp = TempDir::new().expect("tempdir");
    let opts = WorkingDirOpenOptions::new(tmp.path(), test_creds());
    let mut mgr = AccountManager::open_and_unlock(opts, b"").expect("open");
    let tdata = tmp.path().join("tdata");
    mgr.complete_login(0, &user_with_id(777_001))
        .expect("first login");
    let bot_data = tdata.join("bot_storage").join("user_777001");
    fs::create_dir_all(&bot_data).expect("mkdir");
    fs::write(bot_data.join("cookies"), b"old").expect("seed");
    record_pending_cleanup(&tdata, &bot_data);

    mgr.complete_login(0, &user_with_id(777_001))
        .expect("the same person again");
    assert!(!bot_data.join("cookies").exists(), "the old data is gone");

    fs::create_dir_all(&bot_data).expect("mkdir");
    fs::write(bot_data.join("cookies"), b"new").expect("seed");
    process_pending_cleanups(&tdata);
    assert!(bot_data.join("cookies").is_file(), "the new data stays");
}

/// While the program runs, only the data of Mini Apps is tried again: nobody else can have begun
/// to use those folders.
#[test]
fn a_retry_while_running_deletes_bot_data_and_nothing_else() {
    let tmp = TempDir::new().expect("tempdir");
    let tdata = tmp.path().join("tdata");
    let bot_data = tdata.join("bot_storage").join("user_5");
    let other = tdata.join("0011223344556677");
    for dir in [&bot_data, &other] {
        fs::create_dir_all(dir).expect("mkdir");
        fs::write(dir.join("f"), b"old").expect("seed");
        record_pending_cleanup(&tdata, dir);
    }
    assert!(retry_bot_data(&tdata));
    assert!(!bot_data.exists());
    assert!(other.join("f").is_file());
    assert_eq!(
        read_pending_queue(&tdata),
        vec!["live:0011223344556677".to_owned()]
    );
}

/// The folder of the ended login cannot be deleted, not even renamed: the next login of the same
/// person starts with an empty one beside it, and the old one goes when it can.
#[test]
fn a_busy_folder_of_mini_apps_is_not_used_again() {
    let tmp = TempDir::new().expect("tempdir");
    let tdata = tmp.path().join("tdata");
    let user = UserId(5);
    let old = tdata.join("bot_storage").join("user_5");
    assert_eq!(bot_data_dir(&tdata, user), old);
    let generation = "00112233aabbccdd";
    let new = choose_bot_data_dir(&tdata, user, generation, true).expect("another one");
    assert_eq!(
        new,
        tdata
            .join("bot_storage")
            .join(format!("user_5_{generation}"))
    );
    assert_eq!(bot_data_dir(&tdata, user), new, "also after a restart");
    assert_eq!(
        bot_data_dir(&tdata, UserId(6)),
        tdata.join("bot_storage").join("user_6")
    );

    // A note somebody else wrote leads nowhere.
    fs::write(bot_data_note(&tdata, user), "user_5_../../elsewhere").expect("write");
    assert_eq!(bot_data_dir(&tdata, user), old);

    choose_bot_data_dir(&tdata, user, generation, true).expect("another one");
    let back = choose_bot_data_dir(&tdata, user, generation, false).expect("the usual one");
    assert_eq!(back, old);
}

/// The logout removes the folder the login really used.
#[tokio::test]
async fn a_logout_removes_the_other_folder_of_mini_apps_too() {
    let tmp = TempDir::new().expect("tempdir");
    let opts = WorkingDirOpenOptions::new(tmp.path(), test_creds());
    let mut mgr = AccountManager::open_and_unlock(opts, b"").expect("open");
    let tdata = tmp.path().join("tdata");
    mgr.complete_login(0, &user_with_id(777_001))
        .expect("login");
    let user = UserId(777_001);
    let used = choose_bot_data_dir(&tdata, user, "00112233aabbccdd", true).expect("folder");
    fs::create_dir_all(&used).expect("mkdir");
    fs::write(used.join("cookies"), b"secret").expect("seed");
    mgr.logout_account(0).await.expect("logout");
    assert!(!used.exists());
    assert!(!bot_data_note(&tdata, user).exists());
}

/// The program ends when the files of the login are gone and no account has its keys yet.
#[test]
fn a_logout_that_was_cut_short_still_ends_the_keys() {
    for others in [false, true] {
        let tmp = TempDir::new().expect("tempdir");
        let open = || {
            let opts = WorkingDirOpenOptions::new(tmp.path(), test_creds())
                .with_transport_factory(Arc::new(tg_mtproto::FakeTransportFactory::new()))
                .with_pfs(false)
                .with_logout_timeout(Duration::from_millis(20))
                .with_destroy_keys_timeout(Duration::from_millis(20));
            AccountManager::open_and_unlock(opts, b"").expect("open")
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let _in_runtime = runtime.enter();
        let mut mgr = open();
        let login = |mgr: &mut AccountManager, slot, user, key| {
            let keys = vec![(2, AuthKey::new([key; 256]))];
            let account = mgr.account_mut(slot).expect("slot");
            account.client.import_persistent_keys(keys);
            mgr.complete_login(slot, &user_with_id(user))
                .expect("login");
        };
        login(&mut mgr, 0, 1, 0x11);
        if others {
            let slot = mgr.add_account(Environment::Production).expect("add");
            login(&mut mgr, slot, 2, 0x22);
        }
        ENDS_AFTER_WIPE.set(true);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            runtime.block_on(mgr.logout_account(0))
        }));
        ENDS_AFTER_WIPE.set(false);
        assert!(ended.is_err());
        drop(mgr);

        let waiting = |mgr: &AccountManager| -> Vec<u8> {
            let accounts = mgr.live_accounts.values();
            let keys = accounts.flat_map(|live| &live.keys_to_destroy);
            keys.map(|(_, key)| key.data()[0]).collect()
        };
        for _ in 0..2 {
            let mgr = open();
            assert_eq!(waiting(&mgr), [0x11], "others: {others}");
            assert!(!tmp.path().join("tdata").join(ENDED_KEYS_FILE).exists());
        }
    }
}
