//! Live diagnostic for history paging on the Telegram TEST servers (TGB-3176). Ignored: it needs
//! a test-server login of the scenario walk's account B and never runs in the normal suite.
//!
//! It opens chats through the same backend calls the history view makes
//! (`try_load_slice_around` at the bottom or the first unread message, then
//! `try_load_slice_before` / `try_load_slice_after` pages of 40 from the view's first / last
//! message), records every history request the client sends and every page it gets, and compares
//! the ids the view ends up with to the full id list fetched with plain `messages.getHistory`
//! paging. Every connection goes through a guard that refuses anything but the official test data
//! centers, and the account must be a test-server account.
//!
//! ```text
//! RUSTGRAM_DIAG_LOGIN=<login dir> RUSTGRAM_DIAG_STATE=<walk state.json> TDESKTOP_DIR=<tdesktop>
//! cargo test -p tg-app-live --lib tests_history_live_diag -- --ignored --nocapture
//! ```
//!
//! Nothing that identifies the accounts is printed: peers show as their kind, messages as ids.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tg_api::{ApiCredentials, InvocationError, RpcClient, rpc::DcId};
use tg_app_core::history::backend::{HistoryBackend, HistorySlice, Loadable};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_core::domain::Environment as CoreEnvironment;
use tg_data::PeerId as DataPeerId;
use tg_mtproto::dc_options::{DcId as MtpDcId, DcOptions, DcType, Environment as MtpEnvironment};
use tg_mtproto::transport::{Error as TransportError, ProxyData};
use tg_mtproto::transport_adapter::BoxFuture;
use tg_mtproto::{
    ClientConfig, PacketConnection, TgTransportFactory, TransportFactory, build_race_candidates,
};
use tg_session::{
    AccountManager, MtprotoRpc, SessionRuntime, SessionRuntimeConfig, WorkingDirOpenOptions,
};
use tg_tl::{
    Deserializable, Identifiable, RawObject, RemoteCall, Serializable, enums as tl_enums,
    functions as tl_fns, types as tl_types,
};

use crate::{ErasedRpcClient, LiveSession};

const PRODUCTION_DC_IPS: &[&str] = &[
    "149.154.175.50",
    "149.154.167.51",
    "149.154.167.50",
    "95.161.76.100",
    "149.154.175.100",
    "149.154.167.91",
    "149.154.167.92",
    "149.154.171.5",
    "2001:0b28:f23d:f001:0000:0000:0000:000a",
    "2001:067c:04e8:f002:0000:0000:0000:000a",
    "2001:0b28:f23d:f003:0000:0000:0000:000a",
    "2001:067c:04e8:f004:0000:0000:0000:000a",
    "2001:0b28:f23f:f005:0000:0000:0000:000a",
];

const INITIAL_TEST_DC_IPS: &[&str] = &[
    "149.154.175.10",
    "149.154.167.40",
    "149.154.175.117",
    "2001:0b28:f23d:f001:0000:0000:0000:000e",
    "2001:067c:04e8:f002:0000:0000:0000:000e",
    "2001:0b28:f23d:f003:0000:0000:0000:000e",
];

const OPEN_BEFORE: usize = 60;
const OPEN_AFTER: usize = 40;
const SCROLL_PAGE: usize = 40;

fn is_production_ip(ip: &str) -> bool {
    PRODUCTION_DC_IPS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(ip.trim()))
}

/// Refuses every endpoint that is not a known test data center (the walk peer's guard).
struct TestDcGuard {
    inner: TgTransportFactory,
    allowed: RwLock<HashSet<(String, u16)>>,
}

impl TestDcGuard {
    fn new() -> Self {
        let mut allowed = HashSet::new();
        for &ip in INITIAL_TEST_DC_IPS {
            allowed.insert((ip.to_owned(), 443));
            allowed.insert((ip.to_owned(), 80));
        }
        Self {
            inner: TgTransportFactory::default(),
            allowed: RwLock::new(allowed),
        }
    }

