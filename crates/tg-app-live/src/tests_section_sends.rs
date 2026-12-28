//! Topics, channel direct messages, scheduled messages, Articles and edits do not wait for the
//! server on the caller's thread: they show at once, keep their order, and a refused one comes
//! back (TGB-3441).

use crate::window_waits::in_background;
use std::sync::{Arc, Condvar, Mutex};

use tg_data::{ChannelId, FullMsgId as DataFullMsgId, PeerId as DataPeerId, UserId as DataUserId};
use tg_iv::editor::EditorState;
use tg_iv::rich_page::{
    InMemoryMediaResolver, RichBlock, RichMessageLimits, RichPage, SerializeRichMessageMode,
};
use tg_text::TextWithEntities;
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, Reply, SELF_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::convert::to_data_msg;
use tg_app_core::core_types::dto::monoforum::{SuggestOptions, SuggestedPrice};
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{
    BackgroundFailure, EditStart, FinishedSubmit, HistoryBackend, HistoryLiveUpdate,
    HistoryMessage, Layer233ExtrasBackend, SendMessageExtended, SendPlace, SubmitKind,
};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};

const GROUP_ID: i64 = 700;
const LATER: i32 = 1_995_400_000;

fn user() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0)
}

fn group() -> PeerId {
    PeerId(DataPeerId::from_channel(ChannelId(GROUP_ID as u64)).0)
}

fn topic() -> ThreadKey {
    ThreadKey::Topic {
        peer_id: group(),
        topic_root_id: MsgId(5),
    }
}

fn direct_messages() -> ThreadKey {
    ThreadKey::SavedSublist {
        peer_id: group(),
        sublist_peer_id: user(),
    }
}

