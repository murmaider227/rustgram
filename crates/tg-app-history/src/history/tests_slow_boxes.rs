//! Boxes, lists and questions of the chat view with a server that is slow, refuses or does not
//! answer: two clicks ask once, a box stays open with its error, and an answer goes only to the
//! chat and the box that asked.

use std::time::Instant;

use tg_app_core::core_types::dto::monoforum::SuggestApprovalDecision;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::user_error;
use tg_app_info::boxes::compose_ai::TranslateBoxState;
use tg_bots::inline::InlineResultsPage;
use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use super::monoforum::DeclineSuggestBoxState;
use super::sections_ui::{HistorySectionAction, NewTopic};
use super::tests_slow_server::{SOON, TARGET, View, open_chat};
use super::tests_wp79_live_history::render_frame;
use super::*;

/// Frames until `done`.
fn wait_for(view: &mut View, what: &str, mut done: impl FnMut(&View) -> bool) {
    let deadline = Instant::now() + SOON;
    while !done(view) {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
        view.frame();
    }
}

fn translated(text: &str) -> tl_enums::messages::TranslatedText {
    tl_enums::messages::TranslatedText::TranslateResult(tl_types::messages::TranslateResult {
        result: vec![tl_enums::TextWithEntities::TextWithEntities(
            tl_types::TextWithEntities {
                text: text.to_owned(),
                entities: Vec::new(),
            },
        )],
    })
}

const TRANSLATE: u32 = tl_fns::messages::TranslateText::CONSTRUCTOR_ID;

fn translations(view: &View) -> usize {
    let asked = view.rpc.recorded_of::<tl_fns::messages::TranslateText>();
    asked.len()
}

fn click_translate(view: &mut View) {
    view.click(InnerEvent::Translate {
        msg_id: TARGET,
        clear: false,
    });
}

#[test]
fn a_translation_is_asked_for_once_and_shows_when_it_is_here() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.rpc.enqueue_ok(TRANSLATE, &translated("Hallo"));
    click_translate(&mut view);
    click_translate(&mut view);
    view.frame();
    assert!(view.message().extra.translated_text.is_none());
    view.rpc.hold(false);
    wait_for(&mut view, "the translation", |view| {
        let shown = view.message().extra.translated_text;
        shown.is_some_and(|(_, text)| text == "Hallo")
    });
    assert_eq!(translations(&view), 1, "two clicks ask once");
}

#[test]
fn a_translation_that_does_not_come_is_told_and_can_be_asked_for_again() {
    let mut view = open_chat();
    click_translate(&mut view);
    view.wait_for_toast(&tg_lang::tr::lng_translate_box_error());
    assert!(view.message().extra.translated_text.is_none());
    view.rpc.enqueue_ok(TRANSLATE, &translated("Hallo"));
    click_translate(&mut view);
    wait_for(&mut view, "the translation", |view| {
        view.message().extra.translated_text.is_some()
    });
}

/// The person went to another chat before the answer: it is not shown there.
#[test]
fn an_answer_for_a_chat_that_was_left_changes_nothing_in_the_next_one() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.rpc.enqueue_ok(TRANSLATE, &translated("Hallo"));
    click_translate(&mut view);
    let other = PeerId(tg_data::PeerId::from_user(tg_data::UserId(301)).0);
    for _ in 0..2 {
        view.now += 0.05;
        let now = view.now;
        render_frame(
            &view.ctx,
            &mut view.widget,
            &mut view.live,
            other,
            now,
            true,
        );
    }
    view.rpc.hold(false);
    let deadline = Instant::now() + SOON;
    while view
        .widget
        .chat_work
        .is_waiting(&chat_work::about("translate", view.group, TARGET))
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
        view.now += 0.05;
        let now = view.now;
        render_frame(
            &view.ctx,
            &mut view.widget,
            &mut view.live,
            other,
            now,
            true,
        );
    }
    let messages = view.widget.inner_mut().messages();
    assert!(messages.iter().all(|m| m.extra.translated_text.is_none()));
}

