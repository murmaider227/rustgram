//! What is done and opened inside a chat, against a server that is slow, refuses or does not
//! answer: a click shows at once and goes back with a note, a list says that it loads, is asked
//! for once, and again only after a pause.

use std::time::Duration;

use tg_app_core::chat_helpers::backend::ChatHelpersBackend;
use tg_app_core::dialogs::backend::{ChatTypeFilter, DialogsBackend, SearchRequest, SearchTab};
use tg_app_core::history::backend::{HistoryBackend, HistoryLiveUpdate, ListState};
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::history::sections_model::AdminLogFilter;
use tg_app_core::info::backend::{InfoBackend, SharedMediaTab};
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::session_api::AppSession;
use tg_app_core::settings::backend::SettingsBackend;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error;
use tg_app_core::webview::backend::WebViewBackend;
use tg_chat::types::StickerSetId;
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_list_pages::{first_page, forum, topics};
use super::tests_public_groups::{group, session};
use super::tests_reply_targets::{FakeRpcClient, PEER_ID, wait_until};
use super::tests_stickers_reactions_extras::{make_raw_set, make_sticker_doc};
use crate::LiveSession;
use crate::window_waits::{in_background, while_drawing};

const SOON: Duration = Duration::from_secs(20);
const SET: u64 = 951;

fn asked(rpc: &FakeRpcClient, request: u32) -> usize {
    let all = rpc.constructors();
    all.into_iter().filter(|&ctor| ctor == request).count()
}

/// A click whose result is seen at once.
struct Click {
    action: ChatAction,
    request: u32,
    set_up: fn() -> (FakeRpcClient, LiveSession),
    click: fn(&mut LiveSession),
    /// What is seen of it, when it can be seen before the answer.
    look: Option<fn(&LiveSession) -> String>,
    /// A yes of the server.
    yes: fn() -> Vec<u8>,
}

fn is_closed(live: &LiveSession) -> String {
    let topics = while_drawing(|| live.forum_topics(group()));
    let topic = topics.iter().find(|topic| topic.root_id == MsgId(3));
    topic.expect("the topic").is_closed.to_string()
}

fn sets(live: &LiveSession) -> String {
    let sets = while_drawing(|| SettingsBackend::sticker_sets(live));
    let sets: Vec<_> = sets.iter().map(|set| (set.id, set.archived)).collect();
    format!("{sets:?}")
}

fn recent(live: &LiveSession) -> String {
    let sections = while_drawing(|| live.sticker_sections());
    let shown = sections.iter().flat_map(|section| &section.stickers);
    format!("{:?}", shown.map(|sticker| sticker.0).collect::<Vec<_>>())
}

fn with_topics() -> (FakeRpcClient, LiveSession) {
    let (rpc, live, _) = forum(topics(5));
    assert_eq!(first_page(&live).len(), 5);
    (rpc, live)
}

/// An installed set and a sticker that was used.
fn with_stickers() -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = session();
    rpc.set_handler(|ctor, _| {
        use tl_fns::messages as m;
        Some(match ctor {
            m::GetAllStickers::CONSTRUCTOR_ID => {
                let set = make_raw_set(SET as i64, 9, "Foxes", "foxes", 1, false, false);
                let tl_enums::StickerSet::StickerSet(mut set) = set;
                set.installed_date = Some(1_700_000_000);
                let sets = tl_types::messages::AllStickers {
                    hash: 1,
                    sets: vec![tl_enums::StickerSet::StickerSet(set)],
                };
                tl_enums::messages::AllStickers::AllStickers(sets).to_bytes()
            }
            m::GetRecentStickers::CONSTRUCTOR_ID => {
                let recent = tl_types::messages::RecentStickers {
                    hash: 42,
                    packs: Vec::new(),
                    stickers: vec![make_sticker_doc(9101, 1, "👍", 960, false)],
                    dates: vec![1_700_000_001],
                };
                tl_enums::messages::RecentStickers::RecentStickers(recent).to_bytes()
            }
            _ => return None,
        })
    });
    in_background(|| {
        live.refresh_all_stickers(true).expect("the sets");
        live.refresh_recent_stickers(false, true).expect("recent");
    });
    let _ = (sets(&live), recent(&live));
    assert!(live.wait_panel_background_idle(SOON) && live.wait_for_lists(SOON));
    (rpc, live)
}

