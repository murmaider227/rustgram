//! The text of every service message (`HistoryItem::setServiceMessageByAction` and the
//! `prepare*Text` functions in `history/history_item.cpp`, `MediaCall::Text` in
//! `data/data_media_types.cpp`, `PrepareGiftOnchainOfferText` in
//! `history/history_gift_onchain_offer.cpp`).
//!
//! The chat list, notifications, replies and the list of topics show [`service_text`]. The chat
//! itself shows the same, but names the topic where the message is about one, see
//! [`topic_text_in_chat`] (`Element::contextDependentServiceText`).

use tg_app_core::history::backend::{ServiceLink, ServiceLinkTarget};
use tg_data::{
    ChannelId, FullMsgId, Message, MessageContent, MessageMedia, Peer, PeerId, ServiceAction,
    Session, StarsAmount, TodoItemData, UniqueGiftName, UserId,
};
use tg_lang::tr;

use crate::convert::{format_short_time, from_data_peer, now_unix_i32, unix_to_local_datetime};
use crate::preview_text::{
    call_text, duration_words, is_broadcast_peer, peer_real_name, peer_short_name, pinned_text,
};

const NANOS_IN_ONE: i64 = 1_000_000_000;
/// `ForumTopic::kGeneralId`.
const GENERAL_TOPIC: i64 = 1;

/// Who sent the message, and where.
struct Context<'a> {
    session: &'a Session,
    msg: &'a Message,
    from_id: PeerId,
    /// `fromLinkText`.
    from: String,
    /// `_from->isSelf()`.
    from_self: bool,
    is_post: bool,
    /// Whom the names in the text are of, when somebody asks for links; see [`Marks`].
    marks: Option<Marks>,
}

/// The names in a text are put between two signs of a private range while the phrases of the
/// language are filled in: the first sign says which peer it is.
type Marks = std::cell::RefCell<Vec<PeerId>>;

const FIRST_MARK: u32 = 0xF_0000;
const LAST_MARK: u32 = 0xF_FFF0;
const MARK_END: char = '\u{FFFF1}';

fn marked(marks: Option<&Marks>, peer: PeerId, name: String) -> String {
    let Some(marks) = marks.filter(|_| !name.is_empty()) else {
        return name;
    };
    let mut marks = marks.borrow_mut();
    let number = u32::try_from(marks.len()).unwrap_or(u32::MAX);
    let mark = FIRST_MARK
        .checked_add(number)
        .filter(|mark| *mark < LAST_MARK);
    let Some(mark) = mark.and_then(char::from_u32) else {
        return name;
    };
    marks.push(peer);
    format!("{mark}{name}{MARK_END}")
}

/// Takes the signs of [`marked`] out of `text`.
fn links_of(text: &str, peers: &[PeerId]) -> (String, Vec<ServiceLink>) {
    let mut plain = String::with_capacity(text.len());
    let (mut links, mut open) = (Vec::new(), None);
    let mut at = 0;
    for c in text.chars() {
        if c == MARK_END {
            if let Some((start, peer)) = open.take() {
                links.push(ServiceLink {
                    chars: start..at,
                    target: ServiceLinkTarget::Peer(from_data_peer(peer)),
                });
            }
        } else if (FIRST_MARK..LAST_MARK).contains(&u32::from(c)) {
            let number = usize::try_from(u32::from(c) - FIRST_MARK).unwrap_or(usize::MAX);
            open = peers.get(number).map(|peer| (at, *peer));
        } else {
            plain.push(c);
            at += 1;
        }
    }
    (plain, links)
}

/// The text of `action`; empty where Telegram Desktop shows nothing (`PrepareEmptyText`).
#[must_use]
pub fn service_text(session: &Session, msg: &Message, action: &ServiceAction) -> String {
    Context::new(session, msg, None).text(action)
}

/// [`service_text`] with the names in it as links to the profiles.
#[must_use]
pub fn service_text_with_links(
    session: &Session,
    msg: &Message,
    action: &ServiceAction,
) -> (String, Vec<ServiceLink>) {
    let cx = Context::new(session, msg, Some(Marks::default()));
    let text = cx.text(action);
    let peers = cx.marks.map(Marks::into_inner).unwrap_or_default();
    links_of(&text, &peers)
}

/// Whether `action` has no text at all and is drawn as nothing.
#[must_use]
pub fn is_silent(action: &ServiceAction) -> bool {
    matches!(
        action,
        ServiceAction::HistoryClear
            | ServiceAction::ChatMigrateTo { .. }
            | ServiceAction::ChannelMigrateFrom { .. }
            | ServiceAction::RequestedPeerSentMe { .. }
            | ServiceAction::StarGiftPurchaseOffer { name: None, .. }
            | ServiceAction::StarGiftPurchaseOfferDeclined { name: None, .. }
            | ServiceAction::StarGiftOnchainOffer { name: None, .. }
    )
}

/// What the chat shows for a change of a topic, with the name of the topic; its own list shows
/// [`service_text`]. `None`: both show the same (`Element::contextDependentServiceText`).
#[must_use]
pub fn topic_text_in_chat(
    session: &Session,
    msg: &Message,
    action: &ServiceAction,
) -> Option<String> {
    let ServiceAction::TopicEdit { closed, hidden, .. } = action else {
        return None;
    };
    // A bot has threads and no topics that could be closed or hidden.
    msg.peer_id.to_channel()?;
    let root = topic_root_of(msg);
    // A group without topics (any more) has no name for it.
    let forum = session.forum(msg.peer_id)?;
    let topic = match forum.topic(root) {
        Some(topic) => topic_title(root, &topic.title),
        None if forum.deleted_topics.contains(&root) => tr::lng_deleted_message(),
        None => tr::lng_profile_loading(),
    };
    let from = peer_real_name(session, msg.from_id.unwrap_or(msg.peer_id));
    match (closed, hidden) {
        (Some(true), _) => Some(tr::lng_action_topic_closed_by(&from, &topic)),
        (Some(false), _) => Some(tr::lng_action_topic_reopened_by(&from, &topic)),
        (None, Some(true)) => Some(tr::lng_action_topic_hidden(&topic)),
        (None, Some(false)) => Some(tr::lng_action_topic_unhidden(&topic)),
        (None, None) => None,
    }
}

/// The topic a change is about (`HistoryItem::topicRootId`).
fn topic_root_of(msg: &Message) -> tg_data::MsgId {
    let root = msg.topic_root_id().or_else(|| {
        let reply = msg.reply_to.as_ref()?;
        reply.top_msg_id.or(reply.reply_to_msg_id)
    });
    root.unwrap_or(tg_data::MsgId(GENERAL_TOPIC))
}

/// How the card of `msg` calls the other side; `None`: the message has no such card.
#[must_use]
pub fn card_name(session: &Session, msg: &Message) -> Option<String> {
    let from = msg.from_id.unwrap_or(msg.peer_id);
    let other = if from == session.self_peer_id() {
        msg.peer_id
    } else {
        from
    };
    match msg.service_action()? {
        // `history_view_birthday_suggestion.cpp`, `history_view_no_forwards_request.cpp`.
        ServiceAction::SuggestBirthday { .. } | ServiceAction::NoForwardsRequest { .. } => {
            Some(peer_short_name(session, other))
        }
        ServiceAction::SuggestProfilePhoto { .. } => {
            let user = session.peer(other).and_then(Peer::as_user);
            let first = user.map(|user| user.first_name.clone());
            first.filter(|name| !name.is_empty())
        }
        _ => None,
    }
}