/// A server that answers sends and edits only once the test lets it.
#[derive(Clone)]
struct Server {
    open: Arc<(Mutex<bool>, Condvar)>,
    refuse: Arc<Mutex<bool>>,
    /// Refuses the requests that begin with this.
    refuse_text: Arc<Mutex<Option<&'static str>>>,
    received: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(rpc: &FakeRpcClient) -> Self {
        let server = Self {
            open: Arc::new((Mutex::new(false), Condvar::new())),
            refuse: Arc::new(Mutex::new(false)),
            refuse_text: Arc::new(Mutex::new(None)),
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

    fn refuse_text(&self, start: Option<&'static str>) {
        *self.refuse_text.lock().expect("refuse") = start;
    }

    fn wait_again(&self) {
        *self.open.0.lock().expect("gate") = false;
    }

    fn refuse_all(&self) {
        *self.refuse.lock().expect("refuse") = true;
        self.answer_now();
    }

    fn received(&self) -> Vec<String> {
        self.received.lock().expect("received").clone()
    }

    /// Notes `what`, waits for the test, and returns the new message's id unless it is refused.
    fn take(&self, what: String) -> Option<i32> {
        let refused = self
            .refuse_text
            .lock()
            .expect("refuse")
            .is_some_and(|start| what.starts_with(start));
        let id = {
            let mut received = self.received.lock().expect("received");
            received.push(what);
            500 + received.len() as i32
        };
        let (open, wake) = &*self.open;
        let mut open = open.lock().expect("gate");
        while !*open {
            open = wake.wait(open).expect("gate");
        }
        (!refused && !*self.refuse.lock().expect("refuse")).then_some(id)
    }

    fn handle(&self, ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
        if ctor == tl_fns::messages::SendMessage::CONSTRUCTOR_ID {
            let req = tl_fns::messages::SendMessage::from_bytes(bytes).ok()?;
            let name = if req.rich_message.is_some() {
                "article".to_owned()
            } else {
                req.message.clone()
            };
            let id = self.take(name)?;
            let (to, in_channel) = target(&req.peer);
            let in_topic = matches!(&req.reply_to, Some(tl_enums::InputReplyTo::Message(_)));
            let reply = (in_channel && in_topic).then(|| Reply {
                to: 5,
                top: Some(5),
                ..Reply::default()
            });
            let mut message = tl_message(id, to, SELF_ID, &req.message, reply);
            let new = if let Some(date) = req.schedule_date {
                if let tl_enums::Message::Message(m) = &mut message {
                    m.date = date;
                    m.from_scheduled = true;
                }
                tl_enums::Update::NewScheduledMessage(tl_types::UpdateNewScheduledMessage {
                    message,
                })
            } else {
                new_message(message, in_channel)
            };
            return Some(answer(id, req.random_id, new));
        }
        if ctor == tl_fns::messages::ForwardMessages::CONSTRUCTOR_ID {
            let req = tl_fns::messages::ForwardMessages::from_bytes(bytes).ok()?;
            let id = self.take(format!("terms for {}", req.id[0]))?;
            let (to, in_channel) = target(&req.to_peer);
            let message = tl_message(id, to, SELF_ID, "my post", None);
            return Some(answer(
                id,
                req.random_id[0],
                new_message(message, in_channel),
            ));
        }
        if ctor == tl_fns::messages::EditMessage::CONSTRUCTOR_ID {
            let req = tl_fns::messages::EditMessage::from_bytes(bytes).ok()?;
            let text = req.message.unwrap_or_default();
            self.take(format!("edit {}", req.id))?;
            let mut message = tl_message(req.id, tl_user_peer(PEER_ID), SELF_ID, &text, None);
            if let tl_enums::Message::Message(m) = &mut message {
                m.edit_date = Some(1_795_350_000);
            }
            return Some(updates(vec![tl_enums::Update::EditMessage(
                tl_types::UpdateEditMessage {
                    message,
                    pts: 2,
                    pts_count: 1,
                },
            )]));
        }
        None
    }
}

fn target(peer: &tl_enums::InputPeer) -> (tl_enums::Peer, bool) {
    match peer {
        tl_enums::InputPeer::Channel(c) => (
            tl_enums::Peer::Channel(tl_types::PeerChannel {
                channel_id: c.channel_id,
            }),
            true,
        ),
        _ => (tl_user_peer(PEER_ID), false),
    }
}

fn new_message(message: tl_enums::Message, in_channel: bool) -> tl_enums::Update {
    if in_channel {
        tl_enums::Update::NewChannelMessage(tl_types::UpdateNewChannelMessage {
            message,
            pts: 1,
            pts_count: 0,
        })
    } else {
        tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message,
            pts: 1,
            pts_count: 0,
        })
    }
}

fn answer(id: i32, random_id: i64, new: tl_enums::Update) -> Vec<u8> {
    updates(vec![
        tl_enums::Update::MessageID(tl_types::UpdateMessageID { id, random_id }),
        new,
    ])
}

