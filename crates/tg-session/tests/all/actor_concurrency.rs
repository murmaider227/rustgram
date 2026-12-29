//! Session actor concurrency (TGB-2893, smoothness package A):
//! - no network request runs while the actor holds the `Session` write lock, so UI reads never
//!   wait for the server (`getDifference`, `getChannelDifference`, post-update reloads);
//! - history pages, sends, edits, deletes, typing and read receipts run beside the actor loop,
//!   so one slow request does not delay incoming updates;
//! - sends, edits and deletes still reach the server one at a time in the order asked for;
//! - pts / seq ordering and gap recovery are unchanged while requests are in flight;
//! - updates state writes are debounced, run off the actor and are flushed on shutdown.
//!
//! Timings printed with `--nocapture` are measured on the fake RPC below.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tg_api::{DcId, InvocationError, LoadDirection, RpcClient, SendOptions};
use tg_data::{ChangeEvent, FullMsgId, MsgId, PeerId, PersistedUpdatesState, Session, UserId};
use tg_session::{
    InMemoryUpdatesStateStore, SessionRuntime, SessionRuntimeConfig, UpdatesStateStore,
};
use tg_tl::{
    Deserializable, Identifiable, RemoteCall, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};
use tokio::sync::{RwLock, Semaphore, broadcast};

type RpcResponseQueue = VecDeque<Result<Vec<u8>, InvocationError>>;

struct GatedRpcInner {
    main_dc: AtomicI32,
    /// Constructor ids in call order.
    calls: Mutex<Vec<u32>>,
    /// The bytes of every request, in call order.
    requests: Mutex<Vec<Vec<u8>>>,
    queues: Mutex<HashMap<u32, RpcResponseQueue>>,
    /// Requests of a gated constructor wait for a permit before answering.
    gates: Mutex<HashMap<u32, Arc<Semaphore>>>,
    updates_tx: broadcast::Sender<tl_enums::Updates>,
    /// The runtime's session, to check the write lock at request time.
    session: OnceLock<Arc<RwLock<Session>>>,
    /// `(constructor, write lock held)` for every request made by the updates path.
    lock_probe: Mutex<Vec<(u32, bool)>>,
    in_flight: AtomicUsize,
}

#[derive(Clone)]
struct GatedRpc {
    inner: Arc<GatedRpcInner>,
}

/// Requests the actor awaits itself (the updates path): any of them made while the session
/// write lock is held would block UI reads for the whole round trip.
const PROBED: [u32; 4] = [
    tl_fns::updates::GetDifference::CONSTRUCTOR_ID,
    tl_fns::updates::GetChannelDifference::CONSTRUCTOR_ID,
    tl_fns::updates::GetState::CONSTRUCTOR_ID,
    tl_fns::messages::GetPinnedDialogs::CONSTRUCTOR_ID,
];

impl GatedRpc {
    fn new() -> Self {
        let (updates_tx, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(GatedRpcInner {
                main_dc: AtomicI32::new(2),
                calls: Mutex::new(Vec::new()),
                requests: Mutex::new(Vec::new()),
                queues: Mutex::new(HashMap::new()),
                gates: Mutex::new(HashMap::new()),
                updates_tx,
                session: OnceLock::new(),
                lock_probe: Mutex::new(Vec::new()),
                in_flight: AtomicUsize::new(0),
            }),
        }
    }

    fn attach_session(&self, session: &Arc<RwLock<Session>>) {
        let _ = self.inner.session.set(Arc::clone(session));
    }

    fn enqueue_ok<R>(&self, resp: &R::Return)
    where
        R: Identifiable + RemoteCall,
        R::Return: Serializable,
    {
        self.inner
            .queues
            .lock()
            .entry(R::CONSTRUCTOR_ID)
            .or_default()
            .push_back(Ok(resp.to_bytes()));
    }

    /// The next `R` request without a queued answer before it fails with this RPC error.
    fn enqueue_err<R: Identifiable>(&self, code: i32, name: &str) {
        self.inner
            .queues
            .lock()
            .entry(R::CONSTRUCTOR_ID)
            .or_default()
            .push_back(Err(InvocationError::Rpc(tg_api::RpcError {
                code,
                name: name.to_owned(),
                value: None,
            })));
    }

    /// The `R` requests sent so far.
    fn requests<R: Identifiable + Deserializable>(&self) -> Vec<R> {
        let requests = self.inner.requests.lock();
        requests
            .iter()
            .filter(|bytes| bytes.starts_with(&R::CONSTRUCTOR_ID.to_le_bytes()))
            .map(|bytes| R::from_bytes(bytes).expect("the request parses"))
            .collect()
    }

    /// Holds every `R` request until [`Self::open`] gives it a permit.
    fn gate<R: Identifiable>(&self) {
        self.inner
            .gates
            .lock()
            .insert(R::CONSTRUCTOR_ID, Arc::new(Semaphore::new(0)));
    }

    fn open<R: Identifiable>(&self, permits: usize) {
        if let Some(gate) = self.inner.gates.lock().get(&R::CONSTRUCTOR_ID) {
            gate.add_permits(permits);
        }
    }

    fn calls(&self) -> Vec<u32> {
        self.inner.calls.lock().clone()
    }

    fn count<R: Identifiable>(&self) -> usize {
        self.calls()
            .into_iter()
            .filter(|&c| c == R::CONSTRUCTOR_ID)
            .count()
    }

    fn lock_probe(&self) -> Vec<(u32, bool)> {
        self.inner.lock_probe.lock().clone()
    }

    fn push_update(&self, updates: tl_enums::Updates) {
        let _ = self.inner.updates_tx.send(updates);
    }
}

impl RpcClient for GatedRpc {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        let bytes = req.to_bytes();
        let ctor = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        self.inner.calls.lock().push(ctor);
        self.inner.requests.lock().push(bytes.clone());
        if PROBED.contains(&ctor)
            && let Some(session) = self.inner.session.get()
        {
            let locked = session.try_read().is_err();
            self.inner.lock_probe.lock().push((ctor, locked));
        }
        self.inner.in_flight.fetch_add(1, Ordering::SeqCst);
        let gate = self.inner.gates.lock().get(&ctor).cloned();
        if let Some(gate) = gate
            && let Ok(permit) = gate.acquire().await
        {
            permit.forget();
        }
        self.inner.in_flight.fetch_sub(1, Ordering::SeqCst);
        let next = self
            .inner
            .queues
            .lock()
            .get_mut(&ctor)
            .and_then(VecDeque::pop_front);
        let resp_bytes = match next {
            Some(res) => res?,
            None => {
                let name = tg_tl::from_constructor_id(ctor).unwrap_or("unknown");
                return Err(InvocationError::Transport(format!(
                    "no queued response for {name} (0x{ctor:08x})"
                )));
            }
        };
        R::Return::from_bytes(&resp_bytes).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    fn main_dc_id(&self) -> DcId {
        self.inner.main_dc.load(Ordering::SeqCst)
    }

    fn set_main_dc_id(&self, dc_id: DcId) {
        self.inner.main_dc.store(dc_id, Ordering::SeqCst);
    }

    fn subscribe_updates(&self) -> Option<broadcast::Receiver<tl_enums::Updates>> {
        Some(self.inner.updates_tx.subscribe())
    }
}

fn synthetic_user(id: i64, first_name: &str, is_self: bool) -> tl_types::User {
    tl_types::User {
        self_: is_self,
        contact: !is_self,
        mutual_contact: false,
        deleted: false,
        bot: false,
        bot_chat_history: false,
        bot_nochats: false,
        verified: false,
        restricted: false,
        min: false,
        bot_inline_geo: false,
        support: false,
        scam: false,
        apply_min_photo: false,
        fake: false,
        bot_attach_menu: false,
        premium: false,
        attach_menu_enabled: false,
        bot_can_edit: false,
        close_friend: false,
        stories_hidden: false,
        stories_unavailable: true,
        contact_require_premium: false,
        bot_business: false,
        bot_has_main_app: false,
        bot_forum_view: false,
        bot_forum_can_manage_topics: false,
        bot_can_manage_bots: false,
        bot_forum_sidebar: false,
        bot_guard: false,
        bot_guestchat: false,
        id,
        access_hash: Some(id * 100),
        first_name: Some(first_name.to_owned()),
        last_name: Some("Synthetic".to_owned()),
        username: Some(format!("user_{id}")),
        phone: Some(format!("999000{id}")),
        photo: None,
        status: None,
        bot_info_version: None,
        restriction_reason: None,
        bot_inline_placeholder: None,
        lang_code: None,
        emoji_status: None,
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        bot_active_users: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_community_id: None,
    }
}

fn synthetic_msg(peer: tl_enums::Peer, id: i32, date: i32, text: &str) -> tl_enums::Message {
    tl_enums::Message::Message(tl_types::Message {
        out: false,
        mentioned: false,
        media_unread: false,
        silent: false,
        post: false,
        from_scheduled: false,
        legacy: false,
        edit_hide: false,
        pinned: false,
        noforwards: false,
        invert_media: false,
        offline: false,
        video_processing_pending: false,
        paid_suggested_post_stars: false,
        paid_suggested_post_ton: false,
        id,
        from_id: Some(peer.clone()),
        from_boosts_applied: None,
        from_rank: None,
        peer_id: peer,
        saved_peer_id: None,
        fwd_from: None,
        via_bot_id: None,
        via_business_bot_id: None,
        guestchat_via_from: None,
        reply_to: None,
        date,
        message: text.to_owned(),
        media: None,
        reply_markup: None,
        entities: None,
        views: None,
        forwards: None,
        replies: None,
        edit_date: None,
        post_author: None,
        grouped_id: None,
        reactions: None,
        restriction_reason: None,
        ttl_period: None,
        quick_reply_shortcut_id: None,
        effect: None,
        factcheck: None,
        report_delivery_until_date: None,
        paid_message_stars: None,
        suggested_post: None,
        schedule_repeat_period: None,
        summary_from_language: None,
        rich_message: None,
    })
}

const SELF_UID: i64 = 700_001;
const PEER_UID: i64 = 700_002;
const OTHER_UID: i64 = 700_003;

fn tl_state(pts: i32, date: i32, seq: i32) -> tl_types::updates::State {
    tl_types::updates::State {
        pts,
        qts: 0,
        date,
        seq,
        unread_count: 0,
    }
}

fn user_peer(uid: i64) -> tl_enums::Peer {
    tl_enums::Peer::User(tl_types::PeerUser { user_id: uid })
}

fn short_message(id: i32, pts: i32, text: &str) -> tl_enums::Updates {
    tl_enums::Updates::UpdateShortMessage(tl_types::UpdateShortMessage {
        out: false,
        mentioned: false,
        media_unread: false,
        silent: false,
        id,
        user_id: PEER_UID,
        message: text.into(),
        pts,
        pts_count: 1,
        date: 1_750_000_000 + id,
        fwd_from: None,
        via_bot_id: None,
        reply_to: None,
        entities: None,
        ttl_period: None,
    })
}

fn difference(
    messages: Vec<tl_enums::Message>,
    pts: i32,
    seq: i32,
) -> tl_enums::updates::Difference {
    tl_enums::updates::Difference::Difference(tl_types::updates::Difference {
        topics: None,
        new_messages: messages,
        new_encrypted_messages: Vec::new(),
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        state: tl_enums::updates::State::State(tl_state(pts, 1_750_000_500, seq)),
    })
}

