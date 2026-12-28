//! Unsent text survives a restart (`Storage::Account::writeDrafts`): it is on disk until the
//! server has it, and comes back into the chat when the account is opened again.

use std::time::Duration;

use tempfile::TempDir;
use tg_data::{Draft, DraftKey, MsgId as DataMsgId, PeerId as DataPeerId, UserId as DataUserId};
use tg_iv::editor::EditorState;
use tg_iv::rich_page::{
    InMemoryMediaResolver, RichBlock, RichMessageLimits, RichPage, SerializeRichMessageMode,
};
use tg_storage::{AccountStorage, AuthKey, DomainStorage};
use tg_text::{EntityInText, EntityType, TextWithEntities};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, SELF_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use tg_app_core::core_types::dto::edit_caption::EditMediaCaptionRequest;
use tg_app_core::core_types::dto::monoforum::{SuggestOptions, SuggestedPrice};
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::core_types::dto::todo::{CreateTodoListRequest, TodoItemInput};
use tg_app_core::history::backend::{
    EditDraft, ForwardDraft, HistoryBackend, HistoryMedia, Layer233ExtrasBackend, LocalField,
    SendMessageExtended,
};
use tg_app_core::history::pending_sends::SendPlace;
use tg_app_core::history::sections_model::{
    ContactAttachment, CreatePollRequest, DraftPage, ForwardOptions, LocationAttachment,
    ReplyQuote, ThreadKey,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};

const LIMIT: Duration = Duration::from_secs(10);

struct Profile {
    dir: TempDir,
    key: AuthKey,
}

impl Profile {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let key = DomainStorage::create_fresh(dir.path(), "data")
            .expect("domain")
            .local_key()
            .clone();
        Self { dir, key }
    }

    fn storage(&self) -> AccountStorage {
        AccountStorage::open(self.dir.path(), "data", 0, self.key.clone()).expect("open")
    }

    /// Starts the application on this profile. `online`: the server takes every draft.
    fn start(&self, online: bool) -> (FakeRpcClient, LiveSession) {
        let (rpc, live) = build_live(
            DataPeerId(peer().0),
            vec![tl_message(
                10,
                tl_user_peer(PEER_ID),
                PEER_ID,
                "hello",
                None,
            )],
        );
        rpc.set_handler(move |ctor, _| {
            (online && ctor == tl_fns::messages::SaveDraft::CONSTRUCTOR_ID).then(|| true.to_bytes())
        });
        live.attach_drafts_store(self.storage().drafts_store());
        assert!(live.flush_drafts(LIMIT), "the stored drafts are read");
        (rpc, live)
    }
}

fn peer() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0)
}

fn chat() -> ThreadKey {
    ThreadKey::Main(peer())
}

fn topic() -> ThreadKey {
    ThreadKey::Topic {
        peer_id: PeerId(DataPeerId::from_channel(tg_data::ChannelId(700)).0),
        topic_root_id: MsgId(33),
    }
}

fn draft(text: &str) -> RichThreadDraft {
    RichThreadDraft {
        text: TextWithEntities::simple(text),
        ..RichThreadDraft::default()
    }
}