fn clicks() -> Vec<Click> {
    use tl_fns::messages as m;
    let no_updates = || {
        let nothing = tl_types::Updates {
            updates: Vec::new(),
            users: Vec::new(),
            chats: Vec::new(),
            date: 1,
            seq: 0,
        };
        tl_enums::Updates::Updates(nothing).to_bytes()
    };
    let yes = || true.to_bytes();
    vec![
        Click {
            action: ChatAction::CloseTopic,
            request: m::EditForumTopic::CONSTRUCTOR_ID,
            set_up: with_topics,
            click: |live| {
                let closed = live.toggle_forum_topic_closed(group(), MsgId(3));
                assert!(closed.is_ok(), "{closed:?}");
            },
            look: Some(is_closed),
            yes: no_updates,
        },
        Click {
            action: ChatAction::HideTranslation,
            request: m::TogglePeerTranslations::CONSTRUCTOR_ID,
            set_up: session,
            click: |live| {
                live.toggle_peer_translations(group(), true).expect("hide");
            },
            look: Some(|live| live.peer_translations_disabled(group()).to_string()),
            yes,
        },
        Click {
            action: ChatAction::RenameTag,
            request: m::UpdateSavedReactionTag::CONSTRUCTOR_ID,
            set_up: session,
            click: |live| {
                let renamed = HistoryBackend::update_saved_reaction_tag(live, "👍", Some("Work"));
                assert_eq!(renamed, Ok(true));
            },
            look: None,
            yes,
        },
        Click {
            action: ChatAction::ClearRecentStickers,
            request: m::ClearRecentStickers::CONSTRUCTOR_ID,
            set_up: with_stickers,
            click: |live| assert_eq!(live.clear_recent_stickers(false), Ok(true)),
            look: Some(recent),
            yes,
        },
        Click {
            action: ChatAction::RemoveStickerSet,
            request: m::UninstallStickerSet::CONSTRUCTOR_ID,
            set_up: with_stickers,
            click: |live| {
                let _ = ChatHelpersBackend::remove_sticker_set(live, StickerSetId(SET));
            },
            look: Some(sets),
            yes,
        },
        Click {
            action: ChatAction::ArchiveStickerSet,
            request: m::ToggleStickerSets::CONSTRUCTOR_ID,
            set_up: with_stickers,
            click: |live| {
                SettingsBackend::set_sticker_set_archived(live, SET, true).expect("archive");
            },
            look: Some(sets),
            yes,
        },
    ]
}

/// What was told once the server has answered everything.
fn told(live: &mut LiveSession) -> Vec<(ChatAction, String)> {
    assert!(live.wait_chat_actions(SOON) && live.wait_box_work(SOON));
    let failures = HistoryBackend::take_background_failures(live);
    let note = |failure: BackgroundFailure| {
        let text = user_error::background_failure(&failure).into_text();
        let BackgroundFailure::Action { action, .. } = failure else {
            panic!("{failure:?}");
        };
        (action, text.expect("words"))
    };
    failures.into_iter().map(note).collect()
}

#[test]
fn a_click_shows_at_once_and_stays_when_the_slow_server_agrees() {
    for Click {
        action,
        request,
        set_up,
        click,
        look,
        yes,
    } in clicks()
    {
        let (rpc, mut live) = set_up();
        let seen = |live: &LiveSession| look.map(|look| look(live));
        let before = seen(&live);
        rpc.hold();
        rpc.set_handler(move |ctor, _| (ctor == request).then(yes));
        while_drawing(|| click(&mut live));
        let after = seen(&live);
        assert!(
            look.is_none() || after != before,
            "{action:?} shows at once"
        );
        assert!(wait_until(|| asked(&rpc, request) == 1), "{action:?}");
        rpc.answer();
        assert_eq!(told(&mut live), [], "{action:?}");
        assert_eq!(seen(&live), after, "{action:?} stays");
        assert_eq!(asked(&rpc, request), 1, "{action:?} is asked once");
    }
}

#[test]
fn a_refused_click_goes_back_with_a_note_in_plain_words() {
    for refusal in [Some("CHAT_ADMIN_REQUIRED"), None] {
        for click in clicks() {
            let (rpc, mut live) = (click.set_up)();
            let seen = |live: &LiveSession| click.look.map(|look| look(live));
            let before = seen(&live);
            rpc.hold();
            rpc.set_handler(|_, _| None);
            rpc.refuse_with(refusal);
            while_drawing(|| (click.click)(&mut live));
            rpc.answer();
            let told = told(&mut live);
            let [(action, text)] = &told[..] else {
                panic!("{:?}: {told:?}", click.action);
            };
            assert_eq!(*action, click.action);
            assert!(!text.contains("RPC") && !text.contains('_'), "{text}");
            assert_eq!(seen(&live), before, "{action:?} is back");
            assert_eq!(asked(&rpc, click.request), 1, "{action:?} is asked once");
        }
    }
}

