//! Stars under posts: they show at once, wait until they cannot be undone any more, and are paid
//! once, by this account and for this post.

use std::time::Duration;

use tg_data::{
    AllowedReactions, AllowedReactionsType, Channel, ChannelFlags, ChannelId, FullMsgId,
    LoadedStatus, Message, MessageReactionCount, MsgId as DataMsgId, PeerId as DataPeerId,
    PeerUpdateFlags, ReactionId, TopPaidReactor,
};
use tg_tl::{Deserializable, enums as tl_enums, functions as tl_fns, types as tl_types};

use crate::LiveSession;
use crate::convert::from_data_peer;
use crate::tests_money::{Server, session, updates};
use crate::tests_reply_targets::{tl_message, wait_until};
use crate::window_waits::while_drawing;
use tg_app_core::chat_helpers::backend::PaidReactionPrivacy;
use tg_app_core::history::backend::{BackgroundFailure, ChatAction, HistoryBackend};
use tg_app_core::history::paid_reactions::{PaidClick, PaidReactionsBackend, Post};
use tg_app_core::stand_in::types::MsgId;
use tg_app_core::user_error::payment_unknown_text;

const SHOP: u64 = 600;
const OWN_CHANNEL: u64 = 601;
const SOON: Duration = Duration::from_secs(10);
/// Long enough to be undone by a slow test.
const LATER: Duration = Duration::from_secs(60);

type Send = tl_fns::messages::SendPaidReaction;
type Look = tl_fns::messages::GetMessagesReactions;
type Balance = tl_fns::payments::GetStarsStatus;
type Privacy = tl_fns::messages::GetPaidReactionPrivacy;
type Posts = tl_fns::channels::GetMessages;
type Rename = tl_fns::messages::TogglePaidReactionPrivacy;

fn shop() -> DataPeerId {
    DataPeerId::from_channel(ChannelId(SHOP))
}

fn post(id: i32) -> Post {
    (from_data_peer(shop()), MsgId(id))
}

fn full(id: i32) -> FullMsgId {
    FullMsgId::new(shop(), DataMsgId(i64::from(id)))
}

fn stars(amount: i64) -> tl_enums::payments::StarsStatus {
    tl_enums::payments::StarsStatus::StarsStatus(tl_types::payments::StarsStatus {
        balance: tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount { amount, nanos: 0 }),
        subscriptions: None,
        subscriptions_next_offset: None,
        subscriptions_missing_balance: None,
        history: None,
        next_offset: None,
        chats: Vec::new(),
        users: Vec::new(),
    })
}

/// What the server says about the Stars of a post: `all`, and those of this account.
fn told(id: i32, all: i32, mine: i32) -> tl_enums::Updates {
    let mut answer = updates();
    let reactor = tl_types::MessageReactor {
        top: false,
        my: true,
        anonymous: false,
        peer_id: Some(tl_enums::Peer::User(tl_types::PeerUser { user_id: 1 })),
        count: mine,
    };
    let reactions = tl_types::MessageReactions {
        min: false,
        can_see_list: false,
        reactions_as_tags: false,
        results: vec![tl_enums::ReactionCount::ReactionCount(
            tl_types::ReactionCount {
                chosen_order: (mine > 0).then_some(0),
                reaction: tl_enums::Reaction::Paid,
                count: all,
            },
        )],
        recent_reactions: None,
        top_reactors: Some(vec![tl_enums::MessageReactor::MessageReactor(reactor)]),
    };
    if let tl_enums::Updates::Updates(answer) = &mut answer {
        let update = tl_types::UpdateMessageReactions {
            peer: tl_enums::Peer::Channel(tl_types::PeerChannel {
                channel_id: SHOP as i64,
            }),
            msg_id: id,
            top_msg_id: None,
            saved_peer_id: None,
            reactions: tl_enums::MessageReactions::MessageReactions(reactions),
        };
        answer.updates = vec![tl_enums::Update::MessageReactions(update)];
    }
    answer
}

fn like(count: i32) -> MessageReactionCount {
    MessageReactionCount {
        id: ReactionId::Emoji("👍".to_owned()),
        count,
        chosen_order: None,
    }
}