#[test]
fn text_typed_without_a_connection_is_back_after_a_restart() {
    let profile = Profile::new();
    let written = RichThreadDraft {
        text: TextWithEntities {
            text: "half a bold thought".to_owned(),
            entities: vec![EntityInText::new(EntityType::Bold, 7, 4)],
        },
        reply_to: Some(MsgId(10)),
        reply_quote: Some(ReplyQuote {
            text: "hello".to_owned(),
            entities: vec![EntityInText::new(EntityType::Italic, 0, 5)],
            offset_utf16: 2,
        }),
        no_webpage: true,
        page: None,
        suggest: None,
    };
    let with_page = RichThreadDraft {
        page: Some(DraftPage {
            url: "https://example.org/post".to_owned(),
            large: Some(false),
            above: true,
            manual: true,
        }),
        ..draft("example.org/post")
    };
    {
        let (_rpc, mut live) = profile.start(false);
        live.save_rich_draft(chat(), Some(written.clone()));
        live.save_rich_draft(topic(), Some(with_page.clone()));
        assert!(live.flush_drafts(LIMIT));
        // No clean exit: the process is gone here.
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(live.load_rich_draft(chat()), Some(written));
    assert_eq!(live.load_rich_draft(topic()), Some(with_page));
}

fn article(title: &str) -> (tl_types::InputRichMessage, RichPage) {
    let page = RichPage {
        blocks: vec![RichBlock::heading(1, title)],
        ..RichPage::default()
    };
    let input = EditorState::from_rich_page(page.clone(), RichMessageLimits::default())
        .to_input_rich_message(
            SerializeRichMessageMode::Draft,
            &InMemoryMediaResolver::default(),
        )
        .value
        .expect("serialized Article");
    (input, page)
}

fn title(live: &LiveSession) -> Option<String> {
    live.load_article_draft(peer()).map(|a| a.summary_text())
}

#[test]
fn an_article_is_the_draft_on_the_server_and_the_text_stays_here() {
    let profile = Profile::new();
    let saved_article;
    {
        let (rpc, mut live) = profile.start(true);
        live.save_rich_draft(chat(), Some(draft("typed in the field")));
        assert!(live.flush_background_rpcs(LIMIT));
        live.save_article_draft(peer(), Some(article("Plan")));
        live.save_rich_draft(chat(), Some(draft("typed in the field, longer")));
        assert!(live.flush_background_rpcs(LIMIT));
        let requests = rpc.calls::<tl_fns::messages::SaveDraft>();
        assert_eq!(requests.len(), 2, "the text must not replace the Article");
        let Some(tl_enums::InputRichMessage::InputRichMessage(sent)) = &requests[1].rich_message
        else {
            panic!("the draft must be an Article");
        };
        saved_article = tl_enums::RichMessage::RichMessage(tl_types::RichMessage {
            rtl: false,
            part: false,
            blocks: sent.blocks.clone(),
            photos: Vec::new(),
            documents: Vec::new(),
        });
        assert_eq!(title(&live).as_deref(), Some("Plan"));
        assert_eq!(
            live.load_rich_draft(chat()),
            Some(draft("typed in the field, longer"))
        );
        assert!(live.flush_drafts(LIMIT));
    }
    // After a restart the server returns the Article, the file the text.
    let (rpc, mut live) = profile.start(true);
    rpc.push_updates(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::DraftMessage(tl_types::UpdateDraftMessage {
            peer: tl_user_peer(PEER_ID),
            top_msg_id: None,
            saved_peer_id: None,
            draft: tl_enums::DraftMessage::DraftMessage(tl_types::DraftMessage {
                ai_style: None,
                no_webpage: false,
                invert_media: false,
                reply_to: None,
                message: String::new(),
                entities: None,
                media: None,
                date: 1_995_000_000,
                effect: None,
                suggested_post: None,
                rich_message: Some(saved_article),
            }),
        }),
        date: 1_995_000_000,
    }));
    assert!(wait_until(|| title(&live).as_deref() == Some("Plan")));
    assert_eq!(
        live.load_rich_draft(chat()),
        Some(draft("typed in the field, longer"))
    );

    // Discarding it gives the server the text again.
    live.save_article_draft(peer(), None);
    assert_eq!(title(&live), None);
    assert!(live.flush_background_rpcs(LIMIT));
    let last = rpc
        .calls::<tl_fns::messages::SaveDraft>()
        .pop()
        .expect("the text goes to the server");
    assert_eq!(last.message, "typed in the field, longer");
    assert!(last.rich_message.is_none());
}

#[test]
fn a_sent_article_takes_its_draft_along_and_a_sent_text_does_not() {
    let profile = Profile::new();
    let (rpc, mut live) = profile.start(true);
    live.save_article_draft(peer(), Some(article("Plan")));
    let text = SendMessageExtended {
        text: TextWithEntities::simple("by the way"),
        clear_draft: true,
        ..SendMessageExtended::default()
    };
    live.send_message_extended(peer(), text).expect("text");
    live.forget_sent_draft(chat());
    assert_eq!(title(&live).as_deref(), Some("Plan"));
    let (input, page) = article("Plan");
    live.send_rich_message(peer(), input, page, None, false)
        .expect("Article");
    assert_eq!(title(&live), None);
    let sent = || rpc.calls::<tl_fns::messages::SendMessage>();
    assert!(wait_until(|| sent().len() == 2));
    let cleared: Vec<bool> = sent().iter().map(|r| r.clear_draft).collect();
    assert_eq!(cleared, [false, true]);
}