#[test]
fn another_account_sees_nothing_of_a_click() {
    for click in clicks() {
        let (rpc, mut live) = (click.set_up)();
        let (other_rpc, mut other) = (click.set_up)();
        let seen = |live: &LiveSession| click.look.map(|look| look(live));
        let before = seen(&other);
        rpc.set_handler(|_, _| None);
        while_drawing(|| (click.click)(&mut live));
        assert_eq!(told(&mut live).len(), 1, "{:?}", click.action);
        assert_eq!(seen(&other), before, "{:?}", click.action);
        assert_eq!(told(&mut other), [], "{:?}", click.action);
        assert_eq!(asked(&other_rpc, click.request), 0, "{:?}", click.action);
    }
}

/// The set is put back where it was, but a click that came later counts.
#[test]
fn a_refusal_does_not_undo_a_later_click_on_the_same_set() {
    let (rpc, mut live) = with_stickers();
    rpc.hold();
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::messages::UninstallStickerSet::CONSTRUCTOR_ID).then(|| true.to_bytes())
    });
    while_drawing(|| {
        SettingsBackend::set_sticker_set_archived(&mut live, SET, true).expect("archive");
        assert!(ChatHelpersBackend::remove_sticker_set(
            &mut live,
            StickerSetId(SET)
        ));
    });
    assert_eq!(sets(&live), "[]");
    rpc.answer();
    let told = told(&mut live);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, ChatAction::ArchiveStickerSet);
    assert_eq!(sets(&live), "[]", "the set was removed after that");
}

fn everywhere(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_owned(),
        tab: SearchTab::Chats,
        chat_type_filter: ChatTypeFilter::All,
        in_peer: None,
        place: None,
        from: None,
        in_archive: false,
        selected_tag: None,
        messages_offset: 0,
        messages_limit: 20,
    }
}

type Read = fn(&LiveSession) -> Option<ListState>;

/// Everything a page or a box shows when it opens: its request, and how far it is where the view
/// tells that.
fn lists() -> Vec<(&'static str, u32, Read)> {
    use tl_fns::messages as m;
    vec![
        ("reactions", m::GetAvailableReactions::CONSTRUCTOR_ID, |l| {
            let _ = l.available_reactions();
            None
        }),
        ("top reactions", m::GetTopReactions::CONSTRUCTOR_ID, |l| {
            let _ = l.top_reactions();
            None
        }),
        ("effects", m::GetAvailableEffects::CONSTRUCTOR_ID, |l| {
            assert!(l.available_effects().is_empty());
            None
        }),
        ("tags", m::GetSavedReactionTags::CONSTRUCTOR_ID, |l| {
            assert!(l.saved_reaction_tags(None).is_empty());
            None
        }),
        (
            "suggested tags",
            m::GetDefaultTagReactions::CONSTRUCTOR_ID,
            |l| {
                assert!(l.default_tag_reactions(false).is_err());
                None
            },
        ),
        (
            "older sets",
            m::GetOldFeaturedStickers::CONSTRUCTOR_ID,
            |l| {
                assert!(l.load_old_featured_stickers(0, 40).is_err());
                Some(l.old_featured_state(0, 40))
            },
        ),
        (
            "admin log",
            tl_fns::channels::GetAdminLog::CONSTRUCTOR_ID,
            |l| {
                let all = AdminLogFilter::default();
                assert!(l.admin_log_entries(group(), &all).is_empty());
                Some(l.admin_log_state(group(), &all))
            },
        ),
        (
            "admins of the log",
            tl_fns::channels::GetParticipants::CONSTRUCTOR_ID,
            |l| {
                assert!(l.admin_log_admins(group()).is_empty());
                None
            },
        ),
        (
            "calendar",
            m::GetSearchResultsCalendar::CONSTRUCTOR_ID,
            |l| {
                assert!(l.search_results_calendar(group(), 2023, 11).is_err());
                Some(l.calendar_state(group(), 2023, 11))
            },
        ),
        ("search", m::SearchGlobal::CONSTRUCTOR_ID, |l| {
            assert!(l.search_dialogs(&everywhere("cats")).messages.is_empty());
            Some(l.search_state(&everywhere("cats")))
        }),
        ("media", m::SearchGlobal::CONSTRUCTOR_ID, |l| {
            let tab = SharedMediaTab::Files;
            assert!(l.global_media(tab, "cats", 20).entries.is_empty());
            Some(l.global_media_state(tab, "cats"))
        }),
        ("link preview", m::GetWebPagePreview::CONSTRUCTOR_ID, |l| {
            assert!(l.resolve_link_preview("https://example.com/a").is_none());
            l.is_link_preview_loading("https://example.com/a")
                .then_some(ListState::Loading)
        }),
        ("instant view", m::GetWebPage::CONSTRUCTOR_ID, |l| {
            let _ = l.fetch_iv_page("https://example.com/a", None);
            l.is_iv_page_loading("https://example.com/a")
                .then_some(ListState::Loading)
        }),
    ]
}

