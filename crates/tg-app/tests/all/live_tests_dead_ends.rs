//! Places of the live app that once ended in sample content or in nothing.

use egui_kittest::kittest::Queryable;
use tg_app::dialogs::backend::{DialogListQuery, DialogsBackend};
use tg_app::history::backend::HistoryBackend;
use tg_app::history::compose::ComposeShortcut;
use tg_app::live::host::LiveActiveWorkspace;
use tg_app::stand_in::types::{FilterId, MsgId};
use tg_app::window::section::{SectionMemento, SectionShow, SettingsPage};

use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::live_tests_window_wiring::{LiveTestEnv, build_live_harness, synthetic_user};
use crate::live_tests_wp38_chat_l233::make_tl_message;

#[test]
fn the_connection_pill_opens_the_proxy_list_in_a_live_session() {
    let mut env = LiveTestEnv::boot(9_101, 9_102, 9_103);
    let ctrl = env.workspace.controller_mut();
    ctrl.open_proxy_settings();
    assert!(!ctrl.layer_stack().is_layer_shown());
    assert_eq!(
        ctrl.session().and_then(|s| s.main_section()).cloned(),
        Some(SectionMemento::Settings {
            page: SettingsPage::Connection,
        })
    );
}

#[test]
fn a_slash_in_a_live_chat_never_offers_the_demo_quick_replies() {
    let env = LiveTestEnv::boot(9_111, 9_112, 9_113);
    let alice = env.alice_peer;
    let mut harness = build_live_harness(env.workspace);
    let ctrl = harness.state_mut().controller_mut();
    if let Some(session) = ctrl.session_mut() {
        session.show_peer_history(alice, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    }
    harness.step();
    let compose = |h: &mut egui_kittest::Harness<'static, LiveActiveWorkspace>| {
        let ctrl = h.state_mut().controller_mut();
        ctrl.main_widget_mut().history_mut().compose_mut().text = "/".to_owned();
    };
    compose(&mut harness);
    harness.step();
    harness.step();
    let ctrl = harness.state_mut().controller_mut();
    let field = ctrl.main_widget_mut().history_mut().compose_mut();
    assert_eq!(field.text, "/");
    assert!(!field.is_quick_reply_popup_visible());
}

#[test]
fn the_schedule_box_starts_at_the_present_time() {
    let env = LiveTestEnv::boot(9_121, 9_122, 9_123);
    let alice = env.alice_peer;
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_peer_history(alice, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    }
    harness.step();
    let history = harness
        .state_mut()
        .controller_mut()
        .main_widget_mut()
        .history_mut();
    history.compose_mut().text = "later".to_owned();
    history.compose_mut().pending_shortcut = Some(ComposeShortcut::Schedule);
    harness.step();
    let history = harness
        .state_mut()
        .controller_mut()
        .main_widget_mut()
        .history_mut();
    let shown = i64::from(history.schedule_box().expect("schedule box").now_unix);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    assert!((shown - now).abs() < 120, "{shown} is not now ({now})");
}

#[test]
fn a_public_channel_opened_from_a_link_can_be_joined() {
    let mut env = LiveTestEnv::boot(9_131, 9_132, 9_133);
    env.fake.enqueue_ok(
        tl_fns::channels::JoinChannel::CONSTRUCTOR_ID,
        &tl_enums::messages::ChatInviteJoinResult::Ok(tl_types::messages::ChatInviteJoinResultOk {
            updates: tl_enums::Updates::Updates(tl_types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 0,
                seq: 0,
            }),
        }),
    );
    let channel = env.channel_peer;
    env.workspace
        .live_session_mut()
        .join_chat(channel)
        .expect("join");
    let id = tl_fns::channels::JoinChannel::CONSTRUCTOR_ID;
    assert_eq!(env.fake.invoked_count(id), 1);
}

#[test]
fn the_help_rows_of_the_settings_open_their_pages() {
    let env = LiveTestEnv::boot(9_141, 9_142, 9_143);
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_settings(SettingsPage::Main);
    }
    harness.step();
    harness.step();
    let label = tg_lang::tr::lng_settings_ask_question();
    harness.get_by_label(&label).click();
    harness.step();
    harness.step();
    // The answer to "Ask a Question" is a box; it was a toast that asked "are you sure?".
    assert!(harness.state().controller().layer_stack().is_layer_shown());
}

#[test]
fn a_pin_inside_a_folder_changes_the_folder_not_the_main_list() {
    let mut env = LiveTestEnv::boot(9_151, 9_152, 9_153);
    env.fake
        .enqueue_ok(tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID, &true);
    let alice = env.alice_peer;
    let live = env.workspace.live_session_mut();
    let folder = DialogListQuery::Filter(FilterId(2));
    assert!(DialogsBackend::toggle_pin(live, alice, folder));
    let count = |id| env.fake.invoked_count(id);
    assert_eq!(
        count(tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID),
        1
    );
    assert_eq!(count(tl_fns::messages::ToggleDialogPin::CONSTRUCTOR_ID), 0);
}

#[test]
fn the_devices_chosen_in_the_settings_are_the_ones_of_a_call() {
    let mut env = LiveTestEnv::boot(9_161, 9_162, 9_163);
    let core = tg_core::CoreSettings {
        playback_device_id: "speakers".to_owned(),
        capture_device_id: "desk microphone".to_owned(),
        call_playback_device_id: "headset".to_owned(),
        ..tg_core::CoreSettings::default()
    };
    tg_app::live::host::apply_call_devices(&mut env.workspace, &core);
    let used = env
        .workspace
        .calls_host_mut()
        .backend_mut()
        .audio_settings();
    assert_eq!(used.output_device_id, "headset");
    assert_eq!(used.input_device_id, "desk microphone");
}