#[test]
fn an_unfinished_edit_is_back_after_a_restart_and_never_goes_to_the_server() {
    let profile = Profile::new();
    let edit = EditDraft {
        msg_id: MsgId(10),
        text: TextWithEntities {
            text: "hello, everyone".to_owned(),
            entities: vec![EntityInText::new(EntityType::Bold, 7, 8)],
        },
    };
    {
        let (rpc, mut live) = profile.start(true);
        live.save_rich_draft(chat(), Some(draft("typed before the edit")));
        live.save_edit_draft(peer(), Some(edit.clone()));
        assert!(live.flush_background_rpcs(LIMIT));
        assert_eq!(rpc.calls::<tl_fns::messages::SaveDraft>().len(), 1);
        assert!(live.flush_drafts(LIMIT));
    }
    {
        let (_rpc, mut live) = profile.start(false);
        assert_eq!(live.load_edit_draft(peer()), Some(edit));
        live.save_edit_draft(peer(), None);
        assert_eq!(live.load_edit_draft(peer()), None);
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(live.load_edit_draft(peer()), None, "the edit was finished");
}

#[test]
fn text_and_price_for_one_subscriber_are_back_after_a_restart() {
    let profile = Profile::new();
    let to = |user: u64| ThreadKey::SavedSublist {
        peer_id: PeerId(DataPeerId::from_channel(tg_data::ChannelId(700)).0),
        sublist_peer_id: PeerId(DataPeerId::from_user(DataUserId(user)).0),
    };
    let offer = RichThreadDraft {
        suggest: Some(SuggestOptions {
            price: Some(SuggestedPrice::ton_nanos(1_500_000_000)),
            schedule_date: Some(1_900_000_000),
        }),
        ..RichThreadDraft::default()
    };
    {
        let (rpc, mut live) = profile.start(false);
        live.save_rich_draft(to(PEER_ID as u64), Some(offer.clone()));
        live.save_rich_draft(to(300), Some(draft("for another one")));
        assert!(live.flush_background_rpcs(LIMIT));
        let saved = rpc.calls::<tl_fns::messages::SaveDraft>();
        assert!(
            matches!(
                saved.first().and_then(|r| r.reply_to.as_ref()),
                Some(tl_enums::InputReplyTo::MonoForum(_))
            ),
            "the server must file it under the person, not under the channel"
        );
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(live.load_rich_draft(to(PEER_ID as u64)), Some(offer));
    assert_eq!(
        live.load_rich_draft(to(300)),
        Some(draft("for another one"))
    );
}

#[test]
fn a_draft_the_server_has_does_not_stay_on_disk() {
    let profile = Profile::new();
    let (_rpc, mut live) = profile.start(true);
    live.save_rich_draft(chat(), Some(draft("synced")));
    assert!(live.flush_background_rpcs(LIMIT));
    assert!(live.flush_drafts(LIMIT));
    assert!(
        profile.storage().drafts_store().peers().is_empty(),
        "sent from the phone meanwhile, it would come back here"
    );
}

#[test]
fn a_sent_or_emptied_field_leaves_nothing_behind() {
    let profile = Profile::new();
    let (_rpc, mut live) = profile.start(false);
    live.save_rich_draft(chat(), Some(draft("to send")));
    live.save_rich_draft(topic(), Some(draft("to delete")));
    assert!(live.flush_drafts(LIMIT));
    assert_eq!(profile.storage().drafts_store().peers().len(), 2);
    live.forget_sent_draft(chat());
    live.save_rich_draft(topic(), None);
    assert!(live.flush_drafts(LIMIT));
    assert!(profile.storage().drafts_store().peers().is_empty());
    assert_eq!(live.load_rich_draft(chat()), None);
}

#[test]
fn the_newer_of_the_disk_and_the_cloud_draft_wins() {
    let profile = Profile::new();
    {
        let (_rpc, mut live) = profile.start(false);
        live.save_rich_draft(chat(), Some(draft("typed here")));
        assert!(live.flush_drafts(LIMIT));
    }
    let now = crate::convert::now_unix_i32();
    for (cloud_date, shown) in [
        (now - 3600, "typed here"),
        (now + 3600, "typed on the phone"),
    ] {
        let (_rpc, live) = profile.start(false);
        live.write_session(|s| {
            s.set_draft(
                DataPeerId(peer().0),
                DraftKey::cloud(DataMsgId::ZERO, DataPeerId::ZERO),
                Draft {
                    date: cloud_date,
                    text: tg_data::TextWithEntities::plain("typed on the phone"),
                    ..Draft::default()
                },
            );
        });
        let loaded = live.load_rich_draft(chat()).expect("a draft");
        assert_eq!(loaded.text.text, shown);
    }
}

#[test]
fn a_logged_out_account_writes_no_more_drafts() {
    let profile = Profile::new();
    let (_rpc, mut live) = profile.start(false);
    live.close_drafts_store();
    live.save_rich_draft(chat(), Some(draft("late")));
    live.finish_drafts();
    assert!(profile.storage().drafts_store().peers().is_empty());
}

#[test]
fn a_quit_waits_for_the_server_to_take_the_last_draft() {
    let profile = Profile::new();
    let (rpc, mut live) = profile.start(true);
    live.save_rich_draft(chat(), Some(draft("last words")));
    live.finish_drafts();
    assert_eq!(rpc.calls::<tl_fns::messages::SaveDraft>().len(), 1);
    assert!(wait_until(|| profile
        .storage()
        .drafts_store()
        .peers()
        .is_empty()));
}

/// Sends get no answer until the returned handle is dropped.
fn silent_sends(rpc: &FakeRpcClient) -> std::sync::mpsc::Sender<()> {
    let (end, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    rpc.set_handler(move |ctor, _| {
        if ctor == tl_fns::messages::SendMessage::CONSTRUCTOR_ID {
            let _ = wait.lock().expect("wait").recv();
        }
        None
    });
    end
}

fn send(live: &mut LiveSession, thread: ThreadKey, text: &str) {
    let request = SendMessageExtended {
        text: TextWithEntities::simple(text),
        thread_key: Some(thread),
        ..SendMessageExtended::default()
    };
    live.send_message_extended(thread.peer_id(), request)
        .expect("send");
}

fn text(live: &LiveSession, thread: ThreadKey) -> Option<String> {
    live.load_rich_draft(thread).map(|d| d.text.text)
}

#[test]
fn messages_without_an_answer_at_exit_are_drafts_after_a_restart() {
    let profile = Profile::new();
    let sent = {
        let (rpc, mut live) = profile.start(false);
        let end = silent_sends(&rpc);
        send(&mut live, chat(), "under way");
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::SendMessage>().len() == 1
        }));
        send(&mut live, topic(), "for the topic");
        send(&mut live, chat(), "one more");
        live.save_rich_draft(chat(), Some(draft("typed last")));
        live.finish_drafts();
        drop(end);
        // The connection is back a moment too late.
        std::thread::sleep(std::time::Duration::from_millis(200));
        rpc.calls::<tl_fns::messages::SendMessage>()
            .into_iter()
            .map(|r| r.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(sent, ["under way"], "the others are drafts and stay unsent");
    let (_rpc, live) = profile.start(false);
    assert_eq!(
        text(&live, chat()).as_deref(),
        Some("under way\none more\ntyped last")
    );
    assert_eq!(text(&live, topic()).as_deref(), Some("for the topic"));
    assert!(live.draft_may_be_sent(chat()), "the user has to be told");
    assert!(!live.draft_may_be_sent(topic()));
}

/// The draft is on its way when its text is sent: it comes to the server after the message, which
/// took the draft of the server along. It is taken back, or it is in the field at the next start.
#[test]
fn a_draft_that_is_slower_than_its_message_does_not_come_back() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        rpc.hold();
        live.save_rich_draft(chat(), Some(draft("hello")));
        let text = SendMessageExtended {
            text: TextWithEntities::simple("hello"),
            clear_draft: true,
            ..SendMessageExtended::default()
        };
        live.send_message_extended(peer(), text).expect("text");
        live.forget_sent_draft(chat());
        rpc.answer();
        assert!(live.flush_background_rpcs(LIMIT));
        let saved = rpc.calls::<tl_fns::messages::SaveDraft>();
        let saved: Vec<_> = saved.iter().map(|r| r.message.as_str()).collect();
        assert_eq!(saved, ["hello", ""]);
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, live) = profile.start(true);
    assert_eq!(text(&live, chat()), None);
}