/// The posts as the server has them, without a reaction.
fn posts(ids: &[i32]) -> tl_enums::messages::Messages {
    let peer = tl_enums::Peer::Channel(tl_types::PeerChannel {
        channel_id: SHOP as i64,
    });
    let post = |id: &i32| tl_message(*id, peer.clone(), 5_001, "post", None);
    tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
        messages: ids.iter().map(post).collect(),
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

/// "Paid reactions are seen so from now on."
fn seen(name: tl_enums::PaidReactionPrivacy) -> tl_enums::Updates {
    let mut answer = updates();
    if let tl_enums::Updates::Updates(answer) = &mut answer {
        let update = tl_types::UpdatePaidReactionPrivacy { r#private: name };
        answer.updates = vec![tl_enums::Update::PaidReactionPrivacy(update)];
    }
    answer
}

/// Two posts with a thumb in a channel that takes Stars; the account has 100.
fn channel(delay: Duration) -> (Server, LiveSession) {
    let server = Server::default();
    server.answers::<Look>(&updates());
    server.answers::<Posts>(&posts(&[7, 8, 9]));
    server.answers::<Balance>(&stars(100));
    let live = session(&server);
    live.paid_reactions.set_delay(delay);
    live.write_session(|s| {
        let own = s.self_user_id();
        let peer = tl_enums::Peer::Channel(tl_types::PeerChannel {
            channel_id: SHOP as i64,
        });
        for id in [7, 8, 9] {
            let message = tl_message(id, peer.clone(), 5_001, "post", None);
            let mut message: Message =
                tg_api::convert::message_from_tl(&message, own).expect("message");
            if id != 9 {
                message.reactions.get_or_insert_default().results = vec![like(3)];
            }
            s.insert_message(message);
        }
        let Some(tg_data::Peer::Channel(shop)) = s.peer_mut(shop()) else {
            panic!("the channel");
        };
        shop.allowed_reactions = AllowedReactions {
            kind: AllowedReactionsType::All,
            paid_enabled: true,
            ..AllowedReactions::default()
        };
        let mut mine = Channel::new(ChannelId(OWN_CHANNEL));
        mine.common.name = "My News".to_owned();
        mine.common.loaded_status = LoadedStatus::Full;
        mine.access_hash = 23;
        mine.flags = ChannelFlags::BROADCAST;
        s.upsert_channel(mine, PeerUpdateFlags::NAME);
    });
    crate::payments::record_self_stars_balance(
        &live,
        tg_payments::credits::CreditsAmount::stars(100),
    );
    (server, live)
}

/// The buttons under a post: what is on them, how many, and whether they are of this account.
fn buttons(live: &LiveSession, id: i32) -> Vec<(String, u32, bool)> {
    live.read_session(|s| {
        let message = s.message(full(id)).expect("message");
        let shown = crate::convert::message_to_history_message(s, message).reactions;
        shown
            .into_iter()
            .map(|r| (r.emoji, r.count, r.chosen))
            .collect()
    })
}

fn star(live: &LiveSession, id: i32) -> Option<(u32, bool)> {
    let first = buttons(live, id).into_iter().next()?;
    (first.0 == "⭐").then_some((first.1, first.2))
}

fn balance(live: &LiveSession) -> Option<i64> {
    crate::payments::shown_stars(live)
}

fn click(live: &mut LiveSession, id: i32, stars: i32) -> PaidClick {
    while_drawing(|| live.add_paid_reaction(post(id), stars, None))
}

fn settled(live: &LiveSession) {
    assert!(wait_until(|| live.paid_reactions.is_idle()));
}

fn sent(server: &Server) -> Vec<Send> {
    let sent = server.requests::<Send>();
    sent.iter()
        .map(|bytes| Send::from_bytes(bytes).expect("decode"))
        .collect()
}

fn failures(live: &mut LiveSession) -> Vec<(ChatAction, String)> {
    let failures = live.take_background_failures().into_iter();
    let told = failures.map(|failure| match failure {
        BackgroundFailure::Action { action, error } => (action, error),
        other => panic!("{other:?}"),
    });
    told.collect()
}

#[test]
fn the_star_is_there_before_anybody_sent_one() {
    let (_server, live) = channel(LATER);
    let thumb = ("👍".to_owned(), 3, false);
    assert_eq!(
        buttons(&live, 7),
        [("⭐".to_owned(), 0, false), thumb.clone()]
    );
    assert!(buttons(&live, 9).is_empty(), "no reaction at all: no row");
    let strip = live.reaction_strip_emojis(Some(post(7).0));
    assert_eq!(strip.first().map(String::as_str), Some("⭐"));
    live.write_session(|s| {
        if let Some(tg_data::Peer::Channel(shop)) = s.peer_mut(shop()) {
            shop.allowed_reactions.paid_enabled = false;
        }
    });
    assert_eq!(buttons(&live, 7), [thumb]);
}

#[test]
fn clicks_show_at_once_and_are_sent_as_one_payment_when_the_time_is_over() {
    let (server, mut live) = channel(Duration::from_millis(400));
    server.answers::<Send>(&told(7, 3, 3));
    server.answers::<Balance>(&stars(97));
    for clicks in 1..=3 {
        assert_eq!(click(&mut live, 7, 1), PaidClick::Added);
        assert_eq!(star(&live, 7), Some((clicks, true)));
        assert_eq!(balance(&live), Some(100 - i64::from(clicks)));
        let note = live.paid_note().expect("note");
        assert_eq!((note.post, note.stars), (post(7), clicks as i32));
    }
    assert!(sent(&server).is_empty(), "it can still be undone");
    settled(&live);
    let sent = sent(&server);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].msg_id, sent[0].count), (7, 3));
    assert_eq!(sent[0].private, None, "nobody chose a name");
    let time = crate::convert::now_unix_i64();
    assert!(
        ((sent[0].random_id >> 32) - time).abs() < 30,
        "a number of now: the server refuses others"
    );
    assert_eq!(star(&live, 7), Some((3, true)), "counted once");
    assert_eq!(live.paid_note(), None);
    assert!(wait_until(|| balance(&live) == Some(97)));
    assert_eq!(failures(&mut live), []);
}

