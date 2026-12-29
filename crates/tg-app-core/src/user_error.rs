//! What the user sees after a request fails (TGB-2957).
//!
//! Backend traits return `Result<_, String>`, so an RPC failure reaches the UI as text such as
//! `"RPC error 400: CHANNELS_TOO_MUCH"`. tdesktop never shows that text. Each request's
//! `.fail()` handler shows a translated message for the error names it knows, the bare error
//! type (`showToast(error.type())`), or nothing. The functions here make the same decision per
//! call site and cite the tdesktop handler they port. Where tdesktop shows the bare type, a
//! sentence is shown instead ([`server_refusal`]): `PEER_FLOOD` says nothing to a person. Every
//! failure is logged in full.
//!
//! Internal design: the error stays a string across the backend traits (changing ~200 trait
//! signatures would touch every backend and mock); [`ApiFailure::parse`] reads the RPC error
//! back from its stable `RPC error <code>: <NAME>` display form
//! ([`tg_api::RpcError::find_in_text`]).

use tg_api::RpcError;
use tg_lang::tr;

/// What a call site shows for a failed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserFacingError {
    /// A toast with this text.
    Toast(String),
    /// An inform box (one "OK"/"Close" button) with this text (`Ui::MakeInformBox`).
    Inform {
        /// Box title, if the tdesktop box has one.
        title: Option<String>,
        /// Box text.
        text: String,
    },
    /// An inform box whose text has links (`Ui::MakeInformBox` with a `TextWithEntities`), e.g.
    /// the "more info" link to @SpamBot.
    InformRich {
        /// Box title, if the tdesktop box has one.
        title: Option<String>,
        /// Box text with its link spans.
        text: tg_ui::text::RichText,
    },
    /// A Premium limit box (`boxes/premium_limits_box.cpp`); its text depends on the account's
    /// Premium status, which the window knows ([`limit_box_content`]).
    LimitBox(LimitBoxKind),
    /// The handler opens the Premium screen (`Settings::ShowPremium(session, ref)`).
    PremiumScreen {
        /// The `ref` tdesktop passes, e.g. `premium_stickers`.
        referral: String,
    },
    /// Nothing visible; the error is only logged.
    Silent,
}

impl UserFacingError {
    /// The visible text (toast or box body), if any.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Toast(text) | Self::Inform { text, .. } => Some(text),
            Self::InformRich { text, .. } => Some(&text.text),
            Self::LimitBox(_) | Self::PremiumScreen { .. } | Self::Silent => None,
        }
    }

    /// The visible text for a surface that can only show a toast or a label.
    #[must_use]
    pub fn into_text(self) -> Option<String> {
        match self {
            Self::Toast(text) | Self::Inform { text, .. } => Some(text),
            Self::InformRich { text, .. } => Some(text.text),
            Self::LimitBox(kind) => Some(limit_box_content(kind, false, true).text.text),
            Self::PremiumScreen { .. } | Self::Silent => None,
        }
    }

    /// `true` when the error needs the window (a box or a screen), not only a toast or label.
    #[must_use]
    pub const fn needs_window(&self) -> bool {
        matches!(
            self,
            Self::Inform { .. }
                | Self::InformRich { .. }
                | Self::LimitBox(_)
                | Self::PremiumScreen { .. }
        )
    }
}

/// A failed request as the UI received it: the raw text plus the RPC error inside it, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiFailure {
    rpc: Option<RpcError>,
}

impl ApiFailure {
    /// Reads the RPC error out of `raw` and logs `raw` under `site`.
    #[must_use]
    pub fn parse(site: &str, raw: &str) -> Self {
        tracing::debug!(target: "user_error", site, error = raw, "request failed");
        Self {
            rpc: RpcError::find_in_text(raw),
        }
    }

    /// The RPC error, if the failure was one.
    #[must_use]
    pub const fn rpc(&self) -> Option<&RpcError> {
        self.rpc.as_ref()
    }

