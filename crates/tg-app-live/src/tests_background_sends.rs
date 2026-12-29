//! Forwards, polls, places, contacts, "Send now", new times and captions do not wait for the server
//! on the caller's thread: they show at once, keep their place in the chat, and a refusal is
//! reported (TGB-3465, TGB-3202).

use crate::window_waits::{in_background, once_loaded, while_drawing};
use std::sync::{Arc, Condvar, Mutex};

use tg_data::{FullMsgId as DataFullMsgId, PeerId as DataPeerId, UserId as DataUserId};
use tg_text::TextWithEntities;
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, SELF_ID, build_live, plain_messages, tl_message, tl_user_peer,
    wait_until,
};
use crate::convert::to_data_msg;
use crate::history_sections::LiveForwardOptions;
use crate::{LivePollOptions, LiveSession};
use tg_app_core::core_types::dto::edit_caption::{EditMediaCaptionRequest, ReplacementMediaFile};
use tg_app_core::core_types::dto::todo::{CreateTodoListRequest, TodoItemInput};
use tg_app_core::history::backend::{
    BackgroundFailure, EditStart, FinishedSubmit, HistoryBackend, HistoryLiveUpdate, HistoryMedia,
    HistoryMessage, Layer233ExtrasBackend, SendMessageExtended, SubmitKind,
};
use tg_app_core::history::sections_model::{
    ContactAttachment, CreatePollRequest, ForwardOptions, LocationAttachment, PollMessageExtras,
    ScheduleTarget, ThreadKey,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};

const LATER: i32 = 1_995_400_000;
const EVEN_LATER: i32 = 1_995_500_000;

fn user() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0)
}

fn saved() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(SELF_ID as u64)).0)
}

/// A server that notes what it gets and answers only once the test lets it.
#[derive(Clone)]
struct Server {
    open: Arc<(Mutex<bool>, Condvar)>,
    refuse: Arc<Mutex<bool>>,
    received: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(rpc: &FakeRpcClient) -> Self {
        let server = Self {
            open: Arc::new((Mutex::new(false), Condvar::new())),
            refuse: Arc::new(Mutex::new(false)),
            received: Arc::new(Mutex::new(Vec::new())),
        };
        let own = server.clone();
        rpc.set_handler(move |ctor, bytes| own.handle(ctor, bytes));
        server
    }

    fn answer_now(&self) {
        let (open, wake) = &*self.open;
        *open.lock().expect("gate") = true;
        wake.notify_all();
    }

    fn silent_again(&self) {
        *self.open.0.lock().expect("gate") = false;
    }

    fn refuse_all(&self) {
        *self.refuse.lock().expect("refuse") = true;
        self.answer_now();
    }

    fn received(&self) -> Vec<String> {
        self.received.lock().expect("received").clone()
    }

    /// Notes `what`, waits for the test, and returns a new message id unless it is refused.
    fn take(&self, what: String) -> Option<i32> {
        let id = {
            let mut received = self.received.lock().expect("received");
            received.push(what);
            500 + 10 * received.len() as i32
        };
        let (open, wake) = &*self.open;
        let mut open = open.lock().expect("gate");
        while !*open {
            open = wake.wait(open).expect("gate");
        }
        (!*self.refuse.lock().expect("refuse")).then_some(id)
    }

    fn handle(&self, ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
        match ctor {
            tl_fns::messages::GetScheduledHistory::CONSTRUCTOR_ID => {
                let mut waiting = tl_message(901, tl_user_peer(PEER_ID), SELF_ID, "later", None);
                if let tl_enums::Message::Message(m) = &mut waiting {
                    m.date = LATER;
                    m.from_scheduled = true;
                }
                Some(plain_messages(vec![waiting], Vec::new()))
            }
            tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID => {
                self.take("file".to_owned())?;
                Some(true.to_bytes())
            }
            tl_fns::messages::SendMessage::CONSTRUCTOR_ID => {
                let req = tl_fns::messages::SendMessage::from_bytes(bytes).ok()?;
                let id = self.take(req.message.clone())?;
                let new = tl_message(id, to_peer(&req.peer), SELF_ID, &req.message, None);
                Some(sent(&[(id, req.random_id)], vec![new], None))
            }
            tl_fns::messages::SendMedia::CONSTRUCTOR_ID => {
                let req = tl_fns::messages::SendMedia::from_bytes(bytes).ok()?;
                let id = self.take(media_name(&req.media).to_owned())?;
                let new = tl_message(id, to_peer(&req.peer), SELF_ID, "", None);
                Some(sent(&[(id, req.random_id)], vec![new], req.schedule_date))
            }
            tl_fns::messages::ForwardMessages::CONSTRUCTOR_ID => {
                let req = tl_fns::messages::ForwardMessages::from_bytes(bytes).ok()?;
                let first = self.take(format!("forward {:?}", req.id))?;
                let ids: Vec<(i32, i64)> = (first..).zip(req.random_id.iter().copied()).collect();
                let new = ids
                    .iter()
                    .map(|&(id, _)| tl_message(id, to_peer(&req.to_peer), SELF_ID, "copy", None))
                    .collect();
                Some(sent(&ids, new, req.schedule_date))
            }
            tl_fns::messages::SendScheduledMessages::CONSTRUCTOR_ID => {
                let req = tl_fns::messages::SendScheduledMessages::from_bytes(bytes).ok()?;
                let id = self.take(format!("now {:?}", req.id))?;
                let new = tl_message(id, tl_user_peer(PEER_ID), SELF_ID, "later", None);
                Some(sent(&[], vec![new], None))
            }
            tl_fns::messages::DeleteScheduledMessages::CONSTRUCTOR_ID => {
                self.take("delete scheduled".to_owned())?;
                Some(sent(&[], Vec::new(), None))
            }
            tl_fns::messages::EditMessage::CONSTRUCTOR_ID => {
                let req = tl_fns::messages::EditMessage::from_bytes(bytes).ok()?;
                let with = if req.media.is_some() {
                    " with file"
                } else {
                    ""
                };
                self.take(format!("edit {}{with}", req.id))?;
                Some(sent(&[], Vec::new(), None))
            }
            _ => None,
        }
    }
}