#[test]
fn a_list_opens_at_once_says_that_it_loads_and_is_asked_for_once() {
    for (name, request, read) in lists() {
        let (rpc, live) = session();
        rpc.hold();
        for _ in 0..3 {
            let state = while_drawing(|| read(&live));
            assert!(
                state.is_none_or(|state| state == ListState::Loading),
                "{name}: {state:?}"
            );
        }
        assert!(wait_until(|| asked(&rpc, request) >= 1), "{name}");
        while_drawing(|| read(&live));
        assert_eq!(asked(&rpc, request), 1, "{name} is asked for once");
        rpc.answer();
        assert!(live.wait_for_lists(SOON) && live.wait_box_work(SOON));
    }
}

#[test]
fn a_list_that_did_not_come_says_so_and_waits_before_the_next_try() {
    for (name, request, read) in lists() {
        let (rpc, live) = session();
        while_drawing(|| read(&live));
        assert!(live.wait_for_lists(SOON) && live.wait_box_work(SOON));
        let times = asked(&rpc, request);
        assert_eq!(times, 1, "{name}");
        for _ in 0..5 {
            let state = while_drawing(|| read(&live));
            assert!(
                // Nobody is told about a preview: the field waits for the next try.
                name == "link preview" || state.is_none_or(|state| state == ListState::Failed),
                "{name}: {state:?}"
            );
        }
        assert!(live.wait_for_lists(SOON) && live.wait_box_work(SOON));
        assert_eq!(asked(&rpc, request), times, "{name} is not asked at once");
    }
}

/// While somebody types, the server gets the first letters and what they stop at.
#[test]
fn a_search_asks_for_what_was_typed_last() {
    let (rpc, live) = session();
    rpc.hold();
    for typed in ["c", "ca", "cat", "cats"] {
        let request = everywhere(typed);
        while_drawing(|| live.search_dialogs(&request));
        assert_eq!(live.search_state(&request), ListState::Loading, "{typed}");
    }
    let queries = || -> Vec<String> {
        let asked = rpc.calls::<tl_fns::messages::SearchGlobal>();
        asked.into_iter().map(|request| request.q).collect()
    };
    assert!(wait_until(|| queries().len() == 2), "{:?}", queries());
    std::thread::sleep(Duration::from_millis(600));
    let mut queries = queries();
    queries.sort_unstable();
    assert_eq!(queries, ["c", "cats"]);
    rpc.answer();
    assert!(live.wait_for_lists(SOON));
}

/// Of another account nothing is shown, and it asks for itself.
#[test]
fn a_list_belongs_to_the_account_that_asked() {
    for (name, request, read) in lists() {
        let ((rpc, live), (other_rpc, other)) = (session(), session());
        rpc.hold();
        while_drawing(|| read(&live));
        assert!(wait_until(|| asked(&rpc, request) == 1), "{name}");
        assert_eq!(asked(&other_rpc, request), 0, "{name}");
        other_rpc.hold();
        while_drawing(|| read(&other));
        assert!(wait_until(|| asked(&other_rpc, request) == 1), "{name}");
        rpc.answer();
        other_rpc.answer();
        assert!(live.wait_for_lists(SOON) && live.wait_box_work(SOON));
        assert!(other.wait_for_lists(SOON) && other.wait_box_work(SOON));
    }
}

type Question = fn(&mut dyn AppSession) -> Result<(), String>;