#[test]
fn undo_takes_everything_back_and_nothing_is_sent() {
    let (server, mut live) = channel(Duration::from_millis(400));
    click(&mut live, 7, 1);
    click(&mut live, 7, 4);
    while_drawing(|| live.undo_paid_reaction(post(7)));
    assert_eq!(star(&live, 7), Some((0, false)));
    assert_eq!(balance(&live), Some(100));
    assert_eq!(live.paid_note(), None);
    settled(&live);
    assert!(sent(&server).is_empty());
}

#[test]
fn the_stars_of_two_posts_do_not_mix() {
    let (server, mut live) = channel(Duration::from_millis(400));
    server.answers::<Send>(&updates());
    click(&mut live, 7, 5);
    click(&mut live, 8, 20);
    assert_eq!(live.paid_note().map(|n| n.post), Some(post(8)));
    while_drawing(|| live.undo_paid_reaction(post(8)));
    assert_eq!(
        live.paid_note().map(|n| (n.post, n.stars)),
        Some((post(7), 5)),
        "the note goes back to the other post"
    );
    click(&mut live, 8, 2);
    settled(&live);
    let sent: Vec<_> = sent(&server).iter().map(|s| (s.msg_id, s.count)).collect();
    assert_eq!(sent, [(7, 5), (8, 2)]);
}

#[test]
fn too_few_stars_add_nothing_and_pending_ones_count() {
    let (server, mut live) = channel(LATER);
    click(&mut live, 7, 60);
    let few = PaidClick::TooFew {
        missing: 10,
        channel: "Shop".to_owned(),
    };
    assert_eq!(click(&mut live, 8, 50), few);
    assert_eq!(star(&live, 8), Some((0, false)));
    assert_eq!(balance(&live), Some(40));
    assert!(server.requests::<Send>().is_empty());
}

#[test]
fn a_click_before_the_balance_is_known_asks_for_it_first() {
    let (server, live) = channel(LATER);
    // Another run of the program: nobody told the balance yet.
    let mut fresh = session(&server);
    fresh.write_session(|s| {
        let message = live.read_session(|old| old.message(full(7)).cloned());
        s.insert_message(message.expect("message"));
    });
    assert_eq!(click(&mut fresh, 7, 1), PaidClick::Asking);
    assert_eq!(star(&fresh, 7), None, "nothing is on the post");
    assert!(wait_until(|| click(&mut fresh, 7, 1) == PaidClick::Added));
    assert_eq!(server.times::<Balance>(), 1);
    assert_eq!(balance(&fresh), Some(99));
}