fn media_name(media: &tl_enums::InputMedia) -> &'static str {
    match media {
        tl_enums::InputMedia::Poll(_) => "poll",
        tl_enums::InputMedia::GeoLive(_) => "live place",
        tl_enums::InputMedia::GeoPoint(_) => "place",
        tl_enums::InputMedia::Contact(_) => "contact",
        tl_enums::InputMedia::Document(_) => "document",
        tl_enums::InputMedia::Todo(_) => "checklist",
        _ => "other media",
    }
}

fn to_peer(peer: &tl_enums::InputPeer) -> tl_enums::Peer {
    match peer {
        tl_enums::InputPeer::User(u) => tl_user_peer(u.user_id),
        _ => tl_user_peer(SELF_ID),
    }
}

/// The answer to a send: the ids of the messages and the messages themselves.
fn sent(ids: &[(i32, i64)], new: Vec<tl_enums::Message>, scheduled: Option<i32>) -> Vec<u8> {
    let mut updates: Vec<tl_enums::Update> = ids
        .iter()
        .map(|&(id, random_id)| {
            tl_enums::Update::MessageID(tl_types::UpdateMessageID { id, random_id })
        })
        .collect();
    updates.extend(new.into_iter().map(|mut message| {
        if let Some(date) = scheduled {
            if let tl_enums::Message::Message(m) = &mut message {
                m.date = date;
                m.from_scheduled = true;
            }
            tl_enums::Update::NewScheduledMessage(tl_types::UpdateNewScheduledMessage { message })
        } else {
            tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
                message,
                pts: 1,
                pts_count: 0,
            })
        }
    }));
    tl_enums::Updates::Updates(tl_types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_795_340_011,
        seq: 0,
    })
    .to_bytes()
}

fn chat() -> (FakeRpcClient, Server, LiveSession) {
    let (rpc, live) = build_live(
        DataPeerId(user().0),
        vec![
            tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None),
            tl_message(11, tl_user_peer(PEER_ID), SELF_ID, "my message", None),
        ],
    );
    let server = Server::start(&rpc);
    (rpc, server, live)
}

fn send_text(live: &mut LiveSession, text: &str) -> HistoryMessage {
    let request = SendMessageExtended {
        text: TextWithEntities::simple(text),
        ..SendMessageExtended::default()
    };
    live.send_message_extended(user(), request).expect("text")
}

fn send_media(live: &mut LiveSession, media: HistoryMedia) -> HistoryMessage {
    let request = SendMessageExtended {
        media: Some(media),
        ..SendMessageExtended::default()
    };
    live.send_message_extended(user(), request).expect("media")
}

fn poll(schedule_date: Option<i32>) -> CreatePollRequest {
    CreatePollRequest {
        question: "Tea or coffee?".to_owned(),
        options: vec!["Tea".to_owned(), "Coffee".to_owned()],
        is_anonymous: true,
        multiple_choice: false,
        is_quiz: false,
        correct_option: None,
        explanation: None,
        silent: false,
        schedule_date,
    }
}

fn place(live_period_secs: Option<u32>) -> HistoryMedia {
    HistoryMedia::Location(LocationAttachment {
        lat: 10.0,
        lon: 20.0,
        venue_title: None,
        venue_address: None,
        live_period_secs,
    })
}

fn contact() -> HistoryMedia {
    HistoryMedia::Contact(ContactAttachment {
        phone_number: "100".to_owned(),
        first_name: "Test".to_owned(),
        last_name: String::new(),
        user_id: None,
    })
}

fn checklist() -> CreateTodoListRequest {
    CreateTodoListRequest {
        title: TextWithEntities::simple("Trip"),
        items: vec![TodoItemInput {
            id: 1,
            text: TextWithEntities::simple("Tickets"),
        }],
        others_can_append: false,
        others_can_complete: false,
    }
}