fn history_page(peer_uid: i64, ids: &[i32]) -> tl_enums::messages::Messages {
    tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
        messages: ids
            .iter()
            .rev()
            .map(|&id| synthetic_msg(user_peer(peer_uid), id, 1_749_000_000 + id, "old"))
            .collect(),
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

fn sent(id: i32, pts: i32) -> tl_enums::Updates {
    tl_enums::Updates::UpdateShortSentMessage(tl_types::UpdateShortSentMessage {
        out: true,
        id,
        pts,
        pts_count: 1,
        date: 1_750_000_900,
        media: None,
        entities: None,
        ttl_period: None,
    })
}

fn affected(pts: i32) -> tl_enums::messages::AffectedMessages {
    tl_enums::messages::AffectedMessages::AffectedMessages(tl_types::messages::AffectedMessages {
        pts,
        pts_count: 1,
    })
}

fn peer(uid: i64) -> PeerId {
    PeerId::from_user(UserId::from_tl(uid))
}

type Rt = Arc<SessionRuntime<GatedRpc>>;

/// Starts a runtime on the current test runtime with `updates.getState` -> `pts = 100`, the
/// two test users known and the fake RPC watching the session lock.
async fn start(store: Option<Arc<dyn UpdatesStateStore>>) -> (GatedRpc, Rt) {
    let rpc = GatedRpc::new();
    rpc.enqueue_ok::<tl_fns::updates::GetState>(&tl_enums::updates::State::State(tl_state(
        100,
        1_750_000_000,
        1,
    )));
    let mut cfg = SessionRuntimeConfig {
        init_updates_state: true,
        run_get_difference_on_start: false,
        load_initial_dialogs: false,
        fetch_self_user_on_start: false,
        idle_ping_enabled: false,
        ..SessionRuntimeConfig::default()
    };
    if let Some(store) = store {
        cfg = cfg.with_updates_state_store(store);
    }
    let rt = SessionRuntime::start_on(
        UserId::from_tl(SELF_UID),
        rpc.clone(),
        tokio::runtime::Handle::current(),
        cfg,
    )
    .expect("start runtime");
    {
        let mut s = rt.session().write().await;
        for (uid, name) in [(PEER_UID, "PeerOne"), (OTHER_UID, "PeerTwo")] {
            tg_api::convert::apply_tl_user(
                &mut s,
                &tl_enums::User::User(synthetic_user(uid, name, false)),
            );
        }
    }
    // The probe watches the lock only from here: this fixture's own write above (held, or
    // queued behind the runtime's startup read) made the startup `updates.getState` look like
    // a request under the lock on a slow runner (TGB-3133). The runtime never holds the lock
    // across a request; every request after this point is checked.
    rpc.attach_session(rt.session());
    rt.wait_ready().await.expect("ready");
    (rpc, Arc::new(rt))
}

async fn wait_until(what: &str, timeout: Duration, mut cond: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !cond().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn has_message(rt: &Rt, peer_uid: i64, id: i64) -> bool {
    rt.session()
        .read()
        .await
        .message(FullMsgId::new(peer(peer_uid), MsgId(id)))
        .is_some()
}

async fn pts(rt: &Rt) -> i32 {
    rt.persisted_updates_state().await.expect("state").pts
}

fn assert_no_request_under_lock(rpc: &GatedRpc) {
    let probe = rpc.lock_probe();
    assert!(!probe.is_empty(), "the updates path made no probed request");
    let locked: Vec<_> = probe.iter().filter(|(_, locked)| *locked).collect();
    assert!(
        locked.is_empty(),
        "requests made while the session write lock was held: {locked:?}"
    );
}

async fn shutdown(rt: Rt) {
    match Arc::try_unwrap(rt) {
        Ok(rt) => rt.shutdown_async().await,
        Err(_) => panic!("runtime still shared at shutdown"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_difference_leaves_the_session_readable() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::updates::GetDifference>();
    rpc.enqueue_ok::<tl_fns::updates::GetDifference>(&difference(
        vec![synthetic_msg(
            user_peer(PEER_UID),
            101,
            1_750_000_101,
            "caught up",
        )],
        101,
        2,
    ));

    let reconnect = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move { rt.on_reconnect().await }
    });
    wait_until(
        "getDifference in flight",
        Duration::from_secs(2),
        async || rpc.count::<tl_fns::updates::GetDifference>() == 1,
    )
    .await;

    // A UI read while the server has not answered: before this change it waited for the whole
    // round trip (the actor held the write lock across `getDifference`).
    let started = Instant::now();
    let read = tokio::time::timeout(Duration::from_millis(500), rt.session().read()).await;
    let waited = started.elapsed();
    assert!(read.is_ok(), "UI read blocked behind getDifference");
    drop(read);
    println!("measured: UI read during an unanswered getDifference took {waited:?}");

    rpc.open::<tl_fns::updates::GetDifference>(1);
    reconnect
        .await
        .expect("join")
        .expect("on_reconnect succeeds");
    assert!(has_message(&rt, PEER_UID, 101).await);
    assert_eq!(pts(&rt).await, 101);
    assert_no_request_under_lock(&rpc);
    shutdown(rt).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_history_page_does_not_delay_incoming_updates() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::messages::GetHistory>();
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&history_page(OTHER_UID, &[1, 2, 3]));

    let history = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            rt.open_history(peer(OTHER_UID), MsgId(0), LoadDirection::Before)
                .await
        }
    });
    wait_until("getHistory in flight", Duration::from_secs(2), async || {
        rpc.count::<tl_fns::messages::GetHistory>() == 1
    })
    .await;

    // The same page asked again while in flight is deduplicated, as before.
    let dup = rt
        .open_history(peer(OTHER_UID), MsgId(0), LoadDirection::Before)
        .await
        .expect("dedup answer");
    assert!(
        dup.is_none(),
        "duplicate history request should answer None"
    );

    let pushed = Instant::now();
    rpc.push_update(short_message(101, 101, "live"));
    wait_until(
        "update applied while history is in flight",
        Duration::from_secs(2),
        async || has_message(&rt, PEER_UID, 101).await,
    )
    .await;
    println!(
        "measured: update applied {:?} after push while getHistory was unanswered",
        pushed.elapsed()
    );
    assert!(!history.is_finished(), "history must still be in flight");
    assert_eq!(pts(&rt).await, 101);

    rpc.open::<tl_fns::messages::GetHistory>(1);
    let slice = history
        .await
        .expect("join")
        .expect("history ok")
        .expect("history slice");
    assert_eq!(slice.message_ids.len(), 3);
    for id in 1..=3 {
        assert!(
            has_message(&rt, OTHER_UID, id).await,
            "history message {id}"
        );
    }
    // A finished request no longer blocks a new one for the same page.
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&history_page(OTHER_UID, &[1, 2, 3]));
    rpc.open::<tl_fns::messages::GetHistory>(1);
    assert!(
        rt.open_history(peer(OTHER_UID), MsgId(0), LoadDirection::Before)
            .await
            .expect("second page")
            .is_some()
    );
    shutdown(rt).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gap_recovery_runs_while_requests_are_in_flight_without_losing_updates() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::messages::GetHistory>();
    rpc.gate::<tl_fns::messages::SendMessage>();
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&history_page(OTHER_UID, &[5, 6]));
    rpc.enqueue_ok::<tl_fns::messages::SendMessage>(&sent(110, 106));
    // The gap at pts 104 (102 and 103 missing) is recovered by getDifference.
    rpc.enqueue_ok::<tl_fns::updates::GetDifference>(&difference(
        vec![
            synthetic_msg(user_peer(PEER_UID), 102, 1_750_000_102, "gap 102"),
            synthetic_msg(user_peer(PEER_UID), 103, 1_750_000_103, "gap 103"),
            synthetic_msg(user_peer(PEER_UID), 104, 1_750_000_104, "gap 104"),
        ],
        104,
        2,
    ));

    let history = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            rt.open_history(peer(OTHER_UID), MsgId(0), LoadDirection::Before)
                .await
        }
    });
    let send = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            rt.send_message(peer(OTHER_UID), "hello", SendOptions::default())
                .await
        }
    });
    wait_until(
        "history and send in flight",
        Duration::from_secs(2),
        async || {
            rpc.count::<tl_fns::messages::GetHistory>() == 1
                && rpc.count::<tl_fns::messages::SendMessage>() == 1
        },
    )
    .await;

    rpc.push_update(short_message(101, 101, "in order"));
    rpc.push_update(short_message(104, 104, "after a gap"));
    rpc.push_update(tl_enums::Updates::TooLong);
    wait_until("gap recovered", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 104).await
    })
    .await;
    for id in 101..=104 {
        assert!(has_message(&rt, PEER_UID, id).await, "message {id} lost");
    }
    assert_eq!(pts(&rt).await, 104);
    let diffs = rpc.count::<tl_fns::updates::GetDifference>();
    assert_eq!(diffs, 1, "one getDifference for the gap");
    assert!(!history.is_finished() && !send.is_finished());

    // The send answers after the difference: its pts (106 = 104 + 1 + an unseen 105) is a
    // gap of its own and must wait like any other, not be applied out of order.
    rpc.enqueue_ok::<tl_fns::updates::GetDifference>(&difference(
        vec![synthetic_msg(
            user_peer(PEER_UID),
            105,
            1_750_000_105,
            "gap 105",
        )],
        106,
        3,
    ));
    rpc.open::<tl_fns::messages::SendMessage>(1);
    rpc.open::<tl_fns::messages::GetHistory>(1);
    let outcome = send.await.expect("join").expect("send ok");
    assert_eq!(outcome.messages.len(), 1);
    history
        .await
        .expect("join")
        .expect("history ok")
        .expect("slice");
    wait_until(
        "send's pts gap recovered",
        Duration::from_secs(4),
        async || pts(&rt).await == 106,
    )
    .await;
    assert!(has_message(&rt, PEER_UID, 105).await);
    assert!(
        has_message(&rt, OTHER_UID, 110).await,
        "sent message promoted to its server id"
    );
    assert!(has_message(&rt, OTHER_UID, 5).await && has_message(&rt, OTHER_UID, 6).await);
    assert_no_request_under_lock(&rpc);
    shutdown(rt).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_edits_and_deletes_reach_the_server_in_order() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::messages::SendMessage>();
    rpc.enqueue_ok::<tl_fns::messages::SendMessage>(&sent(201, 102));
    rpc.enqueue_ok::<tl_fns::messages::DeleteMessages>(&affected(103));
    rpc.enqueue_ok::<tl_fns::messages::SendMessage>(&sent(202, 104));

    let first = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            rt.send_message(peer(OTHER_UID), "first", SendOptions::default())
                .await
        }
    });
    wait_until("first send in flight", Duration::from_secs(2), async || {
        rpc.count::<tl_fns::messages::SendMessage>() == 1
    })
    .await;
    // The delete is queued before the second send is even created: two separately spawned
    // tasks reached the command channel in either order (TGB-3133), which the runtime then
    // kept, as it should.
    let (queued_tx, queued_rx) = tokio::sync::oneshot::channel();
    let delete = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            let mut delete =
                std::pin::pin!(rt.delete_messages(peer(OTHER_UID), vec![MsgId(7)], true));
            // The first poll sends the command; the answer comes later.
            let first_poll =
                std::future::poll_fn(|cx| std::task::Poll::Ready(delete.as_mut().poll(cx))).await;
            let _ = queued_tx.send(());
            match first_poll {
                std::task::Poll::Ready(res) => res,
                std::task::Poll::Pending => delete.await,
            }
        }
    });
    queued_rx.await.expect("delete queued");
    let second = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move {
            rt.send_message(peer(OTHER_UID), "second", SendOptions::default())
                .await
        }
    });
    // Commands are queued behind the first send; updates still flow meanwhile.
    rpc.push_update(short_message(150, 101, "while sending"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rpc.count::<tl_fns::messages::SendMessage>(), 1);
    assert_eq!(rpc.count::<tl_fns::messages::DeleteMessages>(), 0);

    rpc.open::<tl_fns::messages::SendMessage>(2);
    first.await.expect("join").expect("first send");
    delete.await.expect("join").expect("delete");
    second.await.expect("join").expect("second send");

    let order: Vec<u32> = rpc
        .calls()
        .into_iter()
        .filter(|&c| {
            c == tl_fns::messages::SendMessage::CONSTRUCTOR_ID
                || c == tl_fns::messages::DeleteMessages::CONSTRUCTOR_ID
        })
        .collect();
    assert_eq!(
        order,
        vec![
            tl_fns::messages::SendMessage::CONSTRUCTOR_ID,
            tl_fns::messages::DeleteMessages::CONSTRUCTOR_ID,
            tl_fns::messages::SendMessage::CONSTRUCTOR_ID,
        ]
    );
    assert!(has_message(&rt, OTHER_UID, 201).await && has_message(&rt, OTHER_UID, 202).await);
    assert!(has_message(&rt, PEER_UID, 150).await);
    shutdown(rt).await;
}

/// A store whose writes take `delay`, counting them.
struct SlowStore {
    inner: InMemoryUpdatesStateStore,
    delay: Duration,
    saves: AtomicUsize,
}

impl UpdatesStateStore for SlowStore {
    fn load(&self) -> tg_session::Result<Option<PersistedUpdatesState>> {
        self.inner.load()
    }

    fn save(&self, state: &PersistedUpdatesState) -> tg_session::Result<()> {
        std::thread::sleep(self.delay);
        self.saves.fetch_add(1, Ordering::SeqCst);
        self.inner.save(state)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn state_writes_are_debounced_off_the_actor_and_flushed_on_shutdown() {
    let store = Arc::new(SlowStore {
        inner: InMemoryUpdatesStateStore::new(),
        delay: Duration::from_millis(50),
        saves: AtomicUsize::new(0),
    });
    let (rpc, rt) = start(Some(store.clone() as Arc<dyn UpdatesStateStore>)).await;
    let mut changes = rt.subscribe_changes();

    const COUNT: i32 = 40;
    let started = Instant::now();
    for i in 1..=COUNT {
        rpc.push_update(short_message(1_000 + i, 100 + i, "burst"));
    }
    let last = FullMsgId::new(peer(PEER_UID), MsgId(i64::from(1_000 + COUNT)));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, changes.recv()).await {
            Ok(Ok(ChangeEvent::MessageUpdated { id, .. })) if id == last => break,
            Ok(_) => {}
            Err(_) => panic!("burst not applied"),
        }
    }
    let applied_in = started.elapsed();
    println!(
        "measured: {COUNT} updates applied in {applied_in:?} with a 50 ms store write \
         ({} writes so far; one synchronous write per update would block the actor >= {:?})",
        store.saves.load(Ordering::SeqCst),
        Duration::from_millis(50) * COUNT as u32,
    );
    assert!(
        applied_in < Duration::from_millis(50) * (COUNT as u32) / 2,
        "the store write is still on the actor path"
    );
    assert_eq!(pts(&rt).await, 100 + COUNT);

    shutdown(rt).await;
    let saves = store.saves.load(Ordering::SeqCst);
    assert!(
        (1..=3).contains(&saves),
        "expected the burst to be coalesced into a few writes, got {saves}"
    );
    assert_eq!(
        store.inner.snapshot().map(|s| s.pts),
        Some(100 + COUNT),
        "shutdown must write the newest state"
    );
}

