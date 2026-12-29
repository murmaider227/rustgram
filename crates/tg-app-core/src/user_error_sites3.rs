//! Failure handlers of the chat's lists and boxes, quick replies and payment links, each a port
//! of the tdesktop `.fail()` handler it cites (TGB-2977). Paths are under `Telegram/SourceFiles/`.

use tg_lang::tr;

use crate::history::pending_sends::{BackgroundFailure, ChatAction};

use super::{ApiFailure, UserFacingError, error_type_toast, send_message, silent};

fn toast(text: String) -> UserFacingError {
    UserFacingError::Toast(text)
}

/// A setting of a group or channel that was not saved (`Controller::save…` of
/// `boxes/peers/edit_peer_info_box.cpp` and the boxes opened from it): the error type as a toast,
/// the limit box when the group could not become a supergroup (`ApiWrap::migrateFail`). Unlike
/// tdesktop, which resends a request that got no answer, this always says something. A text that
/// is not a failed request (a check made here) loses only its technical words.
#[must_use]
pub fn group_setting(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("group setting", raw);
    if failure.is("CHANNELS_TOO_MUCH") {
        return super::channels_limit_box();
    }
    toast(if failure.rpc().is_some() || super::got_no_answer(raw) {
        super::refused_text("group setting", raw)
    } else {
        super::in_plain_words(raw)
    })
}

/// People were not added to a group or channel, or to a group that was to be made with them
/// (`ShowAddParticipantsError` in `boxes/add_contact_box.cpp`). A box after `PEER_FLOOD`, for its
/// link to @SpamBot.
#[must_use]
pub fn people_not_added(raw: &str, to_channel: bool) -> UserFacingError {
    if ApiFailure::parse("channels.inviteToChannel", raw).is("PEER_FLOOD") {
        // The text about channels is the one about messages.
        return super::spambot_inform(if to_channel {
            tr::lng_cant_send_to_not_contact
        } else {
            tr::lng_cant_invite_not_contact
        });
    }
    group_setting(raw)
}

/// Who posts a story, for [`story_refused`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoryPoster {
    /// A group, and not a channel or the account itself.
    pub is_group: bool,
    /// The account has Telegram Premium.
    pub is_premium: bool,
    /// Premium is sold (`session->premiumPossible()`).
    pub premium_possible: bool,
}

/// Why a story was not posted (`CanSendStoryFromError` in `api/api_stories.cpp`,
/// `ShowCanSendStoryError`, `StoriesCountLimitBox` and the weekly and monthly one of
/// `boxes/premium_limits_box.cpp`). Never empty.
#[must_use]
pub fn story_refused(raw: &str, poster: StoryPoster) -> String {
    let failure = ApiFailure::parse("stories.sendStory", raw);
    let name = failure.error_type().unwrap_or_default();
    let limits = tg_payments::premium::PremiumLimits::new(poster.is_premium);
    let limit = |key: &str, free: i32, premium: i32| {
        let (key, fallback) = if poster.is_premium {
            (format!("{key}_limit_premium"), premium)
        } else {
            (format!("{key}_limit_default"), free)
        };
        limits.overrides.get(&key).copied().unwrap_or(fallback)
    };
    let offers = !poster.is_premium && poster.premium_possible;
    let text = if name == "PREMIUM_ACCOUNT_REQUIRED" {
        "Only Telegram Premium subscribers can post stories.".to_owned()
    } else if name.contains("BOOSTS_REQUIRED") {
        if poster.is_group {
            tr::lng_story_boosts_required_group()
        } else {
            tr::lng_story_boosts_required()
        }
    } else if name == "STORIES_TOO_MUCH" {
        let count = limit("story_expiring", 50, 100);
        if offers {
            tr::lng_story_limit_count(count)
        } else {
            tr::lng_story_limit_count_premium(count)
        }
    } else if name.starts_with("STORY_SEND_FLOOD_WEEKLY") {
        let count = limit("stories_sent_weekly", 7, 70);
        if offers {
            tr::lng_story_limit_weekly(count)
        } else {
            tr::lng_story_limit_weekly_premium(count)
        }
    } else if name.starts_with("STORY_SEND_FLOOD_MONTHLY") {
        let count = limit("stories_sent_monthly", 30, 300);
        if offers {
            tr::lng_story_limit_monthly(count)
        } else {
            tr::lng_story_limit_monthly_premium(count)
        }
    } else if name.starts_with("STORY_LIVE_ALREADY") {
        tr::lng_story_live_already()
    } else {
        return super::box_error("stories", raw);
    };
    text.replace("**", "")
}

