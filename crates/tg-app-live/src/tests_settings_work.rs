//! The settings and a slow server: the window does not wait, a value that is not known is not
//! shown as one, what was refused goes back with a note, and the server is asked again when it did
//! not answer.

use std::time::Duration;

use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::window_waits::while_drawing;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::settings::backend::{
    Birthday, ChatFolder, CloudPasswordError, GlobalPrivacySettings, NotificationEventsSettings,
    PrivacyKey, PrivacyOption, PrivacyRule, ReactionsNotifyFrom, SettingsBackend, SettingsQueue,
    SettingsRead, UsernameStatus,
};
use tg_app_core::user_error;

const SOON: Duration = Duration::from_secs(10);
const KEY: PrivacyKey = PrivacyKey::LastSeen;

fn session() -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    build_live(peer, vec![message])
}

type Save = fn(&mut dyn SettingsBackend) -> Result<(), String>;

fn plain(error: CloudPasswordError) -> String {
    match error {
        CloudPasswordError::Server(name) if !name.contains(' ') => {
            format!("RPC error 400: {name}")
        }
        CloudPasswordError::Server(text) => text,
        error => error.to_string(),
    }
}

/// Everything a page saves, by the name of its first request.
fn saves() -> Vec<(&'static str, u32, Save)> {
    macro_rules! save {
        ($request:path, $save:expr) => {
            (stringify!($request), <$request>::CONSTRUCTOR_ID, $save)
        };
    }
    use tl_fns::{account, chatlists, contacts, messages, upload};
    vec![
        save!(account::UpdateProfile, |b| b.update_name("Ann", "Lee")),
        save!(account::UpdateProfile, |b| b.update_bio("Likes tea")),
        save!(account::UpdateUsername, |b| b.update_username("ann_lee")),
        save!(account::UpdateBirthday, |b| b.update_birthday(Some(
            Birthday {
                day: 1,
                month: 2,
                year: None
            }
        ))),
        save!(account::SetPrivacy, |b| b
            .set_privacy_rule(KEY, PrivacyRule::default())),
        save!(account::SetGlobalPrivacySettings, |b| b
            .set_global_privacy(GlobalPrivacySettings::default())),
        save!(account::ResetWebAuthorization, |b| b
            .disconnect_website(7, false)
            .map(drop)),
        save!(account::ResetWebAuthorizations, |b| b
            .disconnect_all_websites()
            .map(drop)),
        save!(account::SaveRingtone, |b| b.save_ringtone(7, true)),
        save!(upload::SaveFilePart, |b| b
            .upload_ringtone("a.mp3", "audio/mpeg", b"sound")
            .map(drop)),
        save!(account::UpdatePersonalChannel, |b| b
            .update_personal_channel(None)
            .map(drop)),
        save!(account::ResetAuthorization, |b| b
            .review_authorization(7, false)
            .map(drop)),
        save!(account::GetPassword, |b| b
            .verify_cloud_password("secret")
            .map_err(plain)),
        save!(account::GetPassword, |b| b
            .set_cloud_password(None, "secret", "", None)
            .map(drop)
            .map_err(plain)),
        save!(account::GetPassword, |b| b
            .disable_cloud_password("secret")
            .map(drop)
            .map_err(plain)),
        save!(account::ConfirmPasswordEmail, |b| b
            .confirm_recovery_email("123456")
            .map(drop)
            .map_err(plain)),
        save!(account::CancelPasswordEmail, |b| b
            .cancel_recovery_email()
            .map(drop)
            .map_err(plain)),
        save!(messages::UpdateDialogFilter, |b| b.delete_folder(5)),
        save!(messages::GetDialogFilters, |b| b
            .set_folder_tags_enabled(true)
            .map(drop)),
        save!(chatlists::ExportChatlistInvite, |b| b
            .create_folder_invite_link(5, "Trips", &[PEER_ID])
            .map(drop)),
        save!(chatlists::GetExportedInvites, |b| b
            .load_folder_invite_links(5)
            .map(drop)),
        save!(chatlists::EditExportedInvite, |b| b
            .edit_folder_invite_link(5, "slug", Some("Trips"), None)
            .map(drop)),
        save!(chatlists::DeleteExportedInvite, |b| b
            .delete_folder_invite_link(5, "slug")
            .map(drop)),
        save!(chatlists::GetChatlistUpdates, |b| b
            .check_folder_updates(5)
            .map(drop)),
        save!(chatlists::JoinChatlistUpdates, |b| b
            .join_folder_updates(5, &[PEER_ID])),
        save!(account::InitPasskeyRegistration, |b| b
            .start_passkey_hybrid_qr()
            .map(drop)),
        save!(account::DeletePasskey, |b| b.delete_passkey("key")),
        save!(contacts::Block, |b| b.block_peer(
            DataPeerId::from_user(DataUserId(PEER_ID as u64)).0
        )),
    ]
}

fn done<T: Send + 'static>(later: &Later<T>, live: &LiveSession) -> T {
    let mut answer = None;
    assert!(wait_until(|| {
        match later.poll_account(live.settings_account()) {
            Progress::Waiting => false,
            Progress::Done(value) => {
                answer = Some(value);
                true
            }
            Progress::Lost => panic!("the work is lost"),
        }
    }));
    answer.expect("an answer")
}

fn told(live: &mut LiveSession) -> Vec<String> {
    let failures = HistoryBackend::take_background_failures(live);
    failures
        .iter()
        .map(|failure| {
            assert!(matches!(
                failure,
                BackgroundFailure::Action {
                    action: ChatAction::Setting,
                    ..
                }
            ));
            let text = user_error::background_failure(failure).into_text();
            text.expect("words")
        })
        .collect()
}