// ---------------------------------------------------------------------------------------------
// TGB-2898: a folder edited during the session requests the chats it now includes.
// ---------------------------------------------------------------------------------------------

fn tl_folder(id: i32, include: &[i64]) -> tl_enums::DialogFilter {
    tl_enums::DialogFilter::DialogFilter(tl_types::DialogFilter {
        contacts: false,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: false,
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: true,
        title_noanimate: false,
        id,
        title: tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
            text: "Work".to_owned(),
            entities: Vec::new(),
        }),
        emoticon: None,
        color: None,
        pinned_peers: Vec::new(),
        include_peers: include
            .iter()
            .map(|&uid| {
                tl_enums::InputPeer::User(tl_types::InputPeerUser {
                    user_id: uid,
                    access_hash: uid * 7,
                })
            })
            .collect(),
        exclude_peers: Vec::new(),
    })
}

fn peer_dialog(uid: i64) -> tl_enums::Dialog {
    tl_enums::Dialog::Dialog(tl_types::Dialog {
        spam: false,
        pinned: false,
        unread_mark: false,
        view_forum_as_messages: false,
        peer: user_peer(uid),
        top_message: 5,
        read_inbox_max_id: 5,
        read_outbox_max_id: 5,
        unread_count: 0,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        notify_settings: tl_enums::PeerNotifySettings::PeerNotifySettings(
            tl_types::PeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: None,
                ios_sound: None,
                android_sound: None,
                other_sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_ios_sound: None,
                stories_android_sound: None,
                stories_other_sound: None,
            },
        ),
        pts: None,
        draft: None,
        folder_id: None,
        ttl_period: None,
    })
}

async fn folder_known(rt: &Rt, uid: i64) -> bool {
    rt.session()
        .read()
        .await
        .history(peer(uid))
        .is_some_and(|h| h.folder_known())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_edited_during_the_session_requests_the_chats_it_now_includes() {
    let (rpc, rt) = start(None).await;
    // The chat list is loaded and the folders the session started with went to the loader.
    let start_filters = tl_types::messages::DialogFilters {
        tags_enabled: false,
        filters: vec![tl_folder(2, &[])],
    };
    {
        let mut s = rt.session().write().await;
        s.set_folder_loaded(0, true);
        let parsed = start_filters
            .filters
            .iter()
            .filter_map(|f| tg_api::convert::dialog_filter_from_tl(f, None))
            .collect();
        s.sync_filters_from_list(parsed, false);
    }
    assert!(
        !rt.load_filter_exceptions(Some(start_filters))
            .await
            .expect("exceptions"),
        "the empty folder needs no chat"
    );
    assert_eq!(rpc.count::<tl_fns::messages::GetPeerDialogs>(), 0);

    rpc.enqueue_ok::<tl_fns::messages::GetPeerDialogs>(
        &tl_enums::messages::PeerDialogs::PeerDialogs(tl_types::messages::PeerDialogs {
            topics: None,
            dialogs: vec![peer_dialog(OTHER_UID)],
            messages: vec![synthetic_msg(user_peer(OTHER_UID), 5, 1_749_999_000, "hi")],
            chats: Vec::new(),
            users: vec![tl_enums::User::User(synthetic_user(
                OTHER_UID, "PeerTwo", false,
            ))],
            state: tl_enums::updates::State::State(tl_state(100, 1_750_000_000, 1)),
        }),
    );
    // Another device adds a chat this client has no dialog entry for to the folder.
    rpc.push_update(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::DialogFilter(tl_types::UpdateDialogFilter {
            id: 2,
            filter: Some(tl_folder(2, &[OTHER_UID])),
        }),
        date: 1_750_000_010,
    }));

    wait_until(
        "messages.getPeerDialogs for the folder's new chat",
        Duration::from_secs(5),
        async || rpc.count::<tl_fns::messages::GetPeerDialogs>() == 1,
    )
    .await;
    wait_until(
        "the new chat's folder is known",
        Duration::from_secs(5),
        async || folder_known(&rt, OTHER_UID).await,
    )
    .await;
    // The same folder state again requests nothing more.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rpc.count::<tl_fns::messages::GetPeerDialogs>(), 1);
    shutdown(rt).await;
}

// ---------------------------------------------------------------------------------------------
// TGB-2899 / TGB-2917: chat-list pages and presence updates run beside the actor loop.
// ---------------------------------------------------------------------------------------------

/// A 500-chat page held by the server while an update arrives and another command is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dialogs_page_in_flight_does_not_hold_updates_or_commands() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::messages::GetDialogs>();
    rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&tl_enums::messages::Dialogs::Slice(
        tl_types::messages::DialogsSlice {
            topics: None,
            count: 1_000,
            dialogs: vec![peer_dialog(OTHER_UID)],
            messages: vec![synthetic_msg(user_peer(OTHER_UID), 5, 1_749_999_000, "hi")],
            chats: Vec::new(),
            users: vec![tl_enums::User::User(synthetic_user(
                OTHER_UID, "PeerTwo", false,
            ))],
        },
    ));
    rpc.enqueue_ok::<tl_fns::messages::GetPinnedDialogs>(
        &tl_enums::messages::PeerDialogs::PeerDialogs(tl_types::messages::PeerDialogs {
            topics: None,
            dialogs: Vec::new(),
            messages: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
            state: tl_enums::updates::State::State(tl_state(100, 1_750_000_000, 1)),
        }),
    );

    let page = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move { rt.load_dialogs_page(0).await }
    });
    wait_until("getDialogs in flight", Duration::from_secs(2), async || {
        rpc.count::<tl_fns::messages::GetDialogs>() == 1
    })
    .await;

    // Before TGB-2899 the actor awaited the page: the update and the snapshot waited for it.
    let started = Instant::now();
    rpc.push_update(short_message(101, 101, "while the page loads"));
    wait_until(
        "the update applied while the page is in flight",
        Duration::from_secs(2),
        async || has_message(&rt, PEER_UID, 101).await,
    )
    .await;
    let snapshot = tokio::time::timeout(Duration::from_secs(2), rt.snapshot(10)).await;
    assert!(snapshot.is_ok(), "a command waited behind the dialogs page");
    println!(
        "measured: update + command answered after {:?} while getDialogs was held",
        started.elapsed()
    );
    // A second request for the same folder while the page is on its way waits for it and then
    // gets the next page, as when the loop ran them one after another.
    let second = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move { rt.load_dialogs_page(0).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(rpc.count::<tl_fns::messages::GetDialogs>(), 1);
    rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&tl_enums::messages::Dialogs::Slice(
        tl_types::messages::DialogsSlice {
            topics: None,
            count: 1_000,
            dialogs: Vec::new(),
            messages: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));

    rpc.open::<tl_fns::messages::GetDialogs>(2);
    let page = page
        .await
        .expect("join")
        .expect("page")
        .expect("a page arrived");
    assert_eq!(page.dialogs.len(), 1);
    assert!(folder_known(&rt, OTHER_UID).await, "the page is applied");
    let second = second
        .await
        .expect("join")
        .expect("second page")
        .expect("the next page arrived");
    assert!(second.dialogs.is_empty());
    assert_eq!(rpc.count::<tl_fns::messages::GetDialogs>(), 2);
    shutdown(rt).await;
}

/// `account.updateStatus` held by the server while an update arrives (TGB-2917).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_presence_update_in_flight_does_not_hold_updates() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::account::UpdateStatus>();
    rpc.enqueue_ok::<tl_fns::account::UpdateStatus>(&true);

    let presence = tokio::spawn({
        let rt = Arc::clone(&rt);
        async move { rt.update_presence(true, 0).await }
    });
    wait_until(
        "account.updateStatus in flight",
        Duration::from_secs(2),
        async || rpc.count::<tl_fns::account::UpdateStatus>() == 1,
    )
    .await;

    rpc.push_update(short_message(101, 101, "while the status is sent"));
    wait_until(
        "the update applied while updateStatus is in flight",
        Duration::from_secs(2),
        async || has_message(&rt, PEER_UID, 101).await,
    )
    .await;

    rpc.open::<tl_fns::account::UpdateStatus>(1);
    let result = presence.await.expect("join").expect("presence");
    assert!(result.sent && result.online);
    shutdown(rt).await;
}

// ---------------------------------------------------------------------------------------------
// TGB-3442: `updates.getDifference` and `updates.getChannelDifference` run beside the loop.
// ---------------------------------------------------------------------------------------------

type GetDifference = tl_fns::updates::GetDifference;
type GetChannelDifference = tl_fns::updates::GetChannelDifference;

const CHANNEL: i64 = 909;

fn channel_id() -> tg_data::ChannelId {
    tg_data::ChannelId::from_tl(CHANNEL)
}

fn channel_peer() -> PeerId {
    PeerId::from_channel(channel_id())
}

fn synthetic_channel(id: i64, title: &str) -> tl_types::Channel {
    tl_types::Channel {
        creator: false,
        left: false,
        broadcast: false,
        verified: false,
        megagroup: true,
        restricted: false,
        signatures: false,
        min: false,
        scam: false,
        has_link: false,
        has_geo: false,
        slowmode_enabled: false,
        call_active: false,
        call_not_empty: false,
        fake: false,
        gigagroup: false,
        noforwards: false,
        join_to_send: false,
        join_request: false,
        forum: false,
        stories_hidden: false,
        stories_hidden_min: false,
        stories_unavailable: true,
        signature_profiles: false,
        autotranslation: false,
        broadcast_messages_allowed: false,
        monoforum: false,
        forum_tabs: false,
        forum_sidebar: false,
        in_news: false,
        id,
        access_hash: Some(id * 100),
        title: title.to_owned(),
        username: Some(format!("chan_{id}")),
        photo: tl_enums::ChatPhoto::Empty,
        date: 1_750_000_000,
        restriction_reason: None,
        admin_rights: None,
        banned_rights: None,
        default_banned_rights: None,
        participants_count: Some(10),
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        emoji_status: None,
        level: None,
        subscription_until_date: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_community_id: None,
        linked_monoforum_id: None,
        pinned_msg_id: None,
    }
}

fn channel_msg(id: i32, text: &str) -> tl_enums::Message {
    let mut msg = synthetic_msg(
        tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: CHANNEL,
        }),
        id,
        1_750_000_000 + id,
        text,
    );
    if let tl_enums::Message::Message(m) = &mut msg {
        m.from_id = Some(user_peer(PEER_UID));
    }
    msg
}

fn batch(updates: Vec<tl_enums::Update>, seq: i32) -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_750_000_600,
        seq,
    })
}

fn new_channel_message(id: i32, pts: i32) -> tl_enums::Update {
    tl_enums::Update::NewChannelMessage(tl_types::UpdateNewChannelMessage {
        message: channel_msg(id, "live"),
        pts,
        pts_count: 1,
    })
}

