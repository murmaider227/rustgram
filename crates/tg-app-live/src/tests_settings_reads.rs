//! Settings reads return at once and load in the background (TGB-3070): the window no longer
//! waits for `account.getAuthorizations`, `contacts.getBlocked`, `account.getAccountTTL`,
//! `account.getPassword` or the notification requests the first time a screen asks.

use std::time::{Duration, Instant};

use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer};
use crate::LiveSession;
use crate::window_waits::in_background;
use tg_app_core::settings::backend::{NotifyScope, SettingsBackend, SettingsRead};

/// Simulated round trip of the fake server.
const ROUND_TRIP: Duration = Duration::from_millis(400);

const ALL_READS: [SettingsRead; 7] = [
    SettingsRead::ActiveSessions,
    SettingsRead::BlockedUsers,
    SettingsRead::AccountTtl,
    SettingsRead::CloudPassword,
    SettingsRead::ScopeNotifications(NotifyScope::PrivateChats),
    SettingsRead::ScopeNotifications(NotifyScope::Groups),
    SettingsRead::ScopeNotifications(NotifyScope::Channels),
];

/// A session whose server answers the account TTL (365 days), the sessions list (TTL 90
/// days) and the blocked list after [`ROUND_TRIP`]; every other request fails after it.
fn slow_server() -> (FakeRpcClient, LiveSession) {
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let (rpc, live) = build_live(
        peer,
        vec![tl_message(
            10,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "hello",
            None,
        )],
    );
    rpc.set_handler(|ctor, _| {
        if ctor == tl_fns::account::SetAccountTTL::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        std::thread::sleep(ROUND_TRIP);
        match ctor {
            c if c == tl_fns::account::GetAccountTTL::CONSTRUCTOR_ID => Some(
                tl_enums::AccountDaysTTL::AccountDaysTTL(tl_types::AccountDaysTTL { days: 365 })
                    .to_bytes(),
            ),
            c if c == tl_fns::account::GetAuthorizations::CONSTRUCTOR_ID => Some(
                tl_enums::account::Authorizations::Authorizations(
                    tl_types::account::Authorizations {
                        authorization_ttl_days: 90,
                        authorizations: Vec::new(),
                    },
                )
                .to_bytes(),
            ),
            c if c == tl_fns::contacts::GetBlocked::CONSTRUCTOR_ID => Some(
                tl_enums::contacts::Blocked::Blocked(tl_types::contacts::Blocked {
                    blocked: Vec::new(),
                    chats: Vec::new(),
                    users: Vec::new(),
                })
                .to_bytes(),
            ),
            _ => None,
        }
    });
    (rpc, live)
}

#[test]
fn settings_reads_return_before_the_round_trip_and_fill_in_later() {
    let (rpc, live) = slow_server();

    let started = Instant::now();
    assert_eq!(live.account_ttl_days(), 180, "placeholder");
    assert!(live.active_sessions().is_empty());
    assert_eq!(live.session_ttl_days(), 180, "placeholder");
    assert!(live.blocked_users().is_empty());
    let _ = live.cloud_password_state();
    for scope in NotifyScope::ALL {
        let _ = live.scope_notifications(scope);
    }
    let waited = started.elapsed();
    eprintln!("first Settings reads returned after {waited:?}");
    assert!(waited < ROUND_TRIP / 2, "the UI waited {waited:?}");
    for read in ALL_READS {
        assert!(
            live.settings_read_pending(read),
            "{read:?} shows its loading state"
        );
    }

    assert!(live.wait_settings_reads(Duration::from_secs(10)));
    for read in ALL_READS {
        assert!(!live.settings_read_pending(read), "{read:?} answered");
    }
    assert_eq!(live.account_ttl_days(), 365);
    assert_eq!(live.session_ttl_days(), 90);
    // Each read went out once, the notification scopes' two requests each together.
    assert_eq!(rpc.calls::<tl_fns::account::GetAccountTTL>().len(), 1);
    assert_eq!(rpc.calls::<tl_fns::account::GetAuthorizations>().len(), 1);
    assert_eq!(rpc.calls::<tl_fns::contacts::GetBlocked>().len(), 1);
    assert_eq!(rpc.calls::<tl_fns::account::GetPassword>().len(), 1);
    assert_eq!(rpc.calls::<tl_fns::account::GetNotifySettings>().len(), 3);
    assert_eq!(rpc.calls::<tl_fns::account::GetNotifyExceptions>().len(), 3);
}