/// Whether the text of `action` tells of another message, which has to be here for it
/// (`HistoryItem::resolveDependent`).
#[must_use]
pub fn is_about_a_message(action: &ServiceAction) -> bool {
    matches!(
        action,
        ServiceAction::PinMessage
            | ServiceAction::GameScore { .. }
            | ServiceAction::PaymentSent { .. }
            | ServiceAction::TodoCompletions { .. }
    )
}

/// The card of a decision about a suggested post, as text (`GenerateSuggestDecisionMedia`).
/// `None` outside of the direct messages of a channel.
#[must_use]
pub fn suggest_decision_text(session: &Session, msg: &Message) -> Option<String> {
    let Some(ServiceAction::SuggestedPostApproval {
        rejected,
        balance_too_low,
        reject_comment,
        schedule_date,
        price,
    }) = msg.service_action()
    else {
        return None;
    };
    let direct = session.peer(msg.peer_id)?.as_channel()?;
    if !direct.is_monoforum() {
        return None;
    }
    // The chat of direct messages has the name of its channel.
    let channel = peer_real_name(session, msg.peer_id);
    // `sublistPeer->isSelf()`: who does not manage the channel sees the own messages only.
    let person = person_of(session, msg);
    let mine = !manages_direct_messages(session, direct) || person == session.self_peer_id();
    let short = peer_short_name(session, person);
    let price = price.filter(|price| price.amount != 0 || price.nanos != 0);
    let ton = price.is_some_and(|price| price.is_ton);
    if *balance_too_low {
        let text = match (mine, ton) {
            (true, true) => tr::lng_suggest_action_your_not_enough_ton(),
            (true, false) => tr::lng_suggest_action_your_not_enough_stars(),
            (false, true) => tr::lng_suggest_action_his_not_enough_ton(),
            (false, false) => tr::lng_suggest_action_his_not_enough_stars(),
        };
        return Some(plain(&format!("\u{26A0}\u{FE0F} {text}")));
    }
    if *rejected {
        let comment = reject_comment.as_deref().filter(|text| !text.is_empty());
        return Some(match comment {
            Some(comment) => format!(
                "\u{274C} {}\n\"{comment}\"",
                tr::lng_suggest_action_declined_reason(&channel)
            ),
            None => format!("\u{274C} {}", tr::lng_suggest_action_declined(&channel)),
        });
    }
    let mut lines = vec![format!("\u{1F91D} {}", tr::lng_suggest_action_agreement())];
    if let Some(date) = schedule_date.filter(|date| *date > 0) {
        let when = crate::convert::format_date_time(date);
        let line = tr::lng_suggest_action_agree_date(&channel, &when);
        lines.push(format!("\u{1F4C6} {line}"));
    }
    if let Some(price) = price {
        let count = tg_lang::PluralCount::decimal(amount_value(&price));
        let charged = match (mine, ton) {
            (true, true) => tr::lng_suggest_action_your_charged_ton(count),
            (true, false) => tr::lng_suggest_action_your_charged_stars(count),
            (false, true) => tr::lng_suggest_action_his_charged_ton(count, &short),
            (false, false) => tr::lng_suggest_action_his_charged_stars(count, &short),
        };
        lines.push(format!("\u{1F4B0} {charged}"));
        let (receives, removed) = if ton {
            (
                tr::lng_suggest_action_agree_receive_ton(&channel),
                tr::lng_suggest_action_agree_removed_ton(&channel),
            )
        } else {
            (
                tr::lng_suggest_action_agree_receive_stars(&channel),
                tr::lng_suggest_action_agree_removed_stars(&channel),
            )
        };
        lines.push(format!("\u{231B}\u{FE0F} {receives}"));
        lines.push(format!("\u{1F504} {removed}"));
    }
    Some(plain(&lines.join("\n")))
}

/// Whose direct messages `msg` is in (`HistoryItem::sublistPeerId`).
fn person_of(session: &Session, msg: &Message) -> PeerId {
    let from = msg.from_id.unwrap_or(msg.peer_id);
    msg.saved_peer_id.unwrap_or(if from == msg.peer_id {
        session.self_peer_id()
    } else {
        from
    })
}

/// `PeerData::amMonoforumAdmin`: the channel of these direct messages lets the person answer them.
fn manages_direct_messages(session: &Session, direct: &tg_data::Channel) -> bool {
    let channel = direct.monoforum_link.and_then(|id| session.channel(id));
    channel.is_some_and(tg_data::Channel::can_access_monoforum)
}

/// A request to enable sharing nobody answered ends after a day
/// (`no_forwards_request_expire_period` in `main/main_app_config.cpp`).
pub fn request_expired(msg: &Message, expired: bool) -> bool {
    const PERIOD: i32 = 86_400;
    expired || msg.date.saturating_add(PERIOD) <= now_unix_i32()
}

/// What the chat, and no list, adds to a request that can be looked at
/// (`TonConnectTopicReviewable`).
pub fn review_text(action: &ServiceAction, text: &str) -> Option<String> {
    let ServiceAction::WalletTonConnectRequest {
        expires,
        accepted,
        declined,
        topic,
        ..
    } = action
    else {
        return None;
    };
    let topic = topic.as_deref().unwrap_or("");
    let read_only = matches!(topic, "signData" | "signMessage" | "disconnect");
    let pending = !accepted && !declined && *expires > now_unix_i32();
    (pending && !read_only).then(|| tr::lng_action_ton_connect_review(text, "\u{203A}"))
}