#[test]
fn a_refusal_gives_the_stars_back_and_says_so() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.refuses::<Send>(400, "BALANCE_TOO_LOW");
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(star(&live, 7), Some((0, false)));
    assert_eq!(balance(&live), Some(100));
    let failures = failures(&mut live);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, ChatAction::PaidReaction);
    // The next one is an ordinary payment.
    server.answers::<Send>(&updates());
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 2);
}

#[test]
fn an_old_number_is_replaced_and_paid_once() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.refuses::<Send>(400, "RANDOM_ID_EXPIRED");
    click(&mut live, 7, 5);
    settled(&live);
    let numbers: std::collections::BTreeSet<i64> =
        sent(&server).iter().map(|s| s.random_id).collect();
    assert_eq!(numbers.len(), 3, "a new number each time, and not for ever");
    assert_eq!(failures(&mut live).len(), 1);
}

/// Nobody knows whether they were paid: that is told, and the next click does not pay blindly.
#[test]
fn stars_without_an_answer_are_not_sent_again_by_the_next_click() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Look>(&told(7, 10, 2));
    server.is_silent_to::<Send>();
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 1);
    let unknown = (ChatAction::PaidReaction, payment_unknown_text());
    assert_eq!(failures(&mut live), [unknown]);

    // They arrived: 2 from before and these 5.
    server.answers::<Look>(&told(7, 15, 7));
    server.answers::<Send>(&updates());
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 1, "looked at, not paid");
    let told = failures(&mut live);
    assert!(told[0].1.contains("went through after all"), "{told:?}");
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 2);
}

#[test]
fn stars_that_arrived_without_an_answer_are_called_sent() {
    let (server, mut live) = channel(Duration::from_millis(100));
    server.answers::<Look>(&told(7, 10, 2));
    server.is_silent_to::<Send>();
    click(&mut live, 7, 5);
    // The question before the payment, then the payment.
    assert!(wait_until(|| server.times::<Send>() == 1));
    server.answers::<Look>(&told(7, 15, 7));
    settled(&live);
    assert_eq!(failures(&mut live), []);
    assert_eq!(star(&live, 7), Some((15, true)));
    assert_eq!(server.times::<Send>(), 1);
}

#[test]
fn stars_are_not_sent_when_the_server_does_not_answer_the_question_before() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.drops::<Look>();
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 0);
    let told = failures(&mut live);
    assert!(told[0].1.contains("Nothing was paid"), "{told:?}");
    assert_eq!(balance(&live), Some(100));
}

#[test]
fn a_change_of_the_name_alone_costs_nothing() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Rename>(&true);
    live.write_session(|s| {
        let reactions = s.message_mut(full(7)).and_then(|m| m.reactions.as_mut());
        let mine = TopPaidReactor {
            peer: Some(s_self()),
            count: 9,
            top: false,
            my: true,
        };
        reactions.expect("reactions").top_paid = vec![mine];
    });
    let hidden = Some(PaidReactionPrivacy::Anonymous);
    while_drawing(|| live.add_paid_reaction(post(7), 0, hidden));
    assert_eq!(live.paid_note(), None, "nothing to undo");
    settled(&live);
    let asked = &server.requests::<Rename>()[0];
    let asked = Rename::from_bytes(asked).expect("decode");
    assert_eq!(asked.msg_id, 7);
    assert_eq!(asked.r#private, tl_enums::PaidReactionPrivacy::Anonymous);
    assert!(sent(&server).is_empty());
    let top = live.paid_box(post(7)).expect("box").senders;
    let mine = top.iter().find(|s| s.mine.is_some()).expect("mine");
    assert_eq!((mine.peer, mine.stars), (None, 9), "{top:?}");
}

fn s_self() -> DataPeerId {
    DataPeerId::from_user(tg_data::UserId(1))
}