#[test]
fn the_download_path_of_the_settings_is_used() {
    use tg_app::live::host::downloads_dir_for;
    use tg_app::live::multi_account::resolve_default_downloads_dir;

    assert_eq!(downloads_dir_for(""), resolve_default_downloads_dir());
    assert_eq!(
        downloads_dir_for("/data/tg"),
        std::path::Path::new("/data/tg")
    );
    assert!(downloads_dir_for("tmp").starts_with(std::env::temp_dir()));
}

#[test]
fn a_premium_account_has_premium_limits_in_the_chat() {
    let env = LiveTestEnv::boot(9_171, 9_172, 9_173);
    let alice = env.alice_peer;
    let mut harness = build_live_harness(env.workspace);
    let ctrl = harness.state_mut().controller_mut();
    if let Some(session) = ctrl.session_mut() {
        session.show_peer_history(alice, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    }
    harness.step();
    let ctrl = harness.state_mut().controller_mut();
    assert!(ctrl.main_widget_mut().history_mut().is_premium());
}

#[test]
fn a_live_account_sees_no_switches_that_nothing_reads() {
    let env = LiveTestEnv::boot(9_181, 9_182, 9_183);
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_settings(SettingsPage::Advanced);
    }
    for _ in 0..3 {
        harness.step();
    }
    assert!(
        harness
            .query_by_label("Debug tools & secret codes")
            .is_none()
    );
    let experimental = tg_lang::tr::lng_settings_experimental();
    assert!(harness.query_by_label(&experimental).is_none());
}

#[test]
fn a_real_checkout_starts_with_an_empty_card() {
    use tg_app::payments::backend::PaymentsBackend;

    let env = LiveTestEnv::boot(9_191, 9_192, 9_193);
    assert!(!env.workspace.live_session().is_demo());
    let bundle = tg_app::payments::mock::MockPaymentsBackend::new()
        .load_checkout_form(tg_app::payments::mock::SAMPLE_INVOICE_ID)
        .expect("sample invoice");
    let today = tg_payments::card::YearMonth::new(2027, 1);
    let view = tg_app::payments::checkout::CheckoutView::new(bundle).for_real_payment(today);
    assert!(view.card_form.number.is_empty() && view.card_form.cardholder_name.is_empty());
}

