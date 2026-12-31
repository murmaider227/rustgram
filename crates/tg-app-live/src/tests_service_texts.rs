//! Every kind of service message says what Telegram Desktop says
//! (`HistoryItem::setServiceMessageByAction`, phrases of `lang.strings`).

use std::collections::HashSet;

use tg_app_core::dialogs::backend::DialogListQuery;
use tg_app_core::stand_in::types::FilterId;
use tg_data::{
    Birthday, CallId, Channel, ChannelFlags, ChannelId, ChatId, DocumentId, GameId, Message,
    MessageFlags, MsgId, PeerId, PeerUpdateFlags, PhoneCallDiscardReason, PollAnswer, ReplyInfo,
    ServiceAction as A, Session, StarsAmount, TextWithEntities, TodoItemData, UniqueGiftName, User,
    UserId, WallPaperId,
};

use crate::convert::{dialog_item_from_session, displays_nothing, message_to_history_message};
use crate::service_texts::service_text;

const NOW: i32 = 1_764_000_000;
const ME: PeerId = PeerId::from_user(UserId(1001));
const ANNA: PeerId = PeerId::from_user(UserId(1002));
const BOT: PeerId = PeerId::from_user(UserId(1003));
const TELEGRAM: PeerId = PeerId::from_user(UserId(777_000));
const GROUP: PeerId = PeerId::from_channel(ChannelId(50));
const NEWS: PeerId = PeerId::from_channel(ChannelId(51));
const COMMUNITY: ChannelId = ChannelId(52);

fn session() -> Session {
    let mut s = Session::new(UserId(1001));
    for (id, first) in [
        (1001, "Me"),
        (1002, "Anna"),
        (1003, "Helper"),
        (1004, "Boris"),
    ] {
        let mut user = User::new(UserId(id), id == 1001);
        user.set_name(first, "", "", "");
        if id == 1003 {
            user.bot_info = Some(Default::default());
        }
        s.upsert_user(user, PeerUpdateFlags::all());
    }
    for (id, name, flags) in [
        (
            ChannelId(50),
            "Hikers",
            ChannelFlags::MEGAGROUP | ChannelFlags::FORUM,
        ),
        (ChannelId(51), "News", ChannelFlags::BROADCAST),
        (COMMUNITY, "Outdoors", ChannelFlags::MEGAGROUP),
    ] {
        let mut channel = Channel::new(id);
        channel.common.name = name.to_owned();
        channel.flags |= flags;
        s.upsert_channel(channel, PeerUpdateFlags::all());
    }
    s
}

fn message(chat: PeerId, from: PeerId, action: A) -> Message {
    let mut msg = Message::new_service(chat, MsgId(5), Some(from), NOW, action);
    if from == ME {
        msg.flags.insert(MessageFlags::OUTGOING);
    }
    if chat == NEWS {
        msg.flags.insert(MessageFlags::POST);
    }
    msg
}

fn stars(amount: i64) -> StarsAmount {
    StarsAmount {
        amount,
        nanos: 0,
        is_ton: false,
    }
}

fn cake() -> Option<UniqueGiftName> {
    Some(UniqueGiftName {
        title: "Cake".to_owned(),
        number: 1234,
    })
}

fn answer(text: &str) -> PollAnswer {
    PollAnswer {
        text: TextWithEntities::plain(text),
        ..PollAnswer::default()
    }
}

fn star_gift(from_id: Option<PeerId>, peer: Option<PeerId>, prepaid_upgrade: bool) -> A {
    A::StarGift {
        gift_id: 1,
        stars: 100,
        convert_stars: None,
        name_hidden: false,
        saved: false,
        converted: false,
        upgraded: false,
        refunded: false,
        message: None,
        from_id,
        to_id: None,
        peer,
        upgrade_stars: Some(25),
        prepaid_upgrade,
        upgrade_separate: false,
        auction_acquired: false,
    }
}

fn unique_gift(upgrade: bool, resale_amount: Option<StarsAmount>, from_offer: bool) -> A {
    A::StarGiftUnique {
        gift_id: 1,
        slug: "cake-1234".to_owned(),
        name: cake(),
        peer: None,
        prepaid_upgrade: false,
        assigned: false,
        from_offer,
        craft: false,
        upgrade,
        transferred: !upgrade,
        saved: false,
        refunded: false,
        transfer_stars: None,
        resale_amount,
        from_id: None,
        message: None,
    }
}

fn onchain(buyer: bool, accepted: bool, expired: bool) -> A {
    A::StarGiftOnchainOffer {
        offer_id: 1,
        name: cake(),
        amount: 2_500_000_000,
        expires_at: NOW,
        buyer,
        accepted,
        declined: false,
        cancelled: false,
        expired,
    }
}

fn ton_connect(expires: i32, accepted: bool, topic: &str) -> A {
    A::WalletTonConnectRequest {
        session_id: 1,
        expires,
        accepted,
        declined: false,
        topic: Some(topic.to_owned()),
        trace_id: None,
        dapp_name: Some("Shop".to_owned()),
    }
}