#[test]
fn the_box_knows_the_senders_and_the_channels_to_react_as() {
    let (server, mut live) = channel(LATER);
    let as_peer = |peer| {
        tl_enums::SendAsPeer::SendAsPeer(tl_types::SendAsPeer {
            premium_required: false,
            peer,
        })
    };
    let own_channel = tl_enums::Peer::Channel(tl_types::PeerChannel {
        channel_id: OWN_CHANNEL as i64,
    });
    server.answers::<tl_fns::channels::GetSendAs>(&tl_enums::channels::SendAsPeers::SendAsPeers(
        tl_types::channels::SendAsPeers {
            peers: vec![
                as_peer(tl_enums::Peer::User(tl_types::PeerUser { user_id: 1 })),
                as_peer(own_channel),
            ],
            chats: Vec::new(),
            users: Vec::new(),
        },
    ));
    server.answers::<tl_fns::messages::GetPaidReactionPrivacy>(&updates());
    live.write_session(|s| {
        let ann = DataPeerId::from_user(tg_data::UserId(5_001));
        let reactions = s.message_mut(full(7)).and_then(|m| m.reactions.as_mut());
        let other = |peer, count| TopPaidReactor {
            peer,
            count,
            top: true,
            my: false,
        };
        reactions.expect("reactions").top_paid = vec![other(Some(ann), 40), other(None, 10)];
    });
    let mine = PaidReactionPrivacy::Peer(from_data_peer(DataPeerId::from_channel(ChannelId(
        OWN_CHANNEL,
    ))));
    while_drawing(|| live.add_paid_reaction(post(7), 20, Some(mine)));
    let known = |live: &LiveSession| while_drawing(|| live.paid_box(post(7))).expect("box");
    assert!(wait_until(|| known(&live)
        .senders
        .iter()
        .filter(|s| s.mine.is_some())
        .count()
        == 3));
    let info = known(&live);
    assert_eq!((info.channel.as_str(), info.max), ("Shop", 10_000));
    assert!(info.balance.is_some());
    let top: Vec<_> = info
        .top(mine, 0)
        .into_iter()
        .map(|s| (s.name, s.stars))
        .collect();
    let row = |name: &str, stars| (name.to_owned(), stars);
    assert_eq!(top, [row("Ann", 40), row("My News", 20), row("", 10)]);
    assert!(server.times::<Send>() == 0);
}

/// `Reactions::isQuitPrevent`: what a person sent is not lost with the program.
#[test]
fn the_end_of_the_program_sends_what_waits() {
    let (server, mut live) = channel(LATER);
    server.answers::<Send>(&updates());
    click(&mut live, 7, 5);
    live.hurry_paid_reactions();
    live.finish_paid_reactions(SOON, &mut crate::kept_sends::UnsentNote::default());
    assert_eq!(server.times::<Send>(), 1);
}

#[test]
fn another_account_does_not_pay() {
    let (server, mut live) = channel(Duration::from_millis(100));
    server.answers::<Send>(&updates());
    let (other_server, other) = channel(Duration::from_millis(100));
    click(&mut live, 7, 5);
    assert_eq!(other.paid_note(), None);
    assert_eq!(star(&other, 7), Some((0, false)));
    assert_eq!(balance(&other), Some(100));
    settled(&live);
    assert_eq!(server.times::<Send>(), 1);
    assert_eq!(other_server.times::<Send>(), 0);
}

/// A `min` update does not say which Stars are of this account: they stay.
#[test]
fn a_short_update_keeps_the_own_stars() {
    let (_server, live) = channel(LATER);
    let own = |min, all| {
        let tl_enums::Updates::Updates(answer) = told(7, all, 5) else {
            panic!("updates");
        };
        let Some(tl_enums::Update::MessageReactions(update)) = answer.updates.into_iter().next()
        else {
            panic!("reactions");
        };
        let mut reactions = tg_api::convert::reactions_from_tl(&update.reactions);
        if min {
            reactions.min = true;
            reactions.top_paid.clear();
            reactions.results[0].chosen_order = None;
            let other = TopPaidReactor {
                peer: None,
                count: 80,
                top: true,
                my: false,
            };
            reactions.top_paid.push(other);
        }
        live.write_session(|s| s.update_message_reactions(full(7), reactions));
        live.read_session(|s| {
            let message = s.message(full(7)).expect("message");
            message.reactions.as_ref().map(|r| r.my_stars())
        })
    };
    assert_eq!(own(false, 5), Some(5));
    assert_eq!(own(true, 85), Some(5));
    assert_eq!(star(&live, 7), Some((85, true)));
}

const HIDDEN: Option<PaidReactionPrivacy> = Some(PaidReactionPrivacy::Anonymous);
const TL_HIDDEN: Option<tl_enums::PaidReactionPrivacy> =
    Some(tl_enums::PaidReactionPrivacy::Anonymous);