/// Collects what the view hears until `count` submits ended.
fn finished(live: &mut LiveSession, count: usize) -> (Vec<FinishedSubmit>, Vec<HistoryLiveUpdate>) {
    let mut submits = Vec::new();
    let mut updates = Vec::new();
    assert!(
        wait_until(|| {
            submits.extend(live.take_finished_submits());
            updates.extend(live.drain_history_updates(user()));
            submits.len() >= count
        }),
        "the server's answer never arrived: {submits:?}"
    );
    updates.extend(live.drain_history_updates(user()));
    assert_eq!(submits.len(), count, "{submits:?}");
    (submits, updates)
}

/// The server's next answer to a forward, a poll, an edit or the like.
pub(super) fn wait_submit(live: &mut LiveSession) -> FinishedSubmit {
    let mut all = Vec::new();
    assert!(
        wait_until(|| {
            all.extend(live.take_finished_submits());
            !all.is_empty()
        }),
        "the server's answer never arrived"
    );
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

fn shown(live: &LiveSession) -> Vec<(MsgId, bool)> {
    crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 50, 50)
    })
    .messages
    .iter()
    .map(|m| (m.id, m.extra.send_failed))
    .collect()
}

#[test]
fn everything_sent_in_a_chat_shows_at_once_and_arrives_in_the_order_of_the_clicks() {
    let (_rpc, server, mut live) = chat();
    // The server is silent: a call that waited for it would never return.
    let mut pending = vec![send_text(&mut live, "before")];
    pending.extend(
        live.forward_messages_with_options(
            user(),
            &[MsgId(10), MsgId(11)],
            user(),
            ForwardOptions::default(),
        )
        .expect("forward"),
    );
    pending.push(
        live.send_poll_with_options(user(), None, poll(None), LivePollOptions::default())
            .expect("poll"),
    );
    pending.push(
        live.send_poll_with_extras(user(), None, poll(None), PollMessageExtras::default())
            .expect("poll with extras"),
    );
    pending.push(send_media(&mut live, place(Some(900))));
    pending.push(send_media(&mut live, contact()));
    pending.push(
        live.create_todo_list(user(), checklist())
            .expect("checklist"),
    );
    pending.extend(
        live.forward_messages(user(), &[MsgId(10)], user())
            .expect("plain forward"),
    );
    pending.push(send_text(&mut live, "after"));
    assert_eq!(pending.len(), 10);
    for message in &pending {
        assert!(message.id.is_local() && message.is_sending, "{message:?}");
    }
    assert_eq!(pending[1].text.text, "hello");
    assert!(pending[1].forward.is_some() && pending[2].forward.is_some());
    assert!(matches!(&pending[3].media, Some(HistoryMedia::Poll(p)) if p.options.len() == 2));
    assert!(matches!(pending[5].media, Some(HistoryMedia::Location(_))));
    // They are part of the chat, in the same order, with what they send.
    let slice = crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 50, 50)
    });
    let waiting: Vec<_> = slice.messages.iter().filter(|m| m.id.is_local()).collect();
    let ids: Vec<MsgId> = waiting.iter().map(|m| m.id).collect();
    assert_eq!(ids, pending.iter().map(|m| m.id).collect::<Vec<_>>());
    assert!(matches!(waiting[3].media, Some(HistoryMedia::Poll(_))));

    server.answer_now();
    let (submits, updates) = finished(&mut live, 7);
    assert!(submits.iter().all(|s| s.error.is_none()), "{submits:?}");
    assert_eq!(submits[0].kind, SubmitKind::Forward);
    assert_eq!(submits[0].msg_id, pending[1].id);
    assert_eq!(submits[0].sent, [MsgId(520), MsgId(521)]);
    assert!(wait_until(|| server.received().len() == 9));
    assert_eq!(
        server.received(),
        [
            "before",
            "forward [10, 11]",
            "poll",
            "poll",
            "live place",
            "contact",
            "checklist",
            "forward [10]",
            "after"
        ]
    );
    let replaced = updates.iter().any(|u| {
        matches!(u, HistoryLiveUpdate::LocalMessageSent { local_id, message }
            if *local_id == pending[1].id && message.id == MsgId(520))
    });
    assert!(replaced, "{updates:?}");
    assert!(wait_until(|| {
        let _ = live.drain_history_updates(user());
        shown(&live).iter().all(|(id, _)| !id.is_local())
    }));
}

#[test]
fn a_forward_is_asked_for_once_with_the_random_ids_of_its_pending_messages() {
    let (rpc, server, mut live) = chat();
    live.forward_messages(user(), &[MsgId(10), MsgId(11)], user())
        .expect("forward");
    let random_ids = live.read_session(|s| {
        s.stored_message_ids(DataPeerId(user().0))
            .filter(|id| id.is_client())
            .count()
    });
    assert_eq!(random_ids, 2);
    server.answer_now();
    let _ = finished(&mut live, 1);
    let requests = rpc.calls::<tl_fns::messages::ForwardMessages>();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].random_id.len(), 2);
    assert_ne!(requests[0].random_id[0], requests[0].random_id[1]);
    // `updateMessageID` found the pending messages by these ids: nothing is there twice.
    let ids: Vec<MsgId> = shown(&live).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [MsgId(10), MsgId(11), MsgId(510), MsgId(511)]);
}