/// Every place forgets a text that went out as a caption, on this disk and on the server.
#[test]
fn a_used_draft_is_gone_in_every_place_after_a_restart() {
    let places = [chat(), topic()].map(SendPlace::thread);
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        for place in places {
            live.save_place_draft(place, Some(draft("a caption")));
            assert!(live.flush_background_rpcs(LIMIT));
            live.save_place_draft(place, None);
            assert!(live.flush_background_rpcs(LIMIT));
            let last = rpc.calls::<tl_fns::messages::SaveDraft>().pop();
            assert_eq!(last.expect("a draft").message, "", "{place:?}");
        }
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, live) = profile.start(true);
    for place in places {
        assert_eq!(live.load_place_draft(place), None, "{place:?}");
    }
}

#[test]
fn the_doubt_about_a_text_ends_when_it_is_changed_or_sent() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(false);
        let end = silent_sends(&rpc);
        send(&mut live, chat(), "sent or not");
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::SendMessage>().len() == 1
        }));
        live.finish_drafts();
        drop(end);
    }
    let (_rpc, mut live) = profile.start(true);
    assert!(live.draft_may_be_sent(chat()));
    live.save_rich_draft(chat(), Some(draft("sent or not, changed")));
    assert!(!live.draft_may_be_sent(chat()));
}