fn channel_difference(
    ids: &[i32],
    pts: i32,
    is_final: bool,
) -> tl_enums::updates::ChannelDifference {
    tl_enums::updates::ChannelDifference::ChannelDifference(tl_types::updates::ChannelDifference {
        r#final: is_final,
        pts,
        timeout: Some(3_600),
        new_messages: ids.iter().map(|&id| channel_msg(id, "missed")).collect(),
        topics: None,
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

fn difference_slice(ids: &[i32], pts: i32) -> tl_enums::updates::Difference {
    tl_enums::updates::Difference::Slice(tl_types::updates::DifferenceSlice {
        topics: None,
        new_messages: missed(ids),
        new_encrypted_messages: Vec::new(),
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        intermediate_state: tl_enums::updates::State::State(tl_state(pts, 1_750_000_400, 1)),
    })
}

fn missed(ids: &[i32]) -> Vec<tl_enums::Message> {
    ids.iter()
        .map(|&id| synthetic_msg(user_peer(PEER_UID), id, 1_750_000_000 + id, "missed"))
        .collect()
}

/// How the tests below start a runtime.
#[derive(Default)]
struct Setup {
    store: Option<Arc<dyn UpdatesStateStore>>,
    saved: Option<PersistedUpdatesState>,
    new_session_rx: Option<broadcast::Receiver<i32>>,
}

impl Setup {
    /// Like [`start`], with the test channel known at `pts = 50` and without waiting until the
    /// runtime is ready.
    async fn start(self, rpc: &GatedRpc) -> Rt {
        if self.saved.is_none() {
            rpc.enqueue_ok::<tl_fns::updates::GetState>(&tl_enums::updates::State::State(
                tl_state(100, 1_750_000_000, 1),
            ));
        }
        let mut cfg = SessionRuntimeConfig {
            init_updates_state: true,
            run_get_difference_on_start: false,
            load_initial_dialogs: false,
            fetch_self_user_on_start: false,
            idle_ping_enabled: false,
            initial_updates_state: self.saved,
            ..SessionRuntimeConfig::default()
        }
        .with_tick_interval(Duration::from_millis(20));
        if let Some(store) = self.store {
            cfg = cfg.with_updates_state_store(store);
        }
        let rt = SessionRuntime::start_with_new_session_on(
            UserId::from_tl(SELF_UID),
            rpc.clone(),
            self.new_session_rx,
            None,
            tokio::runtime::Handle::current(),
            cfg,
        )
        .expect("start runtime");
        {
            let mut s = rt.session().write().await;
            for (uid, name) in [(PEER_UID, "PeerOne"), (OTHER_UID, "PeerTwo")] {
                tg_api::convert::apply_tl_user(
                    &mut s,
                    &tl_enums::User::User(synthetic_user(uid, name, false)),
                );
            }
            tg_api::convert::apply_tl_chat(
                &mut s,
                &tl_enums::Chat::Channel(synthetic_channel(CHANNEL, "Group")),
            );
        }
        Arc::new(rt)
    }

    async fn start_ready(self) -> (GatedRpc, Rt) {
        let rpc = GatedRpc::new();
        let rt = self.start(&rpc).await;
        rt.wait_ready().await.expect("ready");
        rt.init_channel_pts(channel_id(), 50).await.expect("pts");
        rpc.attach_session(rt.session());
        (rpc, rt)
    }
}

async fn wait_for_calls<R: Identifiable>(rpc: &GatedRpc, count: usize) {
    wait_until("the request", Duration::from_secs(5), async || {
        rpc.count::<R>() == count
    })
    .await;
}

/// What a person does: opens a chat, sends a message, reads. All of it must be answered while
/// the server is silent with something else.
async fn chats_work(rpc: &GatedRpc, rt: &Rt, sent_id: i32, sent_pts: i32) {
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&history_page(OTHER_UID, &[1, 2, 3]));
    rpc.enqueue_ok::<tl_fns::messages::SendMessage>(&sent(sent_id, sent_pts));
    let limit = Duration::from_secs(3);
    let page = tokio::time::timeout(
        limit,
        rt.open_history(peer(OTHER_UID), MsgId(0), LoadDirection::Before),
    )
    .await
    .expect("the chat opens while the server is silent")
    .expect("history")
    .expect("a page");
    assert_eq!(page.message_ids.len(), 3);
    tokio::time::timeout(
        limit,
        rt.send_message(peer(OTHER_UID), "hello", SendOptions::default()),
    )
    .await
    .expect("the message is sent while the server is silent")
    .expect("sent");
    let session = rt.session().read().await;
    let msg = session
        .message(FullMsgId::new(peer(OTHER_UID), MsgId(i64::from(sent_id))))
        .expect("the sent message has its server id");
    assert!(
        !msg.flags.contains(tg_data::MessageFlags::BEING_SENT),
        "the clock on the sent message is gone"
    );
}

/// Until the loop has handled every update pushed so far.
async fn updates_taken(rpc: &GatedRpc, rt: &Rt) {
    wait_until(
        "the loop to take the updates",
        Duration::from_secs(5),
        async || rpc.inner.updates_tx.is_empty(),
    )
    .await;
    rt.persisted_updates_state()
        .await
        .expect("the loop goes on");
}

/// How often each message was announced as new.
fn new_messages(changes: &mut broadcast::Receiver<ChangeEvent>) -> HashMap<i64, usize> {
    let mut out = HashMap::new();
    while let Ok(event) = changes.try_recv() {
        if let ChangeEvent::MessageUpdated { id, flags } = event
            && flags.contains(tg_data::MessageUpdateFlags::NEW_ADDED)
            && id.msg.is_server()
        {
            *out.entry(id.msg.0).or_default() += 1;
        }
    }
    out
}

fn reconnect(rt: &Rt) -> tokio::task::JoinHandle<tg_session::Result<()>> {
    let rt = Arc::clone(rt);
    tokio::spawn(async move { rt.on_reconnect().await })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unanswered_difference_holds_back_neither_chats_nor_sending() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    // The sent message counts as pts 102: that waits for the difference, the message does not.
    chats_work(&rpc, &rt, 110, 102).await;
    assert_eq!(pts(&rt).await, 100, "nothing is confirmed yet");
    assert!(!sync.is_finished(), "who asked for the difference waits");

    rpc.open::<GetDifference>(1);
    sync.await.expect("join").expect("synced");
    assert!(has_message(&rt, PEER_UID, 101).await);
    wait_until("the kept pts", Duration::from_secs(2), async || {
        pts(&rt).await == 102
    })
    .await;
    assert_eq!(rpc.count::<GetDifference>(), 1, "nothing was missing");
    assert_no_request_under_lock(&rpc);
    shutdown(rt).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unanswered_channel_difference_holds_back_only_that_channel() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let mut changes = rt.subscribe_changes();
    rpc.gate::<GetChannelDifference>();
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[51, 52], 52, true));
    let too_long = |pts| {
        tl_enums::Update::ChannelTooLong(tl_types::UpdateChannelTooLong {
            channel_id: CHANNEL,
            pts,
            last_msg_id: None,
            last_msg_date: None,
        })
    };
    rpc.push_update(batch(vec![too_long(Some(52))], 0));
    wait_for_calls::<GetChannelDifference>(&rpc, 1).await;

    // The channel's own news wait (52 is in the difference as well); everything else goes on.
    rpc.push_update(batch(
        vec![
            new_channel_message(52, 52),
            new_channel_message(53, 53),
            too_long(Some(53)),
        ],
        0,
    ));
    rpc.push_update(short_message(101, 101, "from somebody else"));
    wait_until("the other chat", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 101).await
    })
    .await;
    chats_work(&rpc, &rt, 110, 102).await;
    let has = async |id| {
        rt.session()
            .read()
            .await
            .message(FullMsgId::new(channel_peer(), MsgId(id)))
            .is_some()
    };
    assert!(!has(53).await, "53 waits for 51 and 52");
    let state = rt.persisted_updates_state().await.expect("state");
    assert_eq!((state.pts, state.channel_pts[&channel_id()]), (102, 50));

    rpc.open::<GetChannelDifference>(1);
    wait_until("the channel", Duration::from_secs(3), async || {
        has(53).await
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let state = rt.persisted_updates_state().await.expect("state");
    assert_eq!(state.channel_pts[&channel_id()], 53);
    let added = new_messages(&mut changes);
    assert_eq!(
        [51, 52, 53].map(|id| added.get(&id).copied()),
        [Some(1); 3],
        "each message is applied once"
    );
    assert_eq!(
        rpc.count::<GetChannelDifference>(),
        1,
        "the second updateChannelTooLong named nothing new"
    );
    shutdown(rt).await;
}

/// The difference ends at 102. What arrived meanwhile starts at 102 and goes on to 104.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn updates_that_arrive_during_a_difference_are_applied_after_it_once_and_in_order() {
    let store = Arc::new(InMemoryUpdatesStateStore::new());
    let (rpc, rt) = Setup {
        store: Some(store.clone() as Arc<dyn UpdatesStateStore>),
        ..Setup::default()
    }
    .start_ready()
    .await;
    rt.session()
        .write()
        .await
        .set_history_unread_count(peer(PEER_UID), 0);
    let mut changes = rt.subscribe_changes();
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101, 102]), 102, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    for id in 102..=104 {
        rpc.push_update(short_message(id, id, "live"));
    }
    // The loop has seen them, and the state is saved at least once meanwhile.
    chats_work(&rpc, &rt, 110, 105).await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert!(!has_message(&rt, PEER_UID, 103).await, "103 waits");
    assert_eq!(
        store.snapshot().map(|s| s.pts),
        Some(100),
        "the saved state says what is applied"
    );

    rpc.open::<GetDifference>(1);
    sync.await.expect("join").expect("synced");
    wait_until("the kept updates", Duration::from_secs(2), async || {
        pts(&rt).await == 105
    })
    .await;
    let mut order = Vec::new();
    while let Ok(event) = changes.try_recv() {
        if let ChangeEvent::MessageUpdated { id, flags } = event
            && flags.contains(tg_data::MessageUpdateFlags::NEW_ADDED)
            && id.peer == peer(PEER_UID)
        {
            order.push(id.msg.0);
        }
    }
    assert_eq!(order, [101, 102, 103, 104], "once and in order");
    let unread = {
        let session = rt.session().read().await;
        session.history(peer(PEER_UID)).and_then(|h| h.unread_count)
    };
    assert_eq!(unread, Some(4));
    assert_eq!(rpc.count::<GetDifference>(), 1, "no gap was left");
    shutdown(rt).await;
    assert_eq!(store.snapshot().map(|s| s.pts), Some(105));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_difference_is_repeated_while_chats_work() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDifference>();
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    rpc.enqueue_ok::<GetDifference>(&difference_slice(&[101], 101));
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[102]), 102, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    chats_work(&rpc, &rt, 110, 104).await;

    rpc.open::<GetDifference>(1);
    assert!(
        sync.await.expect("join").is_err(),
        "who asked hears about the failure at once"
    );
    // Between the tries: kept as well, no difference will bring it before the next one.
    rpc.push_update(short_message(103, 103, "between the tries"));
    let started = Instant::now();
    wait_for_calls::<GetDifference>(&rpc, 2).await;
    assert!(
        started.elapsed() > Duration::from_millis(700),
        "the retry waits its second"
    );
    assert_eq!(pts(&rt).await, 100);
    rpc.open::<GetDifference>(3);
    wait_until("everything", Duration::from_secs(6), async || {
        pts(&rt).await == 104
    })
    .await;
    for id in 101..=103 {
        assert!(has_message(&rt, PEER_UID, id).await, "message {id} lost");
    }
    let asked: Vec<i32> = rpc
        .requests::<GetDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [100, 100, 100, 101]);
    shutdown(rt).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_difference_asked_for_during_another_runs_once_after_it() {
    let (new_session_tx, new_session_rx) = broadcast::channel(8);
    let (rpc, rt) = Setup {
        new_session_rx: Some(new_session_rx),
        ..Setup::default()
    }
    .start_ready()
    .await;
    rpc.gate::<GetDifference>();
    // `seq` 40 counts the updates of the session that is gone.
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 40));
    // The new session has no `seq` yet.
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[102]), 102, 0));
    let first = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    let _ = new_session_tx.send(2);
    rpc.push_update(tl_enums::Updates::TooLong);
    // The first poll queues the request: it is in front of everything that follows, so it cannot
    // reach the session late and ask for a third difference.
    let again = Arc::clone(&rt);
    let mut second = Box::pin(async move { again.on_reconnect().await });
    std::future::poll_fn(|cx| {
        assert!(second.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    let second = tokio::spawn(second);
    chats_work(&rpc, &rt, 110, 103).await;
    assert_eq!(rpc.count::<GetDifference>(), 1, "one at a time");

    rpc.open::<GetDifference>(1);
    wait_for_calls::<GetDifference>(&rpc, 2).await;
    assert!(
        !second.is_finished(),
        "the second caller waits for the repeat"
    );
    rpc.open::<GetDifference>(5);
    first.await.expect("join").expect("first");
    second.await.expect("join").expect("second");
    // The first batch of the new session.
    rpc.push_update(batch(
        vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: synthetic_msg(user_peer(PEER_UID), 104, 1_750_000_104, "new session"),
            pts: 104,
            pts_count: 1,
        })],
        1,
    ));
    wait_until("the new session", Duration::from_secs(2), async || {
        has_message(&rt, PEER_UID, 104).await
    })
    .await;
    assert!(has_message(&rt, PEER_UID, 102).await);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rpc.count::<GetDifference>(), 2, "joined into one repeat");
    let asked: Vec<i32> = rpc
        .requests::<GetDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [100, 101]);
    shutdown(rt).await;
}

/// `updates.channelDifferenceTooLong` with loaded messages: their edits are asked for by a
/// second request of the same channel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_channel_that_is_too_far_behind_keeps_its_news_until_its_range_is_checked() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let mut events = rt.subscribe_events();
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&tl_enums::messages::Messages::ChannelMessages(
        tl_types::messages::ChannelMessages {
            inexact: false,
            pts: 50,
            count: 3,
            offset_id_offset: None,
            messages: [3, 2, 1].map(|id| channel_msg(id, "old")).to_vec(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    rt.open_history(channel_peer(), MsgId(0), LoadDirection::Before)
        .await
        .expect("history");
    rpc.gate::<GetChannelDifference>();
    let mut dialog = peer_dialog(PEER_UID);
    if let tl_enums::Dialog::Dialog(d) = &mut dialog {
        d.peer = tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: CHANNEL,
        });
        d.pts = Some(900);
        d.top_message = 500;
        d.read_inbox_max_id = 500;
    }
    rpc.enqueue_ok::<GetChannelDifference>(&tl_enums::updates::ChannelDifference::TooLong(
        tl_types::updates::ChannelDifferenceTooLong {
            r#final: true,
            timeout: Some(3_600),
            dialog,
            topics: None,
            messages: vec![channel_msg(500, "newest")],
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    let mut edited = channel_msg(2, "edited");
    if let tl_enums::Message::Message(m) = &mut edited {
        m.edit_date = Some(1_750_000_700);
    }
    rpc.enqueue_ok::<GetChannelDifference>(
        &tl_enums::updates::ChannelDifference::ChannelDifference(
            tl_types::updates::ChannelDifference {
                r#final: true,
                pts: 900,
                timeout: None,
                new_messages: Vec::new(),
                topics: None,
                other_updates: vec![tl_enums::Update::EditChannelMessage(
                    tl_types::UpdateEditChannelMessage {
                        message: edited,
                        pts: 60,
                        pts_count: 1,
                    },
                )],
                chats: Vec::new(),
                users: Vec::new(),
            },
        ),
    );
    rpc.push_update(batch(
        vec![tl_enums::Update::ChannelTooLong(
            tl_types::UpdateChannelTooLong {
                channel_id: CHANNEL,
                pts: None,
                last_msg_id: None,
                last_msg_date: None,
            },
        )],
        0,
    ));
    wait_for_calls::<GetChannelDifference>(&rpc, 1).await;
    rpc.open::<GetChannelDifference>(1);
    wait_for_calls::<GetChannelDifference>(&rpc, 2).await;

    let told = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(tg_session::SessionEvent::ChannelTooLong {
                channel_id: id,
                pts,
            }) = events.recv().await
            {
                return (id, pts);
            }
        }
    })
    .await
    .expect("the view reloads before the range is answered");
    assert_eq!(told, (channel_id(), Some(900)));
    rpc.push_update(batch(vec![new_channel_message(501, 901)], 0));
    chats_work(&rpc, &rt, 110, 101).await;
    let state = rt.persisted_updates_state().await.expect("state");
    assert_eq!(state.channel_pts[&channel_id()], 50, "not all is applied");

    rpc.open::<GetChannelDifference>(1);
    wait_until("the kept message", Duration::from_secs(3), async || {
        rt.persisted_updates_state()
            .await
            .expect("state")
            .channel_pts[&channel_id()]
            == 901
    })
    .await;
    let session = rt.session().read().await;
    let text = |id| {
        session
            .message(FullMsgId::new(channel_peer(), MsgId(id)))
            .and_then(|m| m.text())
            .map(|t| t.text.clone())
    };
    assert_eq!(text(2).as_deref(), Some("edited"));
    assert_eq!(text(501).as_deref(), Some("live"));
    drop(session);
    assert_eq!(rpc.count::<GetChannelDifference>(), 2);
    shutdown(rt).await;
}