#[test]
fn a_gift_from_a_profile_is_for_that_person() {
    let mut env = LiveTestEnv::boot(9_201, 9_202, 9_203);
    let alice = env.alice_peer;
    env.fake.enqueue_ok(
        tl_fns::payments::GetStarGifts::CONSTRUCTOR_ID,
        &tl_enums::payments::StarGifts::StarGifts(tl_types::payments::StarGifts {
            hash: 0,
            gifts: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    env.fake.enqueue_ok(
        tl_fns::payments::GetSavedStarGifts::CONSTRUCTOR_ID,
        &tl_enums::payments::SavedStarGifts::SavedStarGifts(tl_types::payments::SavedStarGifts {
            count: 0,
            chat_notifications_enabled: None,
            gifts: Vec::new(),
            next_offset: None,
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    let live = env.workspace.live_session_mut();
    tg_app::payments::backend::PaymentsBackend::set_gift_recipient(live, Some(alice));
    let gifts = tg_app::payments::backend::PaymentsBackend::load_star_gifts(live).expect("gifts");
    assert_eq!(gifts.recipient_peer_id, alice.0);
    assert!(!gifts.recipient_is_self);
}

#[test]
fn group_calls_offer_no_video_and_one_to_one_calls_only_whole_screens() {
    use tg_app::calls::backend::CallsBackend;
    use tg_app_core::core_types::screen_picker::ScreenSourceKind;

    let env = LiveTestEnv::boot(9_211, 9_212, 9_213);
    let live = env.workspace.live_session();
    assert!(!live.supports_group_video());
    let sources = live.screen_share_sources();
    assert!(sources.iter().all(|s| s.kind == ScreenSourceKind::Display));
}

#[test]
fn the_default_device_can_be_chosen_again() {
    let mut env = LiveTestEnv::boot(9_221, 9_222, 9_223);
    let used = |env: &mut LiveTestEnv| {
        let calls = env.workspace.calls_host_mut().backend_mut();
        let used = calls.audio_settings();
        (used.input_device_id.clone(), used.output_device_id.clone())
    };
    let before = used(&mut env);
    let mut core = tg_core::CoreSettings {
        playback_device_id: "speakers".to_owned(),
        capture_device_id: "desk microphone".to_owned(),
        ..tg_core::CoreSettings::default()
    };
    tg_app::live::host::apply_call_devices(&mut env.workspace, &core);
    assert_ne!(used(&mut env), before);
    core.playback_device_id.clear();
    core.capture_device_id.clear();
    tg_app::live::host::apply_call_devices(&mut env.workspace, &core);
    for id in <[String; 2]>::from(used(&mut env)) {
        assert!(tg_audio::device::is_default_device_id(&id), "still {id}");
    }
}

#[test]
fn a_device_chosen_in_the_call_stays_when_another_setting_changes() {
    let mut env = LiveTestEnv::boot(9_231, 9_232, 9_233);
    let before = tg_core::CoreSettings {
        playback_device_id: "speakers".to_owned(),
        capture_device_id: "desk microphone".to_owned(),
        ..tg_core::CoreSettings::default()
    };
    tg_app::live::host::apply_call_devices(&mut env.workspace, &before);
    let calls = env.workspace.calls_host_mut().backend_mut();
    calls.set_audio_devices("headset mic".to_owned(), "headset".to_owned());

    // Every move of the window changes the settings.
    let mut after = before.clone();
    after.include_muted_counter = !before.include_muted_counter;
    tg_app::live::host::apply_changed_call_devices(&mut env.workspace, &before, &after);
    let calls = env.workspace.calls_host_mut().backend_mut();
    assert_eq!(calls.audio_settings().output_device_id, "headset");

    after.playback_device_id = "monitor".to_owned();
    tg_app::live::host::apply_changed_call_devices(&mut env.workspace, &before, &after);
    let calls = env.workspace.calls_host_mut().backend_mut();
    assert_eq!(calls.audio_settings().output_device_id, "monitor");
}

type LiveHarness = egui_kittest::Harness<'static, LiveActiveWorkspace>;

/// Steps until `done` holds (work in the background comes back between two frames).
fn step_until(
    harness: &mut LiveHarness,
    what: &str,
    mut done: impl FnMut(&mut LiveHarness) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(harness) {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(3));
        harness.step();
    }
}

fn now_unix() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |now| now.as_secs() as i32)
}

/// Lets animations come to their end.
fn settle(harness: &mut LiveHarness) {
    for _ in 0..40 {
        harness.step();
    }
}

/// A message of yours with a photo or a file of `size` bytes in the chat with Alice.
fn insert_media(env: &LiveTestEnv, msg_id: i64, size: Option<i64>) {
    let peer = tg_data::PeerId(env.alice_peer.0);
    let me = tg_data::PeerId(env.self_peer.0);
    let empty = tg_data::TextWithEntities::default;
    let mut msg =
        tg_data::Message::new_text(peer, tg_data::MsgId(msg_id), Some(me), now_unix(), empty());
    msg.flags |= tg_data::MessageFlags::OUTGOING;
    let media = match size {
        None => tg_data::MessageMedia::Photo(Box::new(tg_data::PhotoData {
            id: tg_data::PhotoId(msg_id as u64),
            ..tg_data::PhotoData::default()
        })),
        Some(size) => tg_data::MessageMedia::Document(Box::new(tg_data::DocumentData {
            id: tg_data::DocumentId(msg_id as u64),
            file_name: "plan.pdf".to_owned(),
            mime_type: "application/pdf".to_owned(),
            size,
            dc_id: 2,
            ..tg_data::DocumentData::default()
        })),
    };
    msg.content = tg_data::MessageContent::Regular {
        text: empty(),
        media,
    };
    env.runtime.tokio_handle().block_on(async {
        env.runtime.session().write().await.insert_message(msg);
    });
}

#[test]
fn delete_in_the_viewer_asks_and_does_what_was_chosen() {
    type Delete = tl_fns::messages::DeleteMessages;
    let env = LiveTestEnv::boot(9_221, 9_222, 9_223);
    insert_media(&env, 40, None);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let mut harness = build_live_harness(env.workspace);
    let ctrl = harness.state_mut().controller_mut();
    ctrl.open_history_media(alice, MsgId(40), None);
    assert!(ctrl.media_overlay().is_open());
    let delete = tg_lang::tr::lng_mediaview_delete();
    harness.step();
    harness.step();
    harness.get_by_label("More").click();
    harness.step();
    harness.step();
    harness.get_by_label(&delete).click();
    harness.step();
    harness.step();

    // The viewer is closed, the usual box asks, and nothing was sent.
    assert!(!harness.state().controller().media_overlay().is_open());
    assert_eq!(fake.invoked_count(Delete::CONSTRUCTOR_ID), 0);
    let question = tg_lang::tr::lng_selected_delete_sure_this();
    assert!(harness.query_by_label(&question).is_some());

    // "Also delete for Alice" is taken back: only for me.
    let also = tg_lang::tr::lng_delete_for_other_check("Alice");
    harness.get_by_label(&also).click();
    harness.step();
    harness.get_by_label(&tg_lang::tr::lng_box_delete()).click();
    step_until(&mut harness, "nothing was deleted", |_| {
        fake.invoked_count(Delete::CONSTRUCTOR_ID) == 1
    });
    let sent = fake.last_request::<Delete>().expect("request");
    assert_eq!((sent.id, sent.revoke), (vec![40], false));
    harness.step();
    assert!(harness.query_by_label(&question).is_none());
}

fn file_part(bytes: Vec<u8>) -> tl_enums::upload::File {
    tl_enums::upload::File::File(tl_types::upload::File {
        r#type: tl_enums::storage::FileType::FileUnknown,
        mtime: 0,
        bytes,
    })
}

#[test]
fn a_file_is_saved_in_the_background_with_progress_and_can_be_cancelled() {
    type GetFile = tl_fns::upload::GetFile;
    const PART: usize = 128 * 1024;
    let env = LiveTestEnv::boot(9_231, 9_232, 9_233);
    insert_media(&env, 41, Some(PART as i64 + 5));
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let dir = tempfile::tempdir().expect("temp dir");
    let files = |dir: &std::path::Path| std::fs::read_dir(dir).expect("folder").count();
    let mut harness = build_live_harness(env.workspace);
    harness.step();

    // The server is silent: the window goes on, shows the file and lets it go.
    fake.hold(GetFile::CONSTRUCTOR_ID, true);
    let path = dir.path().join("plan.pdf");
    let ctrl = harness.state_mut().controller_mut();
    let started = std::time::Instant::now();
    ctrl.save_message_file(alice, MsgId(41), &path);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let cancel = format!("{}: plan.pdf", tg_lang::tr::lng_cancel());
    step_until(&mut harness, "no row for the file", |h| {
        h.query_by_label(&cancel).is_some() && fake.invoked_count(GetFile::CONSTRUCTOR_ID) == 1
    });
    harness.get_by_label(&cancel).click();
    harness.step();
    harness.step();
    assert!(harness.query_by_label(&cancel).is_none());
    fake.hold(GetFile::CONSTRUCTOR_ID, false);
    step_until(&mut harness, "the cancelled file stayed", |_| {
        files(dir.path()) == 0
    });

    // The second time it arrives, in two parts.
    fake.enqueue_ok(GetFile::CONSTRUCTOR_ID, &file_part(vec![7; PART]));
    fake.enqueue_ok(GetFile::CONSTRUCTOR_ID, &file_part(vec![9; 5]));
    let ctrl = harness.state_mut().controller_mut();
    ctrl.save_message_file(alice, MsgId(41), &path);
    let told = |h: &LiveHarness| {
        let toast = h.state().controller().layer_stack().toast_text();
        toast.is_some_and(|text| text.starts_with("Saved to"))
    };
    step_until(&mut harness, "nothing was told", |h| told(h));
    let saved = std::fs::read(&path).expect("the file");
    assert_eq!(saved.len(), PART + 5);
    assert_eq!((saved[0], saved[PART]), (7, 9));
}

#[test]
fn a_download_that_breaks_off_asks_to_try_again() {
    type GetFile = tl_fns::upload::GetFile;
    let env = LiveTestEnv::boot(9_241, 9_242, 9_243);
    insert_media(&env, 42, Some(5));
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.pdf");
    let mut harness = build_live_harness(env.workspace);
    harness.step();
    fake.enqueue_error(GetFile::CONSTRUCTOR_ID, "LOCATION_INVALID");
    let ctrl = harness.state_mut().controller_mut();
    ctrl.save_message_file(alice, MsgId(42), &path);
    let asked = |h: &LiveHarness| {
        matches!(
            h.state().controller().box_host().top_kind(),
            Some(tg_app::boxes::BoxKind::Confirm(question))
                if question.body == tg_lang::tr::lng_download_finish_failed()
        )
    };
    step_until(&mut harness, "no question", |h| asked(h));
    harness.step();
    assert!(!path.exists(), "half a file stayed");
    fake.enqueue_ok(GetFile::CONSTRUCTOR_ID, &file_part(vec![3; 5]));
    let again = tg_lang::tr::lng_box_ok();
    step_until(&mut harness, "no button", |h| {
        h.query_by_label(&again).is_some()
    });
    harness.step();
    harness.get_by_label(&again).click();
    step_until(&mut harness, "not saved", |h| {
        !asked(h) && path.exists() && { std::fs::read(&path).is_ok_and(|bytes| bytes == [3; 5]) }
    });
}

#[test]
fn a_photo_goes_up_in_the_background_and_a_refusal_is_told() {
    use tg_app::info::InfoBackend;
    use tg_app_core::media::transfers::Started;
    type SavePart = tl_fns::upload::SaveFilePart;
    type EditPhoto = tl_fns::channels::EditPhoto;
    let env = LiveTestEnv::boot(9_251, 9_252, 9_253);
    let (fake, channel) = (env.fake.clone(), env.channel_peer);
    let mut harness = build_live_harness(env.workspace);
    harness.step();
    fake.hold(SavePart::CONSTRUCTOR_ID, true);
    fake.enqueue_ok(SavePart::CONSTRUCTOR_ID, &true);
    fake.enqueue_error(EditPhoto::CONSTRUCTOR_ID, "PHOTO_INVALID_DIMENSIONS");
    let live = harness.state_mut().live_session_mut();
    let started = live.start_peer_photo(channel, vec![1, 2, 3]);
    assert_eq!(started, Ok(Started::Running));
    let cancel = format!(
        "{}: {}",
        tg_lang::tr::lng_cancel(),
        tg_lang::tr::lng_attach_photo()
    );
    step_until(&mut harness, "no row for the photo", |h| {
        h.query_by_label(&cancel).is_some() && fake.invoked_count(SavePart::CONSTRUCTOR_ID) == 1
    });
    fake.hold(SavePart::CONSTRUCTOR_ID, false);
    step_until(&mut harness, "the refusal is not told", |h| {
        let toast = h.state().controller().layer_stack().toast_text();
        toast.is_some_and(|text| text.contains("PHOTO_INVALID_DIMENSIONS"))
    });
    assert!(harness.query_by_label(&cancel).is_none());
}

#[test]
fn statistics_boosts_and_giveaways_never_take_another_channel() {
    use tg_app::payments::backend::PaymentsBackend;
    use tg_app::payments::marketplace_backend::StarGiftsMarketplaceBackend;
    use tg_app::statistics::StatisticsScreen;
    use tg_app::statistics::backend::{STATS_NOT_AVAILABLE, StatsBackend, StatsPeerKind};

    // The account knows a channel; the person looks at Alice.
    let env = LiveTestEnv::boot(9_261, 9_262, 9_263);
    let live = env.workspace.live_session();
    let shown = |screen: StatisticsScreen| screen.fits(live.stats_peer_kind());
    live.set_stats_target_peer(env.alice_peer);
    assert_eq!(live.stats_peer_kind(), Some(StatsPeerKind::Other));
    let refused = Err(STATS_NOT_AVAILABLE.to_owned());
    assert_eq!(live.channel_statistics().map(|_| ()), refused);
    assert_eq!(live.supergroup_statistics().map(|_| ()), refused);
    assert_eq!(live.boost_status().map(|_| ()), refused);
    assert_eq!(live.channel_earn().map(|_| ()), refused);
    assert_eq!(live.bot_earn().map(|_| ()), refused);
    assert!(!shown(StatisticsScreen::Boosts));

    live.set_stats_target_peer(env.channel_peer);
    assert!(shown(StatisticsScreen::Channel) && shown(StatisticsScreen::Boosts));
    assert!(!shown(StatisticsScreen::Supergroup) && !shown(StatisticsScreen::BotEarn));
    assert_eq!(live.supergroup_statistics().map(|_| ()), refused);

    // No channel was chosen for the boosts and the giveaway.
    assert!(live.load_boosts_giveaway().is_err());
    assert!(live.load_giveaway_options(" ").is_err());
    let count = |id| env.fake.invoked_count(id);
    assert_eq!(count(tl_fns::premium::GetBoostsStatus::CONSTRUCTOR_ID), 0);
    assert_eq!(count(tl_fns::stats::GetBroadcastStats::CONSTRUCTOR_ID), 0);
    let mut live = live.clone();
    assert!(live.apply_channel_boost("", &[1]).is_err());
    assert!(live.apply_channel_boost("Another", &[1]).is_err());
    assert_eq!(count(tl_fns::premium::ApplyBoost::CONSTRUCTOR_ID), 0);
}

#[test]
fn a_refused_request_is_not_called_a_success() {
    use tg_app::settings::backend::{PrivacyKey, PrivacyOption, PrivacyRule, SettingsBackend};
    use tg_app::settings::privacy::PrivacyEditor;

    let env = LiveTestEnv::boot(9_271, 9_272, 9_273);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    type Block = tl_fns::contacts::Block;
    type SetPrivacy = tl_fns::account::SetPrivacy;
    let mut live = env.workspace.live_session().clone();
    fake.enqueue_error(Block::CONSTRUCTOR_ID, "PEER_ID_INVALID");
    assert!(live.block_peer(alice.0).is_err());
    fake.enqueue_error(Block::CONSTRUCTOR_ID, "PEER_ID_INVALID");
    let told = tg_app::dialogs::inner::toggle_block_from_chat_list(&mut live, alice);
    assert_eq!(told.as_deref(), Some("PEER_ID_INVALID"));

    // The privacy page: "Save" with a server that refuses.
    let rule = PrivacyRule {
        option: PrivacyOption::Nobody,
        ..PrivacyRule::default()
    };
    fake.enqueue_error(SetPrivacy::CONSTRUCTOR_ID, "PRIVACY_TOO_LONG");
    assert!(
        live.set_privacy_rule(PrivacyKey::LastSeen, rule.clone())
            .is_err()
    );
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_settings(SettingsPage::PrivacySecurity);
    }
    harness.step();
    harness.step();
    let settings = harness
        .state_mut()
        .controller_mut()
        .main_widget_mut()
        .settings_mut();
    settings.expect("settings").privacy.editor = PrivacyEditor::EditRule {
        key: PrivacyKey::LastSeen,
        draft: rule,
        editing_exceptions: None,
    };
    harness.step();
    let save = tg_lang::tr::lng_settings_save();
    harness.get_by_label(&save).scroll_to_me();
    settle(&mut harness);
    fake.enqueue_error(SetPrivacy::CONSTRUCTOR_ID, "PRIVACY_TOO_LONG");
    harness.get_by_label(&save).click();
    harness.step();
    harness.step();
    let settings = harness
        .state_mut()
        .controller_mut()
        .main_widget_mut()
        .settings_mut();
    let toasts = &settings.expect("settings").toasts;
    assert_eq!(toasts.last_text(), Some("PRIVACY_TOO_LONG"));
}

#[test]
fn a_chat_with_scheduled_messages_has_a_button_that_opens_them() {
    use tg_app::history::sections_ui::HistorySectionKind;
    type GetScheduled = tl_fns::messages::GetScheduledHistory;
    let env = LiveTestEnv::boot(9_281, 9_282, 9_283);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let mut later = make_tl_message(33, 9_282, 9_281, "Later");
    later.date = i32::MAX - 100_000;
    later.from_scheduled = true;
    fake.enqueue_ok(
        GetScheduled::CONSTRUCTOR_ID,
        &tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
            messages: vec![tl_enums::Message::Message(later)],
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        }),
    );
    fake.hold(GetScheduled::CONSTRUCTOR_ID, true);
    let button = tg_lang::tr::lng_scheduled_messages();
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_peer_history(alice, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    }
    step_until(&mut harness, "nobody asked for scheduled messages", |_| {
        fake.invoked_count(GetScheduled::CONSTRUCTOR_ID) == 1
    });
    assert!(harness.query_by_label(&button).is_none());
    fake.hold(GetScheduled::CONSTRUCTOR_ID, false);
    step_until(&mut harness, "no button", |h| {
        h.query_by_label(&button).is_some()
    });
    harness.get_by_label(&button).click();
    harness.step();
    harness.step();
    let history = harness
        .state_mut()
        .controller_mut()
        .main_widget_mut()
        .history_mut();
    assert_eq!(
        history.active_section(),
        Some(HistorySectionKind::Scheduled {
            peer_id: alice,
            topic_root_id: None,
        })
    );
    assert_eq!(fake.invoked_count(GetScheduled::CONSTRUCTOR_ID), 1);
}