fn edit(title: Option<&str>, icon: Option<u64>, closed: Option<bool>, hidden: Option<bool>) -> A {
    A::TopicEdit {
        title: title.map(str::to_owned),
        icon_emoji_id: icon.map(DocumentId),
        closed,
        hidden,
    }
}

fn plain_call(reason: Option<PhoneCallDiscardReason>, duration: Option<i32>) -> A {
    A::PhoneCall {
        call_id: CallId(1),
        video: false,
        reason,
        duration,
    }
}

fn conference(missed: bool, active: bool, duration: Option<i32>) -> A {
    A::ConferenceCall {
        call_id: CallId(1),
        missed,
        active,
        video: false,
        duration,
        other_participants: Vec::new(),
    }
}

fn decision(rejected: bool, balance_too_low: bool) -> A {
    A::SuggestedPostApproval {
        rejected,
        balance_too_low,
        reject_comment: None,
        schedule_date: None,
        price: None,
    }
}

/// Every kind: the chat, who sent it, and the text.
#[allow(clippy::too_many_lines)]
fn all_kinds() -> Vec<(PeerId, PeerId, A, &'static str)> {
    let boris = UserId(1004);
    let anna = UserId(1002);
    vec![
        (GROUP, ANNA, A::Empty, "Empty Message"),
        (
            GROUP,
            ANNA,
            A::ChatCreate {
                title: "Hikers".to_owned(),
                users: vec![boris],
            },
            "Anna created the group «Hikers»",
        ),
        (
            GROUP,
            ANNA,
            A::ChatEditTitle {
                title: "Climbers".to_owned(),
            },
            "Anna changed group name to «Climbers»",
        ),
        (
            NEWS,
            NEWS,
            A::ChatEditTitle {
                title: "Today".to_owned(),
            },
            "Channel name was changed to «Today»",
        ),
        (
            GROUP,
            ANNA,
            A::ChatEditPhoto { photo: None },
            "Anna updated group photo",
        ),
        (
            NEWS,
            NEWS,
            A::ChatEditPhoto { photo: None },
            "Channel photo updated",
        ),
        (GROUP, ANNA, A::ChatDeletePhoto, "Anna removed group photo"),
        (NEWS, NEWS, A::ChatDeletePhoto, "Channel photo removed"),
        (
            GROUP,
            ANNA,
            A::ChatAddUser { users: vec![anna] },
            "Anna joined the group",
        ),
        (
            GROUP,
            ANNA,
            A::ChatAddUser {
                users: vec![boris, UserId(1003)],
            },
            "Anna added Boris and Helper",
        ),
        (
            GROUP,
            ANNA,
            A::ChatDeleteUser { user_id: anna },
            "Anna left the group",
        ),
        (
            GROUP,
            ANNA,
            A::ChatDeleteUser { user_id: boris },
            "Anna removed Boris",
        ),
        (
            GROUP,
            ANNA,
            A::ChatJoinedByLink { inviter_id: boris },
            "Anna joined the group via invite link",
        ),
        (
            NEWS,
            NEWS,
            A::ChannelCreate {
                title: "News".to_owned(),
            },
            "Channel created",
        ),
        (
            GROUP,
            ANNA,
            A::ChatMigrateTo {
                channel_id: ChannelId(50),
            },
            "",
        ),
        (
            GROUP,
            ANNA,
            A::ChannelMigrateFrom {
                title: "Hikers".to_owned(),
                chat_id: ChatId(9),
            },
            "",
        ),
        (GROUP, ANNA, A::PinMessage, "Anna pinned a deleted message"),
        (GROUP, ANNA, A::HistoryClear, ""),
        (
            GROUP,
            ANNA,
            A::GameScore {
                game_id: GameId(1),
                score: 7,
            },
            "Anna scored 7",
        ),
        (
            BOT,
            ME,
            A::PaymentSentMe {
                currency: "USD".to_owned(),
                total_amount: 1250,
                payload: Vec::new(),
                shipping_option_id: None,
                recurring_init: false,
                recurring_used: false,
                subscription_until_date: None,
            },
            "Bot connected to this account received $12.50",
        ),
        (
            BOT,
            ME,
            A::PaymentSent {
                currency: "XTR".to_owned(),
                total_amount: 1500,
                invoice_slug: None,
                recurring_init: false,
                recurring_used: false,
                subscription_until_date: None,
            },
            "You successfully transferred ⭐1,500 to Helper",
        ),
        (
            ANNA,
            ANNA,
            plain_call(Some(PhoneCallDiscardReason::Missed), None),
            "Missed call",
        ),
        (ANNA, ANNA, A::ScreenshotTaken, "Anna took a screenshot!"),
        (ANNA, ME, A::ScreenshotTaken, "You took a screenshot!"),
        (
            BOT,
            BOT,
            A::CustomAction {
                message: "Text of the server".to_owned(),
            },
            "Text of the server",
        ),
        (
            BOT,
            BOT,
            A::BotAllowed {
                attach_menu: false,
                from_request: false,
                domain: None,
                app_id: Some(tg_data::BotAppId(1)),
                app_title: Some("Chess".to_owned()),
            },
            "You allowed this bot to message you when you opened Chess.",
        ),
        (
            BOT,
            ME,
            A::SecureValuesSentMe { values_count: 2 },
            "Empty Message",
        ),
        (
            BOT,
            ME,
            A::SecureValuesSent {
                types: vec!["passport".to_owned(), "utility_bill".to_owned()],
            },
            "Helper received the following documents: proof of identity, proof of address",
        ),
        (ANNA, ANNA, A::ContactSignUp, "Anna joined Telegram"),
        (
            GROUP,
            ANNA,
            A::GeoProximityReached {
                from_id: ANNA,
                to_id: ME,
                distance: 1500,
            },
            "Anna is now within 1.5 km from you",
        ),
        (
            GROUP,
            ANNA,
            A::GroupCall {
                call_id: CallId(1),
                duration: None,
            },
            "Anna started a video chat",
        ),
        (
            GROUP,
            ANNA,
            A::GroupCall {
                call_id: CallId(1),
                duration: Some(600),
            },
            "Anna ended the video chat (10 minutes)",
        ),
        (
            NEWS,
            NEWS,
            A::GroupCall {
                call_id: CallId(1),
                duration: None,
            },
            "Live stream started",
        ),
        (
            GROUP,
            ANNA,
            A::InviteToGroupCall {
                call_id: CallId(1),
                users: vec![boris, UserId(1003)],
            },
            "Anna invited Boris and Helper to the video chat",
        ),
        (
            GROUP,
            ANNA,
            A::SetMessagesTtl {
                period: 7 * 86_400,
                auto_setting_from: None,
            },
            "Anna set messages to auto-delete in 1 week",
        ),
        (
            GROUP,
            ME,
            A::SetMessagesTtl {
                period: 0,
                auto_setting_from: None,
            },
            "You disabled the auto-delete timer",
        ),
        (
            ANNA,
            ANNA,
            A::SetChatTheme {
                theme: "🌷".to_owned(),
                gift: None,
            },
            "Anna changed the chat theme to 🌷",
        ),
        (
            ANNA,
            ME,
            A::SetChatTheme {
                theme: String::new(),
                gift: None,
            },
            "You disabled the chat theme",
        ),
        (
            ANNA,
            ME,
            A::SetChatTheme {
                theme: "cake-1234".to_owned(),
                gift: cake(),
            },
            "You set Cake #1234 as a new theme for this chat.",
        ),
        (
            GROUP,
            ANNA,
            A::ChatJoinedByRequest,
            "Anna was accepted to the group",
        ),
        (
            BOT,
            BOT,
            A::WebViewDataSentMe {
                text: "Order".to_owned(),
                data: String::new(),
            },
            "Empty Message",
        ),
        (
            BOT,
            ME,
            A::WebViewDataSent {
                text: "Order".to_owned(),
            },
            "Data from the \"Order\" button was transferred to the bot.",
        ),
        (
            ANNA,
            ANNA,
            A::GiftPremium {
                currency: "EUR".to_owned(),
                amount: 1199,
                days: 90,
                crypto_currency: None,
                crypto_amount: None,
                message: None,
            },
            "Anna sent you a gift for 11,99 €",
        ),
        (
            GROUP,
            ANNA,
            A::TopicCreate {
                title: "hi".to_owned(),
                icon_color: 0,
                icon_emoji_id: None,
                title_missing: false,
            },
            "The topic \"hi\" was created",
        ),
        (
            GROUP,
            ANNA,
            edit(Some("Routes"), None, None, None),
            "Anna renamed the topic to \"Routes\"",
        ),
        (
            GROUP,
            ANNA,
            edit(None, Some(0), None, None),
            "Anna removed the topic icon",
        ),
        (
            GROUP,
            ANNA,
            edit(None, None, Some(true), None),
            "Anna closed the topic",
        ),
        (
            GROUP,
            ANNA,
            edit(None, None, Some(false), None),
            "Anna reopened the topic",
        ),
        (
            GROUP,
            ANNA,
            edit(None, None, None, Some(true)),
            "Topic hidden",
        ),
        (
            GROUP,
            ANNA,
            edit(None, None, None, Some(false)),
            "Topic unhidden",
        ),
        (
            ANNA,
            ANNA,
            A::SuggestProfilePhoto {
                photo: None,
                is_video: false,
            },
            "Anna suggests this photo for your Telegram profile.",
        ),
        (
            BOT,
            ME,
            A::RequestedPeer {
                button_id: 1,
                peers: vec![GROUP, ANNA],
            },
            "You shared Hikers and Anna with Helper",
        ),
        (
            ANNA,
            ME,
            A::SetChatWallPaper {
                same: false,
                for_both: true,
                wallpaper_id: WallPaperId(1),
            },
            "You set a new wallpaper for Anna and you.",
        ),
        (
            ANNA,
            ANNA,
            A::SetChatWallPaper {
                same: true,
                for_both: false,
                wallpaper_id: WallPaperId(1),
            },
            "Anna set the same wallpaper for this chat",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            A::GiftCode {
                via_giveaway: true,
                unclaimed: false,
                boost_peer: Some(NEWS),
                days: 90,
                slug: String::new(),
                currency: None,
                amount: None,
                message: None,
            },
            "You won a prize in a giveaway organized by News.",
        ),
        (
            NEWS,
            NEWS,
            A::GiveawayLaunch { stars: None },
            "News just started a giveaway of Telegram Premium subscriptions for its followers.",
        ),
        (
            GROUP,
            ANNA,
            A::GiveawayLaunch { stars: Some(5000) },
            "Anna just started a giveaway of 5,000 Stars to its members.",
        ),
        (
            NEWS,
            NEWS,
            A::GiveawayResults {
                stars: false,
                winners_count: 0,
                unclaimed_count: 3,
            },
            "No winners of the giveaway could be selected.",
        ),
        (
            GROUP,
            ANNA,
            A::BoostApply { boosts: 3 },
            "Anna boosted the group 3 times",
        ),
        (
            BOT,
            BOT,
            A::RequestedPeerSentMe {
                button_id: 1,
                peers: vec![ANNA],
            },
            "",
        ),
        (
            BOT,
            BOT,
            A::PaymentRefunded {
                peer: BOT,
                currency: "XTR".to_owned(),
                total_amount: 50,
                payload: None,
            },
            "Helper refunded ⭐50",
        ),
        (
            ANNA,
            ME,
            A::GiftStars {
                currency: "USD".to_owned(),
                amount: 199,
                stars: 100,
                crypto_currency: None,
                crypto_amount: None,
                transaction_id: None,
            },
            "You sent a gift for $1.99",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            A::PrizeStars {
                unclaimed: true,
                stars: 10,
                transaction_id: String::new(),
                boost_peer: NEWS,
                giveaway_msg_id: MsgId(1),
            },
            "You have an unclaimed prize from a giveaway by News.",
        ),
        (
            ANNA,
            ANNA,
            star_gift(None, None, false),
            "Anna sent you a gift for 125 Stars",
        ),
        (
            ANNA,
            ANNA,
            star_gift(None, None, true),
            "Anna sent an upgrade worth 25 Stars for your gift.",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            star_gift(Some(ANNA), Some(NEWS), false),
            "Anna sent a gift to News for 125 Stars",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            star_gift(None, None, false),
            "Unknown user sent you a gift for 125 Stars",
        ),
        (
            ANNA,
            ANNA,
            unique_gift(true, None, false),
            "Anna turned the gift from you into a unique collectible",
        ),
        (
            ANNA,
            ME,
            unique_gift(false, None, false),
            "You transferred a gift to Anna",
        ),
        (
            ANNA,
            ANNA,
            unique_gift(false, Some(stars(300)), true),
            "Anna sold you a gift for 300 Stars",
        ),
        (
            ANNA,
            ANNA,
            A::PaidMessagesRefunded {
                count: 1,
                stars: 20,
            },
            "Anna refunded 20 Stars to you",
        ),
        (
            GROUP,
            GROUP,
            A::PaidMessagesPrice {
                stars: 0,
                broadcast_messages_allowed: false,
            },
            "Messages are now free in this group.",
        ),
        (
            NEWS,
            NEWS,
            A::PaidMessagesPrice {
                stars: 10,
                broadcast_messages_allowed: true,
            },
            "Channel allows Direct Messages for 10 Stars each.",
        ),
        (
            ANNA,
            ANNA,
            conference(false, false, None),
            "Group call invitation",
        ),
        (
            GROUP,
            ANNA,
            A::TodoCompletions {
                completed: vec![1, 2],
                incompleted: Vec::new(),
            },
            "Anna marked 2 tasks as done.",
        ),
        (
            GROUP,
            ME,
            A::TodoAppendTasks {
                list: vec![TodoItemData {
                    id: 4,
                    title: TextWithEntities::plain("Tent"),
                }],
            },
            "You added \"Tent\" to the list.",
        ),
        (NEWS, ANNA, decision(true, false), "The post was rejected."),
        (NEWS, ANNA, decision(false, true), "Transaction failed."),
        (NEWS, ANNA, decision(false, false), "Agreement reached!"),
        (
            NEWS,
            NEWS,
            A::SuggestedPostSuccess { price: stars(1) },
            "News has received 1 Star for publishing post.",
        ),
        (
            NEWS,
            NEWS,
            A::SuggestedPostRefund {
                payer_initiated: true,
            },
            "User refunded the Stars so that post was deleted.",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            A::GiftTon {
                currency: "USD".to_owned(),
                amount: 500,
                crypto_currency: "TON".to_owned(),
                crypto_amount: 1,
                transaction_id: None,
            },
            "Unknown user sent you a gift for $5.00",
        ),
        (
            ANNA,
            ME,
            A::SuggestBirthday {
                birthday: Birthday {
                    day: 2,
                    month: 3,
                    year: 0,
                },
            },
            "You suggest Anna add a date of birth:",
        ),
        (
            ANNA,
            ME,
            A::StarGiftPurchaseOffer {
                gift_id: 1,
                name: cake(),
                price: stars(500),
                expires_at: NOW,
                accepted: false,
                declined: false,
            },
            "You offered 500 Stars for Cake #1234.",
        ),
        (
            ANNA,
            ANNA,
            A::StarGiftPurchaseOfferDeclined {
                gift_id: 1,
                name: cake(),
                price: stars(500),
                expired: false,
            },
            "Anna rejected your offer to buy Cake #1234 for 500 Stars.",
        ),
        (
            ANNA,
            ANNA,
            onchain(false, false, false),
            "You were offered 2.5 Grams for Cake #1,234.",
        ),
        (
            ANNA,
            ANNA,
            onchain(true, false, true),
            "You offered 2.5 Grams for Cake #1,234. The offer has expired.",
        ),
        (
            ANNA,
            ANNA,
            onchain(false, true, false),
            "You sold Cake #1,234 for 2.5 Grams.",
        ),
        (
            BOT,
            BOT,
            A::BotInvite { inviter_id: anna },
            "Anna invited you to this bot.",
        ),
        (
            GROUP,
            ANNA,
            A::NewCreatorPending {
                new_creator_id: boris,
            },
            "Boris will become the new main admin in 7 days if Anna does not return.",
        ),
        (
            GROUP,
            ANNA,
            A::ChangeCreator {
                new_creator_id: boris,
            },
            "Anna made Boris the new main admin of the group.",
        ),
        (
            ANNA,
            ANNA,
            A::NoForwardsToggle {
                prev_value: false,
                new_value: true,
            },
            "Anna disabled sharing in this chat",
        ),
        (
            ANNA,
            ANNA,
            A::NoForwardsToggle {
                prev_value: true,
                new_value: true,
            },
            "Sharing in this chat is still disabled",
        ),
        (
            ANNA,
            ANNA,
            A::NoForwardsRequest {
                expired: false,
                prev_value: true,
                new_value: false,
            },
            "Anna would like to enable sharing in this chat, which includes:",
        ),
        (
            GROUP,
            ANNA,
            A::PollAppendAnswer {
                answer: answer("Lake"),
            },
            "Anna added \"Lake\" to the poll.",
        ),
        (
            GROUP,
            ME,
            A::PollDeleteAnswer {
                answer: answer("Lake"),
            },
            "You removed \"Lake\" from the poll.",
        ),
        (
            ANNA,
            ANNA,
            A::ManagedBotCreated {
                bot_id: UserId(1003),
            },
            "Anna created a bot Helper.",
        ),
        (
            GROUP,
            ANNA,
            A::ChangeCommunity {
                community_id: Some(COMMUNITY),
            },
            "Anna added this group to the Outdoors community.",
        ),
        (
            NEWS,
            NEWS,
            A::ChangeCommunity { community_id: None },
            "This channel was removed from the community.",
        ),
        (
            GROUP,
            ANNA,
            A::ChatJoinedViaCommunity {
                community_id: COMMUNITY,
            },
            "Anna joined the group via the Outdoors community",
        ),
        (
            ANNA,
            ANNA,
            A::GramTransfer {
                amount: 1_000_000_000,
                peer_address: String::new(),
                transaction_id: String::new(),
                comment: Some("for lunch".to_owned()),
                comment_encrypted: false,
            },
            "Anna sent you 1 Gram: for lunch",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            ton_connect(i32::MAX, false, "signData"),
            "Shop asks you to sign data",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            ton_connect(1, false, "signData"),
            "The request from Shop has expired",
        ),
        (
            TELEGRAM,
            TELEGRAM,
            ton_connect(1, true, "signData"),
            "The request from Shop was accepted",
        ),
        (
            ANNA,
            ANNA,
            A::NoPaidMessagesTokenUsed,
            "Anna started a chat via your free messages link",
        ),
    ]
}

