//! Fails a test when the thread that draws the window waits for a request (tests only).
//!
//! [`crate::LiveSession::new`] marks the thread of the test: it calls the session as the window
//! does. A request sent in the background is polled by a thread of the runtime and never gets here.
//!
//! [`OPEN`] lists the requests that are still waited for, with the reason. Whoever moves one to the
//! background takes it out of the list; a request that is not in it must not be waited for at all.
//! Inside [`while_drawing`] the list does not count: tests of an action that is done use it, so
//! that the action cannot go back to a request that some other action still waits for.

use std::cell::Cell;

use tg_app_core::core_types::drawing_thread;

/// Requests that are still waited for: why, and their names.
const OPEN: &[(&str, &[&str])] = &[
    (
        "topics, the admin log, photos of chats, links to messages and ephemeral messages: work of their own",
        &[
            "channels.deleteChannel",
            "channels.editPhoto",
            "channels.exportMessageLink",
            "channels.getAdminLog",
            "channels.getAdminedPublicChannels",
            "channels.getFullChannel",
            "channels.getInactiveChannels",
            "channels.getMessageAuthor",
            "channels.getMessages",
            "channels.getParticipants",
            "channels.readMessageContents",
            "channels.reportAntiSpamFalsePositive",
            "channels.reportSpam",
            "channels.restrictSponsoredMessages",
            "channels.searchPosts",
            "chatlists.getLeaveChatlistSuggestions",
            "ephemeral.deleteMessage",
            "ephemeral.editMessage",
            "ephemeral.reportMessage",
            "ephemeral.sendMessage",
            "messages.createForumTopic",
            "messages.editChatPhoto",
            "messages.editForumTopic",
            "messages.getFullChat",
            "messages.toggleSuggestedPostApproval",
        ],
    ),
    (
        "payments, gifts and Stars: work of its own",
        &[
            "account.getPaidMessagesRevenue",
            "account.toggleNoPaidMessagesException",
            "contacts.exportNoPaidMessagesToken",
            "contacts.importNoPaidMessagesToken",
            "messages.getPaidReactionPrivacy",
            "payments.checkCanSendGift",
            "payments.deleteStarGift",
            "payments.getPaymentForm",
            "payments.getSavedStarGift",
            "payments.getSavedStarGifts",
            "payments.getStarGiftCollections",
            "payments.getStarGiftWithdrawalUrl",
            "payments.getStarsGiftOptions",
            "payments.getStarsStatus",
            "payments.getStarsTopupOptions",
            "payments.getStarsTransactions",
            "payments.saveStarGift",
            "payments.sendPaymentForm",
            "payments.sendStarsForm",
            "payments.toggleChatStarGiftNotifications",
            "payments.withdrawStarGift",
        ],
    ),
    (
        "stories: work of their own",
        &[
            "stories.getAlbumStories",
            "stories.getAlbums",
            "stories.getPinnedStories",
            "stories.getStoriesArchive",
            "stories.sendReaction",
            "stories.sendStory",
        ],
    ),
    (
        "calls",
        &[
            "phone.exportGroupCallInvite",
            "phone.inviteToGroupCall",
            "phone.saveDefaultGroupCallJoinAs",
            "phone.startScheduledGroupCall",
            "phone.toggleGroupCallStartSubscription",
        ],
    ),
    (
        "settings, profile and business",
        &[
            "account.acceptAuthorization",
            "account.changeAuthorizationSettings",
            "account.checkUsername",
            "account.confirmBotConnection",
            "account.confirmPhone",
            "account.createBusinessChatLink",
            "account.declinePasswordReset",
            "account.deleteBusinessChatLink",
            "account.disablePeerConnectedBot",
            "account.editBusinessChatLink",
            "account.getAuthorizationForm",
            "account.getBusinessChatLinks",
            "account.getChannelRestrictedStatusEmojis",
            "account.getConnectedBots",
            "account.getDefaultBackgroundEmojis",
            "account.getDefaultEmojiStatuses",
            "account.getDefaultGroupPhotoEmojis",
            "account.getDefaultProfilePhotoEmojis",
            "account.getPassword",
            "account.getPasswordSettings",
            "account.getSavedMusicIds",
            "account.getSavedRingtones",
            "account.getTmpPassword",
            "account.getUniqueGiftChatThemes",
            "account.getWebAuthorizations",
            "account.installTheme",
            "account.reorderUsernames",
            "account.reportProfilePhoto",
            "account.resendPasswordEmail",
            "account.resetPassword",
            "account.resetWebAuthorization",
            "account.resetWebAuthorizations",
            "account.saveMusic",
            "account.saveRingtone",
            "account.saveSecureValue",
            "account.saveTheme",
            "account.sendConfirmPhoneCode",
            "account.setGlobalPrivacySettings",
            "account.setMainProfileTab",
            "account.setPrivacy",
            "account.toggleConnectedBotPaused",
            "account.toggleSponsoredMessages",
            "account.toggleUsername",
            "account.updateBusinessAwayMessage",
            "account.updateBusinessGreetingMessage",
            "account.updateBusinessIntro",
            "account.updateBusinessLocation",
            "account.updateBusinessWorkHours",
            "account.updateColor",
            "account.updateConnectedBot",
            "account.updatePasswordSettings",
            "account.updatePersonalChannel",
            "account.uploadRingtone",
            "help.acceptTermsOfService",
            "help.getPassportConfig",
            "help.getPeerColors",
            "help.getPeerProfileColors",
            "help.getSupport",
            "help.getTermsOfServiceUpdate",
            "help.getTimezonesList",
            "help.hidePromoData",
            "messages.deletePhoneCallHistory",
            "messages.getQuickReplies",
            "messages.getQuickReplyMessages",
            "messages.getShareThemeBackdrops",
            "messages.saveDefaultSendAs",
            "messages.setShareTheme",
            "photos.deletePhotos",
            "photos.getUserPhotos",
            "photos.uploadContactProfilePhoto",
            "photos.uploadProfilePhoto",
        ],
    ),
    (
        "contacts and the profile of a person",
        &[
            "contacts.block",
            "contacts.getBirthdays",
            "contacts.getSponsoredPeers",
            "contacts.getStatuses",
            "contacts.getTopPeers",
            "contacts.importContactToken",
            "contacts.resetTopPeerRating",
            "contacts.resolveUsername",
            "contacts.search",
            "contacts.setBlocked",
            "contacts.toggleTopPeers",
            "users.getFullUser",
            "users.getRequirementsToContact",
            "users.getSavedMusic",
        ],
    ),
    (
        "files",
        &[
            "messages.sendMedia",
            "messages.sendMultiMedia",
            "messages.uploadMedia",
            "upload.getFile",
            "upload.saveFilePart",
        ],
    ),
    (
        "statistics",
        &["stats.getPollStats", "stats.loadAsyncGraph"],
    ),
    (
        "Mini Apps, widgets and what bots offer besides buttons",
        &[
            "bots.allowSendMessage",
            "bots.canSendMessage",
            "bots.checkDownloadFileParams",
            "bots.checkUsername",
            "bots.createBot",
            "bots.getAdminedBots",
            "bots.getBotInfo",
            "bots.getBotRecommendations",
            "bots.getPopularAppBots",
            "bots.getRequestedWebViewButton",
            "bots.reorderUsernames",
            "bots.setBotInfo",
            "bots.toggleUserEmojiStatusPermission",
            "bots.toggleUsername",
            "messages.checkUrlAuthMatchCode",
            "messages.editMessageWidgetData",
            "messages.editWidgetData",
            "messages.getAttachMenuBot",
            "messages.getBotApp",
            "messages.getBotWidgetQueryAnswer",
            "messages.getWidgetPublicData",
            "messages.requestChatJoinWebView",
            "messages.requestSimpleWebView",
            "messages.sendInlineBotResult",
            "messages.toggleBotInAttachMenu",
        ],
    ),
    (
        "the sets of stickers and emoji, and the owner of a set",
        &[
            "messages.clearRecentStickers",
            "messages.getAllStickers",
            "messages.getArchivedStickers",
            "messages.getAttachedStickers",
            "messages.getCustomEmojiDocuments",
            "messages.getEmojiGroups",
            "messages.getEmojiKeywordsLanguages",
            "messages.getEmojiStickers",
            "messages.getOldFeaturedStickers",
            "messages.getRecentStickers",
            "messages.getStickerSet",
            "messages.installStickerSet",
            "messages.readFeaturedStickers",
            "messages.reorderStickerSets",
            "messages.toggleStickerSets",
            "messages.uninstallStickerSet",
            "stickers.changeStickerPosition",
            "stickers.deleteStickerSet",
            "stickers.removeStickerFromSet",
            "stickers.renameStickerSet",
        ],
    ),
    (
        "advertisements, reports and fact checks",
        &[
            "messages.clickSponsoredMessage",
            "messages.deleteFactCheck",
            "messages.editFactCheck",
            "messages.getFactCheck",
            "messages.getSponsoredMessages",
            "messages.report",
            "messages.reportMessagesDelivery",
            "messages.reportSpam",
            "messages.reportSponsoredMessage",
            "messages.viewSponsoredMessage",
        ],
    ),
    (
        "text helpers and voice: translation, transcription, AI",
        &[
            "messages.composeRichMessageWithAI",
            "messages.getRichMessage",
            "messages.getWebPage",
            "messages.rateTranscribedAudio",
            "messages.transcribeAudio",
            "messages.translateRichMessage",
            "messages.translateText",
        ],
    ),
    (
        "what a list or a box shows when it opens",
        &[
            "messages.getAvailableReactions",
            "messages.getDefaultTagReactions",
            "messages.getExtendedMedia",
            "messages.getMessageReadParticipants",
            "messages.getMessagesReactions",
            "messages.getMessagesViews",
            "messages.getOutboxReadDate",
            "messages.getPeerSettings",
            "messages.getPollResults",
            "messages.getSavedReactionTags",
            "messages.getSearchResultsCalendar",
            "messages.getTopReactions",
            "messages.getUnreadMentions",
            "messages.getUnreadPollVotes",
            "messages.getUnreadReactions",
            "messages.search",
            "messages.searchGlobal",
        ],
    ),
    (
        "less frequent actions in a chat",
        &[
            "messages.editMessage",
            "messages.readDiscussion",
            "messages.readMessageContents",
            "messages.readSavedHistory",
            "messages.reorderPinnedSavedDialogs",
            "messages.sendMessage",
        ],
    ),
];