#[test]
fn nothing_a_page_saves_holds_up_the_window() {
    for (name, request, save) in saves() {
        let (rpc, mut live) = session();
        rpc.hold();
        rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
        let later = while_drawing(|| Later::ask_settings(&mut live, SettingsQueue::Profile, save));
        assert!(wait_until(|| !rpc.constructors().is_empty()), "{name}");
        assert_eq!(rpc.constructors(), [request], "{name}");
        let polled = while_drawing(|| later.poll_account(live.settings_account()));
        assert_eq!(polled, Progress::Waiting, "{name}: no answer yet");
        // The page is drawn meanwhile: nothing keeps the data of the account to itself.
        while_drawing(|| {
            let _ = live.profile();
        });
        rpc.answer();
        let raw = done(&later, &live).expect_err(name);
        let shown = user_error::box_error("settings", &raw);
        let wanted = user_error::server_refusal("FROZEN_METHOD_INVALID");
        assert_eq!(shown, wanted, "{name}: {raw}");
    }
}

#[test]
fn without_an_answer_a_page_says_so_and_not_that_something_was_wrong() {
    for (name, _, save) in saves() {
        let (rpc, mut live) = session();
        rpc.refuse_with(None);
        let later = Later::ask_settings(&mut live, SettingsQueue::Profile, save);
        let raw = done(&later, &live).expect_err(name);
        let shown = user_error::box_error("settings", &raw);
        assert_eq!(shown, user_error::no_answer_text(), "{name}: {raw}");
    }
}

#[test]
fn another_account_does_not_get_the_answer() {
    let (_rpc, mut first) = session();
    let (_other, second) = session();
    let later = Later::ask_settings(&mut first, SettingsQueue::Password, |_| "secret");
    assert!(first.wait_box_work(SOON));
    let other = later.poll_account(second.settings_account());
    assert_eq!(other, Progress::Waiting);
    let own = later.poll_account(first.settings_account());
    assert_eq!(own, Progress::Done("secret"));
}

type Look = (SettingsRead, fn(&LiveSession));

/// What the pages read, and how.
fn looks() -> Vec<Look> {
    vec![
        (SettingsRead::ActiveSessions, |live| {
            let _ = live.active_sessions();
        }),
        (SettingsRead::BlockedUsers, |live| {
            let _ = live.blocked_users();
        }),
        (SettingsRead::AccountTtl, |live| {
            let _ = live.account_ttl_days();
        }),
        (SettingsRead::CloudPassword, |live| {
            let _ = live.cloud_password_state();
        }),
        (SettingsRead::GlobalPrivacy, |live| {
            let _ = live.global_privacy();
        }),
        (SettingsRead::Privacy(KEY), |live| {
            let _ = live.privacy_rule(KEY);
        }),
        (SettingsRead::Websites, |live| {
            let _ = live.web_authorizations();
        }),
        (SettingsRead::Ringtones, |live| {
            let _ = live.saved_ringtones();
        }),
        (SettingsRead::Folders, |live| {
            let _ = SettingsBackend::folders(live);
            let _ = SettingsBackend::folder_tags_enabled(live);
        }),
        (SettingsRead::Passkeys, |live| {
            let _ = live.passkeys();
        }),
        (SettingsRead::NotificationEvents, |live| {
            let _ = live.notification_events();
        }),
    ]
}

#[test]
fn what_did_not_come_is_not_shown_as_a_value_and_is_tried_again() {
    for refusal in [Some("AUTH_KEY_INVALID"), None] {
        for (read, look) in looks() {
            let (rpc, live) = session();
            rpc.hold();
            rpc.refuse_with(refusal);
            while_drawing(|| {
                look(&live);
                look(&live);
            });
            assert!(live.settings_read_pending(read), "{read:?} loads");
            assert!(!live.settings_read_failed(read), "{read:?}");
            assert!(wait_until(|| !rpc.constructors().is_empty()));
            rpc.answer();
            assert!(live.wait_settings_reads(SOON));
            assert!(live.settings_read_failed(read), "{read:?} did not come");
            assert!(!live.settings_read_pending(read), "{read:?}");
            let asked = rpc.constructors().len();

            // Not in every frame.
            while_drawing(|| look(&live));
            assert!(live.wait_settings_reads(SOON));
            assert_eq!(rpc.constructors().len(), asked, "{read:?}");

            live.cache.lock().expect("cache").settings_reads.retry_now();
            while_drawing(|| look(&live));
            assert!(live.wait_settings_reads(SOON));
            assert!(rpc.constructors().len() > asked, "{read:?} is tried again");
        }
    }
}

fn rule_of(nobody: bool) -> Vec<u8> {
    let rule = if nobody {
        tl_enums::PrivacyRule::PrivacyValueDisallowAll
    } else {
        tl_enums::PrivacyRule::PrivacyValueAllowAll
    };
    let rules = tl_types::account::PrivacyRules {
        rules: vec![rule],
        chats: Vec::new(),
        users: Vec::new(),
    };
    tl_enums::account::PrivacyRules::PrivacyRules(rules).to_bytes()
}

fn nobody() -> PrivacyRule {
    PrivacyRule {
        option: PrivacyOption::Nobody,
        ..PrivacyRule::default()
    }
}

