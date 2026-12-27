//! View-once and timed media of the live session: reported to the server when viewed, dropped
//! when closed, never a neighbour in the media viewer (tdesktop 6d11f0fa, 13b3f4b3, 121899bf).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tg_api::{DcId, InvocationError, RpcClient};
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::media::backend::{MediaBackend, MediaItemId, MediaRef};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{
    FullMsgId, Message, MessageContent, MessageFlags, MessageMedia, MsgId as DataMsgId,
    PeerId as DataPeerId, PeerUpdateFlags, PhotoData, PhotoId, PhotoSize, User, UserId,
};
use tg_session::{SessionRuntime, SessionRuntimeConfig};
use tg_tl::{
    Deserializable, Identifiable, RemoteCall, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};
use tokio::sync::broadcast;

use crate::ErasedRpcClient;
use crate::convert::message_to_history_message;
use crate::session::LiveSession;

/// Answers `messages.readMessageContents`; every other request fails.
#[derive(Clone)]
struct ReadContentsClient {
    read: Arc<Mutex<Vec<Vec<i32>>>>,
    /// `false`: there is no connection.
    online: bool,
    updates_tx: broadcast::Sender<tl_enums::Updates>,
}

impl RpcClient for ReadContentsClient {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        self.invoke_in_dc(2, req).await
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _dc_id: DcId,
        req: &R,
    ) -> Result<R::Return, Self::Error> {
        let bytes = req.to_bytes();
        let ctor = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if !self.online || ctor != tl_fns::messages::ReadMessageContents::CONSTRUCTOR_ID {
            return Err(InvocationError::Dropped);
        }
        let read = tl_fns::messages::ReadMessageContents::from_bytes(&bytes).expect("request");
        self.read.lock().expect("requests").push(read.id);
        let answer = tl_enums::messages::AffectedMessages::AffectedMessages(
            tl_types::messages::AffectedMessages {
                pts: 1,
                pts_count: 0,
            },
        );
        R::Return::from_bytes(&answer.to_bytes()).map_err(|_| InvocationError::Dropped)
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _dc_id: DcId) {}

    fn subscribe_updates(&self) -> Option<broadcast::Receiver<tl_enums::Updates>> {
        Some(self.updates_tx.subscribe())
    }
}

fn data_peer() -> DataPeerId {
    DataPeerId::from_user(UserId(201))
}

fn peer() -> PeerId {
    PeerId(data_peer().0)
}

fn photo(msg: i64, ttl_seconds: Option<i32>, flags: MessageFlags) -> Message {
    let mut m = Message::new_text(
        data_peer(),
        DataMsgId(msg),
        Some(data_peer()),
        1_750_000_000,
        tg_data::TextWithEntities::default(),
    );
    m.content = MessageContent::Regular {
        text: tg_data::TextWithEntities::default(),
        media: MessageMedia::Photo(Box::new(PhotoData {
            id: PhotoId(9_000 + msg as u64),
            dc_id: 2,
            ttl_seconds,
            sizes: vec![PhotoSize {
                kind: "y".to_owned(),
                width: 800,
                height: 600,
                size: 4_000,
            }],
            ..PhotoData::default()
        })),
    };
    m.flags |= flags;
    m
}

fn live(messages: Vec<Message>) -> (LiveSession, Arc<Mutex<Vec<Vec<i32>>>>) {
    live_with(messages, true)
}

fn live_with(messages: Vec<Message>, online: bool) -> (LiveSession, Arc<Mutex<Vec<Vec<i32>>>>) {
    let read = Arc::new(Mutex::new(Vec::new()));
    let client = ReadContentsClient {
        read: Arc::clone(&read),
        online,
        updates_tx: broadcast::channel(4).0,
    };
    let config = SessionRuntimeConfig {
        init_updates_state: false,
        run_get_difference_on_start: false,
        load_initial_dialogs: false,
        fetch_self_user_on_start: false,
        ..Default::default()
    };
    let runtime = SessionRuntime::start(UserId(100), ErasedRpcClient::new(client), config)
        .expect("start runtime");
    let live = LiveSession::new(Arc::new(runtime), 1);
    live.write_session(|s| {
        let mut user = User::new(UserId(201), false);
        user.first_name = "Testname".to_owned();
        s.upsert_user(user, PeerUpdateFlags::NAME);
        for message in messages {
            s.insert_message(message);
        }
    });
    (live, read)
}

/// The photo of message `msg`, see [`photo`].
fn item(msg: i32) -> MediaRef {
    MediaRef::new(data_peer().0, msg, MediaItemId(9_000 + msg as u64))
}

fn has_file(live: &LiveSession, msg: i64) -> bool {
    live.read_session(|s| {
        matches!(
            s.message(FullMsgId::new(data_peer(), DataMsgId(msg))).and_then(Message::media),
            Some(MessageMedia::Photo(p)) if p.id != PhotoId(0)
        )
    })
}