fn click_as(
    live: &mut LiveSession,
    id: i32,
    stars: i32,
    shown: Option<PaidReactionPrivacy>,
) -> PaidClick {
    while_drawing(|| live.add_paid_reaction(post(id), stars, shown))
}

#[test]
fn nobody_guesses_who_is_seen_before_the_server_told_it() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Send>(&updates());
    // An answer without the value is none.
    server.answers::<Privacy>(&updates());
    click(&mut live, 7, 1);
    settled(&live);
    assert!(wait_until(|| server.times::<Privacy>() > 0));
    assert_eq!(live.paid_shown(post(7)), None);
    assert_eq!(live.paid_box(post(7)).expect("box").shown, None);
    assert_eq!(sent(&server)[0].private, None, "the server decides");
}

#[test]
fn the_note_and_the_request_say_the_same_about_the_name() {
    let (server, mut live) = channel(Duration::from_secs(2));
    server.answers::<Send>(&updates());
    server.answers::<Privacy>(&seen(tl_enums::PaidReactionPrivacy::Anonymous));
    // The first click asks how the account is seen.
    click(&mut live, 7, 1);
    assert!(wait_until(|| live.paid_shown(post(7)) == HIDDEN));
    assert!(live.paid_note().expect("note").anonymous);
    settled(&live);
    assert_eq!(sent(&server)[0].private, TL_HIDDEN);
}

#[test]
fn a_chosen_anonymity_outlives_a_payment_that_failed() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Privacy>(&seen(tl_enums::PaidReactionPrivacy::Default));
    server.refuses::<Send>(400, "BALANCE_TOO_LOW");
    click_as(&mut live, 7, 5, HIDDEN);
    settled(&live);
    assert!(wait_until(
        || live.known_paid_reaction_privacy() == Some(PaidReactionPrivacy::Default)
    ));
    assert_eq!(live.paid_box(post(7)).expect("box").shown, HIDDEN);
    server.answers::<Send>(&updates());
    click(&mut live, 8, 1);
    click(&mut live, 7, 1);
    settled(&live);
    assert_eq!(sent(&server).len(), 3);
    assert!(sent(&server).iter().all(|s| s.private == TL_HIDDEN));

    // Too few Stars: the choice is not lost either.
    let named = Some(PaidReactionPrivacy::Default);
    click_as(&mut live, 8, 1, named);
    settled(&live);
    let few = click_as(&mut live, 8, 5_000, HIDDEN);
    assert!(matches!(few, PaidClick::TooFew { .. }));
    click(&mut live, 8, 1);
    settled(&live);
    let last = sent(&server).pop().expect("sent");
    assert_eq!(last.private, TL_HIDDEN);
}

#[test]
fn the_switch_in_the_list_of_reactions_counts_for_the_box_and_the_next_stars() {
    use tg_app_core::chat_helpers::backend::ChatHelpersBackend;
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Privacy>(&seen(tl_enums::PaidReactionPrivacy::Default));
    server.answers::<Rename>(&true);
    server.answers::<Send>(&updates());
    let hide = |live: &mut LiveSession| {
        let (peer, msg) = post(7);
        let hidden = PaidReactionPrivacy::Anonymous;
        while_drawing(|| live.toggle_paid_reaction_privacy(peer, msg, hidden)).expect("toggle");
    };
    hide(&mut live);
    assert_eq!(live.paid_shown(post(7)), HIDDEN);
    assert!(live.wait_chat_actions(SOON));
    assert_eq!(live.paid_box(post(7)).expect("box").shown, HIDDEN);
    click(&mut live, 7, 1);
    settled(&live);
    assert_eq!(sent(&server)[0].private, TL_HIDDEN);

    // Stars that wait under another name get the new one.
    let named = Some(PaidReactionPrivacy::Default);
    live.paid_reactions.set_delay(Duration::from_secs(1));
    click_as(&mut live, 7, 1, named);
    hide(&mut live);
    assert!(live.wait_chat_actions(SOON));
    settled(&live);
    assert_eq!(sent(&server)[1].private, TL_HIDDEN);
}