/// The box of a translation: the answer of a closed box does not open it again, and one for
/// another language is not shown.
#[test]
fn the_translate_box_shows_only_what_it_asked_for() {
    let mut view = open_chat();
    let text = view.message().text;
    let open = |view: &mut View, lang: &str| {
        let boxed = TranslateBoxState::new(Some(view.group), Some(TARGET), text.clone(), lang);
        view.widget.translate_box = Some(boxed);
    };
    view.rpc.hold(true);
    view.rpc.enqueue_ok(TRANSLATE, &translated("Hallo"));
    open(&mut view, "de");
    view.frame();
    wait_for(&mut view, "the question", |view| translations(view) == 1);
    view.widget.translate_box = None;
    view.rpc.hold(false);
    wait_for(&mut view, "the answer", |view| {
        !format!("{:?}", view.widget.chat_work).contains("translate box")
    });
    assert!(view.widget.translate_box.is_none(), "it stays closed");

    open(&mut view, "fr");
    view.widget.ask_for_boxes(&mut view.live, view.now);
    // No answer: the box says so and stays.
    wait_for(&mut view, "the error", |view| {
        let open = view.widget.translate_box.as_ref().expect("open");
        assert!(open.translated.is_none());
        open.error.is_some()
    });
}

fn reactors(view: &View) -> usize {
    let asked = view
        .rpc
        .recorded_of::<tl_fns::messages::GetMessageReactionsList>();
    asked.len()
}

#[test]
fn the_list_of_who_reacted_opens_at_once_and_is_asked_for_again_with_pauses() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.click(InnerEvent::OpenWhoReacted(TARGET));
    view.frame();
    let modal = view.widget.who_reacted_modal.as_ref();
    assert!(modal.expect("open at once").load.is_waiting());
    wait_for(&mut view, "the question", |view| reactors(view) == 1);
    view.rpc.hold(false);
    wait_for(&mut view, "the failure", |view| {
        let modal = view.widget.who_reacted_modal.as_ref();
        modal.is_some_and(|modal| !modal.load.is_waiting() && modal.error.is_some())
    });
    for _ in 0..5 {
        view.frame();
    }
    assert_eq!(reactors(&view), 1, "not in every frame");
    let list = tl_types::messages::MessageReactionsList {
        count: 0,
        reactions: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        next_offset: None,
    };
    view.rpc.enqueue_ok(
        tl_fns::messages::GetMessageReactionsList::CONSTRUCTOR_ID,
        &tl_enums::messages::MessageReactionsList::MessageReactionsList(list),
    );
    view.now += 2.5;
    view.frame();
    wait_for(&mut view, "the list", |view| {
        let modal = view.widget.who_reacted_modal.as_ref();
        modal.is_some_and(|modal| !modal.load.is_waiting() && modal.error.is_none())
    });
    assert_eq!(reactors(&view), 2);
}

#[test]
fn the_answer_for_a_closed_list_does_not_open_it_again() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.click(InnerEvent::OpenWhoReacted(TARGET));
    wait_for(&mut view, "the question", |view| reactors(view) == 1);
    view.widget.who_reacted_modal = None;
    view.rpc.hold(false);
    wait_for(&mut view, "the answer", |view| {
        !format!("{:?}", view.widget.chat_work).contains("reactors")
    });
    assert!(view.widget.who_reacted_modal.is_none());
    assert_eq!(view.toast(), None);
}

/// The link is in the clipboard at once; what the server knows better counts the next time.
#[test]
fn a_copied_link_does_not_wait_for_the_server() {
    let mut view = open_chat();
    let info = view.live.peer_info(view.group).expect("group");
    view.rpc.hold(true);
    view.rpc.enqueue_ok(
        tl_fns::channels::ExportMessageLink::CONSTRUCTOR_ID,
        &tl_enums::ExportedMessageLink::ExportedMessageLink(tl_types::ExportedMessageLink {
            link: "https://t.me/c/601/29?thread=5".to_owned(),
            html: String::new(),
        }),
    );
    let copy = |view: &mut View| {
        let ctx = view.ctx.clone();
        let (live, now) = (&mut view.live, view.now);
        view.widget
            .copy_message_link(&ctx, &info, TARGET, live, now);
    };
    copy(&mut view);
    let first = view.toast().expect("a note");
    assert!(
        first.contains("/29") && !first.contains("thread"),
        "{first}"
    );
    copy(&mut view);
    view.rpc.hold(false);
    wait_for(&mut view, "the better link", |view| {
        !view.widget.message_links.is_empty()
    });
    let asked = view
        .rpc
        .recorded_of::<tl_fns::channels::ExportMessageLink>();
    assert_eq!(asked.len(), 1, "two clicks ask once");
    copy(&mut view);
    assert!(view.toast().is_some_and(|toast| toast.contains("thread=5")));
}