/// Constructors of `MessageAction` in `schema/api.tl`.
const KINDS: usize = 74;

#[test]
fn every_kind_of_service_message_has_the_text_of_telegram_desktop() {
    let s = session();
    let mut kinds = HashSet::new();
    let mut wrong = Vec::new();
    for (chat, from, action, expected) in all_kinds() {
        kinds.insert(std::mem::discriminant(&action));
        let mut msg = message(chat, from, action.clone());
        if matches!(action, A::NoForwardsRequest { .. }) {
            // One that is older has expired, see below.
            msg.date = crate::convert::now_unix_i32();
        }
        if matches!(action, A::TopicEdit { .. }) {
            // Without a topic it is about "General", see below.
            msg.reply_to = Some(ReplyInfo {
                reply_to_msg_id: Some(MsgId(3)),
                forum_topic: true,
                ..ReplyInfo::default()
            });
        }
        let text = service_text(&s, &msg, &action);
        if text != expected {
            wrong.push(format!("{action:?}\n  is   {text:?}\n  want {expected:?}"));
        }
        // What has no text is not drawn at all, everything else is.
        assert_eq!(displays_nothing(&msg), expected.is_empty(), "{action:?}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A video chat that is planned has the time in its text, see below.
    assert_eq!(kinds.len() + 1, KINDS, "a kind is not in the list");
}

/// `HistoryItem::fromLinkText`: the name is isolated, whatever sentence it is in.
#[test]
fn a_name_does_not_turn_the_sentence_around() {
    let mut s = session();
    let mut user = User::new(UserId(1002), false);
    user.set_name("Anna\u{202E}", "", "", "");
    s.upsert_user(user, PeerUpdateFlags::all());
    let action = A::ChatEditTitle {
        title: "שלום".to_owned(),
    };
    let text = service_text(&s, &message(GROUP, ANNA, action.clone()), &action);
    assert!(
        text.starts_with("\u{2068}Anna\u{202E}\u{2069} "),
        "{text:?}"
    );
    assert!(text.contains("\u{2068}שלום\u{2069}"), "{text:?}");
}

#[test]
fn a_planned_video_chat_says_when_it_starts() {
    let s = session();
    let at = crate::convert::now_unix_i32();
    let action = A::GroupCallScheduled {
        call_id: CallId(1),
        schedule_date: at,
    };
    let text = service_text(&s, &message(GROUP, ANNA, action.clone()), &action);
    let time = crate::convert::format_short_time(at);
    assert_eq!(
        text,
        format!("Anna scheduled a video chat for today at {time}")
    );
}

fn shown(s: &Session, msg: &Message) -> String {
    let shown = message_to_history_message(s, msg);
    let service = shown.service.expect("a service message");
    service.display_text(&shown.sender_name)
}

#[test]
fn a_new_topic_is_named_in_the_chat_and_in_the_chat_list() {
    let mut s = session();
    let msg = message(
        GROUP,
        ANNA,
        A::TopicCreate {
            title: "hi".to_owned(),
            icon_color: 0x6F_B9F0,
            icon_emoji_id: None,
            title_missing: false,
        },
    );
    assert_eq!(shown(&s, &msg), "The topic \"hi\" was created");
    s.insert_message(msg);
    let all = DialogListQuery::Filter(FilterId::ALL);
    let row = dialog_item_from_session(&s, GROUP, all, NOW).expect("row");
    assert_eq!(row.last_message, "The topic \"hi\" was created");
}

#[test]
fn a_change_of_a_topic_names_it_in_the_chat_only() {
    let mut s = session();
    s.ensure_forum(GROUP).ensure_topic(MsgId(3)).title = "Routes".to_owned();
    let mut msg = message(GROUP, ANNA, edit(None, None, Some(true), None));
    msg.reply_to = Some(ReplyInfo {
        reply_to_msg_id: Some(MsgId(3)),
        forum_topic: true,
        ..ReplyInfo::default()
    });
    assert_eq!(shown(&s, &msg), "Anna closed \"Routes\"");
    let action = msg.service_action().expect("action").clone();
    assert_eq!(service_text(&s, &msg, &action), "Anna closed the topic");
}

#[test]
fn a_decision_about_a_suggested_post_shows_its_card() {
    let mut s = session();
    let mut direct = Channel::new(ChannelId(53));
    direct.common.name = "News".to_owned();
    direct.flags |= ChannelFlags::MEGAGROUP | ChannelFlags::MONOFORUM;
    s.upsert_channel(direct, PeerUpdateFlags::all());
    let chat = PeerId::from_channel(ChannelId(53));
    let card = |rejected, comment: Option<&str>, price| {
        let action = A::SuggestedPostApproval {
            rejected,
            balance_too_low: false,
            reject_comment: comment.map(str::to_owned),
            schedule_date: Some(NOW),
            price,
        };
        shown(&s, &message(chat, ANNA, action))
    };
    let agreed = card(false, None, Some(stars(250)));
    assert!(agreed.contains("Agreement reached!\n"), "{agreed}");
    assert!(
        agreed.contains("You have been charged 250 Stars."),
        "{agreed}"
    );
    let refused = card(true, Some("too long"), None);
    assert!(refused.ends_with("rejected the message with the comment.\n\"too long\""));
}

fn said(s: &Session, msg: &Message) -> String {
    let action = msg.service_action().expect("an action").clone();
    service_text(s, msg, &action)
}

fn about(chat: PeerId, action: A, target: i64) -> Message {
    let mut msg = message(chat, ANNA, action);
    msg.reply_to = Some(ReplyInfo {
        reply_to_msg_id: Some(MsgId(target)),
        ..ReplyInfo::default()
    });
    msg
}

#[test]
fn a_text_about_a_deleted_message_does_not_wait_for_it() {
    let mut s = session();
    let pin = about(GROUP, A::PinMessage, 3);
    let score = about(
        GROUP,
        A::GameScore {
            game_id: GameId(1),
            score: 7,
        },
        3,
    );
    let loading = tg_lang::tr::lng_contacts_loading();
    assert_eq!(said(&s, &pin), format!("Anna pinned {loading}"));
    s.insert_message(Message::new_text(
        GROUP,
        MsgId(3),
        Some(ANNA),
        NOW,
        TextWithEntities::plain("hello"),
    ));
    assert_eq!(said(&s, &pin), "Anna pinned \"hello\"");
    s.delete_messages(GROUP, &[MsgId(3)]);
    assert_eq!(said(&s, &pin), "Anna pinned a deleted message");
    assert_eq!(said(&s, &score), "Anna scored 7");
}

#[test]
fn a_pinned_text_is_cut_as_telegram_desktop_counts() {
    let mut s = session();
    let pin = about(GROUP, A::PinMessage, 3);
    // Each of these is two units of UTF-16.
    let text = "\u{1F600}".repeat(12);
    s.insert_message(Message::new_text(
        GROUP,
        MsgId(3),
        Some(ANNA),
        NOW,
        TextWithEntities::plain(&text),
    ));
    let cut = format!("Anna pinned \"{}\u{2026}\"", "\u{1F600}".repeat(8));
    assert_eq!(said(&s, &pin), cut);
    assert_eq!(shown(&s, &pin), cut);
}

#[test]
fn a_pinned_checklist_has_its_title() {
    let mut s = session();
    let list = tg_data::MessageMedia::TodoList(Box::new(tg_data::TodoListData {
        title: TextWithEntities::plain("Trip"),
        ..Default::default()
    }));
    let mut msg = Message::new_text(
        GROUP,
        MsgId(3),
        Some(ANNA),
        NOW,
        TextWithEntities::default(),
    );
    msg.content = tg_data::MessageContent::Regular {
        text: TextWithEntities::default(),
        media: list,
    };
    s.insert_message(msg);
    let pin = about(GROUP, A::PinMessage, 3);
    assert_eq!(said(&s, &pin), "Anna pinned \u{AB}Trip\u{BB}");
}

#[test]
fn a_request_to_share_ends_after_a_day() {
    let s = session();
    let ask = || {
        message(
            ANNA,
            ANNA,
            A::NoForwardsRequest {
                expired: false,
                prev_value: true,
                new_value: false,
            },
        )
    };
    let gone = tg_lang::tr::lng_action_no_forwards_request_expired();
    assert_eq!(said(&s, &ask()), gone);
    assert_eq!(shown(&s, &ask()), gone);
    let mut today = ask();
    today.date = crate::convert::now_unix_i32() - 3_600;
    assert_ne!(said(&s, &today), gone);
}

#[test]
fn many_grams_have_separators() {
    let s = session();
    let transfer = |amount| {
        let action = all_kinds()
            .into_iter()
            .find_map(|(_, _, action, _)| match action {
                A::GramTransfer { .. } => Some(action),
                _ => None,
            });
        let mut action = action.expect("a transfer");
        if let A::GramTransfer { amount: of, .. } = &mut action {
            *of = amount;
        }
        said(&s, &message(ANNA, ANNA, action))
    };
    let many = transfer(1_500_000_000_000);
    assert!(many.contains("1,500 Gram"), "{many}");
    let part = transfer(12_345_500_000_000);
    assert!(part.contains("12,345.5 Gram"), "{part}");
}

#[test]
fn a_request_of_an_app_can_be_reviewed_in_the_chat_only() {
    let s = session();
    let ask = |topic| message(TELEGRAM, TELEGRAM, ton_connect(i32::MAX, false, topic));
    let (send, sign) = (ask("sendTransaction"), ask("signData"));
    let plain = said(&s, &send);
    assert!(!plain.contains("review"), "{plain}");
    let review = shown(&s, &send);
    assert!(
        review.starts_with(&plain) && review.contains("review"),
        "{review}"
    );
    assert_eq!(shown(&s, &sign), said(&s, &sign), "nothing to review");

    let mut tricky = ton_connect(i32::MAX, false, "signData");
    if let A::WalletTonConnectRequest { dapp_name, .. } = &mut tricky {
        *dapp_name = Some(format!("Sh\u{202E}op\n{}", "x".repeat(200)));
    }
    let text = said(&s, &message(TELEGRAM, TELEGRAM, tricky));
    assert!(!text.contains(['\u{202E}', '\n']), "{text:?}");
    assert!(text.chars().count() < 100, "{text:?}");
}

#[test]
fn general_and_topics_that_are_not_here_have_a_name() {
    let mut s = session();
    let renamed = message(GROUP, ANNA, edit(Some("News"), None, None, None));
    assert_eq!(said(&s, &renamed), "Anna renamed the topic to \"# News\"");
    let mut closed = message(GROUP, ANNA, edit(None, None, Some(true), None));
    closed.reply_to = Some(ReplyInfo {
        reply_to_msg_id: Some(MsgId(3)),
        forum_topic: true,
        ..ReplyInfo::default()
    });
    s.ensure_forum(GROUP);
    let loading = tg_lang::tr::lng_profile_loading();
    assert_eq!(shown(&s, &closed), format!("Anna closed \"{loading}\""));
    s.ensure_forum(GROUP).ensure_topic(MsgId(3));
    s.delete_forum_topic(GROUP, MsgId(3), false);
    let deleted = tg_lang::tr::lng_deleted_message();
    assert_eq!(shown(&s, &closed), format!("Anna closed \"{deleted}\""));
}

#[test]
fn an_app_the_server_does_not_describe_is_no_website() {
    use tg_tl::{enums as tl_enums, types as tl_types};
    let action = tl_enums::MessageAction::BotAllowed(tl_types::MessageActionBotAllowed {
        attach_menu: false,
        from_request: false,
        domain: None,
        app: Some(tl_enums::BotApp::NotModified),
    });
    let action = tg_api::convert::message_action_from_tl(&action);
    let text = said(&session(), &message(BOT, BOT, action));
    assert_eq!(
        text,
        "You allowed this bot to message you when you opened App."
    );
}

/// The person manages News: its direct messages tell who paid, not "you".
#[test]
fn who_manages_a_channel_reads_whose_stars_they_were() {
    let mut s = session();
    let mut news = Channel::new(ChannelId(51));
    news.common.name = "News".to_owned();
    news.flags |= ChannelFlags::BROADCAST | ChannelFlags::CREATOR;
    s.upsert_channel(news, PeerUpdateFlags::all());
    let mut direct = Channel::new(ChannelId(53));
    direct.common.name = "News".to_owned();
    direct.flags |= ChannelFlags::MEGAGROUP | ChannelFlags::MONOFORUM;
    direct.monoforum_link = Some(ChannelId(51));
    s.upsert_channel(direct, PeerUpdateFlags::all());
    let chat = PeerId::from_channel(ChannelId(53));
    let mut approval = message(
        chat,
        NEWS,
        A::SuggestedPostApproval {
            rejected: false,
            balance_too_low: false,
            reject_comment: None,
            schedule_date: None,
            price: Some(stars(250)),
        },
    );
    approval.saved_peer_id = Some(ANNA);
    let card = shown(&s, &approval);
    assert!(card.contains("Anna has been charged 250 Stars."), "{card}");
    let mut refund = message(chat, NEWS, A::PaidMessagesRefunded { count: 1, stars: 5 });
    refund.saved_peer_id = Some(ANNA);
    assert_eq!(said(&s, &refund), "You refunded 5 Stars to Anna");
}

#[test]
fn cards_call_a_person_by_the_first_name() {
    let mut s = session();
    let mut anna = User::new(UserId(1002), false);
    anna.set_name("Anna", "Smith", "", "");
    s.upsert_user(anna, PeerUpdateFlags::all());
    let action = A::SuggestProfilePhoto {
        photo: None,
        is_video: false,
    };
    let card = message_to_history_message(&s, &message(ANNA, ANNA, action));
    assert_eq!(card.extra.service_name.as_deref(), Some("Anna"));
}

#[test]
fn a_notification_about_a_service_message_has_the_whole_sentence_once() {
    let mut s = session();
    s.insert_message(Message::new_text(
        GROUP,
        MsgId(3),
        Some(ANNA),
        NOW,
        TextWithEntities::plain("hello"),
    ));
    let pin = about(GROUP, A::PinMessage, 3);
    let notification = crate::convert::message_to_incoming_notification(&s, &pin, 1);
    assert!(notification.is_service);
    assert_eq!(notification.text, "Anna pinned \"hello\"");
}

/// The names are links to the people, in the order of the language, and the text is the same as
/// without them.
#[test]
fn the_names_in_a_service_message_are_links() {
    use tg_app_core::history::backend::ServiceLinkTarget;

    let s = session();
    let action = A::ChatAddUser {
        users: vec![UserId(1003)],
    };
    let msg = message(GROUP, ANNA, action.clone());
    let (text, links) = crate::service_texts::service_text_with_links(&s, &msg, &action);
    assert_eq!(text, service_text(&s, &msg, &action));
    let links = links.into_iter().map(|link| {
        let chars = text.chars().skip(link.chars.start);
        (
            chars.take(link.chars.len()).collect::<String>(),
            link.target,
        )
    });
    let links: Vec<_> = links.collect();
    let of = |peer: PeerId| {
        let name = s.peer(peer).expect("a person").name().to_owned();
        let target = ServiceLinkTarget::Peer(crate::convert::from_data_peer(peer));
        (name, target)
    };
    assert_eq!(links, [of(ANNA), of(BOT)]);
}