/// `messages.getMessageReactionsList` for the "who reacted" list
/// (`history/view/reactions/history_view_reactions_list.cpp:440-480`): no failure handler.
#[must_use]
pub fn reactions_list(raw: &str) -> UserFacingError {
    silent("messages.getMessageReactionsList", raw)
}

/// `messages.togglePaidReactionPrivacy` (`data/data_message_reactions.cpp:1815-1844`): the
/// handler only finishes the local send; nothing is shown.
#[must_use]
pub fn paid_reaction_privacy(raw: &str) -> UserFacingError {
    silent("messages.togglePaidReactionPrivacy", raw)
}

/// `messages.reportReaction` (`api/api_report.cpp:198-212`): no failure handler.
#[must_use]
pub fn report_reaction(raw: &str) -> UserFacingError {
    silent("messages.reportReaction", raw)
}

/// `messages.deleteParticipantReaction(s)` (`apiwrap.cpp:1570-1600`): no failure handler.
#[must_use]
pub fn delete_participant_reactions(raw: &str) -> UserFacingError {
    silent("messages.deleteParticipantReaction", raw)
}

/// `messages.getPollVotes` (`info/polls/info_polls_results_inner_widget.cpp:326-375`): the
/// handler only clears the request id.
#[must_use]
pub fn poll_votes(raw: &str) -> UserFacingError {
    silent("messages.getPollVotes", raw)
}

/// `messages.getPollResults` (`api/api_polls.cpp:465-478`): nothing is shown.
#[must_use]
pub fn reload_poll_results(raw: &str) -> UserFacingError {
    silent("messages.getPollResults", raw)
}

/// `stats.getPollStats` (`api/api_polls.cpp:520-535`, shown by
/// `history/view/media/menu/history_view_poll_menu.cpp:310-350`): the stats area's label shows
/// the error type, or "No votes" when there is none.
#[must_use]
pub fn poll_stats_label(raw: &str) -> String {
    ApiFailure::parse("stats.getPollStats", raw)
        .error_type()
        .map_or_else(tr::lng_polls_votes_none, str::to_owned)
}

/// `messages.search` inside a chat (`api/api_messages_search.cpp:143-153`): nothing is shown;
/// the search just ends.
#[must_use]
pub fn chat_search(raw: &str) -> UserFacingError {
    silent("messages.search", raw)
}

/// Adding a message to a quick-reply shortcut sends it (`messages.sendMessage` with
/// `quick_reply_shortcut`), so it fails like any send (`ApiWrap::sendMessageFail`).
#[must_use]
pub fn quick_reply_send(raw: &str) -> UserFacingError {
    send_message(raw, super::SendTarget::User)
}