fn new_topic(view: &View) -> HistorySectionAction {
    HistorySectionAction::CreateTopic {
        peer_id: view.group,
        topic: NewTopic {
            title: "Plans".to_owned(),
            color: 0x006F_B9F0,
            icon: None,
        },
    }
}

#[test]
fn a_topic_that_is_refused_keeps_its_bar_with_the_title_and_is_created_once() {
    let mut view = open_chat();
    let topics = &mut view.widget.forum_topics;
    topics.use_bars_of(view.group);
    topics.create_open = true;
    topics.new_title = "Plans".to_owned();
    view.rpc.hold(true);
    for _ in 0..2 {
        let create = new_topic(&view);
        let rest = view.widget.topic_action(create, &mut view.live, view.now);
        assert!(rest.is_none());
    }
    let asked = |view: &View| {
        let asked = view.rpc.recorded_of::<tl_fns::messages::CreateForumTopic>();
        asked.len()
    };
    wait_for(&mut view, "the request", |view| asked(view) == 1);
    view.rpc.enqueue_err(
        tl_fns::messages::CreateForumTopic::CONSTRUCTOR_ID,
        "CHAT_ADMIN_REQUIRED",
    );
    view.rpc.hold(false);
    // The list of topics is not on screen: a note says it.
    wait_for(&mut view, "the note", |view| view.toast().is_some());
    assert_eq!(asked(&view), 1, "two clicks create one topic");
    let topics = &view.widget.forum_topics;
    assert!(topics.create_open, "the bar is still there");
    assert_eq!(topics.new_title, "Plans");
}