#[test]
fn the_window_title_follows_the_check_boxes() {
    use tg_app::live_host::window_title::{TitleParts, compose_title};
    let mut hide = tg_core::settings::WindowTitleContent::default();
    let mut parts = TitleParts {
        chat: Some(("Alice".to_owned(), 2)),
        account: Some("Work".to_owned()),
        unread: 7,
    };
    assert_eq!(compose_title(&parts, hide), "(2) Alice @ Work (7)");
    hide.hide_account_name = true;
    assert_eq!(compose_title(&parts, hide), "(2) Alice \u{2013} (7)");
    hide.hide_chat_name = true;
    assert_eq!(compose_title(&parts, hide), "Rustgram (7)");
    hide.hide_total_unread = true;
    assert_eq!(compose_title(&parts, hide), "Rustgram");
    parts.chat = None;
    hide.hide_account_name = false;
    assert_eq!(compose_title(&parts, hide), "Work");
}

#[test]
fn settings_that_now_have_a_reader() {
    let env = LiveTestEnv::boot(9_291, 9_292, 9_293);
    insert_media(&env, 43, Some(5));
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let mut harness = build_live_harness(env.workspace);
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_settings(SettingsPage::Advanced);
    }
    harness.step();
    harness.step();
    // What nobody reads is not offered to a signed-in account.
    for label in [
        tg_app::settings::strings::HARDWARE_VIDEO_DECODING,
        tg_app::settings::strings::DISABLE_OPENGL,
    ] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }

    let ctrl = harness.state_mut().controller_mut();
    let settings = ctrl.main_widget_mut().settings_mut().expect("settings");
    settings.core_settings.ask_download_path = true;
    harness.step();
    let live = harness.state().live_session().clone();
    let backend = &live;
    let item =
        tg_app::media::backend::MediaRef::new(alice.0, 43, tg_app::media::backend::MediaItemId(43));
    let viewer = harness.state_mut().controller_mut().media_overlay_mut();
    viewer.open_message_item(backend, item, 0).expect("open");
    harness.step();
    let viewer = harness.state_mut().controller_mut().media_overlay_mut();
    let mut events = Vec::new();
    viewer.save_current_item(backend, 0, &mut events);
    assert!(matches!(
        events.as_slice(),
        [tg_app::media::OverlayEvent::SaveAs { file_name, .. }] if file_name == "plan.pdf"
    ));
    let id = tl_fns::upload::GetFile::CONSTRUCTOR_ID;
    assert_eq!(
        fake.invoked_count(id),
        0,
        "nothing goes to a folder unasked"
    );

    // The volumes of the settings are the ones of a call.
    let core = tg_core::CoreSettings {
        call_output_volume: 140,
        call_input_volume: 60,
        ..tg_core::CoreSettings::default()
    };
    tg_app::live::host::apply_call_devices(harness.state_mut(), &core);
    let calls = harness.state_mut().calls_host_mut().backend_mut();
    assert_eq!(calls.call_volumes(), (140, 60));
}