#[test]
fn every_refused_text_of_a_topic_is_kept_at_exit() {
    let profile = Profile::new();
    {
        // This server drops every request.
        let (_rpc, mut live) = profile.start(false);
        send(&mut live, topic(), "first");
        send(&mut live, topic(), "second");
        live.save_rich_draft(topic(), Some(draft("typed")));
        live.finish_drafts();
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(
        text(&live, topic()).as_deref(),
        Some("first\nsecond\ntyped")
    );
    assert!(!live.draft_may_be_sent(topic()), "they were refused");
}

#[test]
fn an_article_without_an_answer_at_exit_is_back_before_a_newer_one() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(false);
        let end = silent_sends(&rpc);
        let (input, page) = article("First");
        live.send_rich_message(peer(), input, page, None, false)
            .expect("Article");
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::SendMessage>().len() == 1
        }));
        live.save_article_draft(peer(), Some(article("Second")));
        live.finish_drafts();
        drop(end);
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(title(&live).as_deref(), Some("First\nSecond"));
    assert!(live.draft_may_be_sent(chat()));
}

/// The Articles the server was asked to save.
fn saved_articles(rpc: &FakeRpcClient) -> Vec<usize> {
    rpc.calls::<tl_fns::messages::SaveDraft>()
        .into_iter()
        .filter_map(|r| match r.rich_message? {
            tl_enums::InputRichMessage::InputRichMessage(input) => Some(input.blocks.len()),
            _ => None,
        })
        .collect()
}

/// A server with `draft` in the chat that takes new drafts.
fn server_with_draft(rpc: &FakeRpcClient, draft: Option<tl_types::DraftMessage>) {
    rpc.set_handler(move |ctor, _| {
        if ctor == tl_fns::messages::SaveDraft::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        (ctor == tl_fns::messages::GetPeerDialogs::CONSTRUCTOR_ID).then(|| {
            let dialog = tl_enums::Dialog::Dialog(tl_types::Dialog {
                draft: draft.clone().map(tl_enums::DraftMessage::DraftMessage),
                ..tl_dialog()
            });
            tl_enums::messages::PeerDialogs::PeerDialogs(tl_types::messages::PeerDialogs {
                dialogs: vec![dialog],
                messages: Vec::new(),
                topics: None,
                chats: Vec::new(),
                users: Vec::new(),
                state: tl_enums::updates::State::State(tl_types::updates::State {
                    pts: 1,
                    qts: 0,
                    date: 1,
                    seq: 0,
                    unread_count: 0,
                }),
            })
            .to_bytes()
        })
    });
}

fn tl_dialog() -> tl_types::Dialog {
    tl_types::Dialog {
        pinned: false,
        unread_mark: false,
        view_forum_as_messages: false,
        spam: false,
        peer: tl_user_peer(PEER_ID),
        top_message: 10,
        read_inbox_max_id: 0,
        read_outbox_max_id: 0,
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
    }
}

#[test]
fn an_article_written_offline_is_there_after_a_restart_and_goes_to_the_server() {
    let profile = Profile::new();
    {
        let (_rpc, mut live) = profile.start(false);
        live.save_article_draft(peer(), Some(article("Plan")));
        live.finish_drafts();
    }
    {
        let (rpc, live) = profile.start(false);
        assert_eq!(title(&live).as_deref(), Some("Plan"));
        // The connection is back while the application runs.
        server_with_draft(&rpc, None);
        assert!(wait_until(|| !saved_articles(&rpc).is_empty()));
        assert!(live.flush_background_rpcs(LIMIT));
        assert_eq!(title(&live).as_deref(), Some("Plan"));
        assert!(live.flush_drafts(LIMIT));
    }
    assert!(
        profile.storage().drafts_store().peers().is_empty(),
        "the server has it now"
    );
}

#[test]
fn an_article_from_the_file_does_not_replace_a_newer_one_of_another_device() {
    let profile = Profile::new();
    {
        let (_rpc, mut live) = profile.start(false);
        live.save_article_draft(peer(), Some(article("Offline")));
        live.finish_drafts();
    }
    let (rpc, live) = profile.start(false);
    let (input, _) = article("Phone");
    server_with_draft(
        &rpc,
        Some(tl_types::DraftMessage {
            ai_style: None,
            no_webpage: false,
            invert_media: false,
            reply_to: None,
            message: String::new(),
            entities: None,
            media: None,
            date: crate::convert::now_unix_i32() + 3600,
            effect: None,
            suggested_post: None,
            rich_message: Some(tl_enums::RichMessage::RichMessage(tl_types::RichMessage {
                rtl: false,
                part: false,
                blocks: input.blocks,
                photos: Vec::new(),
                documents: Vec::new(),
            })),
        }),
    );
    assert!(wait_until(|| saved_articles(&rpc) == [2]), "both in one");
    assert_eq!(title(&live).as_deref(), Some("Phone\nOffline"));
}