#[test]
fn an_older_answer_does_not_replace_a_rule_that_was_just_saved() {
    let (rpc, mut live) = session();
    rpc.set_handler(|ctor, _| match ctor {
        c if c == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID => {
            std::thread::sleep(Duration::from_millis(400));
            Some(rule_of(false))
        }
        c if c == tl_fns::account::SetPrivacy::CONSTRUCTOR_ID => Some(rule_of(true)),
        _ => None,
    });
    while_drawing(|| live.privacy_rule(KEY));
    let saved = Later::ask_settings(&mut live, SettingsQueue::Privacy, |b| {
        b.set_privacy_rule(KEY, nobody())
    });
    assert_eq!(done(&saved, &live), Ok(()));
    assert!(live.wait_settings_reads(SOON));
    let shown = while_drawing(|| live.privacy_rule(KEY));
    assert_eq!(shown.option, PrivacyOption::Nobody);
}

/// "Save" without an answer: the server can have the new rule or the old one. Neither is shown
/// before it was asked.
#[test]
fn a_rule_saved_without_an_answer_is_asked_for() {
    let (rpc, mut live) = session();
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID).then(|| rule_of(false))
    });
    while_drawing(|| live.privacy_rule(KEY));
    assert!(live.wait_settings_reads(SOON));
    assert!(!live.settings_read_failed(SettingsRead::Privacy(KEY)));

    // It is done, but the answer is lost.
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID).then(|| rule_of(true))
    });
    rpc.refuse_with(None);
    let saved = Later::ask_settings(&mut live, SettingsQueue::Privacy, |b| {
        b.set_privacy_rule(KEY, nobody())
    });
    assert!(done(&saved, &live).is_err());
    rpc.hold();
    while_drawing(|| live.privacy_rule(KEY));
    assert!(live.settings_read_pending(SettingsRead::Privacy(KEY)));
    rpc.answer();
    assert!(live.wait_settings_reads(SOON));
    let shown = while_drawing(|| live.privacy_rule(KEY));
    assert_eq!(shown.option, PrivacyOption::Nobody);
}

fn known_events(rpc: &FakeRpcClient, live: &LiveSession) {
    rpc.set_handler(|ctor, _| match ctor {
        c if c == tl_fns::account::GetContactSignUpNotification::CONSTRUCTOR_ID => {
            Some(false.to_bytes())
        }
        c if c == tl_fns::account::GetReactionsNotifySettings::CONSTRUCTOR_ID => {
            let settings = tl_types::ReactionsNotifySettings {
                messages_notify_from: Some(tl_enums::ReactionNotificationsFrom::All),
                stories_notify_from: None,
                poll_votes_notify_from: None,
                sound: tl_enums::NotificationSound::Default,
                show_previews: true,
            };
            Some(tl_enums::ReactionsNotifySettings::ReactionsNotifySettings(settings).to_bytes())
        }
        _ => None,
    });
    while_drawing(|| live.notification_events());
    assert!(live.wait_settings_reads(SOON));
}

#[test]
fn a_refused_switch_of_the_notifications_goes_back_with_a_note() {
    for refusal in [Some("FROZEN_METHOD_INVALID"), None] {
        let (rpc, mut live) = session();
        known_events(&rpc, &live);
        let before = while_drawing(|| live.notification_events());
        assert!(before.contact_joined);
        rpc.hold();
        rpc.refuse_with(refusal);
        let clicked = NotificationEventsSettings {
            contact_joined: false,
            message_reactions: ReactionsNotifyFrom::None,
            ..before.clone()
        };
        while_drawing(|| live.set_notification_events(clicked.clone()));
        let shown = while_drawing(|| live.notification_events());
        assert_eq!(shown, clicked, "at once");
        assert_eq!(told(&mut live), Vec::<String>::new());
        rpc.answer();
        assert!(live.flush_background_rpcs(SOON));
        assert_eq!(while_drawing(|| live.notification_events()), before);
        let notes = told(&mut live);
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("The setting was not changed."));
        assert!(!notes[0].contains("RPC") && !notes[0].contains('_'));
    }
}

#[test]
fn a_switch_clicked_again_keeps_its_last_state_and_sends_only_what_is_new() {
    let (rpc, mut live) = session();
    known_events(&rpc, &live);
    let before = while_drawing(|| live.notification_events());
    rpc.hold();
    let off = NotificationEventsSettings {
        contact_joined: false,
        ..before.clone()
    };
    while_drawing(|| {
        live.set_notification_events(off);
        live.set_notification_events(before.clone());
    });
    rpc.answer();
    assert!(live.flush_background_rpcs(SOON));
    // The first was refused: it does not undo the second.
    assert_eq!(while_drawing(|| live.notification_events()), before);
    let sent = rpc.calls::<tl_fns::account::SetContactSignUpNotification>();
    let silent: Vec<_> = sent.iter().map(|call| call.silent).collect();
    assert_eq!(silent, [true, false]);
    let reactions = rpc.calls::<tl_fns::account::SetReactionsNotifySettings>();
    assert!(reactions.is_empty(), "nobody changed them");
}

#[test]
fn a_device_that_was_not_logged_out_is_told() {
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FRESH_RESET_AUTHORISATION_FORBIDDEN"));
    while_drawing(|| {
        live.terminate_session(77);
        live.set_session_ttl_days(30);
        live.set_account_ttl_days(30);
    });
    assert!(live.flush_background_rpcs(SOON));
    assert_eq!(told(&mut live).len(), 3);
    while_drawing(|| live.account_ttl_days());
    assert!(
        live.settings_read_pending(SettingsRead::AccountTtl)
            || live.settings_read_failed(SettingsRead::AccountTtl),
        "the period that was refused is not shown"
    );
}