/// Opens the chat with Alice.
fn open_chat(harness: &mut LiveHarness, peer: tg_app::stand_in::types::PeerId) {
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_peer_history(peer, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
    }
    harness.step();
    harness.step();
}

/// A valid question for the cloud password.
fn password_question() -> tl_enums::account::Password {
    let prime = tg_crypto::GOOD_PRIME.to_vec();
    let base = num_bigint::BigUint::from(3u32);
    let secret = num_bigint::BigUint::from_bytes_be(&[0x42u8; 256]);
    let raw = base
        .modpow(&secret, &num_bigint::BigUint::from_bytes_be(&prime))
        .to_bytes_be();
    let mut srp_b = vec![0u8; 256];
    srp_b[256 - raw.len()..].copy_from_slice(&raw);
    tl_enums::account::Password::Password(tl_types::account::Password {
        has_recovery: false,
        has_secure_values: false,
        has_password: true,
        current_algo: Some(
            tl_enums::PasswordKdfAlgo::SHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow(
                tl_types::PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow {
                    salt1: b"one".to_vec(),
                    salt2: b"two".to_vec(),
                    g: 3,
                    p: prime,
                },
            ),
        ),
        srp_b: Some(srp_b),
        srp_id: Some(77),
        hint: None,
        email_unconfirmed_pattern: None,
        new_algo: tl_enums::PasswordKdfAlgo::Unknown,
        new_secure_algo: tl_enums::SecurePasswordKdfAlgo::Unknown,
        secure_random: vec![1, 2, 3, 4],
        pending_reset_date: None,
        login_email_pattern: None,
    })
}