/// The payment has the old name: a change that overtakes it would be undone by it.
#[test]
fn a_switch_during_a_payment_follows_it() {
    use tg_app_core::chat_helpers::backend::ChatHelpersBackend;
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Rename>(&true);
    server.answers::<Send>(&updates());
    server.is_slow(true);
    click_as(&mut live, 7, 1, Some(PaidReactionPrivacy::Default));
    assert!(wait_until(|| server.times::<Look>() == 1));
    let (peer, msg) = post(7);
    let hidden = PaidReactionPrivacy::Anonymous;
    while_drawing(|| live.toggle_paid_reaction_privacy(peer, msg, hidden)).expect("toggle");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(server.times::<Rename>(), 0);
    server.is_slow(false);
    settled(&live);
    assert_eq!(server.times::<Send>(), 1);
    assert_eq!(server.times::<Rename>(), 1);
    assert_eq!(live.paid_shown(post(7)), HIDDEN);
}

#[test]
fn undo_takes_back_the_stars_and_not_the_name() {
    let (server, mut live) = channel(Duration::from_millis(400));
    server.answers::<Rename>(&true);
    click_as(&mut live, 7, 0, HIDDEN);
    click(&mut live, 7, 4);
    while_drawing(|| live.undo_paid_reaction(post(7)));
    assert_eq!(star(&live, 7), Some((0, false)));
    assert_eq!(balance(&live), Some(100));
    settled(&live);
    assert!(sent(&server).is_empty());
    assert_eq!(server.times::<Rename>(), 1);
}

fn close(live: &LiveSession, limit: Duration) -> String {
    let mut note = crate::kept_sends::UnsentNote::default();
    live.hurry_paid_reactions();
    live.finish_paid_reactions(limit, &mut note);
    note.into_text()
}

#[test]
fn stars_that_did_not_go_out_before_the_end_are_told_and_not_paid() {
    let (server, mut live) = channel(LATER);
    server.answers::<Send>(&updates());
    server.is_slow(true);
    click(&mut live, 7, 5);
    click(&mut live, 8, 3);
    let note = close(&live, Duration::from_millis(100));
    assert!(note.contains("before this was sent"), "{note}");
    assert!(note.contains("Shop: 5 Stars"), "{note}");
    assert!(note.contains("Shop: 3 Stars"), "{note}");
    assert!(!note.contains("was being sent"), "{note}");
    server.is_slow(false);
    settled(&live);
    assert_eq!(server.times::<Send>(), 0, "what is told is true");
}

#[test]
fn stars_without_an_answer_at_the_end_may_have_been_sent() {
    let (server, mut live) = channel(LATER);
    server.is_silent_to::<Send>();
    click(&mut live, 7, 5);
    live.hurry_paid_reactions();
    assert!(wait_until(|| server.times::<Send>() == 1));
    let note = close(&live, Duration::from_millis(20));
    assert!(note.contains("was being sent"), "{note}");
    assert_eq!(note.matches("Shop: 5 Stars").count(), 1, "{note}");
    assert!(!note.contains("before this was sent"), "{note}");
}

#[test]
fn a_balance_that_comes_before_the_answer_is_not_reduced_again() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Send>(&updates());
    server.drops::<Balance>();
    let look = |live: &LiveSession| {
        let update = tl_types::UpdateStarsBalance {
            balance: tl_enums::StarsAmount::StarsAmount(tl_types::StarsAmount {
                amount: 95,
                nanos: 0,
            }),
        };
        let mut pushed = updates();
        if let tl_enums::Updates::Updates(pushed) = &mut pushed {
            pushed.updates = vec![tl_enums::Update::StarsBalance(update)];
        }
        crate::payments::take_pushed_balance(live.bridge_state(), &pushed);
    };
    // The question before the payment is answered, the payment is not yet.
    server.is_silent_to::<Send>();
    let limit = Duration::from_millis(300);
    click(&mut live, 7, 5);
    assert!(wait_until(|| server.times::<Send>() == 1));
    look(&live);
    std::thread::sleep(limit);
    settled(&live);
    assert_eq!(balance(&live), Some(95));

    // Without a balance from the server they are taken off here.
    server.answers::<Look>(&told(8, 5, 0));
    server.answers::<Send>(&updates());
    click(&mut live, 8, 5);
    settled(&live);
    assert_eq!(balance(&live), Some(90));
}