    fn register_config(&self, cfg: &tl_types::Config) -> Result<(), String> {
        if !cfg.test_mode {
            return Err("SAFETY: help.getConfig says test_mode=false".into());
        }
        let Ok(mut allowed) = self.allowed.write() else {
            return Err("guard lock poisoned".into());
        };
        for opt in &cfg.dc_options {
            let tl_enums::DcOption::DcOption(opt) = opt;
            if is_production_ip(&opt.ip_address) {
                return Err("SAFETY: test config lists a production DC".into());
            }
            for port in [Ok(443), Ok(80), u16::try_from(opt.port)]
                .into_iter()
                .flatten()
            {
                allowed.insert((opt.ip_address.clone(), port));
            }
        }
        Ok(())
    }

    fn check(&self, ip: &str, port: u16) -> Result<(), TransportError> {
        let ok = !is_production_ip(ip)
            && self
                .allowed
                .read()
                .is_ok_and(|a| a.contains(&(ip.to_owned(), port)));
        if ok {
            Ok(())
        } else {
            eprintln!("SAFETY: refused a connection to a non-test endpoint");
            Err(TransportError::Disconnected)
        }
    }
}

impl TransportFactory for TestDcGuard {
    fn connect<'a>(
        &'a self,
        ip: &'a str,
        port: u16,
        protocol_dc_id: i16,
        secret: &'a [u8],
    ) -> BoxFuture<'a, Result<Box<dyn PacketConnection>, TransportError>> {
        Box::pin(async move {
            self.check(ip, port)?;
            if protocol_dc_id.abs() < 10_000 {
                return Err(TransportError::Disconnected);
            }
            self.inner.connect(ip, port, protocol_dc_id, secret).await
        })
    }

    fn connect_dc<'a>(
        &'a self,
        bare_dc: MtpDcId,
        dc_type: DcType,
        dc_options: &'a DcOptions,
        config: &'a ClientConfig,
        proxy: &'a ProxyData,
    ) -> BoxFuture<'a, Result<Box<dyn PacketConnection>, TransportError>> {
        Box::pin(async move {
            if !dc_options.is_test_mode() || config.environment != MtpEnvironment::Test {
                return Err(TransportError::Disconnected);
            }
            for cand in build_race_candidates(bare_dc, dc_type, dc_options, config, proxy) {
                match &cand.endpoint {
                    tg_transport::RaceEndpoint::Tcp {
                        address,
                        port,
                        config: c,
                    } => {
                        self.check(address, *port)?;
                        if c.dc_id.abs() < 10_000 {
                            return Err(TransportError::Disconnected);
                        }
                    }
                    tg_transport::RaceEndpoint::Http { address, config: c } => {
                        self.check(address, c.port)?;
                    }
                }
            }
            self.inner
                .connect_dc(bare_dc, dc_type, dc_options, config, proxy)
                .await
        })
    }
}

/// One login = one process (the walk's `login.lock`).
fn lock_login(dir: &Path) -> std::fs::File {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    match opts.open(dir.join("login.lock")) {
        Ok(file) => file,
        Err(_) => panic!("the login dir is in use by another process"),
    }
}

fn load_test_credentials() -> ApiCredentials {
    let path = std::env::var("TDESKTOP_DIR")
        .map(|d| format!("{d}/docs/api_credentials.md"))
        .unwrap_or_default();
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut api_id = None;
    let mut api_hash = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("**api_id**:") {
            api_id = rest.trim().parse::<i32>().ok();
        } else if let Some(rest) = t.strip_prefix("**api_hash**:") {
            api_hash = Some(rest.trim().to_owned());
        }
    }
    match (api_id, api_hash) {
        (Some(api_id), Some(api_hash)) => ApiCredentials { api_id, api_hash },
        _ => panic!("set TDESKTOP_DIR to read the test credentials"),
    }
}

/// A request as bytes; the answer comes back raw so the log can read it.
struct RawCall(Vec<u8>);

impl Serializable for RawCall {
    fn serialize(&self, buf: &mut Vec<u8>) {
        buf.extend_from_slice(&self.0);
    }
}

impl RemoteCall for RawCall {
    type Return = RawObject;
}

type Log = Arc<Mutex<Vec<String>>>;

