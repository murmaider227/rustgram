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
        "management of groups, channels and communities: work of its own",
        &[
            "bots.setCustomVerification",
            "channels.checkUsername",
            "channels.convertToGigagroup",
            "channels.createChannel",
            "channels.deactivateAllUsernames",
            "channels.deleteChannel",
            "channels.deleteParticipantHistory",
            "channels.editAdmin",
            "channels.editBanned",
            "channels.editPhoto",
            "channels.editTitle",
            "channels.exportMessageLink",
            "channels.getAdminLog",
            "channels.getAdminedPublicChannels",
            "channels.getChannelRecommendations",
            "channels.getFullChannel",
            "channels.getGroupsForDiscussion",
            "channels.getInactiveChannels",
            "channels.getMessageAuthor",
            "channels.getMessages",
            "channels.getParticipants",
            "channels.readMessageContents",
            "channels.reorderUsernames",
            "channels.reportAntiSpamFalsePositive",
            "channels.reportSpam",
            "channels.restrictSponsoredMessages",
            "channels.searchPosts",
            "channels.setBoostsToUnblockRestrictions",
            "channels.setDiscussionGroup",
            "channels.setEmojiStickers",
            "channels.setMainProfileTab",
            "channels.setStickers",
            "channels.toggleAntiSpam",
            "channels.toggleAutotranslation",
            "channels.toggleForum",
            "channels.toggleParticipantsHidden",
            "channels.togglePreHistoryHidden",
            "channels.toggleSlowMode",
            "channels.toggleUsername",
            "channels.toggleViewForumAsMessages",
            "channels.updateColor",
            "channels.updatePaidMessagesPrice",
            "channels.updateUsername",
            "chatlists.getLeaveChatlistSuggestions",
            "communities.create",
            "communities.getJoinedCommunities",
            "communities.getParticipantJoinedChats",
            "communities.getPeerLinkRequests",
            "communities.toggleAllPeerLinkRequestApproval",
            "communities.toggleCommunityCollapsedInDialogs",
            "communities.toggleParticipantBanned",
            "communities.togglePeerLink",
            "communities.togglePeerLinkRequestApproval",
            "ephemeral.deleteAllWelcomeMessages",
            "ephemeral.deleteMessage",
            "ephemeral.deleteWelcomeMessage",
            "ephemeral.editMessage",
            "ephemeral.getWelcomeMessages",
            "ephemeral.reportMessage",
            "ephemeral.sendMessage",
            "messages.addChatUser",
            "messages.createForumTopic",
            "messages.deleteExportedChatInvite",
            "messages.deleteParticipantReaction",
            "messages.deleteParticipantReactions",
            "messages.deleteRevokedExportedChatInvites",
            "messages.deleteTopicHistory",
            "messages.editChatAdmin",
            "messages.editChatCreator",
            "messages.editChatDefaultBannedRights",
            "messages.editChatPhoto",
            "messages.editExportedChatInvite",
            "messages.editForumTopic",
            "messages.exportChatInvite",
            "messages.getAdminsWithInvites",
            "messages.getChatInviteImporters",
            "messages.getExportedChatInvites",
            "messages.getForumTopics",
            "messages.getForumTopicsByID",
            "messages.getFullChat",
            "messages.getFutureChatCreatorAfterLeave",
            "messages.hideAllChatJoinRequests",
            "messages.hideChatJoinRequest",
            "messages.migrateChat",
            "messages.setChatAvailableReactions",
            "messages.setHistoryTTL",
            "messages.toggleNoForwards",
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
            "contacts.acceptContact",
            "contacts.block",
            "contacts.blockFromReplies",
            "contacts.deleteContacts",
            "contacts.exportContactToken",
            "contacts.getBirthdays",
            "contacts.getSponsoredPeers",
            "contacts.getStatuses",
            "contacts.getTopPeers",
            "contacts.importContactToken",
            "contacts.importContacts",
            "contacts.resetTopPeerRating",
            "contacts.resolveUsername",
            "contacts.search",
            "contacts.setBlocked",
            "contacts.toggleTopPeers",
            "contacts.updateContactNote",
            "users.getFullUser",
            "users.getRequirementsToContact",
            "users.getSavedMusic",
            "users.suggestBirthday",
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
            "messages.sendBotRequestedPeer",
            "messages.sendInlineBotResult",
            "messages.startBot",
            "messages.toggleBotInAttachMenu",
        ],
    ),
    (
        "the sets of stickers and emoji, and the owner of a set",
        &[
            "messages.clearRecentStickers",
            "messages.faveSticker",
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
            "messages.saveGif",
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
            "messages.hidePeerSettingsBar",
            "messages.report",
            "messages.reportMessagesDelivery",
            "messages.reportReaction",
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
            "messages.getCommonChats",
            "messages.getDefaultTagReactions",
            "messages.getDiscussionMessage",
            "messages.getExtendedMedia",
            "messages.getMessageReadParticipants",
            "messages.getMessagesReactions",
            "messages.getMessagesViews",
            "messages.getOutboxReadDate",
            "messages.getPeerSettings",
            "messages.getPinnedSavedDialogs",
            "messages.getPollResults",
            "messages.getReplies",
            "messages.getSavedDialogs",
            "messages.getSavedHistory",
            "messages.getSavedReactionTags",
            "messages.getScheduledHistory",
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
            "messages.deleteChat",
            "messages.deleteSavedHistory",
            "messages.editMessage",
            "messages.readDiscussion",
            "messages.readMessageContents",
            "messages.readSavedHistory",
            "messages.reorderPinnedSavedDialogs",
            "messages.sendMessage",
            "messages.toggleSavedDialogPin",
        ],
    ),
];

thread_local! {
    static STRICT: Cell<bool> = const { Cell::new(false) };
}

/// This thread is one that draws from now on. Threads of a runtime are not: the background work
/// runs on them.
pub(crate) fn watch_this_thread() {
    if tokio::runtime::Handle::try_current().is_ok() {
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
    std::thread::scope(|scope| scope.spawn(ask).join().expect("background thread"))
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