    /// `error.type()`: the RPC error name, e.g. `STICKERSET_INVALID`.
    #[must_use]
    pub fn error_type(&self) -> Option<&str> {
        self.rpc.as_ref().map(|e| e.name.as_str())
    }

    /// `error.code()`.
    #[must_use]
    pub fn code(&self) -> Option<i32> {
        self.rpc.as_ref().map(|e| e.code)
    }

    /// `MTP::IsFloodError`.
    #[must_use]
    pub fn is_flood(&self) -> bool {
        self.rpc.as_ref().is_some_and(RpcError::is_flood_error)
    }

    /// `type == name`.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.error_type() == Some(name)
    }
}

fn toast(text: String) -> UserFacingError {
    UserFacingError::Toast(text)
}

/// What a person reads instead of the name of an error of the server.
#[must_use]
pub fn server_refusal(name: &str) -> String {
    let is_wait = |prefix| name.starts_with(prefix);
    if name == "PEER_FLOOD" {
        return plain(&tr::lng_cant_send_to_not_contact(&tr::lng_cant_more_info()));
    }
    if is_wait("FLOOD") || is_wait("SLOWMODE_WAIT") || is_wait("TAKEOUT_INIT_DELAY") {
        return tr::lng_flood_error();
    }
    match name {
        "PASSWORD_HASH_INVALID" => tr::lng_signin_bad_password(),
        "CODE_INVALID" | "PHONE_CODE_INVALID" | "EMAIL_CODE_INVALID" => tr::lng_signin_wrong_code(),
        "PHONE_NUMBER_INVALID" => tr::lng_bad_phone(),
        "EMAIL_INVALID" => tr::lng_cloud_password_bad_email(),
        "EMAIL_NOT_ALLOWED" => tr::lng_settings_error_email_not_alowed(),
        "USERNAME_INVALID" => tr::lng_username_invalid(),
        "USERNAME_OCCUPIED" => tr::lng_username_occupied(),
        "CHANNEL_PRIVATE" | "CHANNEL_INVALID" | "CHAT_ID_INVALID" => {
            // A group or a channel: who knows which one says so.
            tr::lng_restore_windows_unavailable()
        }
        "INVITE_HASH_INVALID" | "INVITE_HASH_EXPIRED" => tr::lng_group_invite_bad_link(),
        "MESSAGE_ID_INVALID" | "MSG_ID_INVALID" => tr::lng_message_not_found(),
        "STICKERSET_INVALID" => tr::lng_stickers_not_found(),
        // Who knows the person names them ([`send_message_to`]).
        "VOICE_MESSAGES_FORBIDDEN" => tr::lng_cant_do_this(),
        "CHAT_WRITE_FORBIDDEN" | "CHAT_SEND_PLAIN_FORBIDDEN" => {
            tr::lng_restricted_send_message_all()
        }
        // `ShowAddParticipantsError`.
        "USER_PRIVACY_RESTRICTED" => tr::lng_cant_invite_privacy(),
        "USER_NOT_MUTUAL_CONTACT" => tr::lng_failed_add_not_mutual(),
        "USER_KICKED" => tr::lng_cant_invite_banned(),
        "USER_BOT" => tr::lng_cant_invite_bot_to_channel(),
        "BOT_GROUPS_BLOCKED" => tr::lng_error_cant_add_bot(),
        "YOU_BLOCKED_USER" => tr::lng_error_you_blocked_user(),
        "CHAT_ADMIN_INVITE_REQUIRED" => tr::lng_error_add_admin_not_member(),
        "USER_ADMIN_INVALID" => tr::lng_error_user_admin_invalid(),
        "BOTS_TOO_MUCH" => tr::lng_error_group_bots_too_much(),
        "ADMINS_TOO_MUCH" => tr::lng_error_admin_limit(),
        // What is paid with Stars.
        "BALANCE_TOO_LOW" => "You don't have enough Stars.".to_owned(),
        "STARGIFT_USAGE_LIMITED" => tr::lng_gift_sold_out_title(),
        "STARGIFT_USER_USAGE_LIMITED" => {
            "You have already sent as many of these gifts as one person can.".to_owned()
        }
        _ => tr::lng_passkey_cable_error_title(),
    }
}