#[test]
fn refused_messages_stay_as_not_sent_and_are_reported_whichever_chat_is_open() {
    let (_rpc, server, mut live) = chat();
    let forwarded = live
        .forward_messages(user(), &[MsgId(10)], user())
        .expect("forward");
    let sent = [
        forwarded[0].id,
        live.send_poll(user(), None, poll(None)).expect("poll").id,
        send_media(&mut live, place(None)).id,
        send_media(&mut live, contact()).id,
    ];
    server.refuse_all();
    let mut submits = Vec::new();
    let mut elsewhere = Vec::new();
    assert!(wait_until(|| {
        submits.extend(live.take_finished_submits());
        elsewhere.extend(live.drain_history_updates(saved()));
        submits.len() == 4
    }));
    let kinds: Vec<(SubmitKind, MsgId)> = submits.iter().map(|s| (s.kind, s.msg_id)).collect();
    assert_eq!(
        kinds,
        [
            (SubmitKind::Forward, sent[0]),
            (SubmitKind::Poll, sent[1]),
            (SubmitKind::Media, sent[2]),
            (SubmitKind::Media, sent[3]),
        ]
    );
    assert!(submits.iter().all(|s| s.error.is_some()));
    let failed: Vec<MsgId> = shown(&live)
        .into_iter()
        .filter(|(_, failed)| *failed)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(failed, sent);
    // The text of a forwarded message is no draft of the user.
    live.finish_drafts();
    assert!(live.load_rich_draft(ThreadKey::Main(user())).is_none());
}

#[test]
fn the_open_chat_marks_a_refused_forward_without_calling_it_a_typed_text() {
    let (_rpc, server, mut live) = chat();
    let id = live
        .forward_messages(user(), &[MsgId(10)], user())
        .expect("forward")[0]
        .id;
    server.refuse_all();
    let (submits, updates) = finished(&mut live, 1);
    assert!(submits[0].error.is_some());
    assert!(
        updates.contains(&HistoryLiveUpdate::LocalMessageNotSent(id)),
        "{updates:?}"
    );
    assert!(
        !updates
            .iter()
            .any(|u| matches!(u, HistoryLiveUpdate::LocalMessageFailed { .. }))
    );
}

#[test]
fn scheduled_forwards_and_polls_wait_in_the_scheduled_list() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    let options = LiveForwardOptions {
        schedule_date: Some(LATER),
        ..LiveForwardOptions::default()
    };
    let forwarded = live
        .forward_messages_extended(user(), &[MsgId(10), MsgId(11)], user(), options)
        .expect("forward");
    assert_eq!(forwarded.len(), 2);
    let scheduled_poll = live
        .send_poll(user(), None, poll(Some(EVEN_LATER)))
        .expect("poll");
    assert_eq!(scheduled_poll.extra.scheduled_date, Some(EVEN_LATER));
    let list = live.scheduled_messages(user(), None);
    assert_eq!(list.len(), 4);
    assert_eq!(list.iter().filter(|m| m.is_sending).count(), 3);
    assert!(shown(&live).iter().all(|(id, _)| !id.is_local()));

    server.answer_now();
    let (submits, _) = finished(&mut live, 2);
    assert_eq!(submits[0].sent, [MsgId(510), MsgId(511)]);
    let list = live.scheduled_messages(user(), None);
    let mut ids: Vec<i32> = list.iter().map(|m| m.id.0).collect();
    ids.sort_unstable();
    assert_eq!(ids, [510, 511, 520, 901]);
    assert!(list.iter().all(|m| !m.is_sending));

    server.silent_again();
    let refused = live
        .send_poll(user(), None, poll(Some(LATER)))
        .expect("poll");
    server.refuse_all();
    let (submits, _) = finished(&mut live, 1);
    assert!(submits[0].error.is_some());
    // It holds no text for the field of the list.
    let place = tg_app_core::history::backend::SendPlace::scheduled(user(), None);
    assert!(live.refused_sends(Some(place)).is_empty());
    let list = live.scheduled_messages(user(), None);
    let message = list.iter().find(|m| m.id == refused.id).expect("kept");
    assert!(message.extra.send_failed);
    live.discard_refused_send(&[refused.id]);
    assert_eq!(live.scheduled_messages(user(), None).len(), 4);
}

#[test]
fn send_now_keeps_the_message_in_its_list_until_the_server_sent_it() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    send_text(&mut live, "before");
    let message = live.send_scheduled_now(user(), MsgId(901)).expect("now");
    assert!(message.is_sending);
    // A second click asks for nothing more.
    live.send_scheduled_now(user(), MsgId(901)).expect("again");
    live.reschedule_message(user(), MsgId(901), ScheduleTarget::WhenOnline)
        .expect("busy");
    send_text(&mut live, "after");
    assert!(live.scheduled_messages(user(), None)[0].is_sending);

    server.answer_now();
    let (submits, _) = finished(&mut live, 1);
    assert_eq!(submits[0].kind, SubmitKind::SendNow);
    assert_eq!(submits[0].sent, [MsgId(520)]);
    assert!(live.scheduled_messages(user(), None).is_empty());
    assert!(wait_until(|| server.received().len() == 3));
    assert_eq!(server.received(), ["before", "now [901]", "after"]);
}

