//! Unsent text survives a restart (`Storage::Account::writeDrafts`): it is on disk until the
//! server has it, and comes back into the chat when the account is opened again.

use std::time::Duration;

use tempfile::TempDir;
use tg_data::{Draft, DraftKey, MsgId as DataMsgId, PeerId as DataPeerId, UserId as DataUserId};
use tg_storage::{AccountStorage, AuthKey, DomainStorage};
use tg_text::{EntityInText, EntityType, TextWithEntities};
use tg_tl::{Identifiable, Serializable, enums as tl_enums, functions as tl_fns};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use tg_app_core::core_types::dto::monoforum::{SuggestOptions, SuggestedPrice};
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::sections_model::{ReplyQuote, ThreadKey};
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
        suggest: None,
    };
    {
        let (_rpc, mut live) = profile.start(false);
        live.save_rich_draft(chat(), Some(written.clone()));
        live.save_rich_draft(topic(), Some(draft("for the topic")));
        assert!(live.flush_drafts(LIMIT));
        // No clean exit: the process is gone here.
    }
    let (_rpc, live) = profile.start(false);
    assert_eq!(live.load_rich_draft(chat()), Some(written));
    assert_eq!(live.load_rich_draft(topic()), Some(draft("for the topic")));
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