#[test]
fn a_late_answer_does_not_overwrite_a_change_made_meanwhile() {
    let (_rpc, mut live) = slow_server();
    assert_eq!(
        live.account_ttl_days(),
        180,
        "placeholder, the request is on its way"
    );
    live.set_account_ttl_days(30);
    assert!(live.wait_settings_reads(Duration::from_secs(10)));
    assert_eq!(
        live.account_ttl_days(),
        30,
        "the server's older 365 days arrived later"
    );
}

#[test]
fn blocking_someone_while_the_list_loads_reloads_it() {
    let (rpc, live) = slow_server();
    assert!(live.blocked_users().is_empty());
    // A block from a profile while the first list is on its way.
    if let Ok(mut c) = live.cache.lock() {
        c.invalidate_blocked_users();
    }
    assert!(live.wait_settings_reads(Duration::from_secs(10)));
    let _ = live.blocked_users();
    assert!(live.wait_settings_reads(Duration::from_secs(10)));
    assert_eq!(
        rpc.calls::<tl_fns::contacts::GetBlocked>().len(),
        2,
        "the stale first answer is dropped and the list is asked again"
    );
}

/// The page of the blocked people searches in all of them, so all of them are read.
#[test]
fn all_blocked_people_are_read_and_not_only_the_first_hundred() {
    use tg_tl::Deserializable;

    let (rpc, live) = slow_server();
    rpc.set_handler(move |ctor, body| {
        if ctor != tl_fns::contacts::GetBlocked::CONSTRUCTOR_ID {
            return None;
        }
        let request = tl_fns::contacts::GetBlocked::from_bytes(body).expect("request");
        assert!(!request.my_stories_from);
        let first = i64::from(request.offset);
        let ids = 5001 + first..5001 + (first + i64::from(request.limit)).min(230);
        let blocked = ids.clone().map(|user_id| {
            tl_enums::PeerBlocked::PeerBlocked(tl_types::PeerBlocked {
                peer_id: tl_enums::Peer::User(tl_types::PeerUser { user_id }),
                date: 1,
            })
        });
        let answer = tl_types::contacts::BlockedSlice {
            count: 230,
            blocked: blocked.collect(),
            chats: Vec::new(),
            users: ids
                .map(|id| super::tests_reply_targets::tl_user(id, &format!("Person {id}")))
                .collect(),
        };
        Some(tl_enums::contacts::Blocked::Slice(answer).to_bytes())
    });
    let _ = live.blocked_users();
    assert!(live.wait_settings_reads(Duration::from_secs(10)));
    let people = live.blocked_users();
    assert_eq!(people.len(), 230);
    assert_eq!(people[229].name, "Person 5230");
    assert_eq!(rpc.calls::<tl_fns::contacts::GetBlocked>().len(), 3);
}