#[test]
fn a_refused_send_now_leaves_the_message_scheduled() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    live.send_scheduled_now(user(), MsgId(901)).expect("now");
    server.refuse_all();
    let (submits, _) = finished(&mut live, 1);
    assert!(submits[0].error.is_some());
    let list = live.scheduled_messages(user(), None);
    assert!(!list[0].is_sending, "it can be tried again");
    assert_eq!(list[0].extra.scheduled_date, Some(LATER));
}

fn at(date: i32) -> ScheduleTarget {
    ScheduleTarget::Timestamp(date)
}

#[test]
fn a_new_time_shows_once_the_server_took_it_and_the_old_one_stays_when_refused() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    send_text(&mut live, "before");
    let message = live
        .reschedule_message(user(), MsgId(901), at(EVEN_LATER))
        .expect("new time");
    assert!(message.is_sending);
    send_text(&mut live, "after");
    let waiting = live.scheduled_messages(user(), None);
    assert!(waiting[0].is_sending);
    assert_eq!(waiting[0].extra.scheduled_date, Some(LATER));

    server.answer_now();
    let (submits, _) = finished(&mut live, 1);
    assert_eq!(submits[0].kind, SubmitKind::Reschedule);
    let moved = live.scheduled_messages(user(), None);
    assert!(!moved[0].is_sending);
    assert_eq!(moved[0].extra.scheduled_date, Some(EVEN_LATER));
    assert!(wait_until(|| server.received().len() == 3));
    assert_eq!(server.received(), ["before", "edit 901", "after"]);

    server.refuse_all();
    live.reschedule_message(user(), MsgId(901), at(LATER))
        .expect("back");
    let (submits, _) = finished(&mut live, 1);
    assert!(submits[0].error.is_some());
    let kept = live.scheduled_messages(user(), None);
    assert!(!kept[0].is_sending);
    assert_eq!(kept[0].extra.scheduled_date, Some(EVEN_LATER));
}

/// A request for each part could split the album when one of them is refused.
#[test]
fn an_album_gets_its_new_time_by_one_request() {
    let (rpc, server, mut live) = chat();
    let own = server.clone();
    rpc.set_handler(move |ctor, bytes| {
        if ctor != tl_fns::messages::GetScheduledHistory::CONSTRUCTOR_ID {
            return own.handle(ctor, bytes);
        }
        let part = |id, album| {
            let mut part = tl_message(id, tl_user_peer(PEER_ID), SELF_ID, "", None);
            if let tl_enums::Message::Message(m) = &mut part {
                m.date = LATER;
                m.from_scheduled = true;
                m.grouped_id = album;
                m.invert_media = true;
                m.schedule_repeat_period = Some(86_400);
            }
            part
        };
        let list = vec![part(901, Some(5)), part(902, Some(5)), part(903, None)];
        Some(plain_messages(list, Vec::new()))
    });
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        3
    );
    live.reschedule_message(user(), MsgId(902), at(EVEN_LATER))
        .expect("new time");
    let list = live.scheduled_messages(user(), None);
    let waiting = list.iter().filter(|m| m.is_sending).map(|m| m.id.0);
    assert_eq!(waiting.collect::<Vec<_>>(), [901, 902]);
    server.answer_now();
    finished(&mut live, 1);
    let list = live.scheduled_messages(user(), None);
    let times: Vec<_> = list
        .iter()
        .map(|m| (m.id.0, m.extra.scheduled_date, m.is_sending))
        .collect();
    assert_eq!(
        times,
        [
            (903, Some(LATER), false),
            (901, Some(EVEN_LATER), false),
            (902, Some(EVEN_LATER), false),
        ]
    );
    let asked = rpc.calls::<tl_fns::messages::EditMessage>();
    assert_eq!(asked.len(), 1);
    // It repeats as before, and its text stays above the picture.
    assert_eq!(asked[0].schedule_repeat_period, Some(86_400));
    assert!(asked[0].invert_media);
}