fn updates(updates: Vec<tl_enums::Update>) -> Vec<u8> {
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

fn to_topic(text: &str) -> SendMessageExtended {
    SendMessageExtended {
        text: TextWithEntities::simple(text),
        thread_key: Some(topic()),
        ..SendMessageExtended::default()
    }
}

fn scheduled(text: &str) -> SendMessageExtended {
    SendMessageExtended {
        text: TextWithEntities::simple(text),
        schedule_date: Some(LATER),
        ..SendMessageExtended::default()
    }
}

fn texts(messages: &[HistoryMessage]) -> Vec<(&str, bool)> {
    messages
        .iter()
        .map(|m| (m.text.text.as_str(), m.id.is_local()))
        .collect()
}

fn article(title: &str) -> (tl_types::InputRichMessage, RichPage) {
    let page = RichPage {
        blocks: vec![RichBlock::heading(1, title)],
        ..RichPage::default()
    };
    let input = EditorState::from_rich_page(page.clone(), RichMessageLimits::default())
        .to_input_rich_message(
            SerializeRichMessageMode::FinalSubmit,
            &InMemoryMediaResolver::default(),
        )
        .value
        .expect("serialized Article");
    (input, page)
}

fn finished(live: &mut LiveSession) -> FinishedSubmit {
    finished_all(live, 1).remove(0)
}

fn finished_all(live: &mut LiveSession, count: usize) -> Vec<FinishedSubmit> {
    let mut all = Vec::new();
    assert!(
        wait_until(|| {
            // The answer to a new Article comes with the updates of its chat.
            let _ = live.drain_history_updates(user());
            all.extend(live.take_finished_submits());
            all.len() >= count
        }),
        "the server's answer never arrived"
    );
    assert_eq!(all.len(), count, "{all:?}");
    all
}

fn edit_article(live: &mut LiveSession, title: &str) -> String {
    let (input, page) = article(title);
    live.edit_rich_message(user(), MsgId(11), input, page)
        .expect("edit")
        .text
        .text
}

fn text_of(live: &LiveSession, id: i32) -> Option<String> {
    live.read_session(|s| {
        let id = DataFullMsgId::new(DataPeerId(user().0), to_data_msg(MsgId(id)));
        s.message(id).and_then(|m| m.text()).map(|t| t.text.clone())
    })
}

#[test]
fn sends_outside_the_plain_chat_show_at_once_and_reach_the_server_in_order() {
    let (_rpc, server, mut live) = chat();
    // The server is silent: a send that waited for it would never return.
    let first = live
        .send_message_extended(group(), to_topic("one"))
        .expect("topic");
    let second = live
        .send_message_extended(user(), scheduled("two"))
        .expect("scheduled");
    let third = live
        .send_monoforum_message(group(), user(), TextWithEntities::simple("three"), None)
        .expect("direct message");
    let fourth = live
        .send_message_extended(group(), to_topic("four"))
        .expect("topic");
    for pending in [&first, &second, &third, &fourth] {
        assert!(pending.id.is_local() && pending.is_sending, "{pending:?}");
    }
    assert_eq!(second.extra.scheduled_date, Some(LATER));
    assert_eq!(
        texts(&in_background(
            || live.load_topic_messages(group(), MsgId(5))
        )),
        [("one", true), ("four", true)]
    );
    assert_eq!(
        texts(&live.scheduled_messages(user(), None)),
        [("two", true)]
    );

    server.answer_now();
    assert!(wait_until(|| {
        let topic = in_background(|| live.load_topic_messages(group(), MsgId(5)));
        let direct = in_background(|| live.monoforum_sublist_messages(group(), user()));
        texts(&topic) == [("one", false), ("four", false)]
            && texts(&live.scheduled_messages(user(), None)) == [("two", false)]
            && texts(&direct) == [("three", false)]
    }));
    assert_eq!(server.received(), ["one", "two", "three", "four"]);
    let topic = in_background(|| live.load_topic_messages(group(), MsgId(5)));
    assert!(topic.iter().all(|m| !m.is_sending));
    let waiting = live.scheduled_messages(user(), None);
    assert!(!waiting[0].is_sending);
    assert_eq!(waiting[0].extra.scheduled_date, Some(LATER));
}

#[test]
fn a_refused_text_is_offered_to_its_field_and_reports_its_error_once() {
    let (_rpc, server, mut live) = chat();
    live.send_message_extended(group(), to_topic("sorry"))
        .expect("topic");
    server.refuse_all();
    let open = Some(SendPlace::thread(topic()));
    let mut refused = Vec::new();
    assert!(wait_until(|| {
        refused = live.refused_sends(open);
        !refused.is_empty()
    }));
    assert_eq!(refused[0].text.text, "sorry");
    assert!(refused[0].error.is_some());
    // The field had no room: the message stays in the list, marked, and is offered again.
    let again = live.refused_sends(open);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].error, None);
    let shown = in_background(|| live.load_topic_messages(group(), MsgId(5)));
    assert!(shown[0].is_sending && shown[0].extra.send_failed);

    live.discard_refused_send(&again[0].local_ids);
    assert!(live.refused_sends(open).is_empty());
    assert!(in_background(|| live.load_topic_messages(group(), MsgId(5))).is_empty());
}