/// What a click asks before something can open or change, by its first request.
fn questions() -> Vec<(&'static str, u32, Question)> {
    use tl_fns::messages as m;
    const ID: MsgId = MsgId(10);
    vec![
        ("set of a sticker", m::GetStickerSet::CONSTRUCTOR_ID, |s| {
            s.resolve_sticker_set_by_id(SET, 9).map(drop)
        }),
        ("set by its name", m::GetStickerSet::CONSTRUCTOR_ID, |s| {
            s.resolve_sticker_set("foxes", false).map(drop)
        }),
        ("translation", m::TranslateText::CONSTRUCTOR_ID, |s| {
            s.translate_message(group(), ID, "de").map(drop)
        }),
        (
            "who reacted",
            m::GetMessageReactionsList::CONSTRUCTOR_ID,
            |s| {
                s.message_reactions_list(group(), ID, None, None, 20)
                    .map(drop)
            },
        ),
        (
            "link",
            tl_fns::channels::ExportMessageLink::CONSTRUCTOR_ID,
            |s| s.export_message_link(group(), ID, false, false).map(drop),
        ),
        (
            "results of an inline bot",
            tl_fns::contacts::ResolveUsername::CONSTRUCTOR_ID,
            |s| {
                let bots = s.as_bots_backend_mut().expect("bots");
                let bot = bots.resolve_inline_bot("cats_bot");
                bot.map(drop).ok_or_else(|| "RPC nobody".to_owned())
            },
        ),
        ("new topic", m::CreateForumTopic::CONSTRUCTOR_ID, |s| {
            let title = "Plans".to_owned();
            s.create_forum_topic(group(), title, 0x006F_B9F0, None)
                .map(drop)
        }),
        ("edited topic", m::EditForumTopic::CONSTRUCTOR_ID, |s| {
            let title = Some("Plans".to_owned());
            s.edit_forum_topic(group(), MsgId(3), title, None).map(drop)
        }),
    ]
}

/// The window goes on while a click is answered, an own answer comes to each click, and the reads
/// of the window are free meanwhile.
#[test]
fn a_question_does_not_hold_up_the_window_and_is_answered_to_its_account() {
    for refusal in [Some("CHAT_ADMIN_REQUIRED"), None] {
        for (name, request, question) in questions() {
            let (rpc, mut live) = with_topics();
            let (_other_rpc, other) = session();
            rpc.set_handler(|_, _| None);
            rpc.refuse_with(refusal);
            rpc.hold();
            let later = while_drawing(|| Later::ask_session(&mut live, None, question));
            assert!(wait_until(|| asked(&rpc, request) == 1), "{name}");
            // The session is free: a frame reads it.
            while_drawing(|| {
                let _ = live.peer_info(group());
                let _ = live.forum_topics(group());
            });
            assert_eq!(later.poll_in_session(&live), Progress::Waiting, "{name}");
            rpc.answer();
            assert!(live.wait_box_work(SOON), "{name}");
            assert_eq!(later.poll_in_session(&other), Progress::Waiting, "{name}");
            let answer = later.poll_in_session(&live);
            assert!(
                matches!(answer, Progress::Done(Err(_))),
                "{name}: {answer:?}"
            );
            assert_eq!(asked(&rpc, request), 1, "{name} is asked once");
        }
    }
}

/// Who a bot is, is asked away from the field somebody types in, and once: a name that is no bot
/// does not go out again with every letter.
#[test]
fn the_field_does_not_wait_for_the_name_of_a_bot() {
    use tg_app_core::bots::backend::BotsBackend;
    let (rpc, live) = session();
    let request = tl_fns::contacts::ResolveUsername::CONSTRUCTOR_ID;
    rpc.hold();
    rpc.refuse_with(Some("USERNAME_NOT_OCCUPIED"));
    for _ in 0..3 {
        assert_eq!(
            while_drawing(|| live.resolve_inline_bot("nobody_bot")),
            None
        );
        assert!(live.is_inline_bot_loading("nobody_bot"));
    }
    assert!(wait_until(|| asked(&rpc, request) == 1));
    rpc.answer();
    assert!(live.wait_for_lists(SOON));
    for _ in 0..3 {
        assert_eq!(
            while_drawing(|| live.resolve_inline_bot("nobody_bot")),
            None
        );
        assert!(!live.is_inline_bot_loading("nobody_bot"));
    }
    assert_eq!(asked(&rpc, request), 1);
}