/// The state is replaced while a difference from the old one is on its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_a_state_that_is_gone_is_dropped() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDifference>();
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    let restored = PersistedUpdatesState {
        pts: 200,
        date: 1_750_000_900,
        ..PersistedUpdatesState::default()
    };
    tokio::time::timeout(Duration::from_secs(3), rt.restore_updates_state(restored))
        .await
        .expect("the state is restored at once")
        .expect("restored");
    wait_for_calls::<GetDifference>(&rpc, 2).await;
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[201]), 201, 2));
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    rpc.open::<GetDifference>(5);
    sync.await.expect("join").expect("synced");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(pts(&rt).await, 201, "pts does not go back");
    assert!(has_message(&rt, PEER_UID, 201).await);
    assert!(!has_message(&rt, PEER_UID, 101).await);
    let asked: Vec<i32> = rpc
        .requests::<GetDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [100, 200]);
    shutdown(rt).await;
}

/// The server ends the login while a difference is on its way: the app hears it at once, and the
/// late answer changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_after_the_logout_is_dropped() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let mut events = rt.subscribe_events();
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    rpc.push_update(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::ServiceNotification(tl_types::UpdateServiceNotification {
            popup: true,
            invert_media: false,
            inbox_date: None,
            r#type: "AUTH_KEY_DROP_1".to_owned(),
            message: "Logged out".to_owned(),
            media: tl_enums::MessageMedia::Empty,
            entities: Vec::new(),
        }),
        date: 1_750_000_700,
    }));
    tokio::time::timeout(Duration::from_secs(3), async {
        while !matches!(
            events.recv().await,
            Ok(tg_session::SessionEvent::ForceLogout { .. })
        ) {}
    })
    .await
    .expect("the logout does not wait for the difference");

    rpc.open::<GetDifference>(5);
    assert!(sync.await.expect("join").is_err());
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(pts(&rt).await, 100);
    assert!(!has_message(&rt, PEER_UID, 101).await);
    assert_eq!(
        rpc.count::<GetDifference>(),
        1,
        "nothing is asked for again"
    );
    shutdown(rt).await;
}

/// The first difference after the start, from the state saved by the last run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chats_work_while_the_first_difference_is_unanswered() {
    let rpc = GatedRpc::new();
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    let rt = Setup {
        saved: Some(PersistedUpdatesState {
            pts: 100,
            date: 1_750_000_000,
            ..PersistedUpdatesState::default()
        }),
        ..Setup::default()
    }
    .start(&rpc)
    .await;
    let mut changes = rt.subscribe_changes();
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    rpc.push_update(short_message(102, 102, "live"));
    chats_work(&rpc, &rt, 110, 103).await;
    assert!(!rt.is_ready(), "the startup is over when it is in sync");

    rpc.open::<GetDifference>(1);
    rt.wait_ready().await.expect("ready");
    wait_until("the kept update", Duration::from_secs(2), async || {
        pts(&rt).await == 103
    })
    .await;
    let mut notify = Vec::new();
    while let Ok(event) = changes.try_recv() {
        if let ChangeEvent::MessageUpdated { id, flags } = event
            && flags.contains(tg_data::MessageUpdateFlags::NEW_UNREAD)
        {
            notify.push(id.msg.0);
        }
    }
    assert_eq!(notify, [102], "only the live message may notify");
    assert!(has_message(&rt, PEER_UID, 101).await);
    shutdown(rt).await;
}

/// A reload that an update asks for (`updateDialogFilters`): the same loop, the same silence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unanswered_reload_after_an_update_holds_back_nothing() {
    type GetDialogFilters = tl_fns::messages::GetDialogFilters;
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDialogFilters>();
    for id in [2, 3] {
        rpc.enqueue_ok::<GetDialogFilters>(&tl_enums::messages::DialogFilters::DialogFilters(
            tl_types::messages::DialogFilters {
                tags_enabled: false,
                filters: vec![tl_folder(id, &[OTHER_UID])],
            },
        ));
    }
    for _ in 0..3 {
        rpc.push_update(batch(vec![tl_enums::Update::DialogFilters], 0));
    }
    wait_for_calls::<GetDialogFilters>(&rpc, 1).await;
    rpc.push_update(short_message(101, 101, "live"));
    wait_until("the live message", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 101).await
    })
    .await;
    chats_work(&rpc, &rt, 110, 102).await;

    rpc.open::<GetDialogFilters>(5);
    // Folders changed again while the first answer was on its way: asked once more.
    wait_until("the newest folders", Duration::from_secs(3), async || {
        let session = rt.session().read().await;
        session.filters().list().iter().any(|f| f.id == 3)
    })
    .await;
    assert_eq!(rpc.count::<GetDialogFilters>(), 2);
    shutdown(rt).await;
}

/// A batch asks for the difference in its middle, because the sender of a message is unknown.
/// What follows in the batch is not in the difference if it has no `pts`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rest_of_a_batch_that_asks_for_a_difference_is_applied_after_it() {
    let (rpc, rt) = Setup::default().start_ready().await;
    const STRANGER: i64 = 700_009;
    let username = |name: &str| {
        tl_enums::Username::Username(tl_types::Username {
            editable: true,
            active: true,
            deletable: false,
            expired: false,
            username: name.to_owned(),
        })
    };
    let from_stranger = synthetic_msg(user_peer(STRANGER), 101, 1_750_000_101, "hello");
    rpc.gate::<GetDifference>();
    let mut diff = difference(vec![from_stranger.clone()], 101, 2);
    if let tl_enums::updates::Difference::Difference(d) = &mut diff {
        d.users = vec![tl_enums::User::User(synthetic_user(
            STRANGER, "Stranger", false,
        ))];
    }
    rpc.enqueue_ok::<GetDifference>(&diff);
    rpc.push_update(batch(
        vec![
            tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
                message: from_stranger,
                pts: 101,
                pts_count: 1,
            }),
            tl_enums::Update::UserName(tl_types::UpdateUserName {
                user_id: PEER_UID,
                first_name: String::new(),
                last_name: String::new(),
                usernames: vec![username("renamed")],
            }),
            tl_enums::Update::UserName(tl_types::UpdateUserName {
                user_id: OTHER_UID,
                first_name: String::new(),
                last_name: String::new(),
                usernames: vec![username("other_renamed")],
            }),
        ],
        0,
    ));
    // Later, and about the same person.
    rpc.push_update(batch(
        vec![tl_enums::Update::UserName(tl_types::UpdateUserName {
            user_id: PEER_UID,
            first_name: String::new(),
            last_name: String::new(),
            usernames: vec![username("renamed_again")],
        })],
        0,
    ));
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    chats_work(&rpc, &rt, 110, 102).await;
    rpc.open::<GetDifference>(1);
    wait_until("the newest name", Duration::from_secs(3), async || {
        let session = rt.session().read().await;
        session
            .user(UserId::from_tl(PEER_UID))
            .is_some_and(|u| format!("{u:?}").contains("renamed_again"))
    })
    .await;
    {
        let session = rt.session().read().await;
        let other = session.user(UserId::from_tl(OTHER_UID)).expect("user");
        assert!(format!("{other:?}").contains("other_renamed"));
    }
    assert!(has_message(&rt, STRANGER, 101).await);
    assert_eq!(rpc.count::<GetDifference>(), 1);
    shutdown(rt).await;
}

/// The app reads a message it has sent, edited or deleted from the session right after the
/// answer: that must not wait for a difference, neither the account's nor the channel's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_changes_show_while_a_difference_is_unanswered() {
    fn own(mut message: tl_enums::Message, text: &str) -> tl_enums::Message {
        if let tl_enums::Message::Message(m) = &mut message {
            m.out = true;
            m.from_id = Some(user_peer(SELF_UID));
            m.message = text.to_owned();
        }
        message
    }
    let (rpc, rt) = Setup::default().start_ready().await;
    let limit = Duration::from_secs(3);
    let text = async |peer: PeerId, id: i64| {
        let session = rt.session().read().await;
        session
            .message(FullMsgId::new(peer, MsgId(id)))
            .and_then(|m| m.text().map(|t| t.text.clone()))
    };
    rpc.gate::<GetDifference>();
    rpc.gate::<GetChannelDifference>();
    // The answer was made before the deletion below, so it still has the deleted message.
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[51], 51, true));
    rpc.push_update(batch(
        vec![tl_enums::Update::ChannelTooLong(
            tl_types::UpdateChannelTooLong {
                channel_id: CHANNEL,
                pts: Some(51),
                last_msg_id: None,
                last_msg_date: None,
            },
        )],
        0,
    ));
    wait_for_calls::<GetChannelDifference>(&rpc, 1).await;

    // Only the channel waits.
    let answer = batch(
        vec![tl_enums::Update::NewChannelMessage(
            tl_types::UpdateNewChannelMessage {
                message: own(channel_msg(52, ""), "checklist"),
                pts: 52,
                pts_count: 1,
            },
        )],
        0,
    );
    tokio::time::timeout(limit, rt.apply_updates(answer))
        .await
        .expect("the answer does not wait for the channel")
        .expect("applied");
    assert_eq!(text(channel_peer(), 52).await.as_deref(), Some("checklist"));

    // The account waits.
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    let message = |id, text| {
        own(
            synthetic_msg(user_peer(OTHER_UID), id, 1_750_000_102, ""),
            text,
        )
    };
    let new = |id, pts, text| {
        tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: message(id, text),
            pts,
            pts_count: 1,
        })
    };
    let edit = tl_enums::Update::EditMessage(tl_types::UpdateEditMessage {
        message: message(120, "poll, edited"),
        pts: 103,
        pts_count: 1,
    });
    for answer in [new(120, 102, "poll"), edit, new(121, 104, "to delete")] {
        tokio::time::timeout(limit, rt.apply_updates(batch(vec![answer], 0)))
            .await
            .expect("the answer does not wait for the difference")
            .expect("applied");
    }
    let edited = text(peer(OTHER_UID), 120).await;
    assert_eq!(edited.as_deref(), Some("poll, edited"));
    let sent = text(peer(OTHER_UID), 121).await;
    assert_eq!(sent.as_deref(), Some("to delete"));
    // An answer without a `pts`, after an older update from another device that waits.
    let rename = |name: &str| {
        batch(
            vec![tl_enums::Update::UserName(tl_types::UpdateUserName {
                user_id: OTHER_UID,
                first_name: String::new(),
                last_name: String::new(),
                usernames: vec![tl_enums::Username::Username(tl_types::Username {
                    editable: true,
                    active: true,
                    deletable: false,
                    expired: false,
                    username: name.to_owned(),
                })],
            })],
            0,
        )
    };
    let is_renamed = async || {
        let session = rt.session().read().await;
        let user = session.user(UserId::from_tl(OTHER_UID)).expect("user");
        format!("{user:?}").contains("name_new")
    };
    rpc.push_update(rename("name_old"));
    updates_taken(&rpc, &rt).await;
    tokio::time::timeout(limit, rt.apply_updates(rename("name_new")))
        .await
        .expect("the answer does not wait for the difference")
        .expect("applied");
    assert!(is_renamed().await);
    rpc.enqueue_ok::<tl_fns::messages::DeleteMessages>(
        &tl_enums::messages::AffectedMessages::AffectedMessages(
            tl_types::messages::AffectedMessages {
                pts: 106,
                pts_count: 2,
            },
        ),
    );
    let delete = rt.delete_messages(peer(OTHER_UID), vec![MsgId(101), MsgId(121)], true);
    tokio::time::timeout(limit, delete)
        .await
        .expect("the deletion does not wait for the difference")
        .expect("deleted");

    rpc.open::<GetDifference>(1);
    rpc.open::<GetChannelDifference>(1);
    sync.await.expect("join").expect("synced");
    wait_until("everything", limit, async || {
        let state = rt.persisted_updates_state().await.expect("state");
        state.pts == 106 && state.channel_pts[&channel_id()] == 52
    })
    .await;
    let edited = text(peer(OTHER_UID), 120).await;
    assert_eq!(edited.as_deref(), Some("poll, edited"));
    assert!(is_renamed().await, "the older name does not come back");
    assert_eq!(text(peer(OTHER_UID), 121).await, None, "stays deleted");
    assert_eq!(
        text(peer(PEER_UID), 101).await,
        None,
        "the difference does not bring a deleted message back"
    );
    assert_eq!(text(channel_peer(), 52).await.as_deref(), Some("checklist"));
    assert_eq!(rpc.count::<GetDifference>(), 1);
    assert_eq!(rpc.count::<GetChannelDifference>(), 1);
    shutdown(rt).await;
}

