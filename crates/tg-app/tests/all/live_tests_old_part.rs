//! A supergroup that was a basic group, in the real window: the messages from before the change
//! are above the new ones, and what is done to them goes to the old group.
//!
//! An in-process fake server with synthetic peers; no network. Both groups number their messages
//! from 1, as the real server does.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tempfile::TempDir;
use tg_api::{DcId, InvocationError, RpcClient};
use tg_app::history::backend::HistoryBackend;
use tg_app::live::{ErasedRpcClient, LiveSession};
use tg_app::stand_in::settings::ShellSettings;
use tg_app::stand_in::types::{MsgId, PeerId};
use tg_app::window::controller::WindowController;
use tg_app::window::section::SectionShow;
use tg_data::{
    Channel, ChannelFlags, ChannelId, LoadedStatus, PeerId as DataPeerId, PeerUpdateFlags, User,
    UserId as DataUserId,
};
use tg_session::{SessionRuntime, SessionRuntimeConfig};
use tg_tl::{
    Deserializable, Identifiable, RemoteCall, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use crate::common::{build_widget_harness, wait_until};

const OLD: u64 = 7001;
const NEW: u64 = 7100;
const ME: i64 = 100;
/// 14 November 2023, 12:00 UTC: the day of the change.
const NOON: i32 = 1_699_963_200;
const NEWEST: i32 = 5;

/// What was said last in the old group, and the first of the supergroup.
const BEFORE: [(i64, &str); 6] = [
    (300, "The cabin has six beds and a stove"),
    (301, "Then I bring the big pot"),
    (ME, "I have two sleeping bags to lend"),
    (300, "Bus leaves at 8:40 from the old station"),
    (
        301,
        "Someone should bring a map, there is no signal up there",
    ),
    (ME, "Done, the map is in my bag"),
];
const AFTER: [(i64, &str); 4] = [
    (300, "Now we can have more than 200 people here"),
    (ME, "Six is plenty for one stove"),
    (301, "See you all on Saturday"),
    (300, "Rain until noon, then sun"),
];
/// Messages of the old group, the notice about the change included.
const OLD_TOTAL: i32 = 67;

type Call = (u32, Vec<u8>);

#[derive(Clone, Default)]
struct FakeServer {
    asked: Arc<Mutex<Vec<Call>>>,
}

impl FakeServer {
    fn calls<R: Deserializable + Identifiable>(&self) -> Vec<R> {
        let asked = self.asked.lock().unwrap();
        let of_kind = asked.iter().filter(|(ctor, _)| *ctor == R::CONSTRUCTOR_ID);
        of_kind
            .filter_map(|(_, bytes)| R::from_bytes(bytes).ok())
            .collect()
    }
}

impl RpcClient for FakeServer {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        let bytes = req.to_bytes();
        let ctor = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let answer = answer(ctor, &bytes);
        self.asked.lock().unwrap().push((ctor, bytes));
        let raw = answer.ok_or(InvocationError::Dropped)?;
        R::Return::from_bytes(&raw).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _dc: DcId,
        req: &R,
    ) -> Result<R::Return, Self::Error> {
        self.invoke(req).await
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _dc_id: DcId) {}
}

fn answer(ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match ctor {
        tl_fns::messages::GetHistory::CONSTRUCTOR_ID => {
            let req = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
            let is_old = is_old(&req.peer);
            let total = if is_old { OLD_TOTAL } else { NEWEST };
            let newest_first: Vec<i32> = (1..=total).rev().collect();
            let below = |id: &i32| req.offset_id == 0 || *id < req.offset_id;
            let at = newest_first
                .iter()
                .position(below)
                .unwrap_or(total as usize) as i32;
            let start = (at + req.add_offset).clamp(0, total);
            let end = (at + req.add_offset + req.limit).clamp(start, total);
            let ids = &newest_first[start as usize..end as usize];
            Some(messages(is_old, ids, total))
        }
        tl_fns::messages::Search::CONSTRUCTOR_ID => {
            let req = tl_fns::messages::Search::from_bytes(bytes).ok()?;
            let pinned = req.filter == tl_enums::MessagesFilter::InputMessagesFilterPinned;
            let is_old = is_old(&req.peer);
            let ids: &[i32] = if pinned && is_old { &[PINNED] } else { &[] };
            Some(messages(is_old, ids, ids.len() as i32))
        }
        tl_fns::channels::GetFullChannel::CONSTRUCTOR_ID => Some(full_group().to_bytes()),
        tl_fns::messages::DeleteMessages::CONSTRUCTOR_ID
        | tl_fns::channels::DeleteMessages::CONSTRUCTOR_ID => {
            let affected = tl_types::messages::AffectedMessages {
                pts: 10,
                pts_count: 0,
            };
            Some(tl_enums::messages::AffectedMessages::AffectedMessages(affected).to_bytes())
        }
        _ => None,
    }
}