#[test]
fn local_fields_are_kept_by_chat_over_a_restart() {
    let profile = Profile::new();
    let scheduled = LocalField::Scheduled {
        peer_id: peer(),
        topic_root_id: None,
    };
    let own = PeerId(DataPeerId::from_user(DataUserId(SELF_ID as u64)).0);
    let notes = |sublist_peer_id| LocalField::SavedNotes {
        peer_id: own,
        sublist_peer_id,
    };
    let channel = PeerId(DataPeerId::from_channel(tg_data::ChannelId(700)).0);
    {
        let (rpc, mut live) = profile.start(true);
        live.save_local_field(scheduled, field("tomorrow"));
        live.save_local_field(notes(peer()), field("about them"));
        live.save_local_field(notes(channel), field("about the channel"));
        assert_eq!(
            live.load_local_field(notes(channel)),
            field("about the channel")
        );
        assert_eq!(live.load_rich_draft(chat()), None);
        assert!(
            rpc.calls::<tl_fns::messages::SaveDraft>().is_empty(),
            "the server has no place for them"
        );
        live.finish_drafts();
    }
    let (_rpc, mut live) = profile.start(false);
    assert_eq!(live.load_local_field(scheduled), field("tomorrow"));
    assert_eq!(live.load_local_field(notes(peer())), field("about them"));
    // The drafts file has no place for this one: it is the draft of Saved Messages.
    assert_eq!(live.load_local_field(notes(channel)), field(""));
    live.save_local_field(scheduled, field(""));
    assert_eq!(live.load_local_field(scheduled), field(""));
}

/// What a field with `text` keeps.
fn field(text: &str) -> Option<RichThreadDraft> {
    (!text.is_empty()).then(|| RichThreadDraft {
        text: TextWithEntities::simple(text),
        ..RichThreadDraft::default()
    })
}

/// Nothing that sends, forwards or edits gets an answer until the returned handle is dropped.
fn silent_server(rpc: &FakeRpcClient) -> std::sync::mpsc::Sender<()> {
    let (end, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    rpc.set_handler(move |ctor, _| {
        let held = [
            tl_fns::messages::SendMessage::CONSTRUCTOR_ID,
            tl_fns::messages::SendMedia::CONSTRUCTOR_ID,
            tl_fns::messages::ForwardMessages::CONSTRUCTOR_ID,
            tl_fns::messages::EditMessage::CONSTRUCTOR_ID,
        ];
        if held.contains(&ctor) {
            let _ = wait.lock().expect("wait").recv();
        }
        None
    });
    end
}

/// Closes the application while the server is silent, and looks a moment longer at what goes out.
fn quit(mut live: LiveSession, end: std::sync::mpsc::Sender<()>) {
    live.finish_drafts();
    drop(end);
    std::thread::sleep(Duration::from_millis(200));
}

fn forward(live: &mut LiveSession, options: ForwardOptions) {
    let ids = [MsgId(10)];
    live.forward_messages_with_options(peer(), &ids, peer(), options)
        .expect("forward");
}

fn bar(options: ForwardOptions) -> Option<ForwardDraft> {
    Some(ForwardDraft {
        from_peer: peer(),
        msg_ids: vec![MsgId(10)],
        options,
    })
}

const HIDE_NAMES: ForwardOptions = ForwardOptions {
    drop_author: true,
    drop_media_captions: false,
};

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

fn send_media(live: &mut LiveSession, media: HistoryMedia) {
    let request = SendMessageExtended {
        media: Some(media),
        ..SendMessageExtended::default()
    };
    live.send_message_extended(peer(), request).expect("media");
}

#[test]
fn a_forward_that_did_not_start_at_exit_is_back_in_the_forward_bar() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        let end = silent_server(&rpc);
        send(&mut live, chat(), "under way");
        forward(&mut live, HIDE_NAMES);
        send(&mut live, chat(), "a comment");
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::SendMessage>().len() == 1
        }));
        quit(live, end);
        assert!(rpc.calls::<tl_fns::messages::ForwardMessages>().is_empty());
    }
    {
        let (_rpc, mut live) = profile.start(true);
        assert_eq!(
            text(&live, chat()).as_deref(),
            Some("under way\na comment"),
            "the forwarded text was not typed here"
        );
        assert_eq!(live.take_forward_draft(peer()), bar(HIDE_NAMES));
        assert_eq!(live.take_forward_draft(peer()), None);
        assert_eq!(live.take_unsent_note(), None, "it is all in sight");
        // The view gives back what is still in its bar.
        live.save_forward_draft(peer(), bar(HIDE_NAMES));
        live.finish_drafts();
    }
    let (_rpc, mut live) = profile.start(true);
    assert_eq!(live.take_forward_draft(peer()), bar(HIDE_NAMES));
    assert!(live.flush_drafts(LIMIT));
    drop(live);
    let (_rpc, mut live) = profile.start(true);
    assert_eq!(live.take_forward_draft(peer()), None, "it was taken");
}