thread_local! {
    static STRICT: Cell<bool> = const { Cell::new(false) };
    /// The test calls the request functions where the app runs them.
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread of a test stands for one of the background.
pub(crate) fn is_background() -> bool {
    BACKGROUND.get()
}

/// The whole test calls request functions as the background does: they wait for their answers. Put
/// it before the session is made.
pub(crate) fn as_background() -> AsBackground {
    drawing_thread::mark(false);
    AsBackground(BACKGROUND.replace(true))
}

pub(crate) struct AsBackground(bool);

impl Drop for AsBackground {
    fn drop(&mut self) {
        BACKGROUND.set(self.0);
    }
}

/// This thread is one that draws from now on. Threads of a runtime are not: the background work
/// runs on them.
pub(crate) fn watch_this_thread() {
    if is_background() || tokio::runtime::Handle::try_current().is_ok() {
        return;
    }
    drawing_thread::watch(refuse);
    drawing_thread::mark(true);
}

/// `messages.sendVote` for `tg_tl::generated::functions::messages::SendVote`.
fn short_name(request: &str) -> String {
    let mut parts = request.rsplit("::");
    let name = parts.next().unwrap_or_default();
    let mut letters = name.chars();
    let name: String = letters
        .next()
        .map(|first| first.to_ascii_lowercase())
        .into_iter()
        .chain(letters)
        .collect();
    match parts.next() {
        Some("functions") | None => name,
        Some(space) => format!("{space}.{name}"),
    }
}

fn is_open(name: &str) -> bool {
    OPEN.iter().any(|(_, names)| names.contains(&name))
}

fn refuse(request: &'static str) {
    let name = short_name(request);
    assert!(
        !STRICT.get() && is_open(&name),
        "the thread that draws the window waits for {name}: send it in the background"
    );
}

/// Runs `action` as the window does; a request it waits for fails the test, whatever [`OPEN`] says.
pub(crate) fn while_drawing<T>(action: impl FnOnce() -> T) -> T {
    struct Restore(bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            drawing_thread::mark(self.0);
            STRICT.set(self.1);
        }
    }
    drawing_thread::watch(refuse);
    let _restore = Restore(drawing_thread::mark(true), STRICT.replace(true));
    action()
}