/// A payments, Passport or gift link that failed to load.
///
/// * an invoice: `payments.getPaymentForm` ([`super::load_payment_screen`]);
/// * a Passport form: `FormController::formFail` (`passport/passport_form_controller.cpp:2623-2630`)
///   shows "Sorry, there was an error..." and the error type;
/// * a unique gift: `core/local_url_handlers.cpp:2393-2397`, `ShowGiftErrorToast` or
///   `"Error: " + type`;
/// * anything else: the error type.
#[must_use]
pub fn payments_link(kind: PaymentsLinkKind, raw: &str) -> UserFacingError {
    match kind {
        PaymentsLinkKind::Invoice => super::load_payment_screen(raw),
        PaymentsLinkKind::Passport => {
            let failure = ApiFailure::parse("account.getAuthorizationForm", raw);
            match failure.error_type() {
                Some(_) => toast(tr::lng_passport_form_error()),
                None => UserFacingError::Silent,
            }
        }
        PaymentsLinkKind::UniqueGift => {
            let failure = ApiFailure::parse("payments.getUniqueStarGift", raw);
            match failure.error_type() {
                Some("STARGIFT_ALREADY_BURNED") => toast(tr::lng_gift_burned_message()),
                Some("STARGIFT_MESSAGE_INVALID") => toast(tr::lng_gift_send_message_restricted()),
                Some(name) => toast(super::server_refusal(name)),
                None => UserFacingError::Silent,
            }
        }
        PaymentsLinkKind::Other => error_type_toast("payments link", raw),
    }
}

/// Which payments link failed, for [`payments_link`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentsLinkKind {
    /// `tg://invoice`, `t.me/$slug`.
    Invoice,
    /// `tg://passport`, `tg://resolve?domain=telegrampassport`.
    Passport,
    /// `t.me/nft/<slug>`.
    UniqueGift,
    /// Another payments screen.
    Other,
}

/// Chat requests whose tdesktop counterparts have no failure UI: accepting a contact and
/// reporting spam from the contact bar (`history/view/history_view_contact_status.cpp:917`,
/// `967`), toggling translations (`data/data_peer.cpp:862`), pausing or disabling a Business
/// bot (`data/business/data_business_chatbots.cpp:161-212`, the peer settings are reloaded),
/// the default "send as" peer (`main/session/send_as_peers.cpp:94`), a saved reaction tag and
/// the default reaction (`data/data_message_reactions.cpp:512-516`, `582`), a to-do item toggle
/// (`api/api_todo_lists.cpp:193-201`), "block from replies" (`window/window_peer_menu.cpp:2847`)
/// and a message translation (`lang/translate_mtproto_provider.cpp:101-149`, `failAll`).
#[must_use]
pub fn chat_silent(site: &str, raw: &str) -> UserFacingError {
    silent(site, raw)
}

/// `messages.sendVote` (`api/api_polls.cpp:345-358`): only a vote restriction shows a toast
/// (`ShowVoteRestrictionToast`, not ported); anything else nothing.
#[must_use]
pub fn poll_vote(raw: &str) -> UserFacingError {
    silent("messages.sendVote", raw)
}

/// Editing a message from the compose field (`history/history_widget.cpp:5724-5746`): the same
/// decision as the quick-reply editor.
#[must_use]
pub fn edit_message(raw: &str) -> UserFacingError {
    super::edit_quick_reply_message(raw)
}

/// `messages.addPollAnswer` (`history/view/history_view_add_poll_option.cpp:469-485`,
/// `mapErrorToText`).
#[must_use]
pub fn add_poll_option(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.addPollAnswer", raw);
    let Some(name) = failure.error_type() else {
        return UserFacingError::Silent;
    };
    toast(if name == "POLL_ANSWERS_TOO_MUCH" {
        tr::lng_polls_max_options_reached()
    } else if name == "POLL_ANSWER_DUPLICATE" {
        tr::lng_polls_add_option_duplicate()
    } else if name.starts_with("POLL") && name.contains("CLOSE") {
        tr::lng_polls_add_option_closed()
    } else {
        tr::lng_polls_add_option_error()
    })
}

/// Accepting a suggested birthday (`core/local_url_handlers.cpp:1065-1069`): a flood wait or
/// `"Error: " + type`.
#[must_use]
pub fn suggested_birthday(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("account.updateBirthday", raw);
    match failure.error_type() {
        Some(name) if name.starts_with("FLOOD_WAIT_") => toast(tr::lng_flood_error()),
        Some(name) => toast(format!("Error: {name}")),
        None => UserFacingError::Silent,
    }
}