fn viewed(live: &LiveSession, msg: i64) -> bool {
    live.read_session(|s| {
        let msg = s
            .message(FullMsgId::new(data_peer(), DataMsgId(msg)))
            .expect("loaded");
        message_to_history_message(s, msg).extra.ttl_viewed
    })
}

/// Waits until the background request arrived.
fn wait_reads(read: &Mutex<Vec<Vec<i32>>>, count: usize) -> Vec<Vec<i32>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let got = read.lock().expect("requests").clone();
        if got.len() >= count || Instant::now() > deadline {
            return got;
        }
        std::thread::yield_now();
    }
}

#[test]
fn a_viewed_photo_is_reported_and_dropped_only_when_closed() {
    let (mut live, read) = live(vec![photo(
        5,
        Some(i32::MAX),
        MessageFlags::MEDIA_IS_UNREAD,
    )]);
    assert!(!viewed(&live, 5));

    HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("not viewed yet");
    assert!(has_file(&live, 5), "closing an unopened photo keeps it");

    HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("viewed");
    HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("viewed");
    assert!(has_file(&live, 5), "still on screen");
    assert_eq!(wait_reads(&read, 1), [vec![5]], "reported once");

    HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("closed");
    assert!(!has_file(&live, 5));
    assert!(viewed(&live, 5));
}

#[test]
fn the_sender_does_not_use_up_the_own_photo() {
    let flags = MessageFlags::MEDIA_IS_UNREAD | MessageFlags::OUTGOING;
    let (mut live, read) = live(vec![photo(5, Some(i32::MAX), flags)]);
    HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("shown");
    HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("closed");
    assert!(has_file(&live, 5));
    assert!(read.lock().expect("requests").is_empty());
}

#[test]
fn the_viewer_opens_it_alone_and_protected() {
    let (live, _) = live(vec![
        photo(4, None, MessageFlags::empty()),
        photo(5, Some(i32::MAX), MessageFlags::MEDIA_IS_UNREAD),
        photo(6, Some(10), MessageFlags::empty()),
    ]);
    let neighbours: Vec<i32> = live
        .siblings_in_chat(data_peer().0, MediaItemId(9_004))
        .into_iter()
        .map(|item| item.msg_id)
        .collect();
    assert!(!neighbours.contains(&5) && !neighbours.contains(&6));

    let state = live.disappearing_media(item(5)).expect("self-destructing");
    assert!(state.incoming && state.is_single_view());
    assert_eq!(live.disappearing_media(item(4)), None);
    let item = live.read_session(|s| {
        let msg = s
            .message(FullMsgId::new(data_peer(), DataMsgId(5)))
            .expect("loaded");
        crate::convert::message_to_viewer_media_item(s, msg)
    });
    let item = item.expect("can be opened");
    assert!(!item.allows_save && !item.allows_forward);
    assert!(viewed(&live, 6), "viewed on another device before");
}

#[test]
fn a_refused_forward_leaves_no_copy_that_can_be_opened_again() {
    let (mut live, _read) = live(vec![photo(
        5,
        Some(i32::MAX),
        MessageFlags::MEDIA_IS_UNREAD,
    )]);
    let forward = HistoryBackend::forward_messages(&mut live, peer(), &[MsgId(5)], peer());
    assert!(forward.is_err(), "refused before anything is copied");
    HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("viewed");
    HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("closed");
    assert!(!has_file(&live, 5), "the photo itself is used up");

    let left = live.read_session(|s| s.messages_with_media(9_005));
    let opens: Vec<bool> = live.read_session(|s| {
        left.iter()
            .filter_map(|&id| s.message(id))
            .map(|m| crate::convert::message_to_viewer_media_item(s, m).is_some())
            .collect()
    });
    assert!(
        left.is_empty(),
        "copies: {left:?}, can be opened: {opens:?}"
    );
}

#[test]
fn the_shared_media_list_does_not_show_an_unopened_view_once_photo() {
    let (live, _) = live(vec![
        photo(4, None, MessageFlags::empty()),
        photo(5, Some(i32::MAX), MessageFlags::MEDIA_IS_UNREAD),
    ]);
    let ids: Vec<i32> = tg_app_core::info::backend::InfoBackend::shared_media(
        &live,
        peer(),
        tg_app_core::info::backend::SharedMediaTab::PhotosVideos,
        "",
    )
    .iter()
    .map(tg_app_core::info::backend::MediaItem::id)
    .collect();
    assert_eq!(ids, [4]);
}

#[test]
fn a_view_once_photo_that_was_forwarded_still_counts_as_received() {
    let (mut live, _read) = live(vec![photo(
        5,
        Some(i32::MAX),
        MessageFlags::MEDIA_IS_UNREAD,
    )]);
    let state = |live: &LiveSession| live.disappearing_media(item(5)).expect("self-destructing");
    assert!(state(&live).incoming);
    let _ = HistoryBackend::forward_messages(&mut live, peer(), &[MsgId(5)], peer());
    assert!(
        state(&live).incoming,
        "the viewer reports and burns only received media"
    );
}