/// Nobody is told that a name is taken because the connection broke.
#[test]
fn a_name_the_server_said_nothing_about_is_not_taken() {
    let (rpc, mut live) = session();
    let check = |live: &mut LiveSession| {
        let later = Later::ask_settings(live, SettingsQueue::Alone, |b| {
            b.check_username("ann_lee_1")
        });
        done(&later, live)
    };
    rpc.refuse_with(None);
    assert_eq!(check(&mut live), UsernameStatus::Unknown);
    rpc.refuse_with(Some("USERNAME_OCCUPIED"));
    assert_eq!(check(&mut live), UsernameStatus::Taken);
    // Somebody who types fast is told to wait; that says nothing about the name.
    rpc.refuse_with(Some("FLOOD_WAIT_30"));
    assert_eq!(check(&mut live), UsernameStatus::Unknown);
    rpc.refuse_with(Some("USERNAME_INVALID"));
    assert_eq!(check(&mut live), UsernameStatus::InvalidChars);
}

/// The first "Save" was done but its answer was lost: the second one is no error.
#[test]
fn a_name_the_account_has_already_counts_as_saved() {
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("USERNAME_NOT_MODIFIED"));
    let later = Later::ask_settings(&mut live, SettingsQueue::Profile, |b| {
        b.update_username("ann_lee_1")
    });
    assert_eq!(done(&later, &live), Ok(()));
    assert_eq!(live.profile().username, "ann_lee_1");
}

/// A password that was changed without an answer, or an email that was not given up: what the
/// account has is asked for, and until then nobody is told that there is no password.
#[test]
fn a_password_change_without_an_answer_reads_the_state_again() {
    let (rpc, mut live) = session();
    rpc.refuse_with(None);
    let later = Later::ask_settings(&mut live, SettingsQueue::Password, |b| {
        b.cancel_recovery_email()
    });
    assert!(matches!(
        done(&later, &live),
        Err(CloudPasswordError::Server(_))
    ));
    let asked = || rpc.calls::<tl_fns::account::GetPassword>().len();
    let before = asked();
    while_drawing(|| live.cloud_password_state());
    assert!(live.wait_settings_reads(SOON));
    assert_eq!(asked(), before + 1);
    assert!(live.settings_read_failed(SettingsRead::CloudPassword));
}

/// "Never share with" a group: the page shows it only as a number, and saving the rule must not
/// open what it closes.
#[test]
fn a_rule_is_saved_with_the_groups_among_its_exceptions() {
    use tl_enums::PrivacyRule as Rule;
    let (rpc, mut live) = session();
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID).then(|| {
            let rules = tl_types::account::PrivacyRules {
                rules: vec![
                    Rule::PrivacyValueAllowChatParticipants(
                        tl_types::PrivacyValueAllowChatParticipants { chats: vec![41] },
                    ),
                    Rule::PrivacyValueDisallowChatParticipants(
                        tl_types::PrivacyValueDisallowChatParticipants { chats: vec![42] },
                    ),
                    Rule::PrivacyValueAllowContacts,
                ],
                chats: Vec::new(),
                users: Vec::new(),
            };
            tl_enums::account::PrivacyRules::PrivacyRules(rules).to_bytes()
        })
    });
    while_drawing(|| live.privacy_rule(KEY));
    assert!(live.wait_settings_reads(SOON));
    let mut rule = while_drawing(|| live.privacy_rule(KEY));
    rule.never_allow
        .push(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0);
    let saved = Later::ask_settings(&mut live, SettingsQueue::Privacy, move |b| {
        b.set_privacy_rule(KEY, rule)
    });
    let _ = done(&saved, &live);
    let sent = rpc.calls::<tl_fns::account::SetPrivacy>();
    let mut chats = (Vec::new(), Vec::new());
    for rule in &sent[0].rules {
        use tl_enums::InputPrivacyRule as Rule;
        match rule {
            Rule::InputPrivacyValueAllowChatParticipants(allowed) => {
                chats.0.extend(&allowed.chats);
            }
            Rule::InputPrivacyValueDisallowChatParticipants(refused) => {
                chats.1.extend(&refused.chats);
            }
            _ => {}
        }
    }
    assert_eq!(chats, (vec![41], vec![42]));
}

/// Someone who was blocked or unblocked on another device: this one believes the opposite. The click
/// goes to the server all the same, or the note says "Unblocked" about someone who stays blocked.
#[test]
fn block_and_unblock_ask_the_server_whatever_is_known_here() {
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    for is_blocked in [false, true] {
        let (rpc, mut live) = session();
        rpc.set_handler(|ctor, _| {
            use tl_fns::contacts::{Block, Unblock};
            [Block::CONSTRUCTOR_ID, Unblock::CONSTRUCTOR_ID]
                .contains(&ctor)
                .then(|| true.to_bytes())
        });
        live.write_session(|s| s.set_peer_blocked(peer, is_blocked));
        let again = Later::ask_settings(&mut live, SettingsQueue::Person(peer.0), move |b| {
            if is_blocked {
                b.block_peer(peer.0)
            } else {
                b.unblock_peer(peer.0)
            }
        });
        assert_eq!(done(&again, &live), Ok(()));
        let asked = (
            rpc.calls::<tl_fns::contacts::Block>().len(),
            rpc.calls::<tl_fns::contacts::Unblock>().len(),
        );
        let expected = if is_blocked { (1, 0) } else { (0, 1) };
        assert_eq!(asked, expected);
    }
}

/// "Abort" that the server refused: the email still waits for its code, and nobody is told that it
/// was given up.
#[test]
fn an_email_that_was_not_given_up_is_not_told_as_gone() {
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetPassword::CONSTRUCTOR_ID).then(|| {
            let mut state = super::tests_peer_management::synthetic_srp_password(true, "", "one");
            let tl_enums::account::Password::Password(password) = &mut state;
            password.email_unconfirmed_pattern = Some("u***@example.test".to_owned());
            state.to_bytes()
        })
    });
    let later = Later::ask_settings(&mut live, SettingsQueue::Password, |b| {
        b.cancel_recovery_email()
    });
    let refusal = CloudPasswordError::Server("FROZEN_METHOD_INVALID".to_owned());
    assert_eq!(done(&later, &live), Err(refusal));
}