#[test]
fn a_text_refused_after_its_list_was_closed_becomes_the_draft_there() {
    let (_rpc, server, mut live) = chat();
    live.send_message_extended(group(), to_topic("for the topic"))
        .expect("topic");
    live.send_monoforum_message(
        group(),
        user(),
        TextWithEntities::simple("for one person"),
        Some(SuggestOptions {
            price: Some(SuggestedPrice::stars(250)),
            schedule_date: None,
        }),
    )
    .expect("direct message");
    server.refuse_all();
    let draft = |live: &LiveSession, thread| live.load_rich_draft(thread).map(|d| d.text.text);
    assert!(wait_until(|| {
        assert!(live.refused_sends(None).is_empty());
        draft(&live, topic()).is_some() && draft(&live, direct_messages()).is_some()
    }));
    assert_eq!(draft(&live, topic()).as_deref(), Some("for the topic"));
    let direct = live
        .load_rich_draft(direct_messages())
        .expect("direct draft");
    assert_eq!(direct.text.text, "for one person");
    assert!(direct.suggest.is_some(), "the offer comes back too");
    assert!(in_background(|| live.load_topic_messages(group(), MsgId(5))).is_empty());
}

#[test]
fn new_terms_of_a_post_show_at_once_and_come_back_when_refused() {
    let (_rpc, server, mut live) = chat();
    server.answer_now();
    live.send_monoforum_message(group(), user(), TextWithEntities::simple("my post"), None)
        .expect("post");
    let mut posts = Vec::new();
    assert!(wait_until(|| {
        posts = in_background(|| live.monoforum_sublist_messages(group(), user()));
        texts(&posts) == [("my post", false)]
    }));
    *server.open.0.lock().expect("gate") = false;

    let terms = SuggestOptions {
        price: Some(SuggestedPrice::stars(700)),
        schedule_date: None,
    };
    live.suggest_post_changes(group(), user(), true, posts[0].id, terms.clone())
        .expect("new terms");
    let shown = in_background(|| live.monoforum_sublist_messages(group(), user()));
    assert_eq!(texts(&shown), [("my post", false), ("my post", true)]);
    assert_eq!(
        live.suggested_post_for(group(), shown[1].id)
            .and_then(|offer| offer.price),
        terms.price
    );

    server.refuse_all();
    let open = Some(SendPlace::thread(direct_messages()));
    let mut refused = Vec::new();
    assert!(wait_until(|| {
        refused = live.refused_sends(open);
        !refused.is_empty()
    }));
    assert_eq!(refused[0].change_of, Some(posts[0].id));
    assert_eq!(refused[0].suggest, Some(terms));
}

#[test]
fn an_edit_is_saved_in_the_background_and_a_refused_one_changes_nothing() {
    let (_rpc, server, mut live) = chat();
    let start = live
        .begin_edit_message(user(), MsgId(11), TextWithEntities::simple("better"))
        .expect("edit");
    assert_eq!(start, EditStart::Saving);
    assert!(live.take_finished_submits().is_empty());
    server.answer_now();
    let saved = finished(&mut live);
    assert_eq!(
        (saved.peer_id, saved.msg_id, saved.error),
        (user(), MsgId(11), None)
    );
    let message = saved.message.expect("the edited message");
    assert_eq!(message.text.text, "better");
    assert!(message.edited);

    server.refuse_all();
    live.begin_edit_message(user(), MsgId(11), TextWithEntities::simple("worse"))
        .expect("edit");
    let refused = finished(&mut live);
    assert!(refused.error.is_some() && refused.message.is_none());
    let text = live.read_session(|s| {
        let id = DataFullMsgId::new(DataPeerId(user().0), to_data_msg(MsgId(11)));
        s.message(id).and_then(|m| m.text()).map(|t| t.text.clone())
    });
    assert_eq!(text.as_deref(), Some("better"));
}