/// The words of `text`, without names and links that a person wrote.
fn plain_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '"' | '`' | '\''))
        .filter(|word| !word.starts_with(['@', '#']) && !word.contains('/'))
        .map(|word| word.trim_matches(['.', ':', '!', '?']))
}

/// `getHistory`, `updatePhoneCall`; not `iPhone`.
fn is_camel_case(word: &str) -> bool {
    let small = word.bytes().take_while(u8::is_ascii_lowercase).count();
    small >= 2
        && word[small..].starts_with(|c: char| c.is_ascii_uppercase())
        && word.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Whether a text names a method, an error or a library of the program. No name and no title of a
/// person's chat looks like these.
fn names_code(text: &str) -> bool {
    names_method(text) || plain_tokens(text).any(is_error_name)
}

fn names_method(text: &str) -> bool {
    text.contains("(os error ")
        || plain_tokens(text).any(|word| {
            // `messages.getHistory`.
            let is_method = word.split_once('.').is_some_and(|(space, name)| {
                space.bytes().all(|b| b.is_ascii_lowercase()) && is_camel_case(name)
            });
            is_method || word.starts_with("tg-")
        })
}

/// `PEER_FLOOD`. A person can call a chat or a file so too.
fn is_error_name(word: &str) -> bool {
    word.contains('_')
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && word
            .split('_')
            .filter(|part| part.bytes().filter(u8::is_ascii_uppercase).count() > 1)
            .count()
            > 1
}

/// Whether a note ends with an error (`Error: PEER_FLOOD`). In the middle of a sentence such a word
/// is a name: "WORK_TEAM was archived".
fn tells_code(text: &str) -> bool {
    let end = text.rsplit([':', '\n']).next().unwrap_or(text).trim();
    names_method(text) || is_error_name(end.trim_end_matches('.'))
}

/// Whether the text of an error has words that only programmers know.
#[must_use]
pub fn is_technical(text: &str) -> bool {
    /// They are found without regard to upper and lower case.
    const WORDS: [&str; 21] = [
        "backend", "boc", "cdn", "crate", "egui", "ffmpeg", "http", "json", "lottie", "mtproto",
        "pbkdf2", "poisoned", "rpc", "rtmp", "runtime", "srp", "tdata", "tdlib", "tokio", "voip",
        "winrt",
    ];
    names_code(text)
        || text.contains(" { ")
        || plain_tokens(text).any(|word| {
            let small = word.to_ascii_lowercase();
            WORDS.contains(&small.as_str())
                || small.starts_with("webview2")
                || small.starts_with("0x")
                || is_camel_case(word)
                // `access_hash`; a file has a dot in its name.
                || (word.contains('_') && !word.contains('.'))
        })
}

/// `text` without its technical words: `Could not save the file: messages.getX failed` reads
/// `Could not save the file.`, and what is technical from the start is told in general words.
#[must_use]
pub fn in_plain_words(text: &str) -> String {
    if is_technical(text) {
        without_technical_end(text)
    } else {
        text.to_owned()
    }
}

fn without_technical_end(text: &str) -> String {
    tracing::warn!(target: "user_error", error = %text, "a technical text was not shown");
    text.rmatch_indices([':', ';', '('])
        .map(|(at, _)| text[..at].trim())
        .find(|head| head.contains(' ') && !is_technical(head))
        .map_or_else(tr::lng_passkey_cable_error_title, |head| {
            format!("{}.", head.trim_end_matches(['.', ':', ';']))
        })
}

/// The most common tdesktop handler, `showToast(error.type())`: what [`server_refusal`] says for an
/// RPC error. A local or transport failure shows nothing (tdesktop retries those requests and
/// never reaches `.fail()`).
#[must_use]
pub fn error_type_toast(site: &str, raw: &str) -> UserFacingError {
    ApiFailure::parse(site, raw)
        .error_type()
        .map_or(UserFacingError::Silent, |name| toast(server_refusal(name)))
}

/// What to tell instead of a success text when the server refused ([`server_refusal`]), or that it
/// did not answer. Never empty.
#[must_use]
pub fn refused_text(site: &str, raw: &str) -> String {
    let failure = ApiFailure::parse(site, raw);
    if failure.is_flood() {
        return tr::lng_flood_error();
    }
    failure.error_type().map_or_else(
        || tg_lang::hardcoded::server_error().to_owned(),
        server_refusal,
    )
}

/// Whether asking again may help: the server did not refuse, it was not there or had a fault of
/// its own.
#[must_use]
pub fn may_come_later(raw: &str) -> bool {
    RpcError::find_in_text(raw).is_none_or(|e| e.code >= 500 || e.is_flood_error())
}

/// How long the server does not want to be asked again.
#[must_use]
pub fn flood_wait(raw: &str) -> std::time::Duration {
    let error = RpcError::find_in_text(raw).filter(RpcError::is_flood_error);
    let seconds = error.and_then(|e| e.value).unwrap_or(0);
    std::time::Duration::from_secs(u64::from(seconds))
}

/// What a request that ended without an answer reads as.
#[must_use]
pub fn no_answer_text() -> String {
    tg_lang::hardcoded::server_error().to_owned()
}

/// What a payment without an answer reads as: nobody here knows whether it was made.
#[must_use]
pub fn payment_unknown_text() -> String {
    "The server did not answer: it is not known whether the payment went through. Nothing is paid \
     twice: the next click only asks what became of it."
        .to_owned()
}

/// Stars for a post that were not sent at all: the server did not even answer the question before.
#[must_use]
pub fn stars_not_sent_text() -> String {
    "The Stars were not sent: the server did not answer. Nothing was paid.".to_owned()
}

/// The error line of a box: a refused request as [`refused_text`] tells it, and a check made here
/// without its technical words. Never empty.
#[must_use]
pub fn box_error(site: &str, raw: &str) -> String {
    if RpcError::find_in_text(raw).is_some() || got_no_answer(raw) {
        refused_text(site, raw)
    } else {
        in_plain_words(raw)
    }
}

/// [`box_error`] for a toast. A `406` stays as it is: [`visible_toast_text`] shows nothing for it.
#[must_use]
pub fn toast_error(site: &str, raw: &str) -> String {
    match RpcError::find_in_text(raw) {
        Some(rpc) if rpc.is_ignored() => raw.to_owned(),
        _ => box_error(site, raw),
    }
}

/// A request whose tdesktop `.fail()` handler shows nothing (or that has no handler).
#[must_use]
pub fn silent(site: &str, raw: &str) -> UserFacingError {
    let _ = ApiFailure::parse(site, raw);
    UserFacingError::Silent
}

/// Last line of defence in every toast sink: a text that still carries a raw RPC error (a call
/// site not yet mapped above) shows what [`server_refusal`] says instead of
/// `Could not X: RPC error 400: NAME`. A `406` shows nothing (`MTP::IgnoreError`). A request that
/// got no answer reads as such, and any other text loses its technical words.
#[must_use]
pub fn visible_toast_text(text: String) -> Option<String> {
    let Some(rpc) = RpcError::find_in_text(&text) else {
        return Some(if got_no_answer(&text) {
            tracing::warn!(target: "user_error", error = %text, "unmapped request failure reached a toast");
            tg_lang::hardcoded::server_error().to_owned()
        } else if tells_code(&text) {
            without_technical_end(&text)
        } else {
            text
        });
    };
    tracing::warn!(target: "user_error", error = %text, "unmapped request failure reached a toast");
    (!rpc.is_ignored()).then(|| server_refusal(&rpc.name))
}

/// Whether `raw` is the text of a request that ended without an answer of the server
/// (`InvocationError` and the time limits of the live backend).
fn got_no_answer(raw: &str) -> bool {
    [
        "request dropped",
        "request timed out",
        "request cancelled",
        "transport error: ",
        "deserialization error: ",
        "deserialize error",
    ]
    .iter()
    .any(|words| raw.contains(words))
}

/// Removes tdesktop's `**bold**` markers from a `tr::rich` phrase shown as plain text.
fn plain(rich: &str) -> String {
    rich.replace("**", "")
}

/// `text` with the first occurrence of `label` made a link to `url` (`tr::link(label, url)`
/// substituted into a phrase, `tr::marked`).
#[must_use]
pub fn text_with_link(text: &str, label: &str, url: &str) -> tg_ui::text::RichText {
    let mut rich = tg_ui::text::RichText::plain(text);
    if !label.is_empty()
        && let Some(start) = text.find(label)
    {
        rich.add_span(
            start,
            start + label.len(),
            tg_ui::text::TextEntityKind::Link(url.to_owned()),
        );
    }
    rich
}

/// `session->createInternalLinkFull("spambot")`: the "more info" target of the flood texts.
pub const SPAMBOT_LINK: &str = "https://t.me/spambot";

/// `PeerFloodErrorText` (`boxes/add_contact_box.cpp:153-166`) and the banned-in-public-groups
/// text of `ApiWrap::sendMessageFail`: `phrase` with its "more info" part linking @SpamBot.
#[must_use]
pub fn spambot_inform(phrase: impl FnOnce(&str) -> String) -> UserFacingError {
    let more_info = tr::lng_cant_more_info();
    UserFacingError::InformRich {
        title: None,
        text: text_with_link(&phrase(&more_info), &more_info, SPAMBOT_LINK),
    }
}

/// `ChannelsLimitBox` (`boxes/premium_limits_box.cpp:544-628`).
#[must_use]
pub const fn channels_limit_box() -> UserFacingError {
    UserFacingError::LimitBox(LimitBoxKind::Channels)
}

#[path = "user_error_limits.rs"]
mod limits;
pub use limits::*;

/// `SubmitChatInvite` fail (`api/api_chat_invite.cpp:166-191`): `messages.importChatInvite`
/// after the user confirmed joining from an invite link.
#[must_use]
pub fn import_chat_invite(raw: &str, is_group: bool) -> UserFacingError {
    let failure = ApiFailure::parse("messages.importChatInvite", raw);
    if failure.is("CHANNELS_TOO_MUCH") {
        return channels_limit_box();
    }
    toast(if failure.is("INVITE_REQUEST_SENT") {
        if is_group {
            tr::lng_group_request_sent()
        } else {
            tr::lng_group_request_sent_channel()
        }
    } else if failure.is("USERS_TOO_MUCH") {
        tr::lng_group_invite_no_room()
    } else {
        tr::lng_group_invite_bad_link()
    })
}

/// `CheckChatInvite` fail (`api/api_chat_invite.cpp:743-757`): `messages.checkChatInvite` when
/// an invite link opens. A flood wait and a `400` show inform boxes; anything else nothing.
#[must_use]
pub fn check_chat_invite(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.checkChatInvite", raw);
    if failure.is_flood() {
        UserFacingError::Inform {
            title: None,
            text: tr::lng_flood_error(),
        }
    } else if failure.code() == Some(400) {
        UserFacingError::Inform {
            title: None,
            text: tr::lng_group_invite_bad_link(),
        }
    } else {
        UserFacingError::Silent
    }
}

#[path = "user_error_sites.rs"]
mod sites;
pub use sites::*;
#[path = "user_error_sites2.rs"]
mod sites2;
pub use sites2::*;
#[path = "user_error_sites3.rs"]
mod sites3;
pub use sites3::*;

#[cfg(test)]
#[path = "user_error_tests.rs"]
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "user_error_w4_tests.rs"]
mod w4_tests;