/// The chat list is newer than the difference that is still on its way: its unread counts
/// include the messages the difference brings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_difference_does_not_count_messages_the_chat_list_has_counted() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101, 102, 103]), 103, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    let mut dialog = peer_dialog(PEER_UID);
    if let tl_enums::Dialog::Dialog(d) = &mut dialog {
        d.top_message = 102;
        d.read_inbox_max_id = 100;
        d.unread_count = 2;
    }
    rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&tl_enums::messages::Dialogs::Dialogs(
        tl_types::messages::Dialogs {
            topics: None,
            dialogs: vec![dialog],
            messages: missed(&[102]),
            chats: Vec::new(),
            users: vec![tl_enums::User::User(synthetic_user(
                PEER_UID, "PeerOne", false,
            ))],
        },
    ));
    tokio::time::timeout(Duration::from_secs(3), rt.load_dialogs_page(0))
        .await
        .expect("the chat list loads while the server is silent")
        .expect("page");
    rpc.open::<GetDifference>(1);
    sync.await.expect("join").expect("synced");
    let session = rt.session().read().await;
    let unread = session.history(peer(PEER_UID)).and_then(|h| h.unread_count);
    drop(session);
    assert_eq!(unread, Some(3), "101 and 102 were counted, 103 is new");
    shutdown(rt).await;
}

/// More arrives than is kept: the rest comes with one more difference, nothing is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn too_many_updates_during_a_difference_are_asked_for_again() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let limit = Duration::from_secs(5);
    // The channel first: its updates are kept apart, while the account is in sync.
    rpc.gate::<GetChannelDifference>();
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[51], 51, true));
    let channel_end = 51 + i32::try_from(tg_api::updates::MAX_HELD_CHANNEL_UPDATES).unwrap() + 1;
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[channel_end], channel_end, true));
    rpc.push_update(batch(
        vec![tl_enums::Update::ChannelTooLong(
            tl_types::UpdateChannelTooLong {
                channel_id: CHANNEL,
                pts: Some(51),
                last_msg_id: None,
                last_msg_date: None,
            },
        )],
        0,
    ));
    wait_for_calls::<GetChannelDifference>(&rpc, 1).await;
    rpc.push_update(batch(
        (52..=channel_end)
            .map(|i| new_channel_message(i, i))
            .collect(),
        0,
    ));
    updates_taken(&rpc, &rt).await;

    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    let end = 101 + i32::try_from(tg_api::updates::MAX_HELD_UPDATES).unwrap() + 1;
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[end]), end, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    // One more than fits, so nothing that comes later could show what is missing.
    chats_work(&rpc, &rt, 5_000, 102).await;
    for i in 103..=end {
        // Not faster than the loop takes them: the fake server's channel is small.
        rpc.push_update(short_message(i, i, "burst"));
        if i % 50 == 0 || i == end {
            updates_taken(&rpc, &rt).await;
        }
    }
    rpc.open::<GetDifference>(5);
    rpc.open::<GetChannelDifference>(5);
    sync.await.expect("join").expect("synced");
    wait_until("both ends", limit, async || {
        let state = rt.persisted_updates_state().await.expect("state");
        state.pts == end && state.channel_pts[&channel_id()] == channel_end
    })
    .await;
    let asked: Vec<i32> = rpc
        .requests::<GetDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [100, 101]);
    let asked: Vec<i32> = rpc
        .requests::<GetChannelDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [50, 51]);
    shutdown(rt).await;
}

/// `updates.getState` fails at the start: it is asked for again, each time later, until it works.
/// The chats are loaded again then, because the state counts what arrived meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_that_fails_at_the_start_is_asked_for_until_it_works() {
    type GetState = tl_fns::updates::GetState;
    let rpc = GatedRpc::new();
    rpc.enqueue_err::<GetState>(500, "INTERNAL");
    rpc.enqueue_err::<GetState>(500, "INTERNAL");
    // `Setup::start` queues the answer that works.
    let rt = Setup::default().start(&rpc).await;
    let started = Instant::now();
    assert!(
        rt.wait_ready().await.is_err(),
        "who waits hears of the failure"
    );
    let mut events = rt.subscribe_events();
    rpc.push_update(short_message(99, 99, "counted by the state already"));
    chats_work(&rpc, &rt, 110, 101).await;

    wait_for_calls::<GetState>(&rpc, 2).await;
    let second = started.elapsed();
    assert!(second > Duration::from_millis(900), "{second:?}");
    rpc.gate::<tl_fns::messages::GetDialogs>();
    wait_for_calls::<GetState>(&rpc, 3).await;
    let third = started.elapsed() - second;
    assert!(third > Duration::from_millis(1_900), "{third:?}");

    wait_until(
        "the account is in sync",
        Duration::from_secs(3),
        async || rt.is_ready() && pts(&rt).await == 101,
    )
    .await;
    rt.wait_ready()
        .await
        .expect("the startup is over after all");
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(event);
    }
    assert!(seen.contains(&tg_session::SessionEvent::DifferenceTooLong { pts: 100 }));
    assert!(seen.contains(&tg_session::SessionEvent::Ready));
    wait_for_calls::<tl_fns::messages::GetDialogs>(&rpc, 1).await;

    // Updates work from here on, and nothing asks for the state again.
    rpc.push_update(short_message(102, 102, "live"));
    wait_until("the live message", Duration::from_secs(2), async || {
        has_message(&rt, PEER_UID, 102).await
    })
    .await;
    assert_eq!(rpc.count::<GetState>(), 3);
    shutdown(rt).await;
}

/// 102, from somebody unknown, arrives before 101 and waits for it. When 101 closes the gap, the
/// sender of 102 still has to be asked for, together with 102 itself: the server sends only what
/// is after the `pts` it is asked from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_from_a_stranger_that_waited_for_a_gap_is_not_lost() {
    const STRANGER: i64 = 700_009;
    let store = Arc::new(InMemoryUpdatesStateStore::new());
    let (rpc, rt) = Setup {
        store: Some(store.clone() as Arc<dyn UpdatesStateStore>),
        ..Setup::default()
    }
    .start_ready()
    .await;
    let mut changes = rt.subscribe_changes();
    let from_stranger = synthetic_msg(user_peer(STRANGER), 102, 1_750_000_102, "hello");
    rpc.gate::<GetDifference>();
    // The first try fails: the retry has to ask for the message as well.
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    rpc.push_update(batch(
        vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: from_stranger.clone(),
            pts: 102,
            pts_count: 1,
        })],
        0,
    ));
    rpc.push_update(short_message(103, 103, "waits as well"));
    rpc.push_update(short_message(101, 101, "closes the gap"));
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    assert!(has_message(&rt, PEER_UID, 101).await);
    let confirmed = pts(&rt).await;

    // The server answers from the `pts` it is asked from.
    let asked = rpc.requests::<GetDifference>()[0].pts;
    let mut missing = Vec::new();
    if asked < 102 {
        missing.push(from_stranger);
    }
    if asked < 103 {
        missing.extend(missed(&[103]));
    }
    let mut diff = difference(missing, 103, 2);
    if let tl_enums::updates::Difference::Difference(d) = &mut diff {
        d.users = vec![tl_enums::User::User(synthetic_user(
            STRANGER, "Stranger", false,
        ))];
    }
    rpc.enqueue_ok::<GetDifference>(&diff);
    rpc.open::<GetDifference>(5);
    wait_until("both messages", Duration::from_secs(5), async || {
        has_message(&rt, STRANGER, 102).await && has_message(&rt, PEER_UID, 103).await
    })
    .await;
    assert_eq!(pts(&rt).await, 103);
    let asked: Vec<i32> = rpc
        .requests::<GetDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [101, 101]);
    assert_eq!(confirmed, 101, "102 and 103 were not applied yet");
    let added = new_messages(&mut changes);
    assert_eq!(
        [101, 102, 103].map(|id| added.get(&id).copied()),
        [Some(1); 3],
        "each message is applied once"
    );
    shutdown(rt).await;
    assert_eq!(store.snapshot().map(|s| s.pts), Some(103));
}

/// Forwards, polls and media go through the send lane as whole requests. Their answers show at
/// once as well: `updateShortSentMessage` names the message only by the request's random id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn media_from_the_send_lane_shows_as_sent_while_a_difference_is_unanswered() {
    const RANDOM_ID: i64 = 77;
    let (rpc, rt) = Setup::default().start_ready().await;
    let local = FullMsgId::new(peer(OTHER_UID), MsgId(-5));
    {
        let mut session = rt.session().write().await;
        let mut pending = tg_data::Message::new_text(
            local.peer,
            local.msg,
            None,
            1_750_000_000,
            tg_data::TextWithEntities::default(),
        );
        pending.flags.insert(tg_data::MessageFlags::BEING_SENT);
        session.insert_message(pending);
        session.register_random_id(RANDOM_ID, local);
    }
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 2));
    let sync = reconnect(&rt);
    wait_for_calls::<GetDifference>(&rpc, 1).await;

    rpc.enqueue_ok::<tl_fns::messages::SendMedia>(&sent(120, 102));
    let request = tl_fns::messages::SendMedia {
        silent: false,
        background: false,
        clear_draft: false,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        allow_paid_floodskip: false,
        peer: tl_enums::InputPeer::User(tl_types::InputPeerUser {
            user_id: OTHER_UID,
            access_hash: OTHER_UID * 100,
        }),
        reply_to: None,
        media: tl_enums::InputMedia::Empty,
        message: String::new(),
        random_id: RANDOM_ID,
        reply_markup: None,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_stars: None,
        suggested_post: None,
    };
    let answer = rt.queue_request(tg_session::LaneRequest::Media(Box::new(request)));
    tokio::time::timeout(Duration::from_secs(3), answer)
        .await
        .expect("the answer does not wait for the difference")
        .expect("sent");
    {
        let session = rt.session().read().await;
        assert!(session.message(local).is_none());
        let msg = session
            .message(FullMsgId::new(local.peer, MsgId(120)))
            .expect("the message has its server id");
        assert!(!msg.flags.contains(tg_data::MessageFlags::BEING_SENT));
    }
    assert_eq!(pts(&rt).await, 100);
    rpc.open::<GetDifference>(1);
    sync.await.expect("join").expect("synced");
    wait_until("the kept pts", Duration::from_secs(2), async || {
        pts(&rt).await == 102
    })
    .await;
    shutdown(rt).await;
}

fn prepared(text: &str) -> Vec<tg_api::PreparedTextChunk> {
    tg_api::MessageSender::default().prepare_text_chunks(peer(OTHER_UID), text, &[])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closing_application_sends_only_what_is_under_way() {
    let (rpc, rt) = start(None).await;
    rpc.gate::<tl_fns::messages::SendMessage>();
    rpc.enqueue_ok::<tl_fns::messages::SendMessage>(&sent(201, 102));
    let long = format!("{}\n{}", "a".repeat(4000), "b".repeat(1000));
    let queue = |text: &str| {
        rt.queue_prepared_send(
            peer(OTHER_UID),
            prepared(text),
            None,
            SendOptions::default(),
        )
    };
    let first = queue(&long);
    let second = queue("waits");
    let forward = || {
        rt.queue_request(tg_session::LaneRequest::Forward(Box::new(
            tl_fns::messages::ForwardMessages {
                silent: false,
                background: false,
                with_my_score: false,
                drop_author: false,
                drop_media_captions: false,
                noforwards: false,
                allow_paid_floodskip: false,
                from_ephemeral: false,
                from_peer: tl_enums::InputPeer::Empty,
                id: vec![1],
                random_id: vec![2],
                to_peer: tl_enums::InputPeer::Empty,
                top_msg_id: None,
                reply_to: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                video_timestamp: None,
                allow_paid_stars: None,
                suggested_post: None,
            },
        )))
    };
    let forwarded = forward();
    wait_until("first part in flight", Duration::from_secs(2), async || {
        rpc.count::<tl_fns::messages::SendMessage>() == 1
    })
    .await;
    assert_eq!(rt.refuse_waiting_sends().await, 1, "one is under way");
    assert!(second.await.is_err());
    assert!(forwarded.await.is_err());
    // A file that is uploaded only now comes too late as well.
    assert!(forward().await.is_err());
    rpc.open::<tl_fns::messages::SendMessage>(5);
    match first.await {
        Err(tg_session::SessionError::SendMessagePartly { sent, .. }) => {
            assert_eq!((sent.messages.len(), sent.updates.len()), (1, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(rpc.count::<tl_fns::messages::SendMessage>(), 1);
    assert_eq!(rpc.count::<tl_fns::messages::ForwardMessages>(), 0);
    shutdown(rt).await;
}

fn dialogs(
    dialog: tl_enums::Dialog,
    messages: Vec<tl_enums::Message>,
) -> tl_enums::messages::Dialogs {
    tl_enums::messages::Dialogs::Dialogs(tl_types::messages::Dialogs {
        topics: None,
        dialogs: vec![dialog],
        messages,
        chats: Vec::new(),
        users: vec![tl_enums::User::User(synthetic_user(
            PEER_UID, "PeerOne", false,
        ))],
    })
}

/// The first start: the chat list is here, `updates.getState` is not. What arrives meanwhile is
/// counted by the state, so it is not applied; the chats have to be loaded again to show it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_arrives_before_the_first_state_is_loaded_with_the_chats() {
    let rpc = GatedRpc::new();
    rpc.gate::<tl_fns::updates::GetState>();
    let rt = Setup::default().start(&rpc).await;
    wait_for_calls::<tl_fns::updates::GetState>(&rpc, 1).await;
    rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&dialogs(peer_dialog(PEER_UID), missed(&[5])));
    rt.load_dialogs_page(0).await.expect("page");
    // `Setup::start` queued a state with `pts` 100: it was made after this message.
    rpc.push_update(short_message(100, 100, "arrived meanwhile"));
    updates_taken(&rpc, &rt).await;
    let mut newer = peer_dialog(PEER_UID);
    if let tl_enums::Dialog::Dialog(d) = &mut newer {
        d.top_message = 100;
        d.unread_count = 1;
    }
    rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&dialogs(newer, missed(&[100])));
    rpc.open::<tl_fns::updates::GetState>(1);
    wait_until("the message", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 100).await
    })
    .await;
    shutdown(rt).await;
}