#[test]
fn a_bot_button_sends_the_cloud_password_and_tells_why_it_failed() {
    use tg_data::{KeyboardButton, KeyboardButtonKind, ReplyMarkup};
    type Press = tl_fns::messages::GetBotCallbackAnswer;
    let env = LiveTestEnv::boot(9_311, 9_312, 9_313);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let peer = tg_data::PeerId(alice.0);
    let mut msg = tg_data::Message::new_text(
        peer,
        tg_data::MsgId(61),
        Some(peer),
        1_760_000_000,
        tg_data::TextWithEntities::default(),
    );
    msg.content = tg_data::MessageContent::Regular {
        text: tg_data::TextWithEntities {
            text: "Your shop".to_owned(),
            ..Default::default()
        },
        media: tg_data::MessageMedia::Empty,
    };
    let kind = KeyboardButtonKind::CallbackWithPassword {
        data: b"sell".to_vec(),
    };
    msg.reply_markup = Some(ReplyMarkup::Inline {
        rows: vec![vec![KeyboardButton::new("Sell it", kind)]],
        force_reply: false,
    });
    env.runtime.tokio_handle().block_on(async {
        env.runtime.session().write().await.insert_message(msg);
    });
    let mut harness = build_live_harness(env.workspace);
    open_chat(&mut harness, alice);

    // Without a cloud password the account is told what is missing.
    fake.enqueue_error(Press::CONSTRUCTOR_ID, "PASSWORD_MISSING");
    harness.get_by_label("Sell it").click();
    let missing = tg_lang::tr::lng_rights_transfer_check();
    step_until(&mut harness, "the missing password is not told", |h| {
        h.query_by_label(&missing).is_some()
    });
    harness.get_by_label(&tg_lang::tr::lng_box_ok()).click();
    harness.step();
    harness.step();

    // With one it is asked for; a wrong one keeps the box open and says so.
    fake.enqueue_error(Press::CONSTRUCTOR_ID, "PASSWORD_HASH_INVALID");
    harness.get_by_label("Sell it").click();
    let title = tg_lang::tr::lng_bots_password_confirm_title();
    step_until(&mut harness, "nobody asks for the password", |h| {
        h.query_by_label(&title).is_some()
    });
    let submit = |h: &mut LiveHarness, password: &str| {
        fake.enqueue_ok(
            tl_fns::account::GetPassword::CONSTRUCTOR_ID,
            &password_question(),
        );
        let field = h.get_by_role(egui::accesskit::Role::PasswordInput);
        field.focus();
        h.step();
        h.get_by_role(egui::accesskit::Role::PasswordInput)
            .type_text(password);
        h.step();
        h.get_by_label(&tg_lang::tr::lng_passcode_submit()).click();
        h.step();
    };
    fake.enqueue_error(Press::CONSTRUCTOR_ID, "PASSWORD_HASH_INVALID");
    submit(&mut harness, "wrong");
    let wrong = tg_lang::tr::lng_cloud_password_wrong();
    step_until(&mut harness, "the wrong password is not told", |h| {
        h.query_by_label(&wrong).is_some()
    });

    let answer = tl_types::messages::BotCallbackAnswer {
        alert: true,
        has_url: false,
        native_ui: false,
        message: Some("Sold!".to_owned()),
        url: None,
        cache_time: 0,
    };
    fake.enqueue_ok(
        Press::CONSTRUCTOR_ID,
        &tl_enums::messages::BotCallbackAnswer::BotCallbackAnswer(answer),
    );
    submit(&mut harness, "right");
    step_until(&mut harness, "the answer is not shown", |h| {
        h.query_by_label("Sold!").is_some()
    });
    let sent = fake.last_request::<Press>().expect("request");
    assert!(
        matches!(
            sent.password,
            Some(tl_enums::InputCheckPasswordSRP::InputCheckPasswordSRP(_))
        ),
        "the password was left out"
    );
    assert_eq!(sent.data, Some(b"sell".to_vec()));
}