/// A decline that is refused leaves the box open with the comment; one answer goes out for a post.
#[test]
fn a_refused_decline_keeps_its_box_and_the_comment() {
    let mut view = open_chat();
    let mut decline = DeclineSuggestBoxState::new(TARGET);
    decline.reason = "Not today".to_owned();
    decline.is_busy = true;
    view.widget.monoforum_section.decline_box = Some(decline);
    view.rpc.hold(true);
    let decline = SuggestApprovalDecision::Reject {
        comment: Some("Not today".to_owned()),
    };
    for _ in 0..2 {
        let about = (view.group, TARGET);
        view.widget
            .decide_on_post(about, decline.clone(), &mut view.live, view.now);
    }
    type Decide = tl_fns::messages::ToggleSuggestedPostApproval;
    wait_for(&mut view, "the request", |view| {
        view.rpc.recorded_of::<Decide>().len() == 1
    });
    view.rpc
        .enqueue_err(Decide::CONSTRUCTOR_ID, "CHAT_ADMIN_REQUIRED");
    view.rpc.hold(false);
    let deadline = Instant::now() + SOON;
    loop {
        let (live, now) = (&mut view.live, view.now);
        view.widget.settle_chat_work(live, now);
        let open = view.widget.monoforum_section.decline_box.as_ref();
        let open = open.expect("the box stays");
        if !open.is_busy {
            assert!(open.error.is_some());
            assert_eq!(open.reason, "Not today");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(view.rpc.recorded_of::<Decide>().len(), 1);
}

/// The answer waits for the account that asked.
#[test]
fn another_account_gets_no_answer() {
    let mut view = open_chat();
    let mut other = open_chat();
    view.rpc.hold(true);
    click_translate(&mut view);
    view.rpc.hold(false);
    let deadline = Instant::now() + std::time::Duration::from_millis(300);
    while Instant::now() < deadline {
        view.widget.settle_chat_work(&mut other.live, view.now);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(view.toast(), None, "it is not told in the other account");
    view.wait_for_toast(&tg_lang::tr::lng_translate_box_error());
}

/// The post was accepted a moment before "Decline": the refusal of the first answer frees the box.
#[test]
fn a_decline_that_waits_behind_a_refused_yes_does_not_turn_for_ever() {
    let mut view = open_chat();
    view.rpc.hold(true);
    let about = (view.group, TARGET);
    let yes = SuggestApprovalDecision::Approve {
        schedule_date: None,
    };
    view.widget
        .decide_on_post(about, yes, &mut view.live, view.now);
    let mut decline = DeclineSuggestBoxState::new(TARGET);
    decline.reason = "Not today".to_owned();
    decline.is_busy = true;
    view.widget.monoforum_section.decline_box = Some(decline);
    let no = SuggestApprovalDecision::Reject { comment: None };
    view.widget
        .decide_on_post(about, no, &mut view.live, view.now);
    view.rpc.hold(false);
    let deadline = Instant::now() + SOON;
    while view.toast().is_none() {
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(5));
        view.widget.settle_chat_work(&mut view.live, view.now);
    }
    let open = view.widget.monoforum_section.decline_box.as_ref();
    let open = open.expect("the box stays");
    assert!(!open.is_busy);
    assert_eq!(open.reason, "Not today");
}

/// The work for an open list panics: the list says that it failed and is asked for again.
#[test]
fn a_list_whose_work_broke_does_not_load_for_ever() {
    let mut view = open_chat();
    let list = ReactionsListWidget::loading(view.group, TARGET, Vec::new());
    view.widget.who_reacted_modal = Some(list);
    let broken = |_: &mut dyn HistoryBackend| -> () { panic!("a fault in the work") };
    let what = chat_work::about("reactors None None", view.group, TARGET);
    view.widget.ask_later(
        &mut view.live,
        what,
        None,
        view.now,
        broken,
        |_, _, (), _| {},
    );
    view.wait_for_toast(&user_error::no_answer_text());
    let list = view.widget.who_reacted_modal.as_ref().expect("open");
    assert!(!list.load.is_waiting());
    assert!(list.load.is_due(view.now + 5.0).is_ok_and(|due| due));
}

/// A day of the calendar is a message of its chat: it does not lead into another one.
#[test]
fn the_calendar_closes_with_its_chat() {
    let mut view = open_chat();
    view.widget
        .open_calendar_box(view.group, "Group", 1_700_000_000);
    view.frame();
    assert!(view.widget.calendar_box.is_some());
    let other = PeerId(tg_data::PeerId::from_user(tg_data::UserId(301)).0);
    let (live, now) = (&mut view.live, view.now + 0.05);
    render_frame(&view.ctx, &mut view.widget, live, other, now, true);
    assert!(view.widget.calendar_box.is_none());
}

fn type_text(view: &mut View, text: &str) {
    text.clone_into(&mut view.widget.compose.text);
    let text = tg_text::TextWithEntities::simple(text);
    view.widget.compose.rich_edit.set_text_with_entities(text);
}

/// A frame; the thread that draws must not wait for the server for what is typed after `@bot`.
fn frame_that_does_not_wait(view: &mut View) {
    use tg_app_core::core_types::drawing_thread;
    drawing_thread::watch(|request| {
        let of_bots = ["GetInlineBotResults", "ResolveUsername"];
        let waits = of_bots.iter().any(|name| request.contains(name));
        assert!(!waits, "{request}");
    });
    drawing_thread::mark(true);
    view.frame();
    drawing_thread::mark(false);
}

/// `@bot query`: nothing waits for the bot, and only the answer to what is typed now is shown.
#[test]
fn the_results_of_an_inline_bot_do_not_hold_up_the_field() {
    type Query = tl_fns::messages::GetInlineBotResults;
    let mut view = open_chat();
    {
        let session = std::sync::Arc::clone(view.live.runtime().session());
        let mut bot = tg_data::User::new(tg_data::UserId(909), false);
        bot.access_hash = 1;
        bot.usernames.set_username("cats_bot");
        bot.bot_info = Some(tg_data::BotInfo::default());
        let added = tg_data::PeerUpdateFlags::empty();
        let mut session = session.blocking_write();
        session.upsert_user(bot, added);
    }
    let found = tl_types::contacts::ResolvedPeer {
        peer: tl_enums::Peer::User(tl_types::PeerUser { user_id: 909 }),
        chats: Vec::new(),
        users: Vec::new(),
    };
    view.rpc.enqueue_ok(
        tl_fns::contacts::ResolveUsername::CONSTRUCTOR_ID,
        &tl_enums::contacts::ResolvedPeer::ResolvedPeer(found),
    );
    let asked = |view: &View| -> Vec<String> {
        let all = view.rpc.recorded_of::<Query>();
        all.into_iter().map(|request| request.query).collect()
    };
    for (typed, so_far) in [("a", &["a"][..]), ("ab", &["a", "ab"][..])] {
        type_text(&mut view, &format!("@cats_bot {typed}"));
        let deadline = Instant::now() + SOON;
        while asked(&view) != so_far || view.widget.inline_results.controller.is_requesting() {
            assert!(Instant::now() < deadline, "{:?}", asked(&view));
            std::thread::sleep(std::time::Duration::from_millis(5));
            frame_that_does_not_wait(&mut view);
        }
        // The server of the fixture refuses it.
        assert!(view.widget.inline_results.last_error.is_some());
    }
}

/// The person types on before the bot has answered: the late answer is not for what is typed now.
#[test]
fn a_late_answer_of_an_inline_bot_is_not_shown_for_another_query() {
    let mut view = open_chat();
    let chat = to_bot_peer(view.group);
    let bots = view.live.as_bots_backend_mut().expect("bots");
    let panel = &mut view.widget.inline_results;
    let bot = tg_bots::stand_in::UserId(909);
    let mut ask = |panel: &mut InlineResultsPanel, query: &str, now: u64| {
        panel.fetch_immediately(bot, "cats_bot", chat, query, now, bots);
        panel.take_question().expect("a question")
    };
    let first = ask(panel, "a", 1_000);
    let second = ask(panel, "ab", 2_000);
    let page = |query: &str| InlineResultsPage {
        query: query.to_owned(),
        next_offset: None,
        switch_pm: None,
        gallery: false,
        cache_time: 0,
        results: Vec::new(),
    };
    panel.answered(&first, Ok(page("a")));
    assert_eq!(panel.page_loads, 0);
    assert!(panel.controller.is_requesting(), "it waits for its own");
    panel.answered(&second, Ok(page("ab")));
    assert_eq!(panel.page_loads, 1);
    assert!(!panel.controller.is_requesting());
}

const TYPED: &str = "look at this";

/// Types [`TYPED`] and lets the field save it as the draft of the chat.
fn write_draft(view: &mut View) {
    type_text(view, TYPED);
    let thread = ThreadKey::Main(view.group);
    let draft = view.widget.compose.current_rich_draft();
    view.live.save_rich_draft(thread, draft.clone());
    view.widget.draft_sync.saved(draft);
    assert!(view.live.flush_background_rpcs(SOON));
    assert_eq!(draft_of_the_server(view), TYPED);
}

/// The draft a server has after these requests; no message of these tests clears it.
fn draft_of_the_server(view: &View) -> String {
    let saved = view.rpc.recorded_of::<tl_fns::messages::SaveDraft>();
    saved.last().map(|r| r.message.clone()).unwrap_or_default()
}

/// The text of the field after the program was started again: nothing is on this disk, the server
/// gives its draft back.
fn field_after_a_restart(view: &View) -> String {
    let mut next = open_chat();
    let message = draft_of_the_server(view);
    if !message.is_empty() {
        let draft = tl_types::DraftMessage {
            ai_style: None,
            no_webpage: false,
            invert_media: false,
            reply_to: None,
            message,
            entities: None,
            media: None,
            date: 1_995_000_000,
            effect: None,
            suggested_post: None,
            rich_message: None,
        };
        let update = tl_types::UpdateDraftMessage {
            peer: tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 601 }),
            top_msg_id: None,
            saved_peer_id: None,
            draft: tl_enums::DraftMessage::DraftMessage(draft),
        };
        next.rpc
            .push_update(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
                update: tl_enums::Update::DraftMessage(update),
                date: 1_995_000_000,
            }));
        let thread = ThreadKey::Main(next.group);
        wait_for(&mut next, "the draft", |next| {
            next.live.load_rich_draft(thread).is_some()
        });
        next.now += 1.0;
        next.frame();
    }
    next.widget.compose.text.clone()
}