/// `messages.editFactCheck` / `deleteFactCheck` (`data/components/factchecks.cpp:200-215`): the
/// error type in a toast.
#[must_use]
pub fn factcheck(raw: &str) -> UserFacingError {
    error_type_toast("messages.editFactCheck", raw)
}

/// `ApiWrap::joinChannel` fail (`apiwrap.cpp`): `channels.joinChannel` of a public group or channel.
#[must_use]
pub fn join_channel(raw: &str, is_group: bool) -> UserFacingError {
    let failure = ApiFailure::parse("channels.joinChannel", raw);
    let text = match failure.error_type() {
        Some("CHANNELS_TOO_MUCH") => return super::channels_limit_box(),
        Some("INVITE_REQUEST_SENT") if is_group => tr::lng_group_request_sent(),
        Some("INVITE_REQUEST_SENT") => tr::lng_group_request_sent_channel(),
        Some("CHANNEL_PRIVATE" | "CHANNEL_PUBLIC_GROUP_NA" | "USER_BANNED_IN_CHANNEL") => {
            if is_group {
                tr::lng_group_not_accessible()
            } else {
                tr::lng_channel_not_accessible()
            }
        }
        Some("USERS_TOO_MUCH") => tr::lng_group_full(),
        // Not an error of the server: it answered with a Mini App.
        Some("JOIN_WEB_VIEW") => {
            "You have not joined: this chat asks something in a Mini App first.".to_owned()
        }
        _ if failure.is_flood() => tr::lng_flood_error(),
        Some(_) => "You have not joined. The server refused it.".to_owned(),
        None => "You have not joined. The server did not answer.".to_owned(),
    };
    toast(text)
}