/// It used to report an error after ten seconds while the change stayed queued and was made later.
#[test]
fn a_slow_server_is_no_refusal_of_a_new_time() {
    let (rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    live.reschedule_message(user(), MsgId(901), at(EVEN_LATER))
        .expect("new time");
    std::thread::sleep(std::time::Duration::from_secs(11));
    assert!(live.take_finished_submits().is_empty());
    assert!(live.scheduled_messages(user(), None)[0].is_sending);
    server.answer_now();
    let (submits, _) = finished(&mut live, 1);
    assert_eq!(submits[0].error, None);
    let moved = live.scheduled_messages(user(), None);
    assert_eq!(moved[0].extra.scheduled_date, Some(EVEN_LATER));
    assert_eq!(rpc.calls::<tl_fns::messages::EditMessage>().len(), 1);
}

fn caption(text: &str, file: Option<ReplacementMediaFile>) -> EditMediaCaptionRequest {
    EditMediaCaptionRequest {
        caption: TextWithEntities::simple(text),
        invert_media: false,
        spoiler: false,
        replacement_media: file,
    }
}

fn text_of(live: &LiveSession, id: MsgId) -> Option<String> {
    live.read_session(|s| {
        let id = DataFullMsgId::new(DataPeerId(user().0), to_data_msg(id));
        s.message(id).and_then(|m| m.text()).map(|t| t.text.clone())
    })
}

#[test]
fn a_caption_is_saved_in_the_background_and_a_refused_one_changes_nothing() {
    let (_rpc, server, mut live) = chat();
    send_text(&mut live, "before");
    let start = live
        .edit_message_media(user(), MsgId(11), caption("better", None))
        .expect("caption");
    assert_eq!(start, EditStart::Saving);
    send_text(&mut live, "after");
    assert_eq!(text_of(&live, MsgId(11)).as_deref(), Some("my message"));

    server.answer_now();
    let (submits, _) = finished(&mut live, 1);
    assert_eq!(submits[0].kind, SubmitKind::Caption);
    assert_eq!(submits[0].msg_id, MsgId(11));
    let edited = submits[0].message.as_ref().expect("the edited message");
    assert_eq!(edited.text.text, "better");
    assert!(wait_until(|| server.received().len() == 3));
    assert_eq!(server.received(), ["before", "edit 11", "after"]);

    server.refuse_all();
    live.edit_message_media(user(), MsgId(11), caption("worse", None))
        .expect("caption");
    let (submits, _) = finished(&mut live, 1);
    assert!(submits[0].error.is_some() && submits[0].message.is_none());
    assert_eq!(text_of(&live, MsgId(11)).as_deref(), Some("better"));
}

#[test]
fn a_new_file_goes_up_in_the_background_before_its_edit() {
    let (_rpc, server, mut live) = chat();
    let file = ReplacementMediaFile::from_bytes("new.pdf", vec![7; 64]);
    let start = live
        .edit_message_media(user(), MsgId(11), caption("with a file", Some(file)))
        .expect("caption");
    assert_eq!(start, EditStart::Saving);
    assert!(wait_until(|| server.received() == ["file"]));
    assert!(live.take_finished_submits().is_empty());
    server.answer_now();
    let (submits, _) = finished(&mut live, 1);
    assert_eq!(submits[0].error, None);
    assert_eq!(server.received(), ["file", "edit 11 with file"]);
}

#[test]
fn forward_to_takes_the_message_of_the_chat_it_was_chosen_in() {
    let (rpc, server, mut live) = chat();
    server.answer_now();
    let channel = |id: u64| DataPeerId::from_channel(tg_data::ChannelId(id));
    live.write_session(|s| {
        for (id, date) in [(701, 1_760_000_900), (702, 1_760_000_100)] {
            let mut ch = tg_data::Channel::new(tg_data::ChannelId(id));
            ch.access_hash = id;
            s.upsert_channel(ch, tg_data::PeerUpdateFlags::NAME);
            let text = tg_data::TextWithEntities::plain(format!("post of {id}"));
            let peer = channel(id);
            let post = tg_data::Message::new_text(peer, tg_data::MsgId(57), Some(peer), date, text);
            s.insert_message(post);
        }
    });
    let known = live.read_session(crate::convert::known_peer_ids);
    let own = [701, 702]
        .into_iter()
        .map(channel)
        .max_by_key(|p| known.iter().position(|k| k == p))
        .expect("a channel");
    // "Forward to..." -> "Saved Messages".
    tg_app_core::info::backend::InfoBackend::forward_messages(
        &mut live,
        Some(PeerId(own.0)),
        &[saved()],
        &[57],
        "",
    )
    .expect("forward");
    assert!(wait_until(|| !rpc
        .calls::<tl_fns::messages::ForwardMessages>()
        .is_empty()));
    let from = rpc.calls::<tl_fns::messages::ForwardMessages>()[0]
        .from_peer
        .clone();
    let tl_enums::InputPeer::Channel(from) = from else {
        panic!("not a channel: {from:?}");
    };
    assert_eq!(channel(from.channel_id as u64), own, "known: {known:?}");
}

#[test]
fn a_newer_caption_is_not_replaced_by_an_older_one_with_a_file() {
    let (rpc, server, mut live) = chat();
    let file = ReplacementMediaFile::from_bytes("new.pdf", vec![7; 64]);
    live.edit_message_media(user(), MsgId(11), caption("older", Some(file)))
        .expect("caption");
    assert!(wait_until(|| server.received() == ["file"]));
    // The person closes the box and saves another caption.
    live.edit_message_media(user(), MsgId(11), caption("newer", None))
        .expect("caption");
    std::thread::sleep(std::time::Duration::from_millis(300));
    server.answer_now();
    let _ = finished(&mut live, 2);
    let order: Vec<Option<String>> = rpc
        .calls::<tl_fns::messages::EditMessage>()
        .into_iter()
        .map(|req| req.message)
        .collect();
    assert_eq!(order, [Some("older".to_owned()), Some("newer".to_owned())]);
}

#[test]
fn messages_of_an_unknown_chat_are_not_forwarded() {
    let (rpc, server, mut live) = chat();
    server.answer_now();
    let forward = tg_app_core::info::backend::InfoBackend::forward_messages(
        &mut live,
        None,
        &[saved()],
        &[10],
        "",
    );
    assert!(forward.is_err());
    assert!(rpc.calls::<tl_fns::messages::ForwardMessages>().is_empty());
}

/// The same photo is in two chats, as after every forward: the viewer acts on the message it shows.
#[test]
fn the_viewer_deletes_and_forwards_the_message_it_shows() {
    use tg_app_core::media::backend::{MediaBackend, MediaItemId, MediaRef};
    let (rpc, server, mut live) = chat();
    server.answer_now();
    live.write_session(|s| {
        for (peer, msg) in [(saved(), 40), (user(), 41)] {
            let peer = DataPeerId(peer.0);
            let empty = tg_data::TextWithEntities::default;
            let mut m = tg_data::Message::new_text(
                peer,
                tg_data::MsgId(msg),
                Some(peer),
                1_760_000_000,
                empty(),
            );
            let photo = tg_data::PhotoData {
                id: tg_data::PhotoId(77),
                ..tg_data::PhotoData::default()
            };
            m.content = tg_data::MessageContent::Regular {
                text: empty(),
                media: tg_data::MessageMedia::Photo(Box::new(photo)),
            };
            s.insert_message(m);
        }
    });
    let shown = MediaRef::new(user().0, 41, MediaItemId(77));
    assert_eq!(live.get_item(shown).map(|item| item.msg_id), Some(41));
    live.forward_item_to(shown, saved().0).expect("forward");
    HistoryBackend::delete_messages(&mut live, user(), &[MsgId(shown.msg_id)], true)
        .expect("delete");
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::messages::ForwardMessages>().is_empty()
            && !rpc.calls::<tl_fns::messages::DeleteMessages>().is_empty()
    }));
    let forward = &rpc.calls::<tl_fns::messages::ForwardMessages>()[0];
    assert_eq!(forward.id, [41]);
    let delete = &rpc.calls::<tl_fns::messages::DeleteMessages>()[0];
    assert_eq!(delete.id, [41], "not the copy in Saved Messages");
    let _ = live.take_finished_submits();
}