/// The favourites are due to be read again when a sticker gets its star. The list that comes then
/// is from before the click.
#[test]
fn a_sticker_keeps_its_star_when_the_old_list_comes_after_the_click() {
    const STICKER: tg_chat::types::DocumentId = tg_chat::types::DocumentId(9101);
    let (rpc, mut live) = with_stickers();
    let later = crate::convert::now_unix_i64() * 1000 + 3 * 60 * 60 * 1000;
    live.set_chat_helpers_now_ms(Some(later));
    rpc.hold();
    rpc.set_handler(|ctor, _| {
        use tl_fns::messages as m;
        match ctor {
            m::GetFavedStickers::CONSTRUCTOR_ID => {
                let none = tl_types::messages::FavedStickers {
                    hash: 5,
                    packs: Vec::new(),
                    stickers: Vec::new(),
                };
                Some(tl_enums::messages::FavedStickers::FavedStickers(none).to_bytes())
            }
            m::FaveSticker::CONSTRUCTOR_ID => {
                // The old list is here first.
                std::thread::sleep(Duration::from_millis(300));
                Some(true.to_bytes())
            }
            _ => None,
        }
    });
    assert!(while_drawing(|| live.toggle_faved_sticker(STICKER)));
    let list = tl_fns::messages::GetFavedStickers::CONSTRUCTOR_ID;
    let star = tl_fns::messages::FaveSticker::CONSTRUCTOR_ID;
    assert!(wait_until(
        || asked(&rpc, star) == 1 && asked(&rpc, list) >= 1
    ));
    rpc.answer();
    assert!(live.wait_box_work(SOON) && live.wait_panel_background_idle(SOON));
    assert!(live.is_sticker_faved(STICKER));
}

/// The view counts a message that is added. When the new count came a frame earlier, the message
/// was in it already and was counted twice: the button to the newest message said 2 for 1.
#[test]
fn a_message_that_comes_after_its_count_is_not_counted_twice() {
    let (_rpc, mut live) = session();
    let data_peer = tg_data::PeerId::from_user(tg_data::UserId(PEER_ID as u64));
    let peer = PeerId(data_peer.0);
    let counts = |live: &mut LiveSession| {
        let updates = live.drain_history_updates(peer).into_iter();
        let counts = updates.filter_map(|update| match update {
            HistoryLiveUpdate::UnreadChanged { unread_count, .. } => Some(unread_count),
            _ => None,
        });
        counts.max()
    };
    live.write_session(|s| s.set_history_unread_count(data_peer, 1));
    assert!(wait_until(|| counts(&mut live) == Some(1)));
    let state = live.bridge_state();
    state.record_message_added(data_peer, tg_data::MsgId(10));
    assert_eq!(counts(&mut live), Some(1), "the count that goes with it");
}

/// The server keeps more favourites than it shows: when one goes, the next one comes back
/// (cbf40664).
#[test]
fn a_hidden_favourite_comes_back_when_another_one_goes() {
    const STICKER: tg_chat::types::DocumentId = tg_chat::types::DocumentId(9101);
    const HIDDEN: tg_chat::types::DocumentId = tg_chat::types::DocumentId(9102);
    let (rpc, mut live) = with_stickers();
    let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let is_gone = std::sync::Arc::clone(&gone);
    rpc.set_handler(move |ctor, _| {
        use std::sync::atomic::Ordering;
        use tl_fns::messages as m;
        match ctor {
            m::GetFavedStickers::CONSTRUCTOR_ID => {
                let shown = if is_gone.load(Ordering::Acquire) {
                    9102
                } else {
                    9101
                };
                let list = tl_types::messages::FavedStickers {
                    hash: shown,
                    packs: Vec::new(),
                    stickers: vec![make_sticker_doc(shown, 1, "👍", 960, false)],
                };
                Some(tl_enums::messages::FavedStickers::FavedStickers(list).to_bytes())
            }
            m::FaveSticker::CONSTRUCTOR_ID => {
                is_gone.store(true, Ordering::Release);
                Some(true.to_bytes())
            }
            _ => None,
        }
    });
    in_background(|| live.refresh_faved_stickers(true).expect("the favourites"));
    assert!(live.is_sticker_faved(STICKER) && !live.is_sticker_faved(HIDDEN));
    assert!(!while_drawing(|| live.toggle_faved_sticker(STICKER)));
    assert!(live.wait_box_work(SOON) && live.wait_panel_background_idle(SOON));
    assert!(!live.is_sticker_faved(STICKER) && live.is_sticker_faved(HIDDEN));
}