/// 100 people and then 20 in the answers about who does not see our stories.
#[test]
fn the_list_stories_are_hidden_from_is_the_one_of_the_server() {
    use tg_app_core::stories::backend::StoriesBackend;
    use tg_tl::Deserializable;

    let (rpc, mut live) = slow_server();
    rpc.set_handler(move |ctor, body| {
        if ctor == tl_fns::contacts::SetBlocked::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        if ctor != tl_fns::contacts::GetBlocked::CONSTRUCTOR_ID {
            return None;
        }
        std::thread::sleep(ROUND_TRIP);
        let request = tl_fns::contacts::GetBlocked::from_bytes(body).expect("request");
        assert!(request.my_stories_from);
        let first = i64::from(request.offset);
        let ids = first..(first + i64::from(request.limit)).min(120);
        let blocked = ids.map(|id| {
            tl_enums::PeerBlocked::PeerBlocked(tl_types::PeerBlocked {
                peer_id: tl_enums::Peer::User(tl_types::PeerUser { user_id: 1000 + id }),
                date: 1,
            })
        });
        let answer = tl_types::contacts::BlockedSlice {
            count: 120,
            blocked: blocked.collect(),
            chats: Vec::new(),
            users: Vec::new(),
        };
        Some(tl_enums::contacts::Blocked::Slice(answer).to_bytes())
    });

    let started = Instant::now();
    assert_eq!(live.stories_blocklist(), None, "not known yet");
    assert!(started.elapsed() < ROUND_TRIP / 2, "the UI waited");
    let list = loop {
        if let Some(list) = live.stories_blocklist() {
            break list;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    let ids: Vec<u64> = list
        .iter()
        .map(|peer| peer.to_user().expect("user").0)
        .collect();
    assert_eq!(ids, (1000..1120).collect::<Vec<_>>());
    assert_eq!(rpc.calls::<tl_fns::contacts::GetBlocked>().len(), 2);

    // The limit covers the whole old list, or the server would keep the rest of it.
    in_background(|| live.save_stories_blocklist(&[])).expect("saved");
    let saved = rpc.calls::<tl_fns::contacts::SetBlocked>();
    assert_eq!(saved[0].limit, 120);
    assert_eq!(live.stories_blocklist(), Some(Vec::new()));

    // Without an answer nothing is known, not "nobody".
    let (rpc, live) = slow_server();
    rpc.set_handler(|_, _| None);
    assert_eq!(live.stories_blocklist(), None);
    std::thread::sleep(ROUND_TRIP);
    assert_eq!(rpc.calls::<tl_fns::contacts::GetBlocked>().len(), 1);
    assert_eq!(live.stories_blocklist(), None);
}

/// Hiding someone while the list still loads is newer than the answer: the list is asked again,
/// and the person stays in it.
#[test]
fn someone_hidden_while_the_hidden_list_loads_stays_hidden() {
    use tg_app_core::stories::backend::StoriesBackend;
    use tg_tl::Deserializable;

    let hidden = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (rpc, mut live) = slow_server();
    let on_server = std::sync::Arc::clone(&hidden);
    rpc.set_handler(move |ctor, body| {
        use std::sync::atomic::Ordering::SeqCst;
        if ctor == tl_fns::contacts::Block::CONSTRUCTOR_ID {
            let request = tl_fns::contacts::Block::from_bytes(body).expect("request");
            assert!(request.my_stories_from);
            on_server.store(true, SeqCst);
            return Some(true.to_bytes());
        }
        if ctor != tl_fns::contacts::GetBlocked::CONSTRUCTOR_ID {
            return None;
        }
        let known = on_server.load(SeqCst);
        std::thread::sleep(ROUND_TRIP);
        let blocked = known.then_some(tl_enums::PeerBlocked::PeerBlocked(tl_types::PeerBlocked {
            peer_id: tl_enums::Peer::User(tl_types::PeerUser { user_id: PEER_ID }),
            date: 1,
        }));
        let answer = tl_types::contacts::Blocked {
            blocked: blocked.into_iter().collect(),
            chats: Vec::new(),
            users: Vec::new(),
        };
        Some(tl_enums::contacts::Blocked::Blocked(answer).to_bytes())
    });
    assert_eq!(live.stories_blocklist(), None);
    while rpc.calls::<tl_fns::contacts::GetBlocked>().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(ROUND_TRIP / 4);
    let person = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    live.set_viewer_stories_blocked(person, true);
    assert!(live.is_viewer_stories_blocked(person), "at once");
    assert!(live.wait_stories(Duration::from_secs(10)));
    assert!(hidden.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(wait_for_blocklist(&live), [person]);
    assert!(live.is_viewer_stories_blocked(person));
}

fn wait_for_blocklist(live: &LiveSession) -> Vec<DataPeerId> {
    use tg_app_core::stories::backend::StoriesBackend;
    let started = Instant::now();
    loop {
        if let Some(list) = live.stories_blocklist() {
            return list;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Everyone hidden on the server, as the answer to `contacts.getBlocked`.
fn hidden_people(ids: &[i64]) -> Vec<u8> {
    let blocked = ids.iter().map(|&user_id| {
        tl_enums::PeerBlocked::PeerBlocked(tl_types::PeerBlocked {
            peer_id: tl_enums::Peer::User(tl_types::PeerUser { user_id }),
            date: 1,
        })
    });
    let answer = tl_types::contacts::Blocked {
        blocked: blocked.collect(),
        chats: Vec::new(),
        users: Vec::new(),
    };
    tl_enums::contacts::Blocked::Blocked(answer).to_bytes()
}

/// After a refused save the list is the one of the server, asked again (`Stories::saveBlocklist`).
#[test]
fn a_hidden_list_that_was_not_saved_is_read_again() {
    use tg_app_core::stories::backend::StoriesBackend;

    let (rpc, mut live) = slow_server();
    rpc.set_handler(|ctor, _| match ctor {
        c if c == tl_fns::contacts::GetBlocked::CONSTRUCTOR_ID => Some(hidden_people(&[7])),
        c if c == tl_fns::contacts::SetBlocked::CONSTRUCTOR_ID => Some(false.to_bytes()),
        _ => None,
    });
    let seven = DataPeerId::from_user(DataUserId(7));
    assert_eq!(wait_for_blocklist(&live), [seven]);
    let person = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let saved = in_background(|| live.save_stories_blocklist(&[seven, person]));
    assert_eq!(saved, Ok(false));
    assert_eq!(live.stories_blocklist(), None, "it may be half saved");
    assert_eq!(wait_for_blocklist(&live), [seven]);
    assert_eq!(rpc.calls::<tl_fns::contacts::GetBlocked>().len(), 2);
}