/// What was read once is read again when its page is opened, and the last value stays until then.
#[test]
fn an_opened_page_shows_what_another_device_changed() {
    let (rpc, live) = session();
    let answer = |rpc: &FakeRpcClient, is_nobody: bool| {
        rpc.set_handler(move |ctor, _| {
            (ctor == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID).then(|| rule_of(is_nobody))
        });
    };
    let option = || while_drawing(|| live.privacy_rule(KEY)).option;
    answer(&rpc, false);
    option();
    assert!(live.wait_settings_reads(SOON));
    assert_eq!(option(), PrivacyOption::Everybody);
    answer(&rpc, true);
    for by_update in [false, true] {
        rpc.hold();
        if by_update {
            live.settings_changed_elsewhere(&tg_session::SessionEvent::PrivacyChanged);
        } else {
            live.read_settings_again(&[SettingsRead::Privacy(KEY)]);
        }
        let shown = option();
        assert!(!live.settings_read_pending(SettingsRead::Privacy(KEY)));
        let before = if by_update {
            PrivacyOption::Nobody
        } else {
            PrivacyOption::Everybody
        };
        assert_eq!(shown, before, "no \"Loading\"");
        let asked = rpc.calls::<tl_fns::account::GetPrivacy>().len();
        rpc.answer();
        assert!(live.wait_settings_reads(SOON));
        assert_eq!(option(), PrivacyOption::Nobody);
        assert!(asked <= rpc.calls::<tl_fns::account::GetPrivacy>().len());
    }
    assert_eq!(rpc.calls::<tl_fns::account::GetPrivacy>().len(), 3);
}

fn devices(accept_calls: bool) -> Vec<u8> {
    let device = tl_types::Authorization {
        current: false,
        official_app: true,
        password_pending: false,
        encrypted_requests_disabled: false,
        call_requests_disabled: !accept_calls,
        unconfirmed: false,
        sim_bind_primary: false,
        hash: 77,
        device_model: "Phone".to_owned(),
        platform: "Android".to_owned(),
        system_version: "1".to_owned(),
        api_id: 1,
        app_name: "App".to_owned(),
        app_version: "1".to_owned(),
        date_created: 1,
        date_active: 1,
        ip: "192.0.2.1".to_owned(),
        country: String::new(),
        region: String::new(),
    };
    tl_enums::account::Authorizations::Authorizations(tl_types::account::Authorizations {
        authorization_ttl_days: 180,
        authorizations: vec![tl_enums::Authorization::Authorization(device)],
    })
    .to_bytes()
}

/// Three quick clicks, the first is refused: the devices are read after the last one was sent, or
/// the page shows the state from before it until the program is started again.
#[test]
fn a_refused_change_reads_the_devices_after_the_later_ones() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let (rpc, mut live) = session();
    let accepts = std::sync::Arc::new(AtomicBool::new(true));
    let changes = std::sync::Arc::new(AtomicUsize::new(0));
    let there = std::sync::Arc::clone(&accepts);
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    rpc.set_handler(move |ctor, bytes| match ctor {
        c if c == tl_fns::account::GetAuthorizations::CONSTRUCTOR_ID => {
            Some(devices(there.load(Ordering::SeqCst)))
        }
        c if c == tl_fns::account::ChangeAuthorizationSettings::CONSTRUCTOR_ID => {
            use tg_tl::Deserializable;
            std::thread::sleep(Duration::from_millis(100));
            if changes.fetch_add(1, Ordering::SeqCst) == 0 {
                return None;
            }
            let request = tl_fns::account::ChangeAuthorizationSettings::from_bytes(bytes).ok()?;
            if let Some(refuses) = request.call_requests_disabled {
                there.store(!refuses, Ordering::SeqCst);
            }
            Some(true.to_bytes())
        }
        _ => None,
    });
    while_drawing(|| live.active_sessions());
    assert!(live.wait_settings_reads(SOON));
    for accept in [false, true, false] {
        while_drawing(|| live.update_session_permissions(77, accept, true));
    }
    // The page is drawn all the time.
    assert!(wait_until(|| {
        while_drawing(|| live.active_sessions());
        live.flush_background_rpcs(Duration::from_millis(1))
    }));
    while_drawing(|| live.active_sessions());
    assert!(live.wait_settings_reads(SOON));
    let shown = while_drawing(|| live.active_sessions());
    assert!(!accepts.load(Ordering::SeqCst));
    assert!(!shown[0].accept_calls, "what the server has");
}

/// Until the own profile came nobody knows whether there is a bio or a birthday, and "Save" would put
/// something over it.
#[test]
fn the_own_bio_and_birthday_are_read_before_they_can_be_changed() {
    let (rpc, live) = session();
    rpc.hold();
    while_drawing(|| {
        live.need_own_profile();
        live.need_own_profile();
    });
    assert!(live.settings_read_pending(SettingsRead::OwnProfile));
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    let asked = rpc.calls::<tl_fns::users::GetFullUser>();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].id, tl_enums::InputUser::Self_);
    rpc.answer();
    assert!(live.wait_settings_reads(SOON));
    assert!(live.settings_read_failed(SettingsRead::OwnProfile));
}