/// An everyday action the server refused or did not answer. tdesktop mostly shows nothing there;
/// here the change is already on screen and goes back, so the person is told.
#[must_use]
pub fn chat_action(action: &ChatAction, raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("chat action", raw);
    // What became of Stars is told in words of our own (`money.rs`): "not sent" may be wrong.
    if *action == ChatAction::PaidReaction
        && failure.error_type().is_none()
        && !super::got_no_answer(raw)
    {
        return toast(raw.to_owned());
    }
    let what = match action {
        ChatAction::Join(is_group) => return join_channel(raw, *is_group),
        ChatAction::Vote => "Your vote was not counted.".to_owned(),
        ChatAction::RetractVote => "Your vote was not taken back.".to_owned(),
        ChatAction::StopPoll => "The poll was not closed.".to_owned(),
        ChatAction::Reaction => "The reaction was not changed.".to_owned(),
        ChatAction::PaidReaction => "The Stars were not sent.".to_owned(),
        ChatAction::PaidPrivacy => "Who sees your Stars was not changed.".to_owned(),
        ChatAction::Pin => "The message was not pinned.".to_owned(),
        ChatAction::Unpin => "The message was not unpinned.".to_owned(),
        ChatAction::UnpinAll => "The messages were not unpinned.".to_owned(),
        ChatAction::Tick => "The checklist was not changed.".to_owned(),
        ChatAction::AddTasks(tasks) => {
            let tasks = tasks.join("”, “");
            format!("The checklist did not get “{tasks}”.")
        }
        ChatAction::EditChecklist => "The checklist was not saved.".to_owned(),
        ChatAction::Mute => "The notifications of the chat were not changed.".to_owned(),
        ChatAction::Sound => "The sound of the chat was not changed.".to_owned(),
        ChatAction::Archive => "The chat was not moved.".to_owned(),
        ChatAction::PinChat => "The pinned chats were not changed.".to_owned(),
        ChatAction::Folder => "The folder was not changed.".to_owned(),
        ChatAction::PinTopic => "The pinned topics were not changed.".to_owned(),
        ChatAction::CloseTopic => "The topic was not changed.".to_owned(),
        ChatAction::HideTranslation => "The translate bar was not hidden.".to_owned(),
        ChatAction::RenameTag => "The tag was not renamed.".to_owned(),
        ChatAction::ClearRecentStickers => "The recent stickers were not cleared.".to_owned(),
        ChatAction::RemoveStickerSet => "The set was not removed.".to_owned(),
        ChatAction::ArchiveStickerSet => "The set was not moved.".to_owned(),
        ChatAction::OrderPins => "The order was not changed.".to_owned(),
        ChatAction::MarkUnread(true) => "The chat was not marked as unread.".to_owned(),
        ChatAction::MarkUnread(false) | ChatAction::ReadAll => {
            "The chat was not marked as read.".to_owned()
        }
        ChatAction::ClearHistory => "The messages were not deleted; they are back.".to_owned(),
        ChatAction::DeleteChat => "The chat was not deleted; it is back in the list.".to_owned(),
        ChatAction::Block(true) => "The user was not blocked.".to_owned(),
        ChatAction::Block(false) => "The user was not unblocked.".to_owned(),
        ChatAction::ReportSpam | ChatAction::ReportReaction => {
            "The report was not sent.".to_owned()
        }
        ChatAction::AddContact => "The contact was not added.".to_owned(),
        ChatAction::DefaultReaction => "The quick reaction was not changed.".to_owned(),
        ChatAction::DeleteTopic => "The messages were not deleted.".to_owned(),
        ChatAction::FaveSticker => "The favorite stickers were not changed.".to_owned(),
        ChatAction::AddStickerSet => "The set was not added.".to_owned(),
        ChatAction::SaveGif => "The saved GIFs were not changed.".to_owned(),
        ChatAction::DeleteReaction => "The reaction was not deleted.".to_owned(),
        ChatAction::JoinRequest => "The request to join was not answered.".to_owned(),
        ChatAction::InlineResult => "The result of the bot was not sent.".to_owned(),
        ChatAction::AttachMenu(true) => "The bot was not added to the menu.".to_owned(),
        ChatAction::AttachMenu(false) => "The bot is still in the menu.".to_owned(),
        ChatAction::BotCommand => "The bot did not get the command.".to_owned(),
        ChatAction::SharePhone => "Your phone number was not shared.".to_owned(),
        ChatAction::AddPollOption => "The answer was not added to the poll.".to_owned(),
        ChatAction::DeleteStory => "The story was not deleted.".to_owned(),
        ChatAction::StoryInProfile(true) => "The story was not saved to the profile.".to_owned(),
        ChatAction::StoryInProfile(false) => {
            "The story was not removed from the profile.".to_owned()
        }
        ChatAction::PinStory => "The pinned stories were not changed.".to_owned(),
        ChatAction::StoryOrder => "The order of the stories was not changed.".to_owned(),
        ChatAction::HideStories(true) => "The stories were not hidden.".to_owned(),
        ChatAction::HideStories(false) => "The stories are still hidden.".to_owned(),
        ChatAction::HideMyStories(true) => "Your stories were not hidden.".to_owned(),
        ChatAction::HideMyStories(false) => "Your stories are still hidden.".to_owned(),
        ChatAction::StealthMode => "Stealth Mode was not enabled.".to_owned(),
        ChatAction::SharePeers => "Nothing was shared with the bot.".to_owned(),
        ChatAction::RemoveTopPeer => "The frequent contacts were not changed.".to_owned(),
        ChatAction::HideAnnouncement => "The announcement was not hidden.".to_owned(),
        ChatAction::BusinessBot => "The bot was not changed.".to_owned(),
        ChatAction::SendAs => "The sender was not changed.".to_owned(),
        ChatAction::JoinCallAs => "Who you join as was not saved for the next time.".to_owned(),
        ChatAction::StartCall => "The call was not started.".to_owned(),
        ChatAction::CallReminder => "The reminder was not changed.".to_owned(),
        ChatAction::Setting => "The setting was not changed.".to_owned(),
        ChatAction::StartBot => "The bot is unblocked, but it was not started.".to_owned(),
    };
    // Words of our own: the error of the server never gets here.
    let reason = match failure.error_type() {
        _ if failure.is_flood() => tr::lng_flood_error(),
        Some("REACTIONS_TOO_MANY") => "The message has too many different reactions.".to_owned(),
        Some("REACTION_INVALID") => "This reaction is not allowed here.".to_owned(),
        Some("MESSAGE_POLL_CLOSED") => "The poll is closed.".to_owned(),
        Some("REVOTE_NOT_ALLOWED") => "You have voted already.".to_owned(),
        Some("PIN_RESTRICTED" | "CHAT_ADMIN_REQUIRED" | "CHAT_WRITE_FORBIDDEN") => {
            "You don't have the right to do that.".to_owned()
        }
        Some("PINNED_DIALOGS_TOO_MUCH" | "PINNED_TOO_MUCH") => {
            "Too many chats are pinned already.".to_owned()
        }
        Some("BALANCE_TOO_LOW") => "You don't have enough Stars.".to_owned(),
        Some(_) => "The server refused it.".to_owned(),
        // Nobody knows whether the server took the Stars.
        None if *action == ChatAction::PaidReaction => {
            "The server did not answer: look at the message before you try again.".to_owned()
        }
        None => "The server did not answer.".to_owned(),
    };
    toast(format!("{what} {reason}"))
}