/// An edit without a file waits only while an earlier one of the same message uploads.
#[test]
fn a_failed_upload_does_not_hold_up_the_next_caption() {
    let (rpc, server, mut live) = chat();
    let file = ReplacementMediaFile::from_bytes("new.pdf", vec![7; 64]);
    live.edit_message_media(user(), MsgId(11), caption("older", Some(file)))
        .expect("caption");
    assert!(wait_until(|| server.received() == ["file"]));
    live.edit_message_media(user(), MsgId(11), caption("newer", None))
        .expect("caption");
    live.edit_message_media(user(), MsgId(10), caption("other", None))
        .expect("caption");
    assert!(
        wait_until(|| server.received().iter().any(|r| r == "edit 10")),
        "another message does not wait"
    );
    server.refuse_all();
    let (submits, _) = finished(&mut live, 3);
    assert!(submits.iter().all(|s| s.error.is_some()), "{submits:?}");
    let sent: Vec<Option<String>> = rpc
        .calls::<tl_fns::messages::EditMessage>()
        .into_iter()
        .map(|req| req.message)
        .collect();
    assert_eq!(sent, [Some("other".to_owned()), Some("newer".to_owned())]);
}

#[test]
fn stars_go_to_no_guessed_channel() {
    use tg_app_core::payments::backend::PaymentsBackend;
    let (rpc, _server, mut live) = chat();
    live.write_session(|s| {
        let mut ch = tg_data::Channel::new(tg_data::ChannelId(701));
        ch.access_hash = 701;
        s.upsert_channel(ch, tg_data::PeerUpdateFlags::NAME);
        let peer = DataPeerId::from_channel(tg_data::ChannelId(701));
        let text = tg_data::TextWithEntities::plain("post".to_owned());
        let post = tg_data::Message::new_text(peer, tg_data::MsgId(57), Some(peer), 1, text);
        s.insert_message(post);
    });
    assert!(live.confirm_paid_reaction(57, 50, false).is_err());
    assert!(rpc.calls::<tl_fns::messages::SendPaidReaction>().is_empty());
}