#[test]
fn a_switch_of_the_notifications_shows_what_the_server_has_in_the_end() {
    // Off, on, off, and only the first is refused.
    let (rpc, mut live) = session();
    known_events(&rpc, &live);
    let before = while_drawing(|| live.notification_events());
    assert!(before.contact_joined);
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    let calls = std::sync::atomic::AtomicUsize::new(0);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::account::SetContactSignUpNotification::CONSTRUCTOR_ID
            && calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0)
            .then(|| true.to_bytes())
    });
    rpc.hold();
    while_drawing(|| {
        for contact_joined in [false, true, false] {
            live.set_notification_events(NotificationEventsSettings {
                contact_joined,
                ..before.clone()
            });
        }
    });
    rpc.answer();
    assert!(live.flush_background_rpcs(SOON));
    assert!(!while_drawing(|| live.notification_events()).contact_joined);
}

#[test]
fn a_switch_without_an_answer_is_asked_for() {
    let (rpc, mut live) = session();
    known_events(&rpc, &live);
    let before = while_drawing(|| live.notification_events());
    let asked = || {
        rpc.calls::<tl_fns::account::GetContactSignUpNotification>()
            .len()
    };
    let reads = asked();
    rpc.refuse_with(None);
    while_drawing(|| {
        live.set_notification_events(NotificationEventsSettings {
            contact_joined: false,
            ..before
        });
    });
    assert!(live.flush_background_rpcs(SOON));
    while_drawing(|| live.notification_events());
    assert!(live.wait_settings_reads(SOON));
    assert_eq!(asked(), reads + 1);
}

/// "Add exception" that the server refused: the chat is not silent on this computer.
#[test]
fn a_refused_exception_does_not_leave_the_chat_muted() {
    use tg_app_core::settings::backend::{NotifyException, NotifyScope, PeerRef};
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    let mut settings = live.scope_notifications(NotifyScope::PrivateChats);
    settings.exceptions.push(NotifyException {
        peer: PeerRef {
            id: peer.0,
            name: "A person".to_owned(),
            username: String::new(),
            subtitle: String::new(),
            is_group_or_channel: false,
        },
        muted: true,
        sound: String::new(),
    });
    let is_muted = |live: &LiveSession| {
        live.read_session(|s| {
            let own = s.peer(peer).and_then(|p| p.common().notify.mute_until);
            s.history(peer).is_some_and(|h| h.muted) || own.is_some()
        })
    };
    rpc.hold();
    while_drawing(|| live.set_scope_notifications(NotifyScope::PrivateChats, settings));
    assert!(is_muted(&live), "at once");
    rpc.answer();
    assert!(live.flush_background_rpcs(SOON));
    assert!(!is_muted(&live));
}

#[test]
fn a_second_click_on_terminate_asks_nothing_and_a_refusal_can_be_tried_again() {
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    rpc.hold();
    while_drawing(|| {
        live.terminate_session(77);
        live.terminate_session(77);
    });
    rpc.answer();
    assert!(live.flush_background_rpcs(SOON));
    let asked = || rpc.calls::<tl_fns::account::ResetAuthorization>().len();
    assert_eq!(asked(), 1);
    assert_eq!(told(&mut live).len(), 1);
    while_drawing(|| live.terminate_session(77));
    assert!(live.flush_background_rpcs(SOON));
    assert_eq!(asked(), 2);
}

/// "Disconnect" with "Block the bot", and the block is refused: it is told, and the site is gone.
#[test]
fn a_bot_of_a_website_that_was_not_blocked_is_told() {
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    rpc.set_handler(|ctor, _| match ctor {
        c if c == tl_fns::account::GetWebAuthorizations::CONSTRUCTOR_ID => {
            let site = tl_types::WebAuthorization {
                hash: 5,
                bot_id: PEER_ID,
                domain: "site.test".to_owned(),
                browser: String::new(),
                platform: String::new(),
                date_created: 1,
                date_active: 1,
                ip: String::new(),
                region: String::new(),
            };
            let sites = tl_types::account::WebAuthorizations {
                authorizations: vec![tl_enums::WebAuthorization::WebAuthorization(site)],
                users: Vec::new(),
            };
            Some(tl_enums::account::WebAuthorizations::WebAuthorizations(sites).to_bytes())
        }
        c if c == tl_fns::account::ResetWebAuthorization::CONSTRUCTOR_ID => Some(true.to_bytes()),
        _ => None,
    });
    while_drawing(|| live.web_authorizations());
    assert!(live.wait_settings_reads(SOON));
    let later = Later::ask_settings(&mut live, SettingsQueue::Sessions, |b| {
        b.disconnect_website(5, true)
    });
    assert_eq!(done(&later, &live), Ok(true));
    assert!(while_drawing(|| live.web_authorizations()).is_empty());
    assert_eq!(rpc.calls::<tl_fns::contacts::Block>().len(), 1);
    assert_eq!(told(&mut live).len(), 1);
}

fn tl_folder(id: i32, title: &str, chats: &[i64]) -> tl_types::DialogFilter {
    let peer = |&user_id: &i64| {
        tl_enums::InputPeer::User(tl_types::InputPeerUser {
            user_id,
            access_hash: 99,
        })
    };
    tl_types::DialogFilter {
        contacts: true,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: false,
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: false,
        title_noanimate: true,
        id,
        title: tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
            text: title.to_owned(),
            entities: Vec::new(),
        }),
        emoticon: None,
        color: None,
        pinned_peers: Vec::new(),
        include_peers: chats.iter().map(peer).collect(),
        exclude_peers: Vec::new(),
    }
}

fn folders_answer(folders: Vec<tl_types::DialogFilter>) -> Vec<u8> {
    let folders = folders
        .into_iter()
        .map(tl_enums::DialogFilter::DialogFilter);
    tl_enums::messages::DialogFilters::DialogFilters(tl_types::messages::DialogFilters {
        tags_enabled: false,
        filters: folders.collect(),
    })
    .to_bytes()
}