/// Puts files into the box, as the dialog does, and sends them.
fn send_files(view: &mut View, names: &[&str], as_photos: bool, at: Option<i32>) {
    // They are read while they go up.
    static DIR: std::sync::LazyLock<tempfile::TempDir> =
        std::sync::LazyLock::new(|| tempfile::tempdir().expect("a folder"));
    let dir = &*DIR;
    let paths = names.iter().map(|name| {
        let path = dir.path().join(name);
        let picture = image::RgbImage::from_pixel(40, 30, image::Rgb([90, 120, 30]));
        picture.save(&path).expect("a photo");
        path
    });
    let arrived = file_entry::Arrived {
        files: attach_files::list_files(paths.collect(), false),
        as_photos: Some(as_photos),
        ..file_entry::Arrived::default()
    };
    let place = file_entry::FilePlace::of(view.widget.field_place());
    let (widget, live) = (&mut view.widget, &mut view.live);
    let text = widget.compose.text.clone();
    let mut files = None;
    let note = widget
        .desk
        .open(place, arrived, &text, &mut files, false, live, 0, &view.ctx);
    assert_eq!(note, None);
    let action = files.as_ref().expect("the box").build_action_for_send();
    let compose_boxes::AttachFilesAction::Send(submission) = action else {
        panic!("{action:?}");
    };
    let terms = attach_desk::SendTerms {
        reply_to: None,
        reply_quote: None,
        silent: false,
        send_as: None,
    };
    let done = widget
        .desk
        .send(&submission, at, place, &terms, &mut files, live, 0);
    assert!(!done.messages.is_empty() && done.took_text, "{done:?}");
    widget.files_sent(done.took_text, live);
}