/// The state is older than what arrived while it was on its way: the message is applied after it,
/// so there is no reason to load the chats again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_newer_than_the_first_state_does_not_load_the_chats_again() {
    let rpc = GatedRpc::new();
    rpc.gate::<tl_fns::updates::GetState>();
    let rt = Setup::default().start(&rpc).await;
    let mut events = rt.subscribe_events();
    wait_for_calls::<tl_fns::updates::GetState>(&rpc, 1).await;
    // `Setup::start` queued a state with `pts` 100.
    rpc.push_update(short_message(101, 101, "arrived meanwhile"));
    updates_taken(&rpc, &rt).await;
    rpc.open::<tl_fns::updates::GetState>(1);
    wait_until("the message", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 101).await && pts(&rt).await == 101
    })
    .await;
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, tg_session::SessionEvent::DifferenceTooLong { .. }),
            "{event:?}"
        );
    }
    assert_eq!(rpc.count::<tl_fns::messages::GetDialogs>(), 0);
    shutdown(rt).await;
}

fn saved_state(pts: i32) -> Option<PersistedUpdatesState> {
    Some(PersistedUpdatesState {
        pts,
        date: 1_750_000_000,
        ..PersistedUpdatesState::default()
    })
}

/// The server does not accept the saved state any more and is slow with the new one. The retry
/// of the refused difference must not take the place of `updates.getState`: it would be refused
/// for ever, and the account would get nothing until the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_saved_state_is_replaced_also_by_a_slow_server() {
    type GetState = tl_fns::updates::GetState;
    let rpc = GatedRpc::new();
    rpc.gate::<GetState>();
    // The first try fails for another reason: the state is as refused after it as before.
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    for _ in 0..5 {
        rpc.enqueue_err::<GetDifference>(400, "PERSISTENT_TIMESTAMP_INVALID");
    }
    rpc.enqueue_ok::<GetState>(&tl_enums::updates::State::State(tl_state(
        500,
        1_750_000_000,
        1,
    )));
    let rt = Setup {
        saved: saved_state(100),
        ..Setup::default()
    }
    .start(&rpc)
    .await;
    let mut events = rt.subscribe_events();
    wait_for_calls::<GetState>(&rpc, 1).await;
    // Counted by the new state already, so only loading the chats again can show it.
    rpc.push_update(short_message(500, 500, "arrived meanwhile"));
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(rpc.count::<GetDifference>(), 2, "it was refused once");
    rpc.open::<GetState>(5);
    wait_until("the new state", Duration::from_secs(3), async || {
        rt.is_ready() && pts(&rt).await == 500
    })
    .await;
    rpc.push_update(short_message(501, 501, "live"));
    wait_until("the live message", Duration::from_secs(2), async || {
        has_message(&rt, PEER_UID, 501).await
    })
    .await;
    assert_eq!(rpc.count::<GetState>(), 1);
    let mut reloaded = false;
    while let Ok(event) = events.try_recv() {
        reloaded |= event == tg_session::SessionEvent::DifferenceTooLong { pts: 500 };
    }
    assert!(reloaded, "the chats are loaded again");
    shutdown(rt).await;
}

/// Which messages were announced so that they may notify.
fn notified(changes: &mut broadcast::Receiver<ChangeEvent>) -> Vec<i64> {
    let mut out = Vec::new();
    while let Ok(event) = changes.try_recv() {
        if let ChangeEvent::MessageUpdated { id, flags } = event
            && flags.contains(tg_data::MessageUpdateFlags::NEW_UNREAD)
        {
            out.push(id.msg.0);
        }
    }
    out
}

/// The start from a saved state with a slow server whose first answer is an error. What arrived
/// while the app was closed stays quiet; what arrived after the chat list was loaded is new.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_first_difference_notifies_only_about_what_is_new() {
    for fails_first in [false, true] {
        let rpc = GatedRpc::new();
        rpc.gate::<GetDifference>();
        if fails_first {
            rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
        }
        rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101, 102, 103]), 103, 2));
        let rt = Setup {
            saved: saved_state(100),
            ..Setup::default()
        }
        .start(&rpc)
        .await;
        let mut changes = rt.subscribe_changes();
        wait_for_calls::<GetDifference>(&rpc, 1).await;
        let mut dialog = peer_dialog(PEER_UID);
        if let tl_enums::Dialog::Dialog(d) = &mut dialog {
            d.top_message = 102;
            d.read_inbox_max_id = 100;
            d.unread_count = 2;
        }
        rpc.enqueue_ok::<tl_fns::messages::GetDialogs>(&dialogs(dialog, missed(&[102])));
        rt.load_dialogs_page(0).await.expect("page");

        rpc.open::<GetDifference>(5);
        wait_until("the difference", Duration::from_secs(4), async || {
            pts(&rt).await == 103
        })
        .await;
        let session = rt.session().read().await;
        let unread = session.history(peer(PEER_UID)).and_then(|h| h.unread_count);
        drop(session);
        assert_eq!(unread, Some(3), "fails_first: {fails_first}");
        assert_eq!(notified(&mut changes), [103], "fails_first: {fails_first}");
        shutdown(rt).await;
    }
}

/// A batch with a message of a channel that is not known: the difference that asks for the
/// channel starts from the date before the batch, else the server may leave the message out. The
/// saved state must not be ahead of the message either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_date_stays_before_a_batch_whose_message_could_not_be_applied() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.enqueue_ok::<GetDifference>(&difference(Vec::new(), 100, 1));
    let mut unknown = channel_msg(7, "from a new channel");
    if let tl_enums::Message::Message(m) = &mut unknown {
        m.peer_id = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 910 });
    }
    rpc.push_update(batch(
        vec![tl_enums::Update::NewChannelMessage(
            tl_types::UpdateNewChannelMessage {
                message: unknown,
                pts: 7,
                pts_count: 1,
            },
        )],
        0,
    ));
    updates_taken(&rpc, &rt).await;
    let saved = rt.persisted_updates_state().await.expect("state");
    assert_eq!(saved.date, 1_750_000_000);
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    assert_eq!(rpc.requests::<GetDifference>()[0].date, 1_750_000_000);
    shutdown(rt).await;
}

/// An answer of `messages.getHistory` overtakes a message: it names the `pts` after the message,
/// which must not count as applied before it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_history_page_does_not_swallow_a_message_on_its_way() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let page = |pts| {
        tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
            inexact: false,
            pts,
            count: 60,
            offset_id_offset: None,
            messages: [3, 2, 1].map(|id| channel_msg(id, "old")).to_vec(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        })
    };
    let channel_pts = async || {
        let state = rt.persisted_updates_state().await.expect("state");
        state.channel_pts[&channel_id()]
    };
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&page(51));
    rt.open_history(channel_peer(), MsgId(4), LoadDirection::Before)
        .await
        .expect("history");
    assert_eq!(channel_pts().await, 50, "51 is not applied");
    rpc.push_update(batch(vec![new_channel_message(51, 51)], 0));
    let has = async |id| {
        let session = rt.session().read().await;
        session
            .message(FullMsgId::new(channel_peer(), MsgId(id)))
            .is_some()
    };
    wait_until("the message", Duration::from_secs(3), async || {
        has(51).await
    })
    .await;
    assert_eq!(channel_pts().await, 51);

    // It does not arrive at all: the channel is asked for what is missing.
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[52], 52, true));
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&page(52));
    rt.open_history(channel_peer(), MsgId(3), LoadDirection::Before)
        .await
        .expect("history");
    wait_until("the missed one", Duration::from_secs(3), async || {
        has(52).await
    })
    .await;
    assert_eq!(rpc.count::<GetChannelDifference>(), 1);
    shutdown(rt).await;
}

/// `updates.differenceTooLong` while a page of the chat list is on its way: that page may be
/// older than the new `pts`, so the list is loaded from its beginning after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_list_is_loaded_again_when_a_page_was_on_its_way() {
    type GetDialogs = tl_fns::messages::GetDialogs;
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.gate::<GetDialogs>();
    let page = {
        let rt = Arc::clone(&rt);
        tokio::spawn(async move { rt.load_dialogs_page(0).await })
    };
    wait_for_calls::<GetDialogs>(&rpc, 1).await;
    rpc.enqueue_ok::<GetDifference>(&tl_enums::updates::Difference::TooLong(
        tl_types::updates::DifferenceTooLong { pts: 900 },
    ));
    rt.on_reconnect().await.expect("synced");
    assert_eq!(pts(&rt).await, 900);

    rpc.enqueue_ok::<GetDialogs>(&dialogs(peer_dialog(PEER_UID), missed(&[5])));
    let mut newer = peer_dialog(PEER_UID);
    if let tl_enums::Dialog::Dialog(d) = &mut newer {
        d.top_message = 800;
        d.unread_count = 9;
    }
    rpc.enqueue_ok::<GetDialogs>(&dialogs(newer, missed(&[800])));
    rpc.open::<GetDialogs>(5);
    page.await.expect("join").expect("page");
    wait_until("the newer chat list", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 800).await
    })
    .await;
    assert_eq!(rpc.count::<GetDialogs>(), 2);
    shutdown(rt).await;
}

/// The server starts a new session while the first difference is on its way: the `seq` of that
/// answer belongs to the old one, and the batches of the new one start from 1 again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_new_session_during_the_first_difference_is_not_ignored() {
    let (new_session_tx, new_session_rx) = broadcast::channel(8);
    let rpc = GatedRpc::new();
    rpc.gate::<GetDifference>();
    rpc.enqueue_ok::<GetDifference>(&difference(missed(&[101]), 101, 40));
    rpc.enqueue_ok::<GetDifference>(&difference(Vec::new(), 101, 0));
    let rt = Setup {
        saved: saved_state(100),
        new_session_rx: Some(new_session_rx),
        ..Setup::default()
    }
    .start(&rpc)
    .await;
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    // The one of this start, one of another data center, and the new one.
    for dc in [2, 4, 2] {
        let _ = new_session_tx.send(dc);
    }
    rpc.open::<GetDifference>(5);
    rt.wait_ready().await.expect("ready");
    rpc.push_update(batch(
        vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: synthetic_msg(user_peer(PEER_UID), 102, 1_750_000_102, "new session"),
            pts: 102,
            pts_count: 1,
        })],
        1,
    ));
    wait_until("the new session", Duration::from_secs(3), async || {
        has_message(&rt, PEER_UID, 102).await
    })
    .await;
    assert_eq!(rpc.count::<GetDifference>(), 2);
    shutdown(rt).await;
}