fn push(log: &Log, line: String) {
    eprintln!("{line}");
    if let Ok(mut l) = log.lock() {
        l.push(line);
    }
}

fn peer_kind(peer: &tl_enums::InputPeer) -> &'static str {
    match peer {
        tl_enums::InputPeer::Channel(_) | tl_enums::InputPeer::ChannelFromMessage(_) => "channel",
        tl_enums::InputPeer::Chat(_) => "chat",
        tl_enums::InputPeer::User(_) | tl_enums::InputPeer::UserFromMessage(_) => "user",
        tl_enums::InputPeer::Self_ => "self",
        tl_enums::InputPeer::Empty => "empty",
    }
}

/// Compressed id list: `330-301,299,297-260`.
fn runs(ids: &[i32]) -> String {
    let mut sorted: Vec<i32> = ids.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    sorted.dedup();
    let mut out = String::new();
    let mut i = 0;
    while i < sorted.len() {
        let start = sorted[i];
        let mut end = start;
        while i + 1 < sorted.len() && sorted[i + 1] == end - 1 {
            i += 1;
            end = sorted[i];
        }
        if !out.is_empty() {
            out.push(',');
        }
        if start == end {
            let _ = write!(out, "{start}");
        } else {
            let _ = write!(out, "{start}-{end}");
        }
        i += 1;
    }
    out
}

fn message_id(m: &tl_enums::Message) -> i32 {
    match m {
        tl_enums::Message::Empty(m) => m.id,
        tl_enums::Message::Message(m) => m.id,
        tl_enums::Message::Service(m) => m.id,
    }
}

fn describe_messages(raw: &[u8]) -> String {
    let Ok(resp) = tl_enums::messages::Messages::from_bytes(raw) else {
        return "<not messages.Messages>".into();
    };
    match resp {
        tl_enums::messages::Messages::Messages(m) => {
            let ids: Vec<i32> = m.messages.iter().map(message_id).collect();
            format!("messages n={} ids=[{}]", ids.len(), runs(&ids))
        }
        tl_enums::messages::Messages::Slice(s) => {
            let ids: Vec<i32> = s.messages.iter().map(message_id).collect();
            format!(
                "messagesSlice count={} offset_id_offset={:?} inexact={} n={} ids=[{}]",
                s.count,
                s.offset_id_offset,
                s.inexact,
                ids.len(),
                runs(&ids)
            )
        }
        tl_enums::messages::Messages::ChannelMessages(c) => {
            let ids: Vec<i32> = c.messages.iter().map(message_id).collect();
            format!(
                "channelMessages count={} offset_id_offset={:?} inexact={} n={} ids=[{}]",
                c.count,
                c.offset_id_offset,
                c.inexact,
                ids.len(),
                runs(&ids)
            )
        }
        tl_enums::messages::Messages::NotModified(_) => "messagesNotModified".into(),
    }
}