#[test]
fn a_forward_the_server_may_have_is_kept_and_named() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        let end = silent_server(&rpc);
        forward(&mut live, ForwardOptions::default());
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::ForwardMessages>().len() == 1
        }));
        quit(live, end);
    }
    let (_rpc, mut live) = profile.start(true);
    assert_eq!(
        live.take_forward_draft(peer()),
        bar(ForwardOptions::default())
    );
    let note = live.take_unsent_note().expect("a note");
    assert!(note.starts_with("This was being sent"), "{note}");
    assert!(note.contains("A message forwarded from"), "{note}");
}

#[test]
fn a_forward_without_a_free_bar_is_named_in_the_note() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        let end = silent_server(&rpc);
        send(&mut live, chat(), "under way");
        forward(&mut live, ForwardOptions::default());
        // Something else waits in the bar already.
        live.save_forward_draft(peer(), bar(HIDE_NAMES));
        quit(live, end);
    }
    let (_rpc, mut live) = profile.start(true);
    assert_eq!(live.take_forward_draft(peer()), bar(HIDE_NAMES));
    let note = live.take_unsent_note().expect("a note");
    assert!(
        note.starts_with("Rustgram closed before this was sent:\n• A message forwarded from"),
        "{note}"
    );
}

#[test]
fn what_cannot_be_a_draft_is_named_once_after_a_restart() {
    let profile = Profile::new();
    let title;
    {
        let (rpc, mut live) = profile.start(true);
        title = live.read_session(|s| crate::convert::peer_display_title(s, DataPeerId(peer().0)));
        let end = silent_server(&rpc);
        send_media(
            &mut live,
            HistoryMedia::Location(LocationAttachment {
                lat: 10.0,
                lon: 20.0,
                venue_title: Some("Old Harbor".to_owned()),
                venue_address: None,
                live_period_secs: None,
            }),
        );
        assert!(wait_until(|| {
            rpc.calls::<tl_fns::messages::SendMedia>().len() == 1
        }));
        send_media(
            &mut live,
            HistoryMedia::Contact(ContactAttachment {
                phone_number: "100".to_owned(),
                first_name: "Test".to_owned(),
                last_name: "Person".to_owned(),
                user_id: None,
            }),
        );
        live.send_poll(peer(), None, poll(None)).expect("poll");
        live.send_poll(peer(), None, poll(Some(1_995_400_000)))
            .expect("scheduled poll");
        live.create_todo_list(
            peer(),
            CreateTodoListRequest {
                title: TextWithEntities::simple("Trip"),
                items: vec![TodoItemInput {
                    id: 1,
                    text: TextWithEntities::simple("Tickets"),
                }],
                others_can_append: false,
                others_can_complete: false,
            },
        )
        .expect("checklist");
        quit(live, end);
        assert_eq!(rpc.calls::<tl_fns::messages::SendMedia>().len(), 1);
    }
    {
        // Closed again before the note was shown.
        let (_rpc, mut live) = profile.start(true);
        live.finish_drafts();
    }
    let (_rpc, mut live) = profile.start(true);
    let note = live.take_unsent_note().expect("a note");
    let (not_sent, maybe) = note.split_once("\n\n").expect("two parts");
    let mut lines: Vec<&str> = not_sent.lines().skip(1).collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            format!("• Checklist “Trip” (Tickets) to {title}"),
            format!("• Contact “Test Person” to {title}"),
            format!("• Poll “Tea or coffee?” (Tea, Coffee) to {title}"),
            format!("• Poll “Tea or coffee?” (Tea, Coffee) to {title} (scheduled)"),
        ]
    );
    assert!(maybe.starts_with("This was being sent"), "{maybe}");
    assert!(
        maybe.ends_with(&format!("• Place “Old Harbor” to {title}")),
        "{maybe}"
    );
    assert_eq!(live.take_unsent_note(), None);
    assert_eq!(live.load_rich_draft(chat()), None);
    assert!(live.flush_drafts(LIMIT));
    drop(live);
    let (_rpc, mut live) = profile.start(true);
    assert_eq!(live.take_unsent_note(), None, "it was shown");
}