/// The name an app gives itself, made harmless (`Sanitize` in `wallet/wallet_ton_connect.cpp`).
fn app_name(name: &str) -> String {
    const LIMIT: usize = 64;
    let hidden = |c: &char| matches!(*c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let line = crate::preview_text::one_line(name);
    let mut left = LIMIT;
    let cut = line.chars().filter(|c| !hidden(c)).take_while(|c| {
        let fits = c.len_utf16() <= left;
        left = left.saturating_sub(c.len_utf16());
        fits
    });
    cut.collect::<String>().trim().to_owned()
}

/// Without the marks for bold text: a service message is painted in one font.
fn plain(text: &str) -> String {
    text.replace("**", "")
}

/// `Data::ForumTopicIconWithTitle`, without the custom emoji.
fn topic_title(root: tg_data::MsgId, title: &str) -> String {
    if root.0 == GENERAL_TOPIC {
        format!("# {title}")
    } else {
        title.to_owned()
    }
}

/// `CreditsAmount::value`.
fn amount_value(amount: &StarsAmount) -> f64 {
    if amount.is_ton {
        amount.amount as f64 / NANOS_IN_ONE as f64
    } else {
        amount.amount as f64 + f64::from(amount.nanos) / NANOS_IN_ONE as f64
    }
}

/// `PrepareCreditsAmountText`.
fn credits_text(amount: &StarsAmount) -> String {
    let count = tg_lang::PluralCount::decimal(amount_value(amount));
    if amount.is_ton {
        tr::lng_action_gift_for_ton(count)
    } else {
        tr::lng_action_gift_for_stars(count)
    }
}

/// `AmountAndStarCurrency`.
fn money(amount: i64, currency: &str) -> String {
    if currency == tg_payments::currency::CREDITS_CURRENCY {
        let count = i64::try_from(amount.unsigned_abs()).unwrap_or(i64::MAX);
        return format!("\u{2B50}{}", tg_lang::format_count_decimal(count));
    }
    tg_payments::currency::fill_amount_and_currency(amount, currency, false)
}

/// `PrepareGramAmountText`.
fn gram_text(nanos: i64) -> String {
    // `FormatGramAmount`: the whole part has the separators of the language.
    let plain = tg_wallet::format_ton(nanos);
    let (whole, rest) = plain.split_at(plain.find('.').unwrap_or(plain.len()));
    let whole = whole
        .parse()
        .map_or_else(|_| whole.to_owned(), tg_lang::format_count_decimal);
    tr::lng_action_gram_transfer_amount(
        nanos as f64 / NANOS_IN_ONE as f64,
        &format!("{whole}{rest}"),
    )
}

/// `GiftDisplayNanos`: a long tail of digits that hardly counts is left out.
fn gift_nanos(nanos: i64) -> i64 {
    const FOUR_ZEROES: i64 = 10_000;
    let mut place = NANOS_IN_ONE;
    while place > FOUR_ZEROES {
        let tail = nanos % place;
        if nanos / place != 0 && tail.abs() < place / FOUR_ZEROES {
            return nanos - tail;
        }
        place /= 10;
    }
    nanos
}

/// `Data::UniqueGiftName`.
fn collectible(name: &UniqueGiftName) -> String {
    format!(
        "{} #{}",
        name.title,
        tg_lang::format_count_decimal(i64::from(name.number))
    )
}

/// The name of a collectible gift in offers and themes, where the number has no separators.
fn collectible_plain(name: &UniqueGiftName) -> String {
    format!("{} #{}", name.title, name.number)
}

/// `Ui::FormatTTL`.
fn ttl_text(period: i32) -> String {
    const DAY: i32 = 86_400;
    if period == 5 {
        "5 seconds".to_owned()
    } else if period < DAY {
        tr::lng_hours(period / 3600)
    } else if period < DAY * 7 {
        tr::lng_days(period / DAY)
    } else if period < DAY * 31 {
        let days = period / DAY;
        if period % 7 == 0 {
            tr::lng_weeks(days / 7)
        } else {
            format!("{} {}", tr::lng_weeks(days / 7), tr::lng_days(days % 7))
        }
    } else if period <= DAY * 31 * 11 {
        tr::lng_months(period / (DAY * 31))
    } else {
        tr::lng_years((f64::from(period) / f64::from(DAY * 365)).round())
    }
}

/// `names` joined by the phrases of the language: `and_one(so far, next)` between two of many,
/// `and_last(so far, last)` before the last.
fn joined(
    names: &[String],
    and_one: impl Fn(&str, &str) -> String,
    and_last: impl Fn(&str, &str) -> String,
) -> String {
    let mut text = names.first().cloned().unwrap_or_default();
    for (index, name) in names.iter().enumerate().skip(1) {
        text = if index + 1 == names.len() {
            and_last(&text, name)
        } else {
            and_one(&text, name)
        };
    }
    text
}

/// `ComposeTodoTasksList`: `None` when a name is not known.
fn tasks_text(count: usize, names: Option<Vec<String>>) -> String {
    let names = names.unwrap_or_default();
    if names.is_empty() {
        return tr::lng_action_todo_tasks_fallback(count);
    }
    let quoted: Vec<String> = names
        .iter()
        .map(|name| tr::lng_action_todo_task_quote(name))
        .collect();
    joined(
        &quoted,
        tr::lng_action_todo_tasks_and_one,
        tr::lng_action_todo_tasks_and_last,
    )
}

fn secure_value_text(kind: &str) -> String {
    match kind {
        "personal_details" => tr::lng_action_secure_personal_details(),
        "address" => tr::lng_action_secure_address(),
        "phone" => tr::lng_action_secure_phone(),
        "email" => tr::lng_action_secure_email(),
        "passport" | "driver_license" | "identity_card" | "internal_passport" => {
            tr::lng_action_secure_proof_of_identity()
        }
        _ => tr::lng_action_secure_proof_of_address(),
    }
}

/// The parts of `messageActionStarGift` its text is made of.
struct GiftText<'a> {
    stars: i64,
    from: Option<PeerId>,
    peer: Option<PeerId>,
    upgrade_stars: Option<i64>,
    prepaid_upgrade: bool,
    upgrade_separate: bool,
    auction_acquired: bool,
    message: &'a Message,
}

/// The parts of `messageActionStarGiftUnique` its text is made of.
struct UniqueGiftText<'a> {
    name: Option<&'a UniqueGiftName>,
    from: Option<PeerId>,
    peer: Option<PeerId>,
    resale: Option<&'a StarsAmount>,
    upgrade: bool,
    prepaid_upgrade: bool,
    assigned: bool,
    from_offer: bool,
    craft: bool,
}

impl<'a> Context<'a> {
    fn new(session: &'a Session, msg: &'a Message, marks: Option<Marks>) -> Self {
        let from_id = msg.from_id.unwrap_or(msg.peer_id);
        let name = peer_real_name(session, from_id);
        Self {
            session,
            msg,
            from_id,
            from: marked(marks.as_ref(), from_id, name),
            from_self: from_id == session.self_peer_id(),
            is_post: msg.is_post() || is_broadcast_peer(session, msg.peer_id),
            marks,
        }
    }
}