#[test]
fn an_old_number_whose_stars_arrived_is_not_paid_again() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Look>(&told(7, 10, 2));
    server.refuses::<Send>(400, "RANDOM_ID_EXPIRED");
    server.answers_after::<Send, Look>(&told(7, 15, 7));
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 1);
    assert_eq!(failures(&mut live), []);
    assert_eq!(star(&live, 7), Some((15, true)));
}

/// "No reactions" of a post nobody has seen is no proof that nothing was paid.
#[test]
fn a_post_that_may_be_gone_does_not_count_as_unpaid() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Posts>(&posts(&[]));
    let (peer, msg) = post(7);
    let look = |live: &LiveSession| {
        let live = live.clone();
        std::thread::spawn(move || crate::money::own_stars_on(&live, peer, msg))
            .join()
            .expect("look")
    };
    assert_eq!(look(&live), Ok(None));
    server.refuses::<Send>(400, "RANDOM_ID_EXPIRED");
    click(&mut live, 7, 5);
    settled(&live);
    assert_eq!(server.times::<Send>(), 1, "no new number");
    let unknown = (ChatAction::PaidReaction, payment_unknown_text());
    assert_eq!(failures(&mut live), [unknown]);
    server.answers::<Posts>(&posts(&[7]));
    assert_eq!(look(&live), Ok(Some(0)));
}

/// Slow texts do not take the time of the Stars, and the note is there at the next start.
#[test]
fn closing_the_program_keeps_a_note_about_stars_that_were_not_sent() {
    let (server, mut live) = channel(LATER);
    server.is_silent_to::<Look>();
    click(&mut live, 7, 5);
    let started = std::time::Instant::now();
    live.finish_drafts();
    assert!(started.elapsed() >= Duration::from_millis(2_900));
    let note = live.take_unsent_note_live().expect("note");
    assert!(note.contains("Shop: 5 Stars"), "{note}");
    assert!(sent(&server).is_empty());
}

/// The server never took the name, so only the file of the account knows it.
#[test]
fn a_chosen_name_outlives_a_restart() {
    let folder = tempfile::tempdir().expect("folder");
    let key = tg_storage::DomainStorage::create_fresh(folder.path(), "data")
        .expect("domain")
        .local_key()
        .clone();
    let start = || {
        let (server, live) = channel(Duration::from_millis(50));
        let storage =
            tg_storage::AccountStorage::open(folder.path(), "data", 0, key.clone()).expect("open");
        live.attach_drafts_store(storage.drafts_store());
        assert!(live.flush_drafts(SOON), "the file is read");
        server.answers::<Privacy>(&seen(tl_enums::PaidReactionPrivacy::Default));
        server.answers::<Send>(&updates());
        (server, live)
    };
    let (server, mut live) = start();
    server.refuses::<Send>(400, "BALANCE_TOO_LOW");
    click_as(&mut live, 7, 5, HIDDEN);
    settled(&live);
    assert!(live.flush_drafts(SOON));
    drop(live);

    let (server, mut live) = start();
    assert_eq!(live.paid_shown(post(7)), HIDDEN);
    click(&mut live, 8, 1);
    click(&mut live, 7, 1);
    settled(&live);
    assert!(sent(&server).iter().all(|s| s.private == TL_HIDDEN));
    assert_eq!(sent(&server).len(), 2);
    assert!(live.flush_drafts(SOON));
    drop(live);

    // The server has it now: the file holds nothing that could go against a choice made elsewhere.
    let (_server, live) = start();
    assert_eq!(live.paid_shown(post(7)), None);
}

/// The last choice counts for the next post, also when an older one never reached the server.
#[test]
fn a_name_chosen_later_ends_an_older_anonymity() {
    let (server, mut live) = channel(Duration::from_millis(50));
    server.answers::<Privacy>(&seen(tl_enums::PaidReactionPrivacy::Default));
    server.refuses::<Send>(400, "BALANCE_TOO_LOW");
    click_as(&mut live, 7, 1, HIDDEN);
    settled(&live);
    server.answers::<Send>(&updates());
    click_as(&mut live, 8, 1, Some(PaidReactionPrivacy::Default));
    settled(&live);
    assert!(wait_until(
        || live.paid_shown(post(9)) == Some(PaidReactionPrivacy::Default)
    ));
    assert_eq!(live.paid_shown(post(7)), HIDDEN);
}