#[test]
fn an_article_shows_at_once_and_keeps_its_content_when_sent() {
    let (_rpc, server, mut live) = chat();
    let (input, page) = article("Plan");
    let pending = live
        .send_rich_message(user(), input, page.clone(), None, false)
        .expect("Article");
    assert!(pending.id.is_local() && pending.is_sending);
    assert!(pending.extra.rich_message.is_some());
    server.answer_now();
    let mut sent = None;
    assert!(wait_until(|| {
        for update in live.drain_history_updates(user()) {
            if let HistoryLiveUpdate::LocalMessageSent { local_id, message } = update {
                assert_eq!(local_id, pending.id);
                sent = Some(message);
            }
        }
        sent.is_some()
    }));
    let sent = sent.expect("sent Article");
    assert!(!sent.id.is_local());
    // The fake server does not repeat the Article in its answer.
    let shown = sent.extra.rich_message.expect("the Article");
    assert_eq!(shown.page.blocks.len(), page.blocks.len());
    assert_eq!(sent.text.text, "Plan");
    let finished = live.take_finished_submits();
    assert_eq!(finished.len(), 1);
    assert_eq!(
        (finished[0].msg_id, &finished[0].error),
        (pending.id, &None)
    );
}

#[test]
fn a_refused_article_is_reported_once_and_is_no_text_draft() {
    let (_rpc, server, mut live) = chat();
    let (input, page) = article("Plan");
    let pending = live
        .send_rich_message(user(), input, page, None, false)
        .expect("Article");
    server.refuse_all();
    let mut updates = Vec::new();
    let mut finished = Vec::new();
    assert!(wait_until(|| {
        updates.extend(live.drain_history_updates(user()));
        finished.extend(live.take_finished_submits());
        !finished.is_empty()
    }));
    assert_eq!(finished[0].msg_id, pending.id);
    assert!(finished[0].error.is_some());
    assert!(updates.iter().all(|u| !matches!(
        u,
        HistoryLiveUpdate::LocalMessageFailed { error: Some(_), .. }
    )));
    assert!(live.load_rich_draft(ThreadKey::Main(user())).is_none());
}

#[test]
fn a_refused_article_edit_puts_the_old_content_back() {
    let (_rpc, server, mut live) = chat();
    server.answer_now();
    let (input, page) = article("Before");
    live.edit_rich_message(user(), MsgId(11), input, page)
        .expect("first edit");
    assert_eq!(finished(&mut live).error, None);

    server.refuse_all();
    let (input, page) = article("After");
    let shown = live
        .edit_rich_message(user(), MsgId(11), input, page)
        .expect("second edit");
    assert_eq!(shown.text.text, "After", "the edit shows at once");
    let refused = finished(&mut live);
    assert!(refused.error.is_some());
    let restored = refused.message.expect("the old message");
    assert_eq!(restored.text.text, "Before");
}

#[test]
fn a_long_text_sent_in_part_keeps_the_sent_part_and_gives_back_the_rest() {
    let (_rpc, server, mut live) = chat();
    server.refuse_text(Some("bbb"));
    server.answer_now();
    let long = format!("{}\n{}", "a".repeat(4000), "b".repeat(1000));
    live.send_message_extended(group(), to_topic(&long))
        .expect("topic");
    let open = Some(SendPlace::thread(topic()));
    let mut refused = Vec::new();
    assert!(wait_until(|| {
        refused = live.refused_sends(open);
        !refused.is_empty()
    }));
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].text.text, "b".repeat(1000));
    assert_eq!(refused[0].local_ids.len(), 1);
    let shown = in_background(|| live.load_topic_messages(group(), MsgId(5)));
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(!shown[0].is_sending && shown[0].text.text.starts_with('a'));
    assert!(shown[1].extra.send_failed && shown[1].text.text.starts_with('b'));

    live.discard_refused_send(&refused[0].local_ids);
    let left = in_background(|| live.load_topic_messages(group(), MsgId(5)));
    assert_eq!(left.len(), 1);
    assert!(left[0].text.text.starts_with('a'), "it was sent");
}