#[test]
fn contacts_opens_the_list_of_contacts() {
    let env = LiveTestEnv::boot(9_321, 9_322, 9_323);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    type GetContacts = tl_fns::contacts::GetContacts;
    let mut bob = synthetic_user(9_324, "Bob", "bob_live", false);
    bob.status = Some(tl_enums::UserStatus::Online(tl_types::UserStatusOnline {
        expires: i32::MAX,
    }));
    let users = vec![synthetic_user(9_322, "Alice", "alice_live", false), bob];
    fake.enqueue_ok(
        GetContacts::CONSTRUCTOR_ID,
        &tl_enums::contacts::Contacts::Contacts(tl_types::contacts::Contacts {
            contacts: users
                .iter()
                .map(|user| {
                    tl_enums::Contact::Contact(tl_types::Contact {
                        user_id: user.id,
                        mutual: false,
                    })
                })
                .collect(),
            saved_count: 0,
            users: users.into_iter().map(tl_enums::User::User).collect(),
        }),
    );
    let mut harness = build_live_harness(env.workspace);
    harness.step();
    let open = |h: &mut LiveHarness| {
        h.state_mut().controller_mut().open_main_menu();
        for _ in 0..4 {
            h.step();
        }
        h.get_by_label(&tg_lang::tr::lng_menu_contacts()).click();
        h.step();
        h.step();
    };
    open(&mut harness);
    // Bob is known only from the answer of the server. He is online, so he comes first.
    step_until(&mut harness, "the contacts were not loaded", |h| {
        h.query_by_label("Bob Tester").is_some()
    });
    let live = harness.state_mut().live_session_mut();
    let rows = tg_app::info::InfoBackend::contacts_by_last_seen(live);
    let names: Vec<_> = rows.iter().map(|peer| peer.title.as_str()).collect();
    assert_eq!(names, ["Bob Tester", "Alice Tester"]);

    // The search leaves one row; the button beside it opens "New contact".
    let controller = harness.state_mut().controller_mut();
    let Some(tg_app::boxes::BoxKind::Contacts(state)) = controller.box_host_mut().top_kind_mut()
    else {
        panic!("another box is open");
    };
    state.search_query = "bo".to_owned();
    harness.step();
    assert!(harness.query_by_label("Bob Tester").is_some());
    let state = harness.state_mut().controller_mut().box_host_mut();
    let Some(tg_app::boxes::BoxKind::Contacts(state)) = state.top_kind_mut() else {
        panic!("another box is open");
    };
    state.search_query.clear();
    harness.step();
    harness
        .get_by_label(&tg_lang::tr::lng_profile_add_contact())
        .click();
    harness.step();
    harness.step();
    assert!(matches!(
        harness.state().controller().box_host().top_kind(),
        Some(tg_app::boxes::BoxKind::AddContact(_))
    ));
    settle(&mut harness);
    harness.get_by_label(&tg_lang::tr::lng_cancel()).click();
    settle(&mut harness);

    // A click opens the chat and closes the list.
    harness.get_by_label("Bob Tester").click();
    harness.step();
    harness.step();
    let ctrl = harness.state().controller();
    assert!(ctrl.box_host().is_empty());
    let shown = ctrl.session().map(|s| s.active_peer());
    assert_ne!(shown, Some(alice));
    assert_eq!(
        shown,
        Some(tg_app::stand_in::types::PeerId::from_user(9_324))
    );
}

#[test]
fn the_attach_menu_offers_location_contact_and_article() {
    let env = LiveTestEnv::boot(9_331, 9_332, 9_333);
    let alice = env.alice_peer;
    let mut harness = build_live_harness(env.workspace);
    open_chat(&mut harness, alice);
    let choose = |h: &mut LiveHarness, row: &str| {
        h.get_by_label("Attach").click();
        h.step();
        h.step();
        h.get_by_label(row).click();
        h.step();
        h.step();
    };
    choose(&mut harness, "Location");
    let history = |h: &mut LiveHarness, look: fn(&mut tg_app::history::HistoryWidget) -> bool| {
        let ctrl = h.state_mut().controller_mut();
        look(ctrl.main_widget_mut().history_mut())
    };
    assert!(history(&mut harness, |h| h.location_box().is_some()));
    harness.get_by_label(&tg_lang::tr::lng_cancel()).click();
    harness.step();
    harness.step();
    assert!(history(&mut harness, |h| h.location_box().is_none()));

    choose(&mut harness, "Contact");
    assert!(harness.query_by_label("Share Contact").is_some());
    harness.get_by_label(&tg_lang::tr::lng_cancel()).click();
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Share Contact").is_none());

    choose(&mut harness, "Article");
    assert!(history(&mut harness, |h| h.rich_editor().is_some()));
}