/// A server that has these folders and takes every change.
fn with_folders(folders: Vec<tl_types::DialogFilter>) -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = session();
    rpc.set_handler(move |ctor, _| match ctor {
        tl_fns::messages::GetDialogFilters::CONSTRUCTOR_ID => Some(folders_answer(folders.clone())),
        tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID
        | tl_fns::messages::UpdateDialogFiltersOrder::CONSTRUCTOR_ID => Some(true.to_bytes()),
        _ => None,
    });
    (rpc, live)
}

fn known_folders(live: &LiveSession) -> Vec<ChatFolder> {
    while_drawing(|| SettingsBackend::folders(live));
    assert!(live.wait_settings_reads(SOON));
    while_drawing(|| SettingsBackend::folders(live))
}

/// The new folder got the number of one that was only not loaded, and took its place on the
/// server.
#[test]
fn a_new_folder_takes_the_place_of_no_folder_that_did_not_load() {
    let new = || ChatFolder {
        title: "Trips".to_owned(),
        include_groups: true,
        ..ChatFolder::default()
    };
    let (rpc, mut live) = session();
    rpc.refuse_with(Some("FLOOD_WAIT_9"));
    assert!(known_folders(&live).is_empty());
    assert!(live.settings_read_failed(SettingsRead::Folders));
    let later = Later::ask_settings(&mut live, SettingsQueue::Folders, move |b| {
        b.save_folder(new())
    });
    assert!(done(&later, &live).is_err(), "nobody knows what is there");
    assert!(
        rpc.calls::<tl_fns::messages::UpdateDialogFilter>()
            .is_empty()
    );

    // The server answers again.
    rpc.set_handler(|ctor, _| match ctor {
        tl_fns::messages::GetDialogFilters::CONSTRUCTOR_ID => Some(folders_answer(vec![
            tl_folder(2, "Work", &[PEER_ID]),
            tl_folder(3, "Home", &[PEER_ID]),
        ])),
        tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID => Some(true.to_bytes()),
        _ => None,
    });
    let later = Later::ask_settings(&mut live, SettingsQueue::Folders, move |b| {
        b.save_folder(new())
    });
    assert_eq!(done(&later, &live).map(|folder| folder.id), Ok(4));
    assert_eq!(known_folders(&live).len(), 3);
}

/// The page shows neither the pinned chats nor who is not loaded yet, and the server replaces the
/// whole folder.
#[test]
fn a_folder_keeps_what_its_card_does_not_show() {
    const LATER: i64 = 4_321;
    let mut folder = tl_folder(2, "Work", &[LATER]);
    folder.pinned_peers = tl_folder(2, "", &[PEER_ID]).include_peers;
    let (rpc, mut live) = with_folders(vec![folder.clone()]);
    let mut card = known_folders(&live)[0].clone();
    card.color_index = Some(3);
    let later = Later::ask_settings(&mut live, SettingsQueue::Folders, move |b| {
        b.save_folder(card)
    });
    assert!(done(&later, &live).is_ok());
    let sent = rpc.calls::<tl_fns::messages::UpdateDialogFilter>();
    let Some(tl_enums::DialogFilter::DialogFilter(sent)) = &sent[0].filter else {
        panic!("{:?}", sent[0].filter);
    };
    assert_eq!(sent.color, Some(3));
    assert_eq!(sent.include_peers, folder.include_peers, "with its address");
    assert_eq!(sent.pinned_peers.len(), 1, "the pin stays");
    assert!(sent.title_noanimate);
}

#[test]
fn folders_move_at_once_and_go_back_after_a_refusal() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    use tg_app_core::stand_in::types::FilterId;
    let folders = [2, 3, 4].map(|id| tl_folder(id, "Folder", &[PEER_ID]));
    let (rpc, mut live) = with_folders(folders.to_vec());
    let order = |live: &LiveSession| -> Vec<i32> {
        let folders = while_drawing(|| SettingsBackend::folders(live));
        folders.iter().map(|f| f.id).collect()
    };
    known_folders(&live);
    rpc.hold();
    while_drawing(|| SettingsBackend::reorder_folders(&mut live, &[3, 2, 4]));
    assert_eq!(order(&live), [3, 2, 4], "at once");
    // The tabs of the chat list are dragged the same way.
    let tabs = [FilterId::ALL, FilterId(4), FilterId(3), FilterId(2)];
    while_drawing(|| DialogsBackend::reorder_folders(&mut live, &tabs));
    assert_eq!(order(&live), [4, 3, 2]);
    rpc.answer();
    assert!(live.wait_chat_actions(SOON));
    let sent = rpc.calls::<tl_fns::messages::UpdateDialogFiltersOrder>();
    assert_eq!(sent.last().expect("sent").order, [4, 3, 2]);

    rpc.refuse_with(Some("FROZEN_METHOD_INVALID"));
    rpc.set_handler(|_, _| None);
    while_drawing(|| SettingsBackend::reorder_folders(&mut live, &[2, 3, 4]));
    assert!(live.wait_chat_actions(SOON));
    assert_eq!(order(&live), [4, 3, 2]);
    assert_eq!(live.take_background_failures().len(), 1);
}

#[test]
fn a_question_about_the_language_is_closed_while_another_language_loads() {
    let (rpc, mut live) = session();
    rpc.hold();
    let later = while_drawing(|| {
        Later::ask_settings(&mut live, SettingsQueue::Language, |b| {
            b.apply_language("de")
        })
    });
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    while_drawing(|| {
        live.dismiss_language_prompt();
        live.remove_recent_language("fr");
        assert!(live.pending_language_prompt().is_none());
    });
    rpc.refuse_with(None);
    rpc.answer();
    assert!(done(&later, &live).is_err());
}