/// Something done in the background failed.
#[must_use]
pub fn background_failure(failure: &BackgroundFailure) -> UserFacingError {
    match failure {
        BackgroundFailure::Send { error } => super::unsent_message(error),
        BackgroundFailure::Delete {
            scheduled,
            count,
            error,
        } => super::delete_messages(error, *count, *scheduled),
        BackgroundFailure::Action { action, error } => chat_action(action, error),
    }
}

/// How long a gift cannot be sold or given away yet (`ShowResaleGiftLater`, `ShowTransferGiftLater`).
#[must_use]
pub fn gift_locked_for(transfer: bool, seconds: i64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600, (seconds / 60).max(1));
    let duration = if days > 0 {
        tr::lng_days(days)
    } else if hours > 0 {
        tr::lng_hours(hours)
    } else {
        tr::lng_minutes(minutes)
    };
    let text = if transfer {
        tr::lng_gift_transfer_early(&duration)
    } else {
        tr::lng_gift_resale_early(&duration)
    };
    format!("{}\n{text}", tr::lng_gift_resale_transfer_early_title())
}

/// Why something was not done with a gift of a profile: the names `Ui::ShowGiftErrorToast`,
/// `TransferGift`, `UpdateGiftSellPrice`, `RequestOurForm` and `EditCollectionBox` know, and
/// [`super::box_error`] for all others. Never empty.
#[must_use]
pub fn gift_refused(raw: &str) -> String {
    let failure = ApiFailure::parse("gifts", raw);
    let Some(rpc) = failure.rpc() else {
        return super::box_error("gifts", raw);
    };
    let seconds = i64::from(rpc.value.unwrap_or(0));
    match rpc.name.as_str() {
        "STARGIFT_ALREADY_BURNED" => tr::lng_gift_burned_message(),
        "STARGIFT_MESSAGE_INVALID" => tr::lng_gift_send_message_restricted(),
        "USER_DISALLOWED_STARGIFTS" => tr::lng_edit_privacy_gifts_restricted(),
        "COLLECTIONS_TOO_MANY" => format!(
            "{}\n{}",
            tr::lng_gift_collection_limit_title(),
            tr::lng_gift_collection_limit_text()
        ),
        name if name.starts_with("STARGIFT_TRANSFER_TOO_EARLY_") => gift_locked_for(true, seconds),
        name if name.starts_with("STARGIFT_RESELL_TOO_EARLY_") => gift_locked_for(false, seconds),
        _ => super::box_error("gifts", raw),
    }
}