/// The report of the view did not reach the server (`RETRY_DELAYS` ends after four attempts), and
/// the chat is loaded again.
#[test]
fn a_used_up_photo_does_not_come_back_with_the_history() {
    let server_copy = photo(5, Some(i32::MAX), MessageFlags::MEDIA_IS_UNREAD);
    let (mut live, _read) = live(vec![server_copy.clone()]);
    HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("viewed");
    HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("closed");
    assert!(viewed(&live, 5) && !has_file(&live, 5));
    live.write_session(|s| s.insert_message(server_copy));
    assert!(viewed(&live, 5), "it can be opened again");
}

#[test]
fn media_with_a_timer_is_not_saved_copied_or_forwarded() {
    let (mut live, _) = live(vec![photo(5, Some(10), MessageFlags::MEDIA_IS_UNREAD)]);
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("photo.jpg");
    let key = crate::media_cache::photo_cache_key(2, 9_005, "y");
    live.media_cache()
        .put_blob(
            &key,
            tg_storage::cache::media_cache::MediaCacheTag::Photo,
            b"PIC!",
        )
        .expect("in the cache");
    assert!(live.save_to_disk(item(5), &file).is_err());
    assert!(!file.exists());
    assert!(live.copy_item(item(5)).is_err());
    assert!(live.open_in_external_app(item(5)).is_err());
    assert!(live.open_in_external_app_confirmed(item(5)).is_err());
    assert!(live.forward_item_to(item(5), data_peer().0).is_err());
    let voice = live.toggle_saved_ringtone_from_message(peer(), MsgId(5), true);
    assert!(voice.is_err_and(|err| err.contains("timer")));
    let gif = live.toggle_saved_gif_from_message(peer(), MsgId(5), true);
    assert!(gif.is_err_and(|err| err.contains("timer")));
}

/// The view is reported after a restart too, and until then the photo stays used up.
#[test]
fn a_view_the_server_did_not_hear_of_is_reported_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let key = tg_storage::DomainStorage::create_fresh(dir.path(), "data")
        .expect("domain")
        .local_key()
        .clone();
    let store = || {
        tg_storage::AccountStorage::open(dir.path(), "data", 0, key.clone())
            .expect("open")
            .drafts_store()
    };
    let unread = || photo(5, Some(i32::MAX), MessageFlags::MEDIA_IS_UNREAD);
    let wait_stored = |count: usize| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while store().viewed_media().read().len() != count {
            assert!(Instant::now() < deadline, "{count} ids expected");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    {
        let (mut live, read) = live_with(vec![unread()], false);
        live.attach_drafts_store(store());
        HistoryBackend::mark_ttl_media_viewed(&mut live, peer(), MsgId(5)).expect("viewed");
        HistoryBackend::expire_ttl_media(&mut live, peer(), MsgId(5)).expect("closed");
        wait_stored(1);
        assert!(read.lock().expect("requests").is_empty());
    }
    let (live, read) = live_with(vec![unread()], true);
    assert!(!viewed(&live, 5), "the server still has it unread");
    live.attach_drafts_store(store());
    assert_eq!(wait_reads(&read, 1), [vec![5]], "reported now");
    wait_stored(0);
    assert!(viewed(&live, 5) && !has_file(&live, 5));
}

/// `HistoryItem::forbidsSaving`: the viewer neither saves nor copies what a chat protects and what
/// was paid for.
#[test]
fn protected_and_paid_media_cannot_be_saved_or_copied() {
    let mut paid = photo(6, None, MessageFlags::empty());
    let shown = paid.media().cloned().expect("a photo");
    paid.content = MessageContent::Regular {
        text: tg_data::TextWithEntities::default(),
        media: MessageMedia::PaidMedia(Box::new(tg_data::PaidMediaData {
            stars_amount: 5,
            extended_media: vec![tg_data::ExtendedMedia::Media(Box::new(shown))],
        })),
    };
    let (live, _) = live(vec![photo(5, None, MessageFlags::empty()), paid]);
    let allows = |msg: i32| {
        let item = MediaBackend::get_item(&live, item(msg)).expect("shown");
        (item.allows_save, item.allows_forward)
    };
    let picture = image::RgbaImage::new(1, 1);
    let refused = |msg: i32| {
        let copied = live.copy_picture(item(msg), &picture);
        copied.is_err_and(|err| err.to_string().contains("restricted"))
    };
    assert_eq!(allows(5), (true, true));
    assert_eq!(allows(6), (false, true), "a paid post");
    assert!(refused(6));
    live.write_session(|s| {
        let user = s.user_mut(UserId(201)).expect("the chat");
        user.flags |= tg_data::UserFlags::NO_FORWARDS_PEER_ENABLED;
    });
    assert_eq!(allows(5), (false, false), "a protected chat");
    assert!(refused(5));
}