#[test]
fn a_refusal_in_a_closed_list_is_reported_once() {
    let (_rpc, server, mut live) = chat();
    live.send_message_extended(group(), to_topic("sorry"))
        .expect("topic");
    server.refuse_all();
    let mut failures = Vec::new();
    assert!(wait_until(|| {
        assert!(live.refused_sends(None).is_empty());
        failures.extend(live.take_background_failures());
        !failures.is_empty()
    }));
    assert!(matches!(failures[..], [BackgroundFailure::Send { .. }]));
    assert!(live.refused_sends(None).is_empty());
    assert!(live.take_background_failures().is_empty());
    let draft = live.load_rich_draft(topic()).expect("the text");
    assert_eq!(draft.text.text, "sorry");
}

#[test]
fn two_refused_edits_of_an_article_bring_back_what_the_server_has() {
    let (_rpc, server, mut live) = chat();
    server.answer_now();
    edit_article(&mut live, "Confirmed");
    assert_eq!(finished(&mut live).error, None);

    server.wait_again();
    edit_article(&mut live, "Second");
    assert_eq!(edit_article(&mut live, "Third"), "Third");
    server.refuse_all();
    let answers = finished_all(&mut live, 2);
    assert!(
        answers
            .iter()
            .all(|a| a.kind == SubmitKind::Article && a.error.is_some())
    );
    let shown: Vec<_> = answers
        .iter()
        .map(|a| a.message.as_ref().map(|m| m.text.text.clone()))
        .collect();
    assert_eq!(
        shown,
        [Some("Third".to_owned()), Some("Confirmed".to_owned())],
        "the later edit stays until its own answer"
    );
    assert_eq!(text_of(&live, 11).as_deref(), Some("Confirmed"));
}

#[test]
fn an_accepted_edit_of_an_article_is_what_a_refused_one_goes_back_to() {
    let (_rpc, server, mut live) = chat();
    edit_article(&mut live, "Second");
    assert!(wait_until(|| server.received().len() == 1));
    edit_article(&mut live, "Third");
    // The first request is under way already and is not refused.
    server.refuse_text(Some("edit"));
    server.answer_now();
    let answers = finished_all(&mut live, 2);
    assert_eq!(answers[0].error, None);
    assert!(answers[1].error.is_some());
    assert_eq!(text_of(&live, 11).as_deref(), Some("Second"));
}

#[test]
fn deleting_does_not_wait_for_a_send_without_an_answer() {
    let (rpc, server, mut live) = chat();
    live.send_message_extended(group(), to_topic("no connection"))
        .expect("topic");
    assert!(wait_until(|| server.received().len() == 1));
    // The server is silent: a deletion that waited for it would never return.
    live.delete_messages(user(), &[MsgId(11)], true)
        .expect("delete");
    assert_eq!(text_of(&live, 11), None);
    let deletions = || rpc.calls::<tl_fns::messages::DeleteMessages>().len();
    assert_eq!(deletions(), 0, "it keeps its place after the message");
    server.answer_now();
    assert!(wait_until(|| deletions() == 1));
}

#[test]
fn a_refused_deletion_brings_the_message_back() {
    let (_rpc, server, mut live) = chat();
    server.answer_now();
    let before = crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 50, 0)
    });
    // The fake server knows no deletions and drops the request.
    live.delete_messages(user(), &[MsgId(10), MsgId(11)], true)
        .expect("delete");
    let mut failures = Vec::new();
    assert!(wait_until(|| {
        failures.extend(live.take_background_failures());
        !failures.is_empty()
    }));
    assert!(matches!(
        failures[..],
        [BackgroundFailure::Delete { count: 2, .. }]
    ));
    let mut updates = Vec::new();
    assert!(wait_until(|| {
        updates.extend(live.drain_history_updates(user()));
        updates.contains(&HistoryLiveUpdate::ReloadRequired)
    }));
    let after = crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 50, 0)
    });
    assert_eq!(texts(&after.messages), texts(&before.messages));
}