/// "Language not found" also when the server was not there.
#[test]
fn a_language_nobody_answered_about_is_not_called_unknown() {
    let (rpc, mut live) = session();
    for (refusal, is_known) in [
        (None, false),
        (Some("FLOOD_WAIT_9"), false),
        (Some("LANG_CODE_NOT_SUPPORTED"), true),
    ] {
        rpc.refuse_with(refusal);
        rpc.hold();
        let later = while_drawing(|| {
            Later::ask_settings(&mut live, SettingsQueue::Language, |b| {
                b.open_set_language_link("tg://setlanguage?lang=pirate")
            })
        });
        rpc.answer();
        assert_eq!(done(&later, &live).is_ok(), is_known, "{refusal:?}");
    }
}

/// "Switch" of a suggested language said that it was done when the server had refused.
#[test]
fn a_refused_language_is_not_called_switched_and_its_question_stays() {
    let (rpc, mut live) = session();
    let before = live.active_language_code();
    let info = tl_types::LangPackLanguage {
        official: false,
        rtl: false,
        beta: false,
        name: "Pirate".to_owned(),
        native_name: "Pirate".to_owned(),
        lang_code: "pirate".to_owned(),
        base_lang_code: None,
        plural_code: "en".to_owned(),
        strings_count: 1000,
        translated_count: 750,
        translations_url: String::new(),
    };
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::langpack::GetLanguage::CONSTRUCTOR_ID)
            .then(|| tl_enums::LangPackLanguage::LangPackLanguage(info.clone()).to_bytes())
    });
    rpc.refuse_with(Some("LANG_CODE_NOT_SUPPORTED"));
    let later = Later::ask_settings(&mut live, SettingsQueue::Language, |b| {
        b.open_set_language_link("tg://setlanguage?lang=pirate")
    });
    assert!(done(&later, &live).is_ok_and(|prompt| prompt.is_some()));
    let later = Later::ask_settings(&mut live, SettingsQueue::Language, |b| {
        b.confirm_language_prompt()
    });
    assert!(done(&later, &live).is_err());
    assert!(live.pending_language_prompt().is_some());
    assert_eq!(live.active_language_code(), before, "without its strings");
}

/// The server tells every group of a rule by its bare number. A supergroup is found under it, or its
/// row in the list is not marked, and allowing it leaves it among those who are never allowed.
#[test]
fn a_supergroup_among_the_exceptions_is_the_one_in_the_list() {
    use tl_enums::PrivacyRule as Rule;
    let (rpc, live) = session();
    let group = DataPeerId::from_channel(tg_data::ChannelId(42));
    live.write_session(|s| {
        let mut group = tg_data::Channel::new(tg_data::ChannelId(42));
        group.set_flags(tg_data::ChannelFlags::MEGAGROUP);
        group.common.loaded_status = tg_data::LoadedStatus::Normal;
        s.upsert_channel(group, tg_data::PeerUpdateFlags::empty());
    });
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetPrivacy::CONSTRUCTOR_ID).then(|| {
            let refused = tl_types::PrivacyValueDisallowChatParticipants {
                chats: vec![42, 43],
            };
            let rules = tl_types::account::PrivacyRules {
                rules: vec![
                    Rule::PrivacyValueDisallowChatParticipants(refused),
                    Rule::PrivacyValueAllowContacts,
                ],
                chats: Vec::new(),
                users: Vec::new(),
            };
            tl_enums::account::PrivacyRules::PrivacyRules(rules).to_bytes()
        })
    });
    while_drawing(|| live.privacy_rule(KEY));
    assert!(live.wait_settings_reads(SOON));
    let rule = while_drawing(|| live.privacy_rule(KEY));
    assert!(rule.never_allow.contains(&group.0), "{rule:?}");
    // One that is not known here is kept, so that saving does not drop it.
    let unknown = DataPeerId::from_chat(tg_data::ChatId(43));
    assert!(rule.never_allow.contains(&unknown.0), "{rule:?}");
}

/// "Premium users" and Mini Apps are exceptions of a rule that is not for everybody (`RulesToTL`).
#[test]
fn a_rule_for_everybody_is_sent_without_premium_users() {
    let (rpc, mut live) = session();
    for (option, sent_kinds) in [(PrivacyOption::Everybody, 0), (PrivacyOption::Contacts, 2)] {
        let rule = PrivacyRule {
            option,
            always_premiums: true,
            always_miniapps: true,
            ..PrivacyRule::default()
        };
        let saved = Later::ask_settings(&mut live, SettingsQueue::Privacy, move |b| {
            b.set_privacy_rule(KEY, rule)
        });
        let _ = done(&saved, &live);
        let sent = rpc.calls::<tl_fns::account::SetPrivacy>();
        let rules = &sent.last().expect("sent").rules;
        assert_eq!(rules.len(), 1 + sent_kinds, "{rules:?}");
    }
}

/// One group refuses the timer: the chats after it get it all the same.
#[test]
fn a_timer_reaches_the_chats_after_one_that_refuses() {
    let (rpc, mut live) = session();
    let person = DataPeerId::from_user(DataUserId(PEER_ID as u64)).0;
    let nobody = DataPeerId::from_chat(tg_data::ChatId(77)).0;
    let saved = Later::ask_settings(&mut live, SettingsQueue::Privacy, move |b| {
        b.set_chats_ttl(&[nobody, person], 86_400)
    });
    assert!(done(&saved, &live).is_err(), "it is told");
    let sent = rpc.calls::<tl_fns::messages::SetHistoryTTL>();
    assert_eq!(sent.len(), 2);
}