impl Context<'_> {
    fn name(&self, peer: PeerId) -> String {
        marked(
            self.marks.as_ref(),
            peer,
            peer_real_name(self.session, peer),
        )
    }

    fn short(&self, peer: PeerId) -> String {
        marked(
            self.marks.as_ref(),
            peer,
            peer_short_name(self.session, peer),
        )
    }

    fn user(&self, user: UserId) -> String {
        self.name(PeerId::from_user(user))
    }

    fn peer(&self) -> Option<&Peer> {
        self.session.peer(self.msg.peer_id)
    }

    /// `PeerData::isServiceUser`.
    fn is_service(peer: PeerId) -> bool {
        peer.is_user() && peer.bare() != 0 && peer.bare().is_multiple_of(1000)
    }

    /// The other side: the chat for what the current user sent, else who sent it.
    fn other(&self) -> PeerId {
        if self.from_self {
            self.msg.peer_id
        } else {
            self.from_id
        }
    }

    /// The first name of the other side, or its name.
    fn other_first(&self) -> String {
        let other = self.other();
        let first = self
            .session
            .peer(other)
            .and_then(Peer::as_user)
            .map(|user| user.first_name.clone())
            .filter(|name| !name.is_empty());
        first.unwrap_or_else(|| self.name(other))
    }

    fn is_monoforum(&self) -> bool {
        self.peer()
            .and_then(Peer::as_channel)
            .is_some_and(tg_data::Channel::is_monoforum)
    }

    fn is_broadcast(&self) -> bool {
        is_broadcast_peer(self.session, self.msg.peer_id)
    }

    fn is_megagroup(&self) -> bool {
        self.peer()
            .and_then(Peer::as_channel)
            .is_some_and(tg_data::Channel::is_megagroup)
    }

    /// The message this one is about, by the header of the reply
    /// (`HistoryServiceDependentData`).
    fn about(&self) -> Option<Result<&Message, ()>> {
        let reply = self.msg.reply_to.as_ref()?;
        let id = reply.reply_to_msg_id?;
        let peer = reply.reply_to_peer_id.unwrap_or(self.msg.peer_id);
        let id = FullMsgId::new(peer, id);
        // One that is deleted is as good as none (`updateServiceDependent`).
        (!self.session.is_missing(id)).then(|| self.session.message(id).ok_or(()))
    }

    fn about_media(&self) -> Option<&MessageMedia> {
        match &self.about()?.ok()?.content {
            MessageContent::Regular { media, .. } => Some(media),
            _ => None,
        }
    }

    fn community(&self, id: ChannelId) -> Option<String> {
        let peer = self.session.peer(PeerId::from_channel(id))?;
        Some(peer.name().to_owned()).filter(|name| !name.is_empty())
    }

    #[allow(clippy::too_many_lines)]
    fn text(&self, action: &ServiceAction) -> String {
        let from = self.from.as_str();
        let out = self.msg.is_outgoing();
        match action {
            // `PrepareErrorText`.
            ServiceAction::Empty
            | ServiceAction::SecureValuesSentMe { .. }
            | ServiceAction::WebViewDataSentMe { .. } => tr::lng_message_empty(),
            // `PrepareEmptyText`.
            ServiceAction::HistoryClear
            | ServiceAction::ChatMigrateTo { .. }
            | ServiceAction::ChannelMigrateFrom { .. }
            | ServiceAction::RequestedPeerSentMe { .. } => String::new(),
            ServiceAction::ChatCreate { .. } | ServiceAction::ChannelCreate { .. }
                if self.is_monoforum() =>
            {
                tr::lng_action_created_monoforum()
            }
            ServiceAction::ChatCreate { title, .. } => tr::lng_action_created_chat(from, title),
            ServiceAction::ChannelCreate { title } => {
                if self.is_post {
                    tr::lng_action_created_channel()
                } else {
                    tr::lng_action_created_chat(from, title)
                }
            }
            ServiceAction::ChatEditTitle { title } => {
                if self.is_post {
                    tr::lng_action_changed_title_channel(title)
                } else {
                    tr::lng_action_changed_title(from, title)
                }
            }
            ServiceAction::ChatEditPhoto { .. } => {
                if self.is_post {
                    tr::lng_action_changed_photo_channel()
                } else {
                    tr::lng_action_changed_photo(from)
                }
            }
            ServiceAction::ChatDeletePhoto => {
                if self.is_post {
                    tr::lng_action_removed_photo_channel()
                } else {
                    tr::lng_action_removed_photo(from)
                }
            }
            ServiceAction::ChatAddUser { users } => match users.as_slice() {
                [] => tr::lng_action_add_user(from, "somebody"),
                [user] if PeerId::from_user(*user) == self.from_id => {
                    tr::lng_action_user_joined(from)
                }
                [user] => tr::lng_action_add_user(from, &self.user(*user)),
                many => {
                    let names: Vec<String> = many.iter().map(|user| self.user(*user)).collect();
                    tr::lng_action_add_users_many(from, &peers_text(&names))
                }
            },
            ServiceAction::ChatDeleteUser { user_id } => {
                if PeerId::from_user(*user_id) == self.from_id {
                    tr::lng_action_user_left(from)
                } else {
                    tr::lng_action_kick_user(from, &self.user(*user_id))
                }
            }
            ServiceAction::ChatJoinedByLink { .. } => tr::lng_action_user_joined_by_link(from),
            ServiceAction::ChatJoinedByRequest => tr::lng_action_user_joined_by_request(from),
            ServiceAction::ChatJoinedViaCommunity { community_id } => {
                match self.community(*community_id) {
                    Some(name) => tr::lng_action_user_joined_via_community(from, &name),
                    None => tr::lng_action_user_joined_via_community_unknown(from),
                }
            }
            ServiceAction::PinMessage => pinned_text(self.session, self.msg, from),
            ServiceAction::GameScore { score, .. } => self.game_score(*score),
            ServiceAction::PaymentSentMe {
                currency,
                total_amount,
                recurring_used,
                ..
            } => {
                let amount = money(*total_amount, currency);
                if *recurring_used {
                    tr::lng_action_payment_bot_recurring(&amount)
                } else {
                    tr::lng_action_payment_bot_done(&amount)
                }
            }
            ServiceAction::PaymentSent {
                currency,
                total_amount,
                recurring_init,
                recurring_used,
                ..
            } => {
                let amount = money(*total_amount, currency);
                let user = self.name(self.msg.peer_id);
                let invoice = match self.about_media() {
                    Some(MessageMedia::Invoice(invoice)) => invoice.title.as_str(),
                    _ => "",
                };
                match (invoice.is_empty(), recurring_init, recurring_used) {
                    (true, _, true) => tr::lng_action_payment_used_recurring(&amount),
                    (true, true, false) => tr::lng_action_payment_init_recurring(&amount, &user),
                    (true, false, false) => tr::lng_action_payment_done(&amount, &user),
                    (false, true, _) => {
                        tr::lng_action_payment_init_recurring_for(&amount, &user, invoice)
                    }
                    (false, false, _) => tr::lng_action_payment_done_for(&amount, &user, invoice),
                }
            }
            ServiceAction::PaymentRefunded {
                peer,
                currency,
                total_amount,
                ..
            } => {
                tr::lng_action_payment_refunded(&self.name(*peer), &money(*total_amount, currency))
            }
            ServiceAction::PhoneCall {
                video,
                reason,
                duration,
                ..
            } => call_text(self.msg, *video, reason.as_ref(), *duration),
            ServiceAction::ConferenceCall {
                missed,
                active,
                duration,
                ..
            } => {
                let duration = duration.unwrap_or(0);
                let kind = if duration == 0 && !missed {
                    if *active {
                        tr::lng_call_ongoing()
                    } else {
                        tr::lng_call_invitation()
                    }
                } else {
                    match (out, duration == 0) {
                        (true, true) => tr::lng_call_group_declined(),
                        (true, false) => tr::lng_call_group_outgoing(),
                        (false, true) => tr::lng_call_group_missed(),
                        (false, false) => tr::lng_call_group_incoming(),
                    }
                };
                if duration > 0 {
                    tr::lng_call_type_and_duration(&kind, &duration_words(i64::from(duration)))
                } else {
                    kind
                }
            }
            ServiceAction::ScreenshotTaken => {
                if out {
                    tr::lng_action_you_took_screenshot()
                } else {
                    tr::lng_action_took_screenshot(from)
                }
            }
            ServiceAction::CustomAction { message } => message.clone(),
            ServiceAction::BotAllowed {
                attach_menu,
                from_request,
                domain,
                app_id,
                app_title,
            } => {
                if *attach_menu {
                    tr::lng_action_attach_menu_bot_allowed()
                } else if *from_request {
                    tr::lng_action_webapp_bot_allowed()
                } else if app_id.is_some() || app_title.is_some() {
                    let title = app_title.as_deref().filter(|title| !title.is_empty());
                    tr::lng_action_bot_allowed_from_app(title.unwrap_or("App"))
                } else {
                    tr::lng_action_bot_allowed_from_domain(domain.as_deref().unwrap_or(""))
                }
            }
            ServiceAction::SecureValuesSent { types } => {
                let documents: Vec<String> =
                    types.iter().map(|kind| secure_value_text(kind)).collect();
                tr::lng_action_secure_values_sent(
                    &self.name(self.msg.peer_id),
                    &documents.join(", "),
                )
            }
            ServiceAction::ContactSignUp => tr::lng_action_user_registered(from),
            ServiceAction::GeoProximityReached {
                from_id,
                to_id,
                distance,
            } => {
                let distance = if *distance >= 1000 {
                    let kilometers = f64::from(10 * (distance / 10)) / 1000.;
                    tr::lng_action_proximity_distance_km(kilometers)
                } else {
                    tr::lng_action_proximity_distance_m(*distance)
                };
                let me = self.session.self_peer_id();
                if *from_id == me {
                    tr::lng_action_you_proximity_reached(&distance, &self.name(*to_id))
                } else if *to_id == me {
                    tr::lng_action_proximity_reached_you(&self.name(*from_id), &distance)
                } else {
                    tr::lng_action_proximity_reached(
                        &self.name(*from_id),
                        &distance,
                        &self.name(*to_id),
                    )
                }
            }
            ServiceAction::GroupCall { duration, .. } => match (duration, self.is_broadcast()) {
                (Some(seconds), broadcast) => {
                    let duration = if seconds / 86_400 > 1 {
                        tr::lng_days(seconds / 86_400)
                    } else if seconds / 3600 > 1 {
                        tr::lng_hours(seconds / 3600)
                    } else if seconds / 60 > 1 {
                        tr::lng_minutes(seconds / 60)
                    } else {
                        tr::lng_seconds(*seconds)
                    };
                    if broadcast {
                        tr::lng_action_group_call_finished(&duration)
                    } else {
                        tr::lng_action_group_call_finished_group(from, &duration)
                    }
                }
                (None, true) => tr::lng_action_group_call_started_channel(),
                (None, false) => tr::lng_action_group_call_started_group(from),
            },
            ServiceAction::InviteToGroupCall { users, .. } => {
                let chat = tr::lng_action_invite_user_chat();
                let names: Vec<String> = users.iter().map(|user| self.user(*user)).collect();
                match names.as_slice() {
                    [] => tr::lng_action_invite_user(from, "somebody", &chat),
                    [name] => tr::lng_action_invite_user(from, name, &chat),
                    many => tr::lng_action_invite_users_many(
                        from,
                        &joined(
                            many,
                            tr::lng_action_invite_users_and_one,
                            tr::lng_action_invite_users_and_last,
                        ),
                        &chat,
                    ),
                }
            }
            ServiceAction::GroupCallScheduled { schedule_date, .. } => {
                let when = scheduled_text(*schedule_date, now_unix_i32());
                if self.is_broadcast() {
                    tr::lng_action_group_call_scheduled_channel(&when)
                } else {
                    tr::lng_action_group_call_scheduled_group(from, &when)
                }
            }
            ServiceAction::SetMessagesTtl {
                period,
                auto_setting_from,
            } => {
                let duration = ttl_text(*period);
                if let Some(user) = auto_setting_from.filter(|_| *period != 0) {
                    return if PeerId::from_user(user) == self.session.self_peer_id() {
                        tr::lng_action_ttl_global_me(&duration)
                    } else {
                        tr::lng_action_ttl_global(&self.user(user), &duration)
                    };
                }
                match (*period == 0, self.is_post, self.from_self) {
                    (true, true, _) => tr::lng_action_ttl_removed_channel(),
                    (false, true, _) => tr::lng_action_ttl_changed_channel(&duration),
                    (true, false, true) => tr::lng_action_ttl_removed_you(),
                    (false, false, true) => tr::lng_action_ttl_changed_you(&duration),
                    (true, false, false) => tr::lng_action_ttl_removed(from),
                    (false, false, false) => tr::lng_action_ttl_changed(from, &duration),
                }
            }
            ServiceAction::SetChatTheme { theme, gift } => match (gift, self.from_self) {
                (Some(gift), true) => {
                    tr::lng_action_you_gift_theme_changed(&collectible_plain(gift))
                }
                (Some(gift), false) => {
                    tr::lng_action_gift_theme_changed(from, &collectible_plain(gift))
                }
                (None, true) if theme.is_empty() => tr::lng_action_you_theme_disabled(),
                (None, false) if theme.is_empty() => tr::lng_action_theme_disabled(from),
                (None, true) => tr::lng_action_you_theme_changed(theme),
                (None, false) => tr::lng_action_theme_changed(from, theme),
            },
            ServiceAction::WebViewDataSent { text } => tr::lng_action_webview_data_done(text),
            ServiceAction::GiftPremium {
                currency, amount, ..
            }
            | ServiceAction::GiftStars {
                currency, amount, ..
            }
            | ServiceAction::GiftTon {
                currency, amount, ..
            } => {
                let cost = money(*amount, currency);
                if Self::is_service(self.from_id) {
                    tr::lng_action_gift_received_anonymous(&cost)
                } else {
                    self.gift_for(&cost)
                }
            }
            ServiceAction::TopicCreate { title, .. } => {
                tr::lng_action_topic_created(&topic_title(self.msg.id, title))
            }
            ServiceAction::TopicEdit {
                title,
                icon_emoji_id,
                closed,
                hidden,
            } => self.topic_edit(title.as_deref(), *icon_emoji_id, *closed, *hidden),
            ServiceAction::SuggestProfilePhoto { is_video, .. } => {
                let name = self.other_first();
                match (self.from_self, is_video) {
                    (true, true) => tr::lng_action_suggested_video_me(&name),
                    (true, false) => tr::lng_action_suggested_photo_me(&name),
                    (false, true) => tr::lng_action_suggested_video(&name),
                    (false, false) => tr::lng_action_suggested_photo(&name),
                }
            }
            ServiceAction::SuggestBirthday { .. } => {
                let name = self.other_first();
                if self.from_self {
                    tr::lng_action_suggested_birthday_me(&name)
                } else {
                    tr::lng_action_suggested_birthday(&name)
                }
            }
            ServiceAction::RequestedPeer { peers, .. } => {
                let names: Vec<String> = peers.iter().map(|peer| self.name(*peer)).collect();
                tr::lng_action_shared_chat_with_bot(
                    &peers_text(&names),
                    &self.name(self.msg.peer_id),
                )
            }
            ServiceAction::SetChatWallPaper { same, for_both, .. } => {
                match (self.from_self, same, for_both) {
                    (true, false, true) => {
                        tr::lng_action_set_wallpaper_both_me(&self.other_first())
                    }
                    (true, true, _) => tr::lng_action_set_same_wallpaper_me(),
                    (true, false, false) => tr::lng_action_set_wallpaper_me(),
                    (false, true, _) => tr::lng_action_set_same_wallpaper(&self.other_first()),
                    (false, false, _) => tr::lng_action_set_wallpaper(&self.other_first()),
                }
            }
            ServiceAction::GiftCode {
                boost_peer: Some(peer),
                via_giveaway,
                unclaimed,
                ..
            } => {
                let channel = self.name(*peer);
                if *unclaimed {
                    tr::lng_prize_unclaimed_about(&channel)
                } else if *via_giveaway {
                    tr::lng_prize_about(&channel)
                } else {
                    tr::lng_prize_gift_about(&channel)
                }
            }
            ServiceAction::GiftCode {
                amount, currency, ..
            } => self.gift_for(&money(
                amount.unwrap_or(0),
                currency.as_deref().unwrap_or(""),
            )),
            ServiceAction::PrizeStars {
                unclaimed,
                boost_peer,
                ..
            } => {
                let channel = self.name(*boost_peer);
                if *unclaimed {
                    tr::lng_prize_unclaimed_about(&channel)
                } else {
                    tr::lng_prize_about(&channel)
                }
            }
            ServiceAction::GiveawayLaunch { stars } => {
                match (stars.filter(|stars| *stars != 0), self.is_megagroup()) {
                    (Some(stars), group) => {
                        let amount = tr::lng_action_giveaway_credits_started_amount(
                            tg_lang::PluralCount::decimal(stars as f64),
                        );
                        if group {
                            tr::lng_action_giveaway_credits_started_group(from, &amount)
                        } else {
                            tr::lng_action_giveaway_credits_started(from, &amount)
                        }
                    }
                    (None, true) => tr::lng_action_giveaway_started_group(from),
                    (None, false) => tr::lng_action_giveaway_started(from),
                }
            }
            ServiceAction::GiveawayResults {
                stars,
                winners_count,
                unclaimed_count,
            } => match (*winners_count, *unclaimed_count != 0, stars) {
                (0, _, _) => tr::lng_action_giveaway_results_none(),
                (_, true, true) => tr::lng_action_giveaway_results_credits_some(),
                (_, true, false) => tr::lng_action_giveaway_results_some(),
                (winners, false, true) => tr::lng_action_giveaway_results_credits(winners),
                (winners, false, false) => tr::lng_action_giveaway_results(winners),
            },
            ServiceAction::BoostApply { boosts } => {
                if self.from_self {
                    tr::lng_action_boost_apply_me()
                } else {
                    tr::lng_action_boost_apply(*boosts, from)
                }
            }
            ServiceAction::StarGift {
                stars,
                from_id,
                peer,
                upgrade_stars,
                prepaid_upgrade,
                upgrade_separate,
                auction_acquired,
                ..
            } => self.star_gift(&GiftText {
                stars: *stars,
                from: *from_id,
                peer: *peer,
                upgrade_stars: *upgrade_stars,
                prepaid_upgrade: *prepaid_upgrade,
                upgrade_separate: *upgrade_separate,
                auction_acquired: *auction_acquired,
                message: self.msg,
            }),
            ServiceAction::StarGiftUnique {
                name,
                upgrade,
                resale_amount,
                from_id,
                peer,
                prepaid_upgrade,
                assigned,
                from_offer,
                craft,
                ..
            } => self.unique_gift(&UniqueGiftText {
                name: name.as_ref(),
                from: *from_id,
                peer: *peer,
                resale: resale_amount.as_ref(),
                upgrade: *upgrade,
                prepaid_upgrade: *prepaid_upgrade,
                assigned: *assigned,
                from_offer: *from_offer,
                craft: *craft,
            }),
            ServiceAction::PaidMessagesRefunded { stars, .. } => {
                let direct = self.peer().and_then(Peer::as_channel);
                let direct = direct.filter(|channel| channel.is_monoforum());
                let admin = direct.is_some_and(|c| manages_direct_messages(self.session, c));
                if self.from_self || admin {
                    let to = if direct.is_some() {
                        person_of(self.session, self.msg)
                    } else {
                        self.msg.peer_id
                    };
                    let to = self.short(to);
                    tr::lng_action_paid_message_refund_self(*stars, &to)
                } else {
                    tr::lng_action_paid_message_refund(*stars, &self.short(self.from_id))
                }
            }
            ServiceAction::PaidMessagesPrice {
                stars,
                broadcast_messages_allowed,
            } => match (self.is_broadcast(), *stars) {
                (true, stars) if stars > 0 => tr::lng_action_direct_messages_paid(stars),
                (true, _) if *broadcast_messages_allowed => {
                    tr::lng_action_direct_messages_enabled()
                }
                (true, _) => tr::lng_action_direct_messages_disabled(),
                (false, 0) => tr::lng_action_message_price_free(),
                (false, stars) => tr::lng_action_message_price_paid(stars),
            },
            ServiceAction::TodoCompletions {
                completed,
                incompleted,
            } => {
                let done = !completed.is_empty();
                let tasks = self.known_tasks(if done { completed } else { incompleted });
                match (done, out) {
                    (true, true) => tr::lng_action_todo_marked_done_self(&tasks),
                    (true, false) => tr::lng_action_todo_marked_done(from, &tasks),
                    (false, true) => tr::lng_action_todo_marked_not_done_self(&tasks),
                    (false, false) => tr::lng_action_todo_marked_not_done(from, &tasks),
                }
            }
            ServiceAction::TodoAppendTasks { list } => {
                let names = list.iter().map(|task| task.title.text.clone()).collect();
                let tasks = tasks_text(list.len(), Some(names));
                if out {
                    tr::lng_action_todo_added_self(&tasks)
                } else {
                    tr::lng_action_todo_added(from, &tasks)
                }
            }
            ServiceAction::PollAppendAnswer { answer } => {
                if out {
                    tr::lng_action_poll_added_answer_self(&answer.text.text)
                } else {
                    tr::lng_action_poll_added_answer(from, &answer.text.text)
                }
            }
            ServiceAction::PollDeleteAnswer { answer } => {
                if out {
                    tr::lng_action_poll_deleted_answer_self(&answer.text.text)
                } else {
                    tr::lng_action_poll_deleted_answer(from, &answer.text.text)
                }
            }
            ServiceAction::SuggestedPostApproval {
                rejected,
                balance_too_low,
                ..
            } => {
                if *rejected {
                    tr::lng_action_post_rejected()
                } else if *balance_too_low {
                    tr::lng_action_not_enough_funds()
                } else {
                    tr::lng_suggest_action_agreement()
                }
            }
            ServiceAction::SuggestedPostSuccess { price } => {
                let count = tg_lang::PluralCount::decimal(amount_value(price));
                let who = self.short(self.from_id);
                if price.is_ton {
                    tr::lng_action_suggest_success_ton(count, &who)
                } else {
                    tr::lng_action_suggest_success_stars(count, &who)
                }
            }
            ServiceAction::SuggestedPostRefund { payer_initiated } => {
                if *payer_initiated {
                    tr::lng_action_suggest_refund_user()
                } else {
                    tr::lng_action_suggest_refund_admin()
                }
            }
            ServiceAction::StarGiftPurchaseOffer { name, price, .. } => match name {
                None => String::new(),
                Some(name) if self.from_self => {
                    tr::lng_action_gift_offer_you(&credits_text(price), &collectible_plain(name))
                }
                Some(_) => tr::lng_action_gift_offer_incoming(&credits_text(price)),
            },
            ServiceAction::StarGiftPurchaseOfferDeclined {
                name,
                price,
                expired,
                ..
            } => {
                let Some(name) = name else {
                    return String::new();
                };
                let (gift, cost) = (collectible_plain(name), credits_text(price));
                let chat = self.name(self.msg.peer_id);
                match (self.from_self, expired) {
                    (true, true) => tr::lng_action_gift_offer_expired(&chat, &gift, &cost),
                    (true, false) => tr::lng_action_gift_offer_declined_you(&chat, &gift, &cost),
                    (false, true) => tr::lng_action_gift_offer_expired_your(&gift, &cost),
                    (false, false) => tr::lng_action_gift_offer_declined(from, &gift, &cost),
                }
            }
            ServiceAction::StarGiftOnchainOffer { name: None, .. } => String::new(),
            ServiceAction::StarGiftOnchainOffer {
                name: Some(name),
                amount,
                buyer,
                accepted,
                declined,
                cancelled,
                expired,
                ..
            } => {
                let gift = collectible(name);
                let amount = gram_text(gift_nanos(*amount));
                if *accepted {
                    return if *buyer {
                        tr::lng_action_gift_onchain_offer_bought(&gift, &amount)
                    } else {
                        tr::lng_action_gift_onchain_offer_sold(&gift, &amount)
                    };
                }
                let offer = if *buyer {
                    tr::lng_action_gift_offer_you(&amount, &gift)
                } else {
                    tr::lng_action_gift_onchain_offer_incoming(&amount, &gift)
                };
                let end = match (declined, cancelled, expired) {
                    (true, _, _) if *buyer => tr::lng_action_gift_onchain_offer_declined(),
                    (true, _, _) => tr::lng_action_gift_onchain_offer_declined_you(),
                    (false, true, _) => tr::lng_action_gift_onchain_offer_withdrawn(),
                    (false, false, true) => tr::lng_action_gift_onchain_offer_expired(),
                    (false, false, false) => return offer,
                };
                format!("{offer} {end}")
            }
            // `PrepareBotInviteText`.
            ServiceAction::BotInvite { inviter_id } => {
                let inviter = self.user(*inviter_id);
                let from_bot = self
                    .session
                    .peer(self.from_id)
                    .and_then(Peer::as_user)
                    .is_some_and(tg_data::User::is_bot);
                if from_bot {
                    tr::lng_action_bot_invited_you(&inviter)
                } else {
                    tr::lng_action_bot_invited_user(from, &inviter)
                }
            }
            ServiceAction::NewCreatorPending { new_creator_id } => {
                tr::lng_action_new_creator_pending(&self.user(*new_creator_id), from)
            }
            ServiceAction::ChangeCreator { new_creator_id } => {
                tr::lng_action_change_creator(from, &self.user(*new_creator_id))
            }
            ServiceAction::NoForwardsToggle {
                prev_value,
                new_value,
            } => match (prev_value == new_value, out, new_value) {
                (true, _, _) => tr::lng_action_no_forwards_still_disabled(),
                (false, true, true) => tr::lng_action_no_forwards_you_disabled(),
                (false, true, false) => tr::lng_action_no_forwards_you_enabled(),
                (false, false, true) => tr::lng_action_no_forwards_disabled(from),
                (false, false, false) => tr::lng_action_no_forwards_enabled(from),
            },
            ServiceAction::NoForwardsRequest { expired, .. } => {
                if request_expired(self.msg, *expired) {
                    tr::lng_action_no_forwards_request_expired()
                } else if self.from_self {
                    tr::lng_action_no_forwards_request_you()
                } else {
                    tr::lng_action_no_forwards_request(from)
                }
            }
            ServiceAction::ManagedBotCreated { bot_id } => {
                tr::lng_action_managed_bot_created(from, &self.user(*bot_id))
            }
            ServiceAction::ChangeCommunity { community_id } => self.community_change(*community_id),
            ServiceAction::GramTransfer {
                amount,
                peer_address,
                comment,
                comment_encrypted,
                ..
            } => self.gram_transfer(
                *amount,
                peer_address,
                comment.as_deref(),
                *comment_encrypted,
            ),
            ServiceAction::WalletTonConnectRequest {
                expires,
                accepted,
                declined,
                topic,
                dapp_name,
                ..
            } => {
                let app = app_name(dapp_name.as_deref().unwrap_or(""));
                let app = app.as_str();
                let pending = !accepted && !declined && *expires > now_unix_i32();
                match (app.is_empty(), accepted, declined, pending) {
                    (false, true, _, _) => tr::lng_action_ton_connect_accepted(app),
                    (true, true, _, _) => tr::lng_action_ton_connect_accepted_unknown(),
                    (false, _, true, _) => tr::lng_action_ton_connect_declined(app),
                    (true, _, true, _) => tr::lng_action_ton_connect_declined_unknown(),
                    (false, _, _, false) => tr::lng_action_ton_connect_expired(app),
                    (true, _, _, false) => tr::lng_action_ton_connect_expired_unknown(),
                    (true, _, _, true) => tr::lng_action_ton_connect_request_unknown(),
                    (false, _, _, true) => match topic.as_deref().unwrap_or("") {
                        "sendTransaction" => tr::lng_action_ton_connect_send_transaction(app),
                        "signData" => tr::lng_action_ton_connect_sign_data(app),
                        "signMessage" => tr::lng_action_ton_connect_sign_message(app),
                        "disconnect" => tr::lng_action_ton_connect_disconnect(app),
                        _ => tr::lng_action_ton_connect_request(app),
                    },
                }
            }
            ServiceAction::NoPaidMessagesTokenUsed => {
                if out {
                    tr::lng_action_you_no_paid_token_used()
                } else {
                    tr::lng_action_no_paid_token_used(from)
                }
            }
        }
    }

    /// `prepareGameScoreText`.
    fn game_score(&self, score: i32) -> String {
        let game = match self.about() {
            None => String::new(),
            Some(Err(())) => tr::lng_contacts_loading(),
            Some(Ok(_)) => match self.about_media() {
                Some(MessageMedia::Game(game)) => game.title.clone(),
                _ => tr::lng_deleted_message(),
            },
        };
        match (self.from_self, game.is_empty()) {
            (true, true) => tr::lng_action_game_you_scored_no_game(score),
            (true, false) => tr::lng_action_game_you_scored(score, &game),
            (false, true) => tr::lng_action_game_score_no_game(score, &self.from),
            (false, false) => tr::lng_action_game_score(score, &self.from, &game),
        }
    }

    /// `prepareTopicEdit`.
    fn topic_edit(
        &self,
        title: Option<&str>,
        icon: Option<tg_data::DocumentId>,
        closed: Option<bool>,
        hidden: Option<bool>,
    ) -> String {
        let from = self.from.as_str();
        let is_bot = self
            .peer()
            .and_then(Peer::as_user)
            .is_some_and(tg_data::User::is_bot);
        let link = if is_bot {
            tr::lng_action_topic_bot_thread()
        } else {
            tr::lng_action_topic_placeholder()
        };
        match (closed, hidden, title, icon) {
            (Some(true), ..) => tr::lng_action_topic_closed_inside_by(from),
            (Some(false), ..) => tr::lng_action_topic_reopened_inside_by(from),
            (None, Some(true), ..) => tr::lng_action_topic_hidden_inside(),
            (None, Some(false), ..) => tr::lng_action_topic_unhidden_inside(),
            (None, None, Some(title), _) => {
                let root = topic_root_of(self.msg);
                tr::lng_action_topic_renamed(from, &link, &topic_title(root, title))
            }
            (None, None, None, Some(icon)) if icon.0 != 0 => {
                // A service message is painted without custom emoji: `Data::SingleCustomEmoji`
                // has this character as its text.
                tr::lng_action_topic_icon_changed(from, &link, "@")
                    .trim_end_matches('@')
                    .trim_end()
                    .to_owned()
            }
            (None, None, None, Some(_)) => tr::lng_action_topic_icon_removed(from, &link),
            (None, None, None, None) => tr::lng_message_empty(),
        }
    }

    /// The names of the tasks `ids` of the checklist this message is about.
    fn known_tasks(&self, ids: &[i32]) -> String {
        let names = match self.about_media() {
            Some(MessageMedia::TodoList(list)) => ids
                .iter()
                .map(|id| {
                    let task: Option<&TodoItemData> = list.items.iter().find(|item| item.id == *id);
                    task.map(|task| task.title.text.clone())
                })
                .collect(),
            _ => None,
        };
        tasks_text(ids.len(), names)
    }

    /// "You sent a gift for …" or "… sent you a gift for …".
    fn gift_for(&self, cost: &str) -> String {
        if self.from_self {
            tr::lng_action_gift_sent(cost)
        } else {
            tr::lng_action_gift_received(&self.short(self.from_id), cost)
        }
    }

    /// `prepareStarGift`.
    fn star_gift(&self, gift: &GiftText<'_>) -> String {
        let me = self.session.self_peer_id();
        let upgrade = gift.upgrade_stars.unwrap_or(0);
        let stars = if gift.stars == 0 {
            // A collectible one has no price.
            0
        } else if gift.prepaid_upgrade {
            upgrade
        } else if gift.upgrade_separate {
            gift.stars
        } else {
            gift.stars.saturating_add(upgrade)
        };
        let peer = self.other();
        if stars == 0 {
            return if self.from_self {
                tr::lng_action_gift_unique_sent()
            } else {
                tr::lng_action_gift_unique_received(&self.short(peer))
            };
        }
        let cost = tr::lng_action_gift_for_stars(stars);
        let service = Self::is_service(self.from_id);
        // Who sent it, when that is somebody else than the current user.
        let sender = gift.from.filter(|from| *from != me);
        if let Some(channel) = gift.peer.filter(|peer| service && peer.is_channel()) {
            let channel = self.name(channel);
            return match (sender, gift.prepaid_upgrade) {
                (None, true) => tr::lng_action_gift_sent_upgrade_self_channel(&cost, &channel),
                (None, false) => tr::lng_action_gift_sent_self_channel(&channel, &cost),
                (Some(sender), true) => tr::lng_action_gift_sent_upgrade_self_other(
                    &cost,
                    &channel,
                    &self.short(sender),
                ),
                (Some(sender), false) => {
                    tr::lng_action_gift_sent_channel(&self.short(sender), &channel, &cost)
                }
            };
        }
        if service || gift.message.peer_id == me {
            return if gift.auction_acquired {
                tr::lng_action_gift_auction_won(&cost)
            } else if service {
                tr::lng_action_gift_received_anonymous(&cost)
            } else {
                tr::lng_action_gift_self_bought(&cost)
            };
        }
        if !gift.prepaid_upgrade {
            return self.gift_for(&cost);
        }
        let name = self.short(peer);
        match (self.from_self, sender) {
            (true, None) => tr::lng_action_gift_sent_upgrade_self(&cost),
            (true, Some(sender)) => {
                tr::lng_action_gift_sent_upgrade_self_other(&cost, &name, &self.short(sender))
            }
            (false, Some(sender)) if sender != peer => {
                tr::lng_action_gift_sent_upgrade_other(&name, &cost, &self.short(sender))
            }
            (false, _) => tr::lng_action_gift_sent_upgrade(&name, &cost),
        }
    }

    /// `prepareStarGiftUnique`.
    fn unique_gift(&self, gift: &UniqueGiftText<'_>) -> String {
        let me = self.session.self_peer_id();
        let peer = self.other();
        let from = gift.from.unwrap_or(peer);
        let unknown = Self::is_service(from);
        let resale = gift
            .resale
            .filter(|price| price.amount != 0 || price.nanos != 0)
            .map(credits_text);
        let service = Self::is_service(self.from_id);
        if let Some(channel) = gift.peer.filter(|peer| service && peer.is_channel()) {
            let channel = self.name(channel);
            let other = !unknown && from != me;
            return match (resale, other) {
                (Some(cost), true) => {
                    tr::lng_action_gift_sent_channel(&self.short(from), &channel, &cost)
                }
                (Some(cost), false) => tr::lng_action_gift_sent_self_channel(&channel, &cost),
                (None, true) if gift.upgrade => {
                    tr::lng_action_gift_upgraded_channel(&self.short(from), &channel)
                }
                (None, true) => {
                    tr::lng_action_gift_transferred_channel(&self.short(from), &channel)
                }
                (None, false) if unknown => {
                    tr::lng_action_gift_transferred_unknown_channel(&channel)
                }
                (None, false) if gift.upgrade => {
                    tr::lng_action_gift_upgraded_self_channel(&channel)
                }
                (None, false) => tr::lng_action_gift_transferred_self_channel(&channel),
            };
        }
        if gift.prepaid_upgrade {
            let name = self.short(peer);
            return if self.from_self {
                tr::lng_action_gift_upgraded_helped_self(&name)
            } else {
                tr::lng_action_gift_upgraded_helped(&name)
            };
        }
        if !unknown && self.msg.peer_id != me {
            return match (resale, self.from_self) {
                (cost, true) if gift.from_offer => {
                    tr::lng_action_gift_sent_sold(&cost.unwrap_or_default())
                }
                (cost, false) if gift.from_offer => {
                    tr::lng_action_gift_received_sold(&self.short(peer), &cost.unwrap_or_default())
                }
                (Some(cost), _) => self.gift_for(&cost),
                (None, true) if gift.upgrade => {
                    tr::lng_action_gift_upgraded_mine(&self.short(from))
                }
                (None, false) if gift.upgrade => tr::lng_action_gift_upgraded(&self.short(from)),
                (None, true) => tr::lng_action_gift_transferred_mine(&self.short(from)),
                (None, false) => tr::lng_action_gift_transferred(&self.short(from)),
            };
        }
        match resale {
            None if gift.assigned => {
                tr::lng_action_gift_displayed_self(&gift.name.map(collectible).unwrap_or_default())
            }
            _ if gift.craft => tr::lng_action_gift_crafted(),
            Some(cost) => tr::lng_action_gift_self_bought(&cost),
            None if unknown => tr::lng_action_gift_transferred_unknown(),
            None if gift.upgrade => tr::lng_action_gift_upgraded_self(),
            None => tr::lng_action_gift_transferred_self(),
        }
    }

    /// `prepareChangeCommunity`.
    fn community_change(&self, id: Option<ChannelId>) -> String {
        let from = self.from.as_str();
        // The chat itself, not an administrator.
        let chat = self.from_id == self.msg.peer_id;
        let broadcast = self.is_broadcast();
        match (id.map(|id| self.community(id)), chat, broadcast) {
            (Some(Some(name)), true, true) => tr::lng_action_community_added_channel(&name),
            (Some(Some(name)), true, false) => tr::lng_action_community_added_chat(&name),
            (Some(Some(name)), false, _) => tr::lng_action_community_added(from, &name),
            (Some(None), true, true) => tr::lng_action_community_added_unknown_channel(),
            (Some(None), true, false) => tr::lng_action_community_added_unknown_chat(),
            (Some(None), false, _) => tr::lng_action_community_added_unknown(from),
            (None, true, true) => tr::lng_action_community_removed_channel(),
            (None, true, false) => tr::lng_action_community_removed_chat(),
            (None, false, _) => tr::lng_action_community_removed(from),
        }
    }

    /// `prepareGramTransferText`, without the value in dollars.
    fn gram_transfer(
        &self,
        nanos: i64,
        address: &str,
        comment: Option<&str>,
        encrypted: bool,
    ) -> String {
        let out = self.msg.is_outgoing();
        let amount = gram_text(nanos);
        let hidden = self
            .peer()
            .and_then(Peer::as_user)
            .is_some_and(tg_data::User::is_notifications_user);
        let other = if out { self.msg.peer_id } else { self.from_id };
        let name = if hidden {
            String::new()
        } else {
            let user = self.session.peer(other).and_then(Peer::as_user);
            user.map(|_| self.short(other))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| address.to_owned())
        };
        let text = match (name.is_empty(), out) {
            (true, true) => tr::lng_action_gram_transfer_sent_unknown(&amount),
            (true, false) => tr::lng_action_gram_transfer_received_unknown(&amount),
            (false, true) => tr::lng_action_gram_transfer_sent(&amount, &name),
            (false, false) => tr::lng_action_gram_transfer_received(&name, &amount),
        };
        let comment = if encrypted {
            tr::lng_action_gram_transfer_encrypted_comment()
        } else {
            crate::preview_text::one_line(comment.unwrap_or(""))
        };
        if comment.is_empty() {
            text
        } else {
            tr::lng_action_gram_transfer_comment(&text, &comment)
        }
    }
}

/// `names` as `prepareChatAddUserText` joins them.
fn peers_text(names: &[String]) -> String {
    joined(
        names,
        tr::lng_action_add_users_and_one,
        tr::lng_action_add_users_and_last,
    )
}

/// When a video chat starts (`prepareCallScheduledText`).
fn scheduled_text(at: i32, now: i32) -> String {
    let time = format_short_time(at);
    let (starts, now_unix) = (at, now);
    let (at, now) = (
        unix_to_local_datetime(at).date,
        unix_to_local_datetime(now).date,
    );
    match now.days_to(at) {
        0 => tr::lng_group_call_starts_today(&time),
        1 => tr::lng_group_call_starts_tomorrow(&time),
        _ => {
            let date = tg_app_core::dates::day_of_month_full_at(starts, now_unix);
            tr::lng_group_call_starts_date(&date, &time)
        }
    }
}