#[test]
fn a_caption_that_was_being_saved_at_exit_is_in_the_note() {
    let profile = Profile::new();
    {
        let (rpc, mut live) = profile.start(true);
        let end = silent_server(&rpc);
        let request = EditMediaCaptionRequest {
            caption: TextWithEntities::simple("a long caption"),
            invert_media: false,
            spoiler: false,
            replacement_media: None,
        };
        live.edit_message_media(peer(), MsgId(10), request)
            .expect("edit");
        quit(live, end);
    }
    let (_rpc, mut live) = profile.start(true);
    let note = live.take_unsent_note().expect("a note");
    assert!(note.contains("New caption “a long caption” in"), "{note}");
}

#[test]
fn the_field_of_every_place_is_back_after_a_restart_as_it_was() {
    use tg_app_core::history::backend::SendPlace;
    let profile = Profile::new();
    let own = PeerId(DataPeerId::from_user(DataUserId(SELF_ID as u64)).0);
    let group = PeerId(DataPeerId::from_channel(tg_data::ChannelId(700)).0);
    let written = |text: &str, reply_to| RichThreadDraft {
        text: TextWithEntities {
            text: text.to_owned(),
            entities: vec![EntityInText::new(EntityType::Bold, 0, 4)],
        },
        reply_to,
        ..RichThreadDraft::default()
    };
    let offer = SuggestOptions {
        price: Some(SuggestedPrice::stars(250)),
        schedule_date: None,
    };
    let places = [
        (
            SendPlace::thread(topic()),
            written("in the topic", Some(MsgId(41))),
        ),
        (
            SendPlace::thread(ThreadKey::SavedSublist {
                peer_id: own,
                sublist_peer_id: peer(),
            }),
            written("a note", Some(MsgId(42))),
        ),
        (
            SendPlace::scheduled(peer(), None),
            written("for tomorrow", None),
        ),
        (
            SendPlace::thread(ThreadKey::SavedSublist {
                peer_id: group,
                sublist_peer_id: peer(),
            }),
            RichThreadDraft {
                suggest: Some(offer),
                ..written("an offer", None)
            },
        ),
        (SendPlace::chat(peer()), written("in the chat", None)),
    ];
    let edit = |n: i32| EditDraft {
        msg_id: MsgId(n),
        text: TextWithEntities::simple(format!("edit {n}")),
    };
    {
        let (_rpc, mut live) = profile.start(false);
        for (n, (place, draft)) in places.iter().enumerate() {
            live.save_place_draft(*place, Some(draft.clone()));
            live.save_place_edit(*place, Some(edit(n as i32 + 60)));
        }
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, mut live) = profile.start(false);
    for (n, (place, draft)) in places.iter().enumerate() {
        assert_eq!(
            live.load_place_draft(*place).as_ref(),
            Some(draft),
            "{place:?}"
        );
        // Scheduled messages are not edited here.
        let kept = (!place.scheduled).then(|| edit(n as i32 + 60));
        assert_eq!(live.load_place_edit(*place), kept, "{place:?}");
    }
    let (topic, _) = &places[0];
    live.forget_place_draft(*topic);
    live.save_place_edit(*topic, None);
    assert_eq!(live.load_place_draft(*topic), None);
    assert_eq!(live.load_place_edit(*topic), None);
    assert!(
        live.load_place_draft(places[4].0).is_some(),
        "the others stay"
    );
}

/// The draft of a supergroup that answers a message from before it was one: the session does not
/// know that group yet when the drafts are read.
#[test]
fn a_reply_to_the_group_from_before_is_back_after_a_restart() {
    let profile = Profile::new();
    let thread = ThreadKey::Main(PeerId(DataPeerId::from_channel(tg_data::ChannelId(700)).0));
    let written = RichThreadDraft {
        reply_to: MsgId(5).to_old_part(),
        ..draft("an answer")
    };
    {
        let (_rpc, mut live) = profile.start(false);
        super::tests_old_part::link(&live);
        live.save_rich_draft(thread, Some(written.clone()));
        assert!(live.flush_drafts(LIMIT));
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(live.load_rich_draft(thread), Some(written.clone()));
    super::tests_old_part::link(&live);
    assert_eq!(live.load_rich_draft(thread), Some(written));
}