#[test]
fn the_list_of_downloads_shows_what_runs_and_what_is_done() {
    use tg_app::info::InfoBackend;
    use tg_app_core::info::backend::DownloadStatus;
    type GetFile = tl_fns::upload::GetFile;
    let env = LiveTestEnv::boot(9_341, 9_342, 9_343);
    insert_media(&env, 43, Some(5));
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("plan.pdf");
    let mut harness = build_live_harness(env.workspace);
    harness.step();
    harness.state_mut().controller_mut().open_downloads();
    let list = |h: &mut LiveHarness| h.state_mut().live_session_mut().downloads_list("");

    // A download that runs is in the list, and "Cancel" there stops it.
    fake.hold(GetFile::CONSTRUCTOR_ID, true);
    let ctrl = harness.state_mut().controller_mut();
    ctrl.save_message_file(alice, MsgId(43), &path);
    let cancel = "Cancel plan.pdf";
    step_until(&mut harness, "the download is not in the list", |h| {
        h.query_by_label(cancel).is_some() && fake.invoked_count(GetFile::CONSTRUCTOR_ID) == 1
    });
    assert!(harness.query_by_label("Pause plan.pdf").is_none());
    assert!(matches!(
        list(&mut harness)[0].status,
        DownloadStatus::Downloading { total_bytes: 5, .. }
    ));
    settle(&mut harness);
    // The list may move under the click while the chat behind it still loads: like a person, click again.
    let mut steps = 0;
    step_until(&mut harness, "the row stayed", |h| {
        if steps % 40 == 0
            && let Some(button) = h.query_by_label(cancel)
        {
            button.click();
        }
        steps += 1;
        list(h).is_empty()
    });
    let live = harness.state_mut().live_session_mut();
    assert!(tg_app::media::backend::MediaBackend::transfers(live).is_empty());
    fake.hold(GetFile::CONSTRUCTOR_ID, false);
    step_until(&mut harness, "the cancelled file stayed", |_| {
        !path.exists()
    });

    // One that broke off says so and can be started again from the list.
    fake.enqueue_error(GetFile::CONSTRUCTOR_ID, "LOCATION_INVALID");
    let ctrl = harness.state_mut().controller_mut();
    ctrl.save_message_file(alice, MsgId(43), &path);
    step_until(&mut harness, "the failure is not in the list", |h| {
        matches!(
            list(h).first().map(|entry| entry.status.clone()),
            Some(DownloadStatus::Failed { .. })
        )
    });
    settle(&mut harness);
    harness.get_by_label(&tg_lang::tr::lng_cancel()).click();
    settle(&mut harness);
    fake.enqueue_ok(GetFile::CONSTRUCTOR_ID, &file_part(vec![3; 5]));
    let id = list(&mut harness)[0].id;
    let live = harness.state_mut().live_session_mut();
    live.toggle_download_pause(id).expect("again");
    step_until(&mut harness, "the file is not done", |h| {
        matches!(list(h)[0].status, DownloadStatus::Completed)
    });
    let done = list(&mut harness);
    assert_eq!(done.len(), 1, "the failed row stayed");
    // Windows may give the folder's long name for a short one (`RUNNER~1`).
    let saved = tg_platform::file_safety::plain_path(path.canonicalize().expect("saved"));
    assert_eq!(done[0].local_path, Some(saved.display().to_string()));
    assert_eq!(done[0].peer_title, "Alice Tester");

    // "Delete" asks, and only then the file goes.
    settle(&mut harness);
    harness.get_by_label("Delete plan.pdf").click();
    settle(&mut harness);
    assert!(path.exists(), "deleted without a question");
    harness.get_by_label(&tg_lang::tr::lng_box_delete()).click();
    settle(&mut harness);
    assert!(!path.exists());
    assert!(list(&mut harness).is_empty());
}

#[test]
fn the_photos_of_a_person_open_from_the_profile() {
    type GetPhotos = tl_fns::photos::GetUserPhotos;
    let env = LiveTestEnv::boot(9_351, 9_352, 9_353);
    let (fake, alice) = (env.fake.clone(), env.alice_peer);
    let photo = |id: i64| {
        tl_enums::Photo::Photo(tl_types::Photo {
            has_stickers: false,
            id,
            access_hash: 5,
            file_reference: vec![1],
            date: 1_760_000_000,
            sizes: vec![tl_enums::PhotoSize::PhotoSize(tl_types::PhotoSize {
                r#type: "x".to_owned(),
                w: 640,
                h: 640,
                size: 3,
            })],
            video_sizes: None,
            dc_id: 2,
        })
    };
    let shown = tg_api::convert::photo_from_tl(&photo(71)).expect("photo");
    env.runtime.tokio_handle().block_on(async {
        let mut session = env.runtime.session().write().await;
        session.cache_photo(shown);
        let user = tg_data::PeerId(alice.0).to_user().expect("a person");
        let user = session.user_mut(user).expect("Alice");
        user.common.userpic_photo_id = tg_data::PhotoId(71);
    });
    let mut harness = build_live_harness(env.workspace);
    harness.step();
    if let Some(session) = harness.state_mut().controller_mut().session_mut() {
        session.show_peer_info(alice, SectionShow::forward());
    }
    harness.step();
    harness.step();
    fake.enqueue_ok(
        GetPhotos::CONSTRUCTOR_ID,
        &tl_enums::photos::Photos::Photos(tl_types::photos::Photos {
            photos: vec![photo(71), photo(70)],
            users: Vec::new(),
        }),
    );
    harness
        .get_by_label(&tg_lang::tr::lng_profile_open_photo())
        .click();
    harness.step();
    harness.step();
    let gallery = |h: &LiveHarness| {
        let viewer = h.state().controller().media_overlay();
        assert!(viewer.is_open());
        let ids: Vec<u64> = viewer.gallery().items().iter().map(|i| i.id.0).collect();
        (ids, viewer.gallery().current().map(|item| item.id.0))
    };
    // The older photo comes a moment later, before the one that is shown.
    step_until(&mut harness, "the older photo did not come", |h| {
        gallery(h).0 == [70, 71]
    });
    assert_eq!(gallery(&harness).1, Some(71));
    let item = harness.state().controller().media_overlay().gallery();
    let item = item.current().expect("photo").clone();
    assert_eq!(
        (item.sender_name.as_str(), item.msg_id),
        ("Alice Tester", 0)
    );
    assert!(!item.allows_delete && !item.allows_forward);
}