fn is_old(peer: &tl_enums::InputPeer) -> bool {
    matches!(peer, tl_enums::InputPeer::Chat(chat) if chat.chat_id == OLD as i64)
}

/// A pinned message of the old group, far above its end.
const PINNED: i32 = 12;

fn messages(is_old: bool, ids: &[i32], count: i32) -> Vec<u8> {
    let messages: Vec<_> = ids.iter().map(|&id| message(is_old, id)).collect();
    if is_old {
        tl_enums::messages::Messages::Slice(tl_types::messages::MessagesSlice {
            inexact: false,
            count,
            next_rate: None,
            offset_id_offset: None,
            search_flood: None,
            messages,
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        })
        .to_bytes()
    } else {
        tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
            inexact: false,
            pts: 10,
            count,
            offset_id_offset: None,
            messages,
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        })
        .to_bytes()
    }
}

fn message(is_old: bool, id: i32) -> tl_enums::Message {
    let peer_id = if is_old {
        tl_enums::Peer::Chat(tl_types::PeerChat {
            chat_id: OLD as i64,
        })
    } else {
        tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: NEW as i64,
        })
    };
    let notice = if is_old && id == OLD_TOTAL {
        let action = tl_types::MessageActionChatMigrateTo {
            channel_id: NEW as i64,
        };
        Some(tl_enums::MessageAction::ChatMigrateTo(action))
    } else if !is_old && id == 1 {
        let action = tl_types::MessageActionChannelMigrateFrom {
            title: "Weekend plans".to_owned(),
            chat_id: OLD as i64,
        };
        Some(tl_enums::MessageAction::ChannelMigrateFrom(action))
    } else {
        None
    };
    // The old group ends at noon, the supergroup starts then: the same day.
    let date = if is_old {
        NOON - (OLD_TOTAL - id) * 600
    } else if id < NEWEST {
        NOON + id * 420
    } else {
        NOON + 86_400
    };
    if let Some(action) = notice {
        return tl_enums::Message::Service(tl_types::MessageService {
            out: false,
            mentioned: false,
            media_unread: false,
            reactions_are_possible: false,
            silent: false,
            post: false,
            legacy: false,
            id,
            from_id: Some(tl_enums::Peer::User(tl_types::PeerUser { user_id: ME })),
            peer_id,
            saved_peer_id: None,
            reply_to: None,
            date,
            action,
            reactions: None,
            ttl_period: None,
        });
    }
    let (from, text) = if !is_old {
        AFTER[(id - 2) as usize]
    } else if id == PINNED {
        (300, "Keys are under the blue flowerpot")
    } else {
        let last = BEFORE.len() as i32;
        BEFORE[((id - OLD_TOTAL) + last).rem_euclid(last) as usize]
    };
    let mut message = plain_message(id, peer_id, from, text, date);
    message.pinned = is_old && id == PINNED;
    tl_enums::Message::Message(message)
}

fn plain_message(
    id: i32,
    peer_id: tl_enums::Peer,
    from: i64,
    text: &str,
    date: i32,
) -> tl_types::Message {
    tl_types::Message {
        out: from == ME,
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
        from_id: Some(tl_enums::Peer::User(tl_types::PeerUser { user_id: from })),
        from_boosts_applied: None,
        from_rank: None,
        peer_id,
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
    }
}