/// Runs a request function where the app runs it: not on the thread that draws.
pub(crate) fn in_background<T: Send>(ask: impl FnOnce() -> T + Send) -> T {
    let ask = || {
        let _background = as_background();
        ask()
    };
    std::thread::scope(|scope| scope.spawn(ask).join().expect("background thread"))
}

/// What a list shows once the server has sent it: read as the window does, which starts the
/// request, and once more after the answer.
pub(crate) fn once_loaded<T>(live: &crate::LiveSession, read: impl Fn() -> T) -> T {
    let _ = read();
    assert!(live.wait_for_lists(std::time::Duration::from_secs(20)));
    read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_named_as_telegram_names_it() {
        assert_eq!(
            short_name("tg_tl::generated::functions::messages::SendVote"),
            "messages.sendVote"
        );
    }

    #[test]
    #[should_panic(expected = "waits for messages.sendVote")]
    fn an_action_that_waits_for_its_request_fails_the_test() {
        while_drawing(|| drawing_thread::waits_for("functions::messages::SendVote"));
    }

    #[test]
    #[should_panic(expected = "waits for messages.thisIsNew")]
    fn a_new_request_that_is_waited_for_fails_every_test() {
        watch_this_thread();
        drawing_thread::waits_for("functions::messages::ThisIsNew");
    }

    #[test]
    fn requests_of_the_background_and_open_ones_are_let_through() {
        watch_this_thread();
        drawing_thread::waits_for("functions::account::GetPassword");
        let other = std::thread::spawn(|| drawing_thread::waits_for("functions::x::Y"));
        other.join().expect("a thread that does not draw may wait");
    }

    #[test]
    fn every_open_request_has_a_reason_and_is_listed_once() {
        let mut all: Vec<_> = OPEN.iter().flat_map(|(_, names)| *names).collect();
        assert!(
            OPEN.iter()
                .all(|(why, names)| !why.is_empty() && !names.is_empty())
        );
        let listed = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), listed);
    }
}