/// The channel changes again while its first answer, `updates.channelDifferenceTooLong`, is on
/// its way: it is asked for once more, also when a range request comes in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_channel_asked_for_again_before_its_range_request_is_asked_for_after_it() {
    let (rpc, rt) = Setup::default().start_ready().await;
    rpc.enqueue_ok::<tl_fns::messages::GetHistory>(&tl_enums::messages::Messages::ChannelMessages(
        tl_types::messages::ChannelMessages {
            inexact: false,
            pts: 50,
            count: 3,
            offset_id_offset: None,
            messages: [3, 2, 1].map(|id| channel_msg(id, "old")).to_vec(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    rt.open_history(channel_peer(), MsgId(0), LoadDirection::Before)
        .await
        .expect("history");
    rpc.gate::<GetChannelDifference>();
    let mut dialog = peer_dialog(PEER_UID);
    if let tl_enums::Dialog::Dialog(d) = &mut dialog {
        d.peer = tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: CHANNEL,
        });
        d.pts = Some(900);
        d.top_message = 500;
    }
    rpc.enqueue_ok::<GetChannelDifference>(&tl_enums::updates::ChannelDifference::TooLong(
        tl_types::updates::ChannelDifferenceTooLong {
            r#final: true,
            timeout: Some(3_600),
            dialog,
            topics: None,
            messages: vec![channel_msg(500, "newest")],
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[], 900, true));
    rpc.enqueue_ok::<GetChannelDifference>(&channel_difference(&[501], 901, true));
    let too_long = || {
        batch(
            vec![tl_enums::Update::ChannelTooLong(
                tl_types::UpdateChannelTooLong {
                    channel_id: CHANNEL,
                    pts: None,
                    last_msg_id: None,
                    last_msg_date: None,
                },
            )],
            0,
        )
    };
    rpc.push_update(too_long());
    wait_for_calls::<GetChannelDifference>(&rpc, 1).await;
    rpc.push_update(too_long());
    updates_taken(&rpc, &rt).await;
    rpc.open::<GetChannelDifference>(5);
    wait_until("the last message", Duration::from_secs(3), async || {
        let session = rt.session().read().await;
        session
            .message(FullMsgId::new(channel_peer(), MsgId(501)))
            .is_some()
    })
    .await;
    let asked: Vec<i32> = rpc
        .requests::<GetChannelDifference>()
        .iter()
        .map(|r| r.pts)
        .collect();
    assert_eq!(asked, [50, 50, 900]);
    shutdown(rt).await;
}

/// A deletion and an edit lead to a difference, and that one fails. The server has done what was
/// asked, so neither is reported as failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_difference_does_not_fail_the_deletion_or_the_edit_before_it() {
    let (rpc, rt) = Setup::default().start_ready().await;
    let limit = Duration::from_secs(3);
    rpc.gate::<GetDifference>();
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    // From somebody unknown: it waits for 101, then the sender has to be asked for.
    rpc.push_update(batch(
        vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: synthetic_msg(user_peer(700_009), 102, 1_750_000_102, "hello"),
            pts: 102,
            pts_count: 1,
        })],
        0,
    ));
    updates_taken(&rpc, &rt).await;
    rpc.enqueue_ok::<tl_fns::messages::DeleteMessages>(&affected(101));
    let delete = rt.delete_messages(peer(OTHER_UID), vec![MsgId(7)], true);
    tokio::time::timeout(limit, delete)
        .await
        .expect("a deletion that is done does not wait for the difference")
        .expect("the server deleted it");
    wait_for_calls::<GetDifference>(&rpc, 1).await;
    rpc.open::<GetDifference>(1);
    wait_for_calls::<GetDifference>(&rpc, 2).await;
    rpc.enqueue_ok::<GetDifference>(&difference(Vec::new(), 102, 2));
    rpc.open::<GetDifference>(2);
    wait_until(
        "the account is in sync",
        Duration::from_secs(4),
        async || pts(&rt).await == 102,
    )
    .await;

    rpc.enqueue_err::<GetDifference>(500, "INTERNAL");
    rpc.open::<GetDifference>(5);
    rpc.enqueue_ok::<tl_fns::messages::EditMessage>(&tl_enums::Updates::TooLong);
    let edit = rt.edit_message(tl_fns::messages::EditMessage {
        no_webpage: false,
        invert_media: false,
        peer: tl_enums::InputPeer::User(tl_types::InputPeerUser {
            user_id: OTHER_UID,
            access_hash: OTHER_UID * 100,
        }),
        id: 8,
        message: Some("edited".to_owned()),
        media: None,
        reply_markup: None,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        quick_reply_shortcut_id: None,
        rich_message: None,
    });
    tokio::time::timeout(limit, edit)
        .await
        .expect("answered")
        .expect("the server saved it");
    shutdown(rt).await;
}

/// Groups with topics in the main list: their rows ask for their topics.
async fn add_topic_groups(rt: &Rt, ids: std::ops::Range<u64>) {
    let mut session = rt.session().write().await;
    for id in ids {
        let mut group = tg_data::Channel::new(tg_data::ChannelId(id));
        group.flags |= tg_data::ChannelFlags::MEGAGROUP | tg_data::ChannelFlags::FORUM;
        group.common.loaded_status = tg_data::LoadedStatus::Normal;
        group.access_hash = id;
        session.upsert_channel(group, tg_data::PeerUpdateFlags::NAME);
        let peer = PeerId::from_channel(tg_data::ChannelId(id));
        session.set_history_folder(peer, None);
    }
}

/// The first page of a group whose topic 5 has 3 unread messages.
fn one_unread_topic() -> tl_enums::messages::ForumTopics {
    let topic = tl_types::ForumTopic {
        my: false,
        closed: false,
        pinned: false,
        short: false,
        hidden: false,
        title_missing: false,
        id: 5,
        date: 1_750_000_000,
        peer: user_peer(PEER_UID),
        title: "Topic".to_owned(),
        icon_color: 0,
        icon_emoji_id: None,
        top_message: 9,
        read_inbox_max_id: 6,
        read_outbox_max_id: 0,
        unread_count: 3,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        from_id: user_peer(PEER_UID),
        notify_settings: tl_enums::PeerNotifySettings::PeerNotifySettings(
            tl_types::PeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: None,
                ios_sound: None,
                android_sound: None,
                other_sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_ios_sound: None,
                stories_android_sound: None,
                stories_other_sound: None,
            },
        ),
        draft: None,
    };
    tl_enums::messages::ForumTopics::ForumTopics(tl_types::messages::ForumTopics {
        top_icons: None,
        order_by_create_date: false,
        count: 1,
        topics: vec![tl_enums::ForumTopic::ForumTopic(topic)],
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        pts: 1,
    })
}

async fn unread_groups(rt: &Rt) -> i32 {
    rt.session().read().await.main_list().unread_state().chats
}

#[tokio::test(start_paused = true)]
async fn topics_the_server_did_not_give_are_asked_for_again() {
    use tl_fns::messages::{GetForumTopics, GetForumTopicsByID};
    let (rpc, rt) = start(None).await;
    rpc.enqueue_err::<GetForumTopics>(420, "FLOOD_WAIT_90");
    rpc.enqueue_ok::<GetForumTopics>(&one_unread_topic());
    add_topic_groups(&rt, 800..801).await;
    let asked = Duration::from_secs(5);
    wait_until("the first try", asked, async || {
        rpc.count::<GetForumTopics>() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        rpc.count::<GetForumTopics>(),
        1,
        "not before the wait is over"
    );
    wait_until("the second try", Duration::from_secs(120), async || {
        unread_groups(&rt).await == 1
    })
    .await;

    // The same for a single topic, when the connection is lost meanwhile.
    rpc.enqueue_err::<GetForumTopicsByID>(500, "INTERNAL");
    rpc.enqueue_ok::<GetForumTopicsByID>(&one_unread_topic());
    let group = PeerId::from_channel(tg_data::ChannelId(800));
    rt.session().write().await.request_topic(group, MsgId(77));
    wait_until("both tries", Duration::from_secs(120), async || {
        rpc.count::<GetForumTopicsByID>() == 2
    })
    .await;
    for request in rpc.requests::<GetForumTopicsByID>() {
        assert_eq!(request.topics, [77]);
    }
    // A group one may not see any more is left alone.
    rpc.enqueue_err::<GetForumTopics>(400, "CHANNEL_PRIVATE");
    add_topic_groups(&rt, 801..802).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(rpc.count::<GetForumTopics>(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_group_that_does_not_answer_does_not_hold_the_others() {
    use tl_fns::messages::GetForumTopics;
    let (rpc, rt) = start(None).await;
    rpc.gate::<GetForumTopics>();
    for _ in 0..6 {
        rpc.enqueue_ok::<GetForumTopics>(&one_unread_topic());
    }
    add_topic_groups(&rt, 800..806).await;
    let soon = Duration::from_secs(5);
    wait_until("four at once", soon, async || {
        rpc.count::<GetForumTopics>() == 4
    })
    .await;
    rpc.open::<GetForumTopics>(1);
    wait_until("the next one", soon, async || {
        rpc.count::<GetForumTopics>() == 5
    })
    .await;
    wait_until("its number", soon, async || unread_groups(&rt).await == 1).await;
}

#[tokio::test(start_paused = true)]
async fn dialog_entries_that_did_not_come_are_asked_for_again() {
    use tl_fns::messages::GetPeerDialogs;
    let (rpc, rt) = start(None).await;
    let empty = tl_enums::messages::PeerDialogs::PeerDialogs(tl_types::messages::PeerDialogs {
        topics: None,
        dialogs: Vec::new(),
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        state: tl_enums::updates::State::State(tl_state(100, 1_750_000_000, 1)),
    });
    rpc.enqueue_ok::<GetPeerDialogs>(&empty);
    rpc.enqueue_err::<GetPeerDialogs>(420, "FLOOD_WAIT_90");
    rpc.enqueue_ok::<GetPeerDialogs>(&empty);
    {
        let mut session = rt.session().write().await;
        for id in 1..=150 {
            let user = synthetic_user(id, "Someone", false);
            tg_api::convert::apply_tl_user(&mut session, &tl_enums::User::User(user));
            session.request_dialog_entry(peer(id));
        }
    }
    wait_until("the retry", Duration::from_secs(300), async || {
        rpc.count::<GetPeerDialogs>() == 3
    })
    .await;
    let asked = rpc.requests::<GetPeerDialogs>();
    let sizes: Vec<usize> = asked.iter().map(|request| request.peers.len()).collect();
    assert_eq!(sizes, [100, 50, 50]);
    assert_eq!(asked[1], asked[2]);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(
        rpc.count::<GetPeerDialogs>(),
        3,
        "asked once more, not for ever"
    );
}

/// The direct messages of an own channel: `count` unread ones of the person `uid`.
fn direct_dialogs(uid: i64, count: i32) -> tl_enums::messages::SavedDialogs {
    let top = 9 + uid as i32;
    let channel = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 811 });
    let dialog = tl_types::MonoForumDialog {
        unread_mark: false,
        nopaid_messages_exception: false,
        peer: user_peer(uid),
        top_message: top,
        read_inbox_max_id: top - count,
        read_outbox_max_id: 0,
        unread_count: count,
        unread_reactions_count: 0,
        draft: None,
    };
    tl_enums::messages::SavedDialogs::SavedDialogs(tl_types::messages::SavedDialogs {
        dialogs: vec![tl_enums::SavedDialog::MonoForumDialog(dialog)],
        messages: vec![synthetic_msg(channel, top, 1_750_000_000, "hello")],
        chats: Vec::new(),
        users: vec![tl_enums::User::User(synthetic_user(uid, "Someone", false))],
    })
}

#[tokio::test(start_paused = true)]
async fn people_of_direct_messages_are_asked_for_until_they_come() {
    use tl_fns::messages::{GetSavedDialogs, GetSavedDialogsByID};
    let (rpc, rt) = start(None).await;
    rpc.enqueue_err::<GetSavedDialogs>(420, "FLOOD_WAIT_90");
    rpc.enqueue_ok::<GetSavedDialogs>(&direct_dialogs(41, 3));
    let direct = tg_data::ChannelId(811);
    let direct_peer = PeerId::from_channel(direct);
    {
        let mut session = rt.session().write().await;
        let mut channel = tg_data::Channel::new(tg_data::ChannelId(810));
        channel.flags |= tg_data::ChannelFlags::CREATOR | tg_data::ChannelFlags::BROADCAST;
        channel.monoforum_link = Some(direct);
        session.upsert_channel(channel, tg_data::PeerUpdateFlags::NAME);
        let mut messages = tg_data::Channel::new(direct);
        messages.flags |= tg_data::ChannelFlags::MEGAGROUP | tg_data::ChannelFlags::MONOFORUM;
        messages.monoforum_link = Some(tg_data::ChannelId(810));
        messages.common.loaded_status = tg_data::LoadedStatus::Normal;
        messages.access_hash = 811;
        session.upsert_channel(messages, tg_data::PeerUpdateFlags::NAME);
        session.set_history_folder(direct_peer, None);
    }
    // Who writes while the server asks to wait makes no request.
    wait_until("the first try", Duration::from_secs(5), async || {
        rpc.count::<GetSavedDialogs>() == 1
    })
    .await;
    rt.session()
        .write()
        .await
        .request_direct(direct_peer, peer(41));
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(rpc.count::<GetSavedDialogs>(), 1);
    wait_until("the second try", Duration::from_secs(120), async || {
        unread_groups(&rt).await == 1
    })
    .await;
    assert_eq!(rpc.count::<GetSavedDialogs>(), 2);

    // Somebody who is not in the first page writes: only that person is asked about.
    rpc.enqueue_err::<GetSavedDialogsByID>(500, "INTERNAL");
    rpc.enqueue_ok::<GetSavedDialogsByID>(&direct_dialogs(42, 1));
    {
        let mut session = rt.session().write().await;
        let user = synthetic_user(42, "New", false);
        tg_api::convert::apply_tl_user(&mut session, &tl_enums::User::User(user));
        session.read_direct_messages(direct, peer(42), MsgId(5), None);
    }
    wait_until("both people", Duration::from_secs(120), async || {
        rpc.count::<GetSavedDialogsByID>() == 2 && unread_groups(&rt).await == 1
    })
    .await;
    let messages = async || {
        rt.session()
            .read()
            .await
            .main_list()
            .unread_state()
            .messages
    };
    wait_until("the messages of both", Duration::from_secs(5), async || {
        messages().await == 4
    })
    .await;
    for request in rpc.requests::<GetSavedDialogsByID>() {
        assert_eq!(request.ids.len(), 1);
    }
}