/// `messages.chatFull` of the supergroup: the basic group it came from.
fn full_group() -> tl_enums::messages::ChatFull {
    tl_enums::messages::ChatFull::ChatFull(tl_types::messages::ChatFull {
        full_chat: tl_enums::ChatFull::ChannelFull(tl_types::ChannelFull {
            can_view_participants: true,
            can_set_username: false,
            can_set_stickers: false,
            hidden_prehistory: false,
            can_set_location: false,
            has_scheduled: false,
            can_view_stats: false,
            blocked: false,
            can_delete_channel: false,
            antispam: false,
            participants_hidden: false,
            translations_disabled: false,
            stories_pinned_available: false,
            view_forum_as_messages: false,
            restricted_sponsored: false,
            can_view_revenue: false,
            paid_media_allowed: false,
            can_view_stars_revenue: false,
            paid_reactions_available: false,
            stargifts_available: false,
            paid_messages_available: false,
            has_welcome_messages: false,
            id: NEW as i64,
            about: "Two days in the hills".to_owned(),
            participants_count: Some(6),
            admins_count: Some(2),
            kicked_count: None,
            banned_count: None,
            online_count: Some(15),
            read_inbox_max_id: NEWEST,
            read_outbox_max_id: NEWEST,
            unread_count: 0,
            chat_photo: tl_enums::Photo::Empty(tl_types::PhotoEmpty { id: 0 }),
            notify_settings: tl_enums::PeerNotifySettings::PeerNotifySettings(
                tl_types::PeerNotifySettings {
                    show_previews: Some(true),
                    silent: Some(false),
                    mute_until: Some(0),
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
            exported_invite: None,
            bot_info: Vec::new(),
            migrated_from_chat_id: Some(OLD as i64),
            migrated_from_max_id: Some(OLD_TOTAL),
            pinned_msg_id: None,
            stickerset: None,
            available_min_id: None,
            folder_id: None,
            linked_chat_id: None,
            location: None,
            slowmode_seconds: None,
            slowmode_next_send_date: None,
            stats_dc: None,
            pts: 10,
            call: None,
            ttl_period: None,
            pending_suggestions: None,
            groupcall_default_join_as: None,
            theme_emoticon: None,
            requests_pending: None,
            recent_requesters: None,
            default_send_as: None,
            available_reactions: None,
            reactions_limit: None,
            stories: None,
            wallpaper: None,
            boosts_applied: None,
            boosts_unrestrict: None,
            emojiset: None,
            bot_verification: None,
            stargifts_count: None,
            send_paid_messages_stars: None,
            main_tab: None,
            guard_bot_id: None,
            share_theme: None,
        }),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

struct Window {
    server: FakeServer,
    live: LiveSession,
    ctrl: WindowController,
    _rt: tokio::runtime::Runtime,
    _dir: TempDir,
}

fn group() -> PeerId {
    PeerId::from_channel(NEW)
}

fn old_group() -> PeerId {
    PeerId::from_chat(OLD)
}

fn old(id: i32) -> MsgId {
    MsgId(id).to_old_part().expect("a server id")
}

/// The client after a start: it knows the supergroup from the list of chats, and nothing of what
/// it was. Only the full info of the group says that.
fn window() -> Window {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let server = FakeServer::default();
    let runtime = SessionRuntime::start_on(
        DataUserId(ME as u64),
        ErasedRpcClient::new(server.clone()),
        rt.handle().clone(),
        SessionRuntimeConfig {
            load_initial_dialogs: false,
            ..SessionRuntimeConfig::default()
        },
    )
    .expect("start the session");
    let live = crate::common::live_session(Arc::new(runtime), 1);
    live.write_session(|s| {
        let people = [(ME, "Taylor Kim"), (300, "Mira Chen"), (301, "Theo Park")];
        for (id, name) in people {
            let mut user = User::new(DataUserId(id as u64), id == ME);
            user.set_name(name, "", name, "");
            user.access_hash = id as u64;
            user.common.loaded_status = LoadedStatus::Full;
            s.upsert_user(user, PeerUpdateFlags::empty());
        }
        let mut channel = Channel::new(ChannelId(NEW));
        channel.set_flags(ChannelFlags::MEGAGROUP | ChannelFlags::CREATOR);
        channel.set_name("Weekend plans", "");
        channel.access_hash = 77;
        channel.members_count = 6;
        s.upsert_channel(channel, PeerUpdateFlags::empty());
        let peer = DataPeerId::from_channel(ChannelId(NEW));
        s.set_history_folder(peer, None);
        tg_api::convert::apply_tl_message(s, &message(false, NEWEST));
    });

    let dir = TempDir::new().expect("settings folder");
    let settings = dir.path().join("settings.json");
    let mut ctrl = WindowController::with_boxed_session(
        Box::new(live.clone()),
        ShellSettings::default(),
        settings,
    );
    let session = ctrl.session_mut().expect("the main window");
    session.show_peer_history(
        group(),
        SectionShow::instant_clear_stack(),
        MsgId::SHOW_AT_END,
    );
    Window {
        server,
        live,
        ctrl,
        _rt: rt,
        _dir: dir,
    }
}

fn opened() -> Harness<'static, Window> {
    let mut harness = build_widget_harness(window(), Vec2::new(1024.0, 768.0), |ui, w| {
        w.ctrl.show(ui);
    });
    wait_until(&mut harness, 10, "the messages of both groups", |h| {
        let shown = shown(h);
        shown.first().is_some_and(|m| m.0.is_old_part()) && shown.len() > 20
    });
    harness
}

fn history(window: &mut Window) -> &mut tg_app::history::HistoryWidget {
    window.ctrl.main_widget_mut().history_mut()
}

fn shown(harness: &mut Harness<'_, Window>) -> Vec<(MsgId, String)> {
    let messages = history(harness.state_mut()).inner_mut().messages();
    messages
        .iter()
        .map(|m| (m.id, m.text.text.clone()))
        .collect()
}

/// After a restart only the full info says that the group was a basic one.
#[test]
fn the_chat_goes_on_above_the_change() {
    let mut harness = opened();
    // Scroll up until the first message ever.
    wait_until(&mut harness, 20, "the first message", |h| {
        history(h.state_mut()).inner_mut().set_scroll_offset(0.0);
        shown(h).first().is_some_and(|m| m.0 == old(1))
    });
    let shown = shown(&mut harness);
    let ids: Vec<MsgId> = shown.iter().map(|m| m.0).collect();
    let expected: Vec<MsgId> = (1..OLD_TOTAL)
        .map(old)
        .chain((2..=NEWEST).map(MsgId))
        .collect();
    assert_eq!(
        ids, expected,
        "every message once, no notice about the change"
    );
}

/// The pinned message of the old group is on the bar; a click goes to it.
#[test]
fn a_click_on_the_pinned_bar_goes_into_the_old_part() {
    let mut harness = opened();
    let pinned = "Keys are under the blue flowerpot";
    wait_until(&mut harness, 10, "the pinned bar", |h| {
        h.query_all_by_label_contains(pinned).next().is_some()
    });
    harness
        .query_all_by_label_contains(pinned)
        .next()
        .expect("the pinned bar")
        .click();
    wait_until(&mut harness, 10, "the message in view", |h| {
        let inner = history(h.state_mut()).inner_mut();
        inner.last_painted_bubble_rect(old(PINNED)).is_some()
    });
}

/// A selection over the border, copied and deleted from the bar above the chat.
#[test]
fn a_selection_over_the_border_is_copied_and_deleted_in_both_groups() {
    let mut harness = opened();
    let last = OLD_TOTAL - 1;
    let inner = history(harness.state_mut()).inner_mut();
    inner.toggle_select_message(old(last));
    inner.select_range_to(MsgId(2));
    assert_eq!(inner.selected_msg_ids(), [old(last), MsgId(2)]);
    let copied = inner.extract_selected_text();
    let (before, after) = (copied.find(BEFORE[5].1), copied.find(AFTER[0].1));
    assert!(before.is_some() && before < after, "{copied}");

    harness.step();
    let delete = tg_lang::tr::lng_selected_delete().to_uppercase();
    harness
        .query_all_by_label_contains(&delete)
        .next()
        .expect("Delete in the top bar")
        .click();
    harness.step();
    harness.step();
    // Messages of two chats: neither the checkbox nor the hint of one of them.
    let everyone = tg_lang::tr::lng_delete_for_everyone_check();
    assert!(harness.query_by_label(&everyone).is_none());
    let hint = tg_lang::tr::lng_delete_for_everyone_hint(2);
    assert!(harness.query_by_label_contains(&hint).is_none());
    harness.get_by_label(&tg_lang::tr::lng_box_delete()).click();

    let server = harness.state().server.clone();
    wait_until(&mut harness, 10, "both requests", |_| {
        !server
            .calls::<tl_fns::messages::DeleteMessages>()
            .is_empty()
            && !server
                .calls::<tl_fns::channels::DeleteMessages>()
                .is_empty()
    });
    let of_old = server.calls::<tl_fns::messages::DeleteMessages>().remove(0);
    assert_eq!((of_old.id, of_old.revoke), (vec![last], false));
    let of_new = server.calls::<tl_fns::channels::DeleteMessages>().remove(0);
    assert_eq!(of_new.id, [2]);
    wait_until(&mut harness, 10, "both are gone from the chat", |h| {
        shown(h).iter().all(|m| m.0 != old(last) && m.0 != MsgId(2))
    });
}

/// A link, a found message or a notification can still name the old group.
#[test]
fn a_message_of_the_old_group_opens_in_the_supergroup() {
    let mut harness = opened();
    let session = harness
        .state_mut()
        .ctrl
        .session_mut()
        .expect("the main window");
    session.show_peer_history(old_group(), SectionShow::instant_clear_stack(), MsgId(20));
    wait_until(&mut harness, 10, "message 20 in view", |h| {
        let history = history(h.state_mut());
        history.active_peer() == group()
            && history
                .inner_mut()
                .last_painted_bubble_rect(old(20))
                .is_some()
    });
    let version = harness.state().live.chat_version(group());
    assert!(version > 0);
}

/// A command in the caption of an old photo goes to the supergroup, as from the chat itself: nobody
/// can write in the old group.
#[test]
fn a_command_under_an_old_photo_goes_to_the_supergroup() {
    let mut harness = opened();
    let ctrl = &mut harness.state_mut().ctrl;
    ctrl.send_caption_command(old_group(), "/start");
    let server = harness.state().server.clone();
    wait_until(&mut harness, 10, "the command", |_| {
        !server.calls::<tl_fns::messages::SendMessage>().is_empty()
    });
    let sent = server.calls::<tl_fns::messages::SendMessage>().remove(0);
    let to_new = matches!(sent.peer, tl_enums::InputPeer::Channel(c) if c.channel_id == NEW as i64);
    assert!(to_new, "the command went to the old group");
}

/// The chat opens at its newest message and stays there while the older part comes in above.
#[test]
fn the_older_part_does_not_move_the_view() {
    let mut harness = opened();
    for _ in 0..30 {
        harness.step();
    }
    let inner = history(harness.state_mut()).inner_mut();
    assert!(!inner.show_scroll_down_button(), "the view left the bottom");
    assert!(inner.last_painted_bubble_rect(MsgId(NEWEST)).is_some());
}

/// Pictures of the border, 1024x768, by day and by night.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn border_shots() {
    let Some(dir) = std::env::var_os("TGFORK_SHOTS_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("shots dir");
    for night in [false, true] {
        let mut window = window();
        if night {
            window.ctrl.toggle_night_mode();
        }
        let mut harness = egui_kittest::HarnessBuilder::default()
            .with_size(Vec2::new(1024.0, 768.0))
            .with_pixels_per_point(2.0)
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .renderer(crate::common::serialized_wgpu_renderer())
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(|ui, w: &mut Window| w.ctrl.show(ui), window);
        wait_until(&mut harness, 10, "the messages of both groups", |h| {
            shown(h).first().is_some_and(|m| m.0.is_old_part())
        });
        for _ in 0..30 {
            harness.step();
        }
        let image = harness.render().expect("render");
        let name = if night { "night" } else { "day" };
        image
            .save(dir.join(format!("border_{name}.png")))
            .expect("save");
    }
}