fn describe_difference(raw: &[u8]) -> String {
    match tl_enums::updates::ChannelDifference::from_bytes(raw) {
        Ok(tl_enums::updates::ChannelDifference::Empty(e)) => {
            format!("channelDifferenceEmpty final={}", e.r#final)
        }
        Ok(tl_enums::updates::ChannelDifference::TooLong(t)) => {
            let ids: Vec<i32> = t.messages.iter().map(message_id).collect();
            format!("channelDifferenceTooLong ids=[{}]", runs(&ids))
        }
        Ok(tl_enums::updates::ChannelDifference::ChannelDifference(d)) => {
            let ids: Vec<i32> = d.new_messages.iter().map(message_id).collect();
            format!("channelDifference final={} new=[{}]", d.r#final, runs(&ids))
        }
        Err(_) => "<not updates.ChannelDifference>".into(),
    }
}

/// Formats the answer to a described request.
type DescribeAnswer = fn(&[u8]) -> String;

/// The history-related request in `bytes`, if it is one.
fn describe_request(bytes: &[u8]) -> Option<(String, DescribeAnswer)> {
    let ctor = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    if ctor == tl_fns::messages::GetHistory::CONSTRUCTOR_ID {
        let r = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
        return Some((
            format!(
                "getHistory peer={} offset_id={} offset_date={} add_offset={} limit={} max_id={} min_id={}",
                peer_kind(&r.peer),
                r.offset_id,
                r.offset_date,
                r.add_offset,
                r.limit,
                r.max_id,
                r.min_id
            ),
            describe_messages,
        ));
    }
    if ctor == tl_fns::channels::GetMessages::CONSTRUCTOR_ID {
        return Some(("channels.getMessages".into(), describe_messages));
    }
    if ctor == tl_fns::messages::GetMessages::CONSTRUCTOR_ID {
        return Some(("messages.getMessages".into(), describe_messages));
    }
    if ctor == tl_fns::messages::Search::CONSTRUCTOR_ID {
        return Some(("messages.search".into(), describe_messages));
    }
    if ctor == tl_fns::updates::GetChannelDifference::CONSTRUCTOR_ID {
        return Some(("updates.getChannelDifference".into(), describe_difference));
    }
    None
}

/// The account's client with every history request and its answer written to the log.
struct LoggingRpc {
    inner: MtprotoRpc,
    log: Log,
}

impl LoggingRpc {
    async fn call(&self, dc: Option<DcId>, bytes: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        let note = describe_request(&bytes);
        let call = RawCall(bytes);
        let res = match dc {
            Some(dc) => self.inner.invoke_in_dc(dc, &call).await,
            None => self.inner.invoke(&call).await,
        };
        if let Some((what, describe)) = note {
            match &res {
                Ok(raw) => push(&self.log, format!("    RPC {what} -> {}", describe(&raw.0))),
                Err(err) => push(&self.log, format!("    RPC {what} -> ERROR {err}")),
            }
        }
        res.map(|raw| raw.0)
    }
}

impl RpcClient for LoggingRpc {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        let raw = self.call(None, req.to_bytes()).await?;
        R::Return::from_bytes(&raw).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        dc_id: DcId,
        req: &R,
    ) -> Result<R::Return, Self::Error> {
        let raw = self.call(Some(dc_id), req.to_bytes()).await?;
        R::Return::from_bytes(&raw).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    fn main_dc_id(&self) -> DcId {
        RpcClient::main_dc_id(&self.inner)
    }

    fn set_main_dc_id(&self, dc_id: DcId) {
        RpcClient::set_main_dc_id(&self.inner, dc_id);
    }

    fn subscribe_updates(&self) -> Option<tokio::sync::broadcast::Receiver<tl_enums::Updates>> {
        RpcClient::subscribe_updates(&self.inner)
    }

    async fn ping(&self) -> Result<(), Self::Error> {
        RpcClient::ping(&self.inner).await
    }

    fn restart_sessions(&self) {
        RpcClient::restart_sessions(&self.inner);
    }
}

/// Every message id of the chat, newest first, by plain `messages.getHistory` paging.
async fn full_history(rpc: &MtprotoRpc, peer: tl_enums::InputPeer) -> Vec<i32> {
    let mut all = Vec::new();
    let mut offset_id = 0;
    for _ in 0..200 {
        let req = tl_fns::messages::GetHistory {
            peer: peer.clone(),
            offset_id,
            offset_date: 0,
            add_offset: 0,
            limit: 100,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        let raw = match rpc.invoke(&RawCall(req.to_bytes())).await {
            Ok(raw) => raw,
            Err(err) => panic!("full history: {err}"),
        };
        let messages = match tl_enums::messages::Messages::from_bytes(&raw.0) {
            Ok(tl_enums::messages::Messages::Messages(m)) => m.messages,
            Ok(tl_enums::messages::Messages::Slice(s)) => s.messages,
            Ok(tl_enums::messages::Messages::ChannelMessages(c)) => c.messages,
            _ => Vec::new(),
        };
        let ids: Vec<i32> = messages.iter().map(message_id).collect();
        let Some(&min) = ids.iter().min() else {
            break;
        };
        all.extend(ids);
        offset_id = min;
    }
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.dedup();
    all
}

/// Asks like the history view does every frame until the page is there.
fn ready(log: &Log, what: &str, mut ask: impl FnMut() -> Loadable<HistorySlice>) -> HistorySlice {
    let start = Instant::now();
    loop {
        match ask() {
            Loadable::Ready(slice) => return slice,
            Loadable::Failed => push(log, format!("  {what}: Failed (the view keeps asking)")),
            Loadable::Loading => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what}: the page never arrived"
        );
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn slice_ids(slice: &HistorySlice) -> Vec<i32> {
    slice.messages.iter().map(|m| m.id.0).collect()
}

fn ranges(live: &LiveSession, peer: DataPeerId) -> String {
    live.read_session(|s| {
        s.history(peer).map_or_else(String::new, |h| {
            h.loaded_ranges
                .slices()
                .iter()
                .map(|sl| {
                    format!(
                        "[{}..{} n={}]",
                        sl.range.from.0,
                        sl.range.till.0,
                        sl.messages.len()
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
    })
}

/// What the history view holds: the shown ids (oldest first) and its end flags.
struct View {
    ids: Vec<i32>,
    at_top: bool,
    at_bottom: bool,
}

struct Walker<'a> {
    live: &'a LiveSession,
    peer: PeerId,
    log: &'a Log,
    step: usize,
}

impl Walker<'_> {
    fn note(&mut self, what: &str, slice: &HistorySlice) {
        self.step += 1;
        let ids = slice_ids(slice);
        let line = format!(
            "  [step {}] {what} -> n={} [{}] at_top={} at_bottom={}  ranges: {}",
            self.step,
            ids.len(),
            runs(&ids),
            slice.loaded_at_top,
            slice.loaded_at_bottom,
            ranges(self.live, DataPeerId(self.peer.0))
        );
        push(self.log, line);
    }

    fn open(&mut self, around: MsgId, label: &str) -> View {
        let (live, peer) = (self.live, self.peer);
        let slice = ready(self.log, label, || {
            live.try_load_slice_around(peer, around, OPEN_BEFORE, OPEN_AFTER)
        });
        self.note(&format!("open {label}"), &slice);
        View {
            ids: slice_ids(&slice),
            at_top: slice.loaded_at_top,
            at_bottom: slice.loaded_at_bottom,
        }
    }

    /// `HistoryInner::load_older_slice` until the view says it reached the top.
    fn scroll_up(&mut self, view: &mut View) {
        let mut empty_in_row = 0;
        for _ in 0..200 {
            if view.at_top {
                return;
            }
            let Some(&first) = view.ids.first() else {
                return;
            };
            let (live, peer) = (self.live, self.peer);
            let older = ready(self.log, "before", || {
                live.try_load_slice_before(peer, MsgId(first), SCROLL_PAGE)
            });
            self.note(&format!("before({first})"), &older);
            // `prepend_older_slice`: an empty page only sets the flag.
            view.at_top = older.loaded_at_top;
            if older.messages.is_empty() {
                empty_in_row += 1;
                if empty_in_row > 20 {
                    push(
                        self.log,
                        "  the view keeps getting empty pages: stuck".into(),
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            empty_in_row = 0;
            let mut ids = slice_ids(&older);
            ids.append(&mut view.ids);
            view.ids = ids;
        }
    }

    /// `HistoryInner::load_newer_slice` until the view says it reached the bottom.
    fn scroll_down(&mut self, view: &mut View) {
        let mut empty_in_row = 0;
        for _ in 0..200 {
            if view.at_bottom {
                return;
            }
            let Some(&last) = view.ids.last() else {
                return;
            };
            let (live, peer) = (self.live, self.peer);
            let newer = ready(self.log, "after", || {
                live.try_load_slice_after(peer, MsgId(last), SCROLL_PAGE)
            });
            self.note(&format!("after({last})"), &newer);
            view.at_bottom = newer.loaded_at_bottom;
            if newer.messages.is_empty() {
                empty_in_row += 1;
                if empty_in_row > 20 {
                    push(
                        self.log,
                        "  the view keeps getting empty pages: stuck".into(),
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            empty_in_row = 0;
            view.ids.extend(slice_ids(&newer));
        }
    }
}

/// Prints where the view's ids differ from the full list; `true` when they are the same.
fn compare(log: &Log, label: &str, truth_oldest_first: &[i32], view: &View) -> bool {
    let shown: Vec<i32> = view.ids.iter().copied().filter(|&id| id > 0).collect();
    let truth_set: HashSet<i32> = truth_oldest_first.iter().copied().collect();
    let shown_set: HashSet<i32> = shown.iter().copied().collect();
    let missing: Vec<i32> = truth_oldest_first
        .iter()
        .copied()
        .filter(|id| !shown_set.contains(id))
        .collect();
    let extra: Vec<i32> = shown
        .iter()
        .copied()
        .filter(|id| !truth_set.contains(id))
        .collect();
    let in_order = shown.windows(2).all(|w| w[0] < w[1]);
    let same = missing.is_empty() && in_order && shown.len() == shown_set.len();
    let first_diff = truth_oldest_first
        .iter()
        .zip(shown.iter())
        .position(|(a, b)| a != b);
    push(
        log,
        format!(
            "RESULT {label}: {} — full={} shown={} missing=[{}] extra=[{}] in_order={in_order} first_difference_at={:?}",
            if same { "IDENTICAL" } else { "DIFFERENT" },
            truth_oldest_first.len(),
            shown.len(),
            runs(&missing),
            runs(&extra),
            first_diff.map(|i| (i, truth_oldest_first.get(i).copied(), shown.get(i).copied()))
        ),
    );
    same
}

fn state_i64(state: &serde_json::Value, path: &[&str]) -> Option<i64> {
    let mut v = state;
    for key in path {
        v = v.get(key)?;
    }
    v.as_i64()
}

#[test]
#[ignore = "needs a Telegram TEST-server login (RUSTGRAM_DIAG_LOGIN) and the walk state"]
fn live_history_paging_matches_plain_get_history() {
    let Ok(login) = std::env::var("RUSTGRAM_DIAG_LOGIN") else {
        panic!("set RUSTGRAM_DIAG_LOGIN");
    };
    let state_path = std::env::var("RUSTGRAM_DIAG_STATE").unwrap_or_default();
    let state: serde_json::Value = std::fs::read_to_string(&state_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| panic!("set RUSTGRAM_DIAG_STATE to the walk's state.json"));
    let only: Option<String> = std::env::var("RUSTGRAM_DIAG_ONLY").ok();
    let dir = Path::new(&login);
    let _lock = lock_login(dir);
    let log: Log = Arc::new(Mutex::new(Vec::new()));

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => panic!("tokio: {err}"),
    };
    let guard = Arc::new(TestDcGuard::new());
    let (mgr, rpc, user_id) = rt.block_on(async {
        let opts = WorkingDirOpenOptions::new(dir, load_test_credentials())
            .with_test_mode(true)
            .with_transport_factory(guard.clone());
        let mgr = match AccountManager::open_and_unlock(opts, b"") {
            Ok(m) => m,
            Err(err) => panic!("open working dir: {err}"),
        };
        let Some(slot) = mgr.active_index() else {
            panic!("no active account");
        };
        let Some(acc) = mgr.account(slot) else {
            panic!("no account in slot");
        };
        assert!(
            acc.environment == CoreEnvironment::Test,
            "SAFETY: not a test-server account"
        );
        let Some(user_id) = acc.user_id else {
            panic!("not logged in");
        };
        let rpc = acc.rpc.clone();
        let client = acc.client.clone();
        let tl_enums::Config::Config(cfg) = match rpc.invoke(&tl_fns::help::GetConfig).await {
            Ok(c) => c,
            Err(err) => panic!("help.getConfig: {err}"),
        };
        if let Err(err) = guard.register_config(&cfg) {
            panic!("{err}");
        }
        assert!(client.apply_tl_config(&cfg), "test config rejected");
        (mgr, rpc, user_id)
    });

    rpc.ensure_updates_bridge(rt.handle());
    let runtime = match SessionRuntime::start_with_new_session_on(
        user_id,
        ErasedRpcClient::new(LoggingRpc {
            inner: rpc.clone(),
            log: Arc::clone(&log),
        }),
        Some(rpc.subscribe_new_session()),
        Some(rpc.subscribe_auth_failures()),
        rt.handle().clone(),
        SessionRuntimeConfig {
            run_get_difference_on_start: false,
            ..SessionRuntimeConfig::default()
        },
    ) {
        Ok(r) => Arc::new(r),
        Err(err) => panic!("runtime: {err}"),
    };
    let first_live = LiveSession::new(Arc::clone(&runtime), 1);
    let _ = rt.block_on(runtime.wait_ready());
    first_live.start_chats_list_request(|| {});

    let mut chats: Vec<(&str, DataPeerId)> = Vec::new();
    if let Some(id) = state_i64(&state, &["chats", "super", "id"]) {
        chats.push((
            "supergroup",
            DataPeerId::from_channel(tg_data::ChannelId(id.unsigned_abs())),
        ));
    }
    if let Some(id) = state_i64(&state, &["chats", "basic", "id"]) {
        chats.push((
            "basic group",
            DataPeerId::from_chat(tg_data::ChatId(id.unsigned_abs())),
        ));
    }
    if let Some(id) = state_i64(&state, &["ids", "a"]) {
        chats.push((
            "private chat",
            DataPeerId::from_user(tg_data::UserId(id.unsigned_abs())),
        ));
    }
    if let Some(only) = &only {
        chats.retain(|(label, _)| label.contains(only.as_str()));
    }

    // Wait until the dialogs brought the chats' access hashes.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        let known = first_live.read_session(|s| {
            chats.iter().all(|(_, p)| {
                !matches!(
                    tg_api::convert::peers::input_peer_for(s, *p),
                    tl_enums::InputPeer::Empty
                )
            })
        });
        if known {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    let mut all_same = true;
    let scenarios = std::env::var("RUSTGRAM_DIAG_SCENARIOS")
        .unwrap_or_else(|_| "unread_up,bottom_up,top_down".into());
    for (label, data_peer) in &chats {
        let input =
            first_live.read_session(|s| tg_api::convert::peers::input_peer_for(s, *data_peer));
        if matches!(input, tl_enums::InputPeer::Empty) {
            push(
                &log,
                format!("{label}: not among the loaded dialogs, skipped"),
            );
            continue;
        }
        let truth_newest_first = rt.block_on(full_history(&rpc, input));
        let truth: Vec<i32> = truth_newest_first.iter().rev().copied().collect();
        push(
            &log,
            format!(
                "== {label}: plain getHistory paging: {} messages [{}]",
                truth.len(),
                runs(&truth)
            ),
        );
        let (read_inbox, top) = first_live.read_session(|s| {
            s.history(*data_peer).map_or((0, 0), |h| {
                (
                    h.inbox_read_before.map_or(0, |m| m.0),
                    h.top_message_id.map_or(0, |m| m.0),
                )
            })
        });
        push(
            &log,
            format!(
                "   before opening: inbox_read_before={read_inbox} top_message={top} ranges: {}",
                ranges(&first_live, *data_peer)
            ),
        );
        let initial =
            first_live.read_session(|s| s.history(*data_peer).map(|h| h.loaded_ranges.clone()));
        let peer = PeerId(data_peer.0);
        for scenario in scenarios.split(',') {
            // Each scenario starts from what a fresh start has: the dialog's own messages.
            let fresh = initial.clone();
            first_live.write_session(|s| {
                if let (Some(h), Some(fresh)) = (s.history_mut(*data_peer), fresh) {
                    h.loaded_ranges = fresh;
                }
            });
            let live = LiveSession::new(Arc::clone(&runtime), 1);
            push(
                &log,
                format!(
                    "-- {label} / {scenario}: ranges {}",
                    ranges(&live, *data_peer)
                ),
            );
            let mut walker = Walker {
                live: &live,
                peer,
                log: &log,
                step: 0,
            };
            let view = match scenario {
                "unread_up" => {
                    let mut v = walker.open(MsgId::SHOW_AT_UNREAD, "at unread");
                    walker.scroll_up(&mut v);
                    walker.scroll_down(&mut v);
                    v
                }
                // What the window does on opening a chat besides the history page: the
                // pinned-messages prefetch (`prepare_open_chat`) and the pinned bar's reads;
                // the chat is opened twice, as the walk's scenarios do one after another.
                "app_open" => {
                    let pinned = |live: &LiveSession| {
                        let start = Instant::now();
                        let mut ids = Vec::new();
                        while start.elapsed() < Duration::from_secs(10) {
                            ids = live
                                .pinned_full_messages(peer, None)
                                .iter()
                                .map(|m| m.id.0)
                                .collect::<Vec<_>>();
                            if !ids.is_empty() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        ids
                    };
                    crate::open_chat_prefetch::start(&live, *data_peer);
                    let mut v = walker.open(MsgId::SHOW_AT_UNREAD, "at unread (first open)");
                    let ids = pinned(&live);
                    push(
                        &log,
                        format!(
                            "  pinned bar: [{}]  ranges: {}",
                            runs(&ids),
                            ranges(&live, *data_peer)
                        ),
                    );
                    walker.scroll_up(&mut v);
                    let again = LiveSession::new(Arc::clone(&runtime), 1);
                    crate::open_chat_prefetch::start(&again, *data_peer);
                    let ids = pinned(&again);
                    push(
                        &log,
                        format!(
                            "  second open, pinned bar: [{}]  ranges: {}",
                            runs(&ids),
                            ranges(&again, *data_peer)
                        ),
                    );
                    let mut walker2 = Walker {
                        live: &again,
                        peer,
                        log: &log,
                        step: 100,
                    };
                    let mut v2 = walker2.open(MsgId::SHOW_AT_END, "at end (second open)");
                    walker2.scroll_up(&mut v2);
                    compare(&log, &format!("{label} / app_open first open"), &truth, &v);
                    v2
                }
                // The pinned message comes a second time while only the bottom is loaded (a
                // reopened chat, a pinned-cache refresh), then the view scrolls up.
                "pinned_twice" => {
                    let pinned = |live: &LiveSession| {
                        crate::open_chat_prefetch::start(live, *data_peer);
                        let start = Instant::now();
                        while start.elapsed() < Duration::from_secs(10) {
                            let ids: Vec<i32> = live
                                .pinned_full_messages(peer, None)
                                .iter()
                                .map(|m| m.id.0)
                                .collect();
                            if !ids.is_empty() {
                                return ids;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Vec::new()
                    };
                    let mut v = walker.open(MsgId::SHOW_AT_END, "at end");
                    let ids = pinned(&live);
                    push(
                        &log,
                        format!(
                            "  pinned bar: [{}]  ranges: {}",
                            runs(&ids),
                            ranges(&live, *data_peer)
                        ),
                    );
                    let again = LiveSession::new(Arc::clone(&runtime), 1);
                    let ids = pinned(&again);
                    push(
                        &log,
                        format!(
                            "  pinned again: [{}]  ranges: {}",
                            runs(&ids),
                            ranges(&live, *data_peer)
                        ),
                    );
                    walker.scroll_up(&mut v);
                    v
                }
                "bottom_up" => {
                    let mut v = walker.open(MsgId::SHOW_AT_END, "at end");
                    walker.scroll_up(&mut v);
                    v
                }
                "top_down" => {
                    let first = truth.first().copied().unwrap_or(1);
                    let mut v = walker.open(MsgId(first), "at first message");
                    walker.scroll_up(&mut v);
                    walker.scroll_down(&mut v);
                    v
                }
                other => panic!("unknown scenario {other}"),
            };
            all_same &= compare(&log, &format!("{label} / {scenario}"), &truth, &view);
        }
    }
    if let Ok(path) = std::env::var("RUSTGRAM_DIAG_OUT")
        && let Ok(lines) = log.lock()
    {
        let _ = std::fs::write(path, lines.join("\n"));
    }
    drop(first_live);
    drop(runtime);
    drop(mgr);
    rt.shutdown_timeout(Duration::from_secs(5));
    assert!(
        all_same,
        "the view's ids differ from plain getHistory paging"
    );
}