#[test]
fn a_caption_saved_twice_is_answered_twice_and_in_order() {
    let (_rpc, server, mut live) = chat();
    let file = ReplacementMediaFile::from_bytes("new.pdf", vec![7; 64]);
    let edit = |live: &mut LiveSession, request| {
        let start = live.edit_message_media(user(), MsgId(11), request);
        assert_eq!(start.expect("edit"), EditStart::Saving);
    };
    edit(&mut live, caption("first", Some(file)));
    edit(&mut live, caption("second", None));
    assert!(wait_until(|| server.received().len() == 1));
    assert_eq!(server.received(), ["file"], "the later one waits");
    server.answer_now();
    let (submits, _) = finished(&mut live, 2);
    let texts: Vec<_> = submits
        .iter()
        .map(|s| s.message.as_ref().map(|m| m.text.text.clone()))
        .collect();
    assert_eq!(texts, [Some("first".to_owned()), Some("second".to_owned())]);
    assert_eq!(text_of(&live, MsgId(11)).as_deref(), Some("second"));
}

#[test]
fn deleting_a_scheduled_message_does_not_wait_and_a_refusal_brings_it_back() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    let delete = |live: &mut LiveSession| {
        live.delete_scheduled_messages(user(), &[MsgId(901)])
            .expect("delete");
        assert!(live.scheduled_messages(user(), None).is_empty());
    };
    delete(&mut live);
    assert!(wait_until(|| server.received() == ["delete scheduled"]));
    // Loading the list again does not show what is being deleted.
    in_background(|| live.refresh_scheduled_messages(user(), 0, true)).expect("list");
    assert!(live.scheduled_messages(user(), None).is_empty());
    server.refuse_all();
    let mut failures = Vec::new();
    assert!(wait_until(|| {
        failures.extend(live.take_background_failures());
        !failures.is_empty() && live.scheduled_messages(user(), None).len() == 1
    }));
    let [
        BackgroundFailure::Delete {
            scheduled: true,
            count: 1,
            error,
        },
    ] = failures.as_slice()
    else {
        panic!("{failures:?}");
    };
    assert!(!error.is_empty());

    *server.refuse.lock().expect("refuse") = false;
    delete(&mut live);
    assert!(wait_until(|| server.received().len() == 2));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(live.scheduled_messages(user(), None).is_empty());
    assert!(live.take_background_failures().is_empty());
}

#[test]
fn answers_of_every_kind_are_reported_in_the_order_of_the_clicks() {
    let (_rpc, server, mut live) = chat();
    assert_eq!(
        once_loaded(&live, || live.scheduled_messages(user(), None)).len(),
        1
    );
    let mut clicked = Vec::new();
    for _ in 0..5 {
        live.forward_messages(user(), &[MsgId(10)], user())
            .expect("forward");
        live.edit_message_media(user(), MsgId(11), caption("new", None))
            .expect("caption");
        send_media(&mut live, contact());
        live.send_poll(user(), None, poll(Some(LATER)))
            .expect("scheduled poll");
        live.send_poll(user(), None, poll(None)).expect("poll");
        clicked.extend([
            SubmitKind::Forward,
            SubmitKind::Caption,
            SubmitKind::Media,
            SubmitKind::Poll,
            SubmitKind::Poll,
        ]);
    }
    server.answer_now();
    let mut reported = Vec::new();
    assert!(wait_until(|| {
        reported.extend(live.take_finished_submits().into_iter().map(|s| s.kind));
        reported.len() == clicked.len()
    }));
    assert_eq!(reported, clicked);
}

/// Tracks of the own list show at once, go out as one album between the texts around them, and a
/// refusal leaves them as not sent.
#[test]
fn music_keeps_its_place_between_the_texts_and_a_refusal_is_told() {
    let track = |id: i64| tg_app_core::info::backend::SavedMusicTrack {
        document_id: id,
        access_hash: id,
        file_reference: vec![1],
        title: format!("Track {id}"),
        performer: "Somebody".to_owned(),
        duration_secs: 60,
        size_bytes: 1000,
        saved_on_profile: true,
    };
    let (rpc, _server, mut live) = chat();
    rpc.set_handler(|_, _| None);
    rpc.refuse_with(Some("CHAT_WRITE_FORBIDDEN"));
    rpc.hold();
    let sent = while_drawing(|| {
        send_text(&mut live, "before");
        let sent = live.send_saved_music(user(), &[track(1), track(2)]);
        send_text(&mut live, "after");
        sent.expect("two pending messages")
    });
    assert_eq!(sent.len(), 2);
    let pending = shown(&live);
    let place = |id| pending.iter().position(|(shown, _)| *shown == id);
    assert!(place(sent[0].id).is_some() && place(sent[0].id) < place(sent[1].id));
    rpc.answer();
    let sends = || -> Vec<u32> {
        use tl_fns::messages as m;
        let mut all = rpc.constructors();
        all.retain(|ctor| {
            [
                m::SendMessage::CONSTRUCTOR_ID,
                m::SendMultiMedia::CONSTRUCTOR_ID,
            ]
            .contains(ctor)
        });
        all
    };
    assert!(wait_until(|| sends().len() == 3), "{:?}", sends());
    assert_eq!(sends()[1], tl_fns::messages::SendMultiMedia::CONSTRUCTOR_ID);
    let failed = |live: &LiveSession| {
        let shown = shown(live);
        sent.iter().all(|m| shown.contains(&(m.id, true)))
    };
    assert!(wait_until(|| {
        let _ = live.drain_history_updates(user());
        failed(&live)
    }));
}