/// A text that left the field as a caption, or for a sticker or a command chosen in the list over
/// it, is no draft any more: not here, not on the server, and so not after the next start.
#[test]
fn a_text_that_went_out_with_something_else_is_no_draft_after_a_restart() {
    type Way = (&'static str, fn(&mut View));
    let ways: [Way; 6] = [
        ("photo", |v| send_files(v, &["a.png"], true, None)),
        ("file", |v| send_files(v, &["a.png"], false, None)),
        ("album", |v| send_files(v, &["a.png", "b.png"], true, None)),
        ("photo with a time", |v| {
            send_files(v, &["a.png"], true, Some(1_995_000_000));
        }),
        ("command", |v| {
            let (live, now) = (&mut v.live, v.now);
            assert!(
                v.widget
                    .send_suggested_command("/start".to_owned(), live, now)
            );
        }),
        ("inline result with a time", |v| {
            let result = tg_bots::inline::InlineResult {
                query_id: 1,
                id: "1".to_owned(),
                kind: tg_bots::inline::InlineResultKind::Article,
                title: "Cats".to_owned(),
                description: String::new(),
                url: String::new(),
                content_url: String::new(),
                photo_id: None,
                document_id: None,
                dimensions: Default::default(),
                has_thumbnail: false,
                location: None,
                duration_secs: None,
                reply_markup: None,
            };
            let bot = tg_bots::stand_in::UserId(909);
            v.widget.waiting_for_time = Some(Outgoing::Inline(bot, Box::new(result)));
            v.rpc.enqueue_ok(
                tl_fns::messages::SendInlineBotResult::CONSTRUCTOR_ID,
                &tl_enums::Updates::TooLong,
            );
            let info = v.live.peer_info(v.group).expect("group");
            let (live, now) = (&mut v.live, v.now);
            v.widget.time_chosen(Some(1_995_000_000), &info, live, now);
        }),
    ];
    for (name, way) in ways {
        let mut view = open_chat();
        write_draft(&mut view);
        way(&mut view);
        assert_eq!(view.widget.compose.text, "", "{name}");
        assert!(view.live.flush_background_rpcs(SOON), "{name}");
        assert_eq!(draft_of_the_server(&view), "", "{name}: on the server");
        let thread = ThreadKey::Main(view.group);
        assert_eq!(view.live.load_rich_draft(thread), None, "{name}: here");
        assert_eq!(field_after_a_restart(&view), "", "{name}");
    }
}

/// The server refuses the photo: the text is on the message that was not sent, and not in the
/// field as well.
#[test]
fn a_refused_photo_gives_its_text_back_once() {
    let mut view = open_chat();
    write_draft(&mut view);
    let part = tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID;
    view.rpc.enqueue_ok(part, &true);
    let photo = tl_fns::messages::SendMedia::CONSTRUCTOR_ID;
    view.rpc.enqueue_err(photo, "CHAT_SEND_PHOTOS_FORBIDDEN");
    send_files(&mut view, &["a.png"], true, None);
    let with_text = |view: &View| -> Vec<bool> {
        let all = view.widget.inner.messages().iter();
        let sent = all.filter(|m| m.text.text == TYPED);
        sent.map(|m| m.extra.send_failed).collect()
    };
    view.widget.reload_active_peer(&view.live);
    wait_for(&mut view, "the refusal", |view| with_text(view) == [true]);
    for _ in 0..30 {
        view.frame();
    }
    assert_eq!(with_text(&view), [true], "one message");
    assert_eq!(view.widget.compose.text, "");
    assert_eq!(draft_of_the_server(&view), "");
    assert_eq!(field_after_a_restart(&view), "");
}