/// Requests that change the draft of the chat, in the order the server gets them. The save of an
/// Article waits for the test when `hold` is set.
fn draft_requests(rpc: &FakeRpcClient, hold: &'static str) -> (Arc<Mutex<Vec<String>>>, Server) {
    let server = Server::start(rpc);
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let (own, noted) = (server.clone(), Arc::clone(&log));
    rpc.set_handler(move |ctor, bytes| {
        if ctor == tl_fns::messages::SaveDraft::CONSTRUCTOR_ID {
            let req = tl_fns::messages::SaveDraft::from_bytes(bytes).ok()?;
            let what = if req.rich_message.is_some() {
                "save article".to_owned()
            } else {
                format!("save {:?}", req.message)
            };
            noted.lock().expect("log").push(what.clone());
            if what == hold {
                own.take(what);
            }
            return Some(true.to_bytes());
        }
        if ctor == tl_fns::messages::SendMessage::CONSTRUCTOR_ID {
            let req = tl_fns::messages::SendMessage::from_bytes(bytes).ok()?;
            noted.lock().expect("log").push("send".to_owned());
            let message = tl_message(501, tl_user_peer(PEER_ID), SELF_ID, "", None);
            return Some(answer(501, req.random_id, new_message(message, false)));
        }
        None
    });
    (log, server)
}

fn save_and_send_article(live: &mut LiveSession, wait_for: impl Fn() -> bool) {
    live.save_rich_draft(
        ThreadKey::Main(user()),
        Some(RichThreadDraft {
            text: TextWithEntities::simple("typed"),
            ..RichThreadDraft::default()
        }),
    );
    let (input, page) = article("Plan");
    live.save_article_draft(user(), Some((input.clone(), page.clone())));
    assert!(wait_until(wait_for));
    live.send_rich_message(user(), input, page, None, false)
        .expect("Article");
}

#[test]
fn an_article_sent_before_its_save_began_is_not_saved_any_more() {
    let (rpc, mut live) = build_live(
        DataPeerId(user().0),
        vec![tl_message(
            10,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "hello",
            None,
        )],
    );
    // An older request holds up the queue of drafts.
    let (log, server) = draft_requests(&rpc, "save \"typed\"");
    save_and_send_article(&mut live, || true);
    assert!(wait_until(|| {
        log.lock().expect("log").iter().any(|l| l == "send")
    }));
    server.answer_now();
    assert!(live.flush_background_rpcs(std::time::Duration::from_secs(10)));
    assert!(!log.lock().expect("log").iter().any(|l| l == "save article"));
}

#[test]
fn a_save_that_ends_after_its_article_was_sent_does_not_leave_a_draft() {
    let (rpc, mut live) = build_live(
        DataPeerId(user().0),
        vec![tl_message(
            10,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "hello",
            None,
        )],
    );
    let (log, server) = draft_requests(&rpc, "save article");
    let under_way = || log.lock().expect("log").iter().any(|l| l == "save article");
    save_and_send_article(&mut live, under_way);
    assert!(wait_until(|| {
        log.lock().expect("log").iter().any(|l| l == "send")
    }));
    server.answer_now();
    // The server has the Article as its draft again: the text of the field replaces it.
    assert!(wait_until(|| {
        let _ = live.take_finished_submits();
        log.lock().expect("log").last().map(String::as_str) == Some("save \"typed\"")
    }));
    assert!(live.load_article_draft(user()).is_none());
}

#[path = "tests_section_files.rs"]
#[cfg(test)]
mod tests_section_files;
