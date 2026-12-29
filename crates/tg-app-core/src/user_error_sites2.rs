//! Failure handlers of the history, bots, settings, media, info, payments, calls and Business
//! screens, each a port of the tdesktop `.fail()` handler it cites (TGB-2957). Paths are under
//! `Telegram/SourceFiles/`.

use tg_lang::tr;

use super::{
    ApiFailure, LimitBoxKind, UserFacingError, error_type_toast, refused_text, server_refusal,
    silent,
};

fn toast(text: String) -> UserFacingError {
    UserFacingError::Toast(text)
}

fn inform(text: String) -> UserFacingError {
    UserFacingError::Inform { title: None, text }
}

/// `MTP::IsFloodError` → `lng_flood_error`, `406` → nothing, anything else the error type: the
/// `ShowFreeToast` / share-theme handlers (`info/profile/info_profile_qr_link.cpp:85-91`,
/// `info/profile/info_profile_share_theme.cpp:26-32`).
fn flood_or_error_type(failure: &ApiFailure) -> UserFacingError {
    match failure.rpc() {
        Some(rpc) if rpc.is_flood_error() => toast(tr::lng_flood_error()),
        Some(rpc) if !rpc.is_ignored() => toast(server_refusal(&rpc.name)),
        _ => UserFacingError::Silent,
    }
}

/// The location for a "Share location" bot button is unavailable
/// (`api/api_bot.cpp:379-383`): an inform box.
#[must_use]
pub fn location_unavailable(raw: &str) -> UserFacingError {
    let _ = ApiFailure::parse("geolocation", raw);
    inform(tr::lng_bot_share_location_unavailable())
}

/// Pressing a bot callback button (`api/api_bot.cpp:157-172`): no error is shown.
#[must_use]
pub fn bot_callback(raw: &str) -> UserFacingError {
    silent("messages.getBotCallbackAnswer", raw)
}

/// Pressing a bot button in a chat. tdesktop stops the turning button without a word; here the
/// person is told that nothing will come.
#[must_use]
pub fn bot_button(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.getBotCallbackAnswer", raw);
    toast(match failure.error_type() {
        None | Some("BOT_RESPONSE_TIMEOUT") => "The bot did not answer.".to_owned(),
        Some(_) if failure.is_flood() => tr::lng_flood_error(),
        Some(_) => "The button did not work.".to_owned(),
    })
}

/// The own phone number was not sent to a bot.
#[must_use]
pub fn phone_not_shared(raw: &str) -> UserFacingError {
    let reason = refused_text("messages.sendMedia", raw);
    toast(format!("Your phone number was not shared. {reason}"))
}

/// A login button was agreed to, and the server did not do it.
#[must_use]
pub fn login_refused(raw: &str) -> UserFacingError {
    let reason = refused_text("messages.acceptUrlAuth", raw);
    toast(format!("You are not logged in. {reason}"))
}

/// Why a bot button that needs the cloud password cannot be used at all (`PrePasswordErrorBox` and
/// `TransferPasswordError`, `boxes/passcode_box.cpp`): title and text of the box. `None` when the
/// password is to be asked for.
#[must_use]
pub fn bot_password_blocked(raw: &str) -> Option<(String, String)> {
    let failure = ApiFailure::parse("messages.getBotCallbackAnswer", raw);
    let error = failure.error_type()?;
    let later = error.starts_with("PASSWORD_TOO_FRESH_") || error.starts_with("SESSION_TOO_FRESH_");
    if !later && error != "PASSWORD_MISSING" {
        return None;
    }
    let mut lines = vec![
        tr::lng_bots_password_confirm_check_about(),
        tr::lng_rights_transfer_check_password(),
        tr::lng_rights_transfer_check_session(),
    ];
    if later {
        lines.push(tr::lng_rights_transfer_check_later());
    }
    let text = lines.join("\n\n").replace("**", "");
    Some((tr::lng_rights_transfer_check(), text))
}

/// Why the cloud password for a bot button did not do (`PasscodeBox::handleCustomCheckError`).
/// Unlike tdesktop, which leaves the box without a word, any other error shows its type.
#[must_use]
pub fn bot_password_failed(raw: &str) -> String {
    let failure = ApiFailure::parse("messages.getBotCallbackAnswer", raw);
    match failure.error_type() {
        Some("PASSWORD_HASH_INVALID" | "SRP_PASSWORD_CHANGED") => tr::lng_cloud_password_wrong(),
        _ => refused_text("messages.getBotCallbackAnswer", raw),
    }
}

/// `payments.getStarsRevenueWithdrawalUrl` (`Api::HandleWithdrawalButton`): why the money cannot be
/// taken out.
#[must_use]
pub fn withdrawal_failed(raw: &str) -> String {
    let failure = ApiFailure::parse("payments.getStarsRevenueWithdrawalUrl", raw);
    match failure.error_type() {
        Some("PASSWORD_HASH_INVALID" | "SRP_PASSWORD_CHANGED") => tr::lng_cloud_password_wrong(),
        _ => match bot_password_blocked(raw) {
            // The first part is about bots.
            Some((_, text)) => text.split("\n\n").skip(1).collect::<Vec<_>>().join("\n\n"),
            None => super::box_error("payments.getStarsRevenueWithdrawalUrl", raw),
        },
    }
}

/// `messages.acceptUrlAuth` from a login-URL button (`boxes/url_auth_box.cpp:428-430`): no
/// error; the URL opens without authorization.
#[must_use]
pub fn accept_url_auth_button(raw: &str) -> UserFacingError {
    silent("messages.acceptUrlAuth", raw)
}

/// `messages.acceptUrlAuth` from a link (`boxes/url_auth_box.cpp:567-585`): a toast naming the
/// domain (title + text).
#[must_use]
pub fn accept_url_auth_link(raw: &str, domain: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.acceptUrlAuth", raw);
    if failure.is("URL_EXPIRED") {
        return toast(tr::lng_url_auth_phone_toast_bad_expired());
    }
    toast(format!(
        "{}\n{}",
        tr::lng_url_auth_phone_toast_bad_title(),
        tr::lng_url_auth_phone_toast_bad(domain)
    ))
}

/// `messages.transcribeAudio` (`api/api_transcribes.cpp:219-231`): the failure is written into
/// the voice bubble ([`transcribe_bubble_text`]), with no toast or box.
#[must_use]
pub fn transcribe_audio(raw: &str) -> UserFacingError {
    silent("messages.transcribeAudio", raw)
}

/// The italic text a voice or round-video bubble shows after a failed transcription
/// (`history/view/media/history_view_document.cpp:533-538`): `MSG_VOICE_TOO_LONG` has its own
/// text, any other failure "Failed".
#[must_use]
pub fn transcribe_bubble_text(too_long: bool) -> String {
    if too_long {
        tr::lng_audio_transcribe_long()
    } else {
        tr::lng_attach_failed()
    }
}

/// `messages.getInlineBotResults` (`inline_bots/inline_results_widget.cpp:476-480`): nothing.
#[must_use]
pub fn inline_query(raw: &str) -> UserFacingError {
    silent("messages.getInlineBotResults", raw)
}

/// Theme and wallpaper requests whose tdesktop handlers show nothing: the cloud catalogs,
/// installing a theme, uploading/installing/resetting/removing a wallpaper, the chat theme,
/// gift themes (`data/data_cloud_themes.cpp:298-303`, `504-506`, `533-535`, `642-645`,
/// `boxes/background_box.cpp:336-371`, `boxes/background_preview_box.cpp:630-678`).
#[must_use]
pub fn theme_sync(site: &str, raw: &str) -> UserFacingError {
    silent(site, raw)
}

/// Saving an edited cloud theme (`window/themes/window_theme_editor_box.cpp:918-939`). Title and
/// link errors mark the fields in tdesktop; here a sentence says which one it is.
#[must_use]
pub fn save_cloud_theme(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("account.createTheme/updateTheme", raw);
    if failure.is("THEME_SLUG_OCCUPIED") {
        toast(tr::lng_create_channel_link_occupied())
    } else if failure.is("THEME_SLUG_INVALID") {
        toast(tr::lng_create_channel_link_invalid())
    } else if failure.is("THEME_TITLE_INVALID") {
        toast("This name can't be used for a theme.".to_owned())
    } else if failure.is("THEME_FILE_INVALID") {
        toast(tr::lng_theme_preview_invalid())
    } else {
        error_type_toast("account.createTheme/updateTheme", raw)
    }
}

/// `messages.setShareTheme`, `contacts.exportContactToken`, `contacts.exportNoPaidMessagesToken`.
#[must_use]
pub fn share_theme_or_qr(site: &str, raw: &str) -> UserFacingError {
    flood_or_error_type(&ApiFailure::parse(site, raw))
}

/// `chatlists.exportChatlistInvite` (`boxes/filters/edit_filter_box.cpp:1076-1089`): the
/// shared-folders, folder-links and channels limit boxes.
#[must_use]
pub fn export_chatlist_invite(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("chatlists.exportChatlistInvite", raw);
    match failure.error_type() {
        Some("USER_CHANNELS_TOO_MUCH") => toast(tr::lng_filters_link_group_admin_error()),
        Some("CHATLISTS_TOO_MUCH") => UserFacingError::LimitBox(LimitBoxKind::ShareableFilters),
        Some("INVITES_TOO_MUCH") => UserFacingError::LimitBox(LimitBoxKind::FilterLinks),
        Some("CHANNELS_TOO_MUCH") => UserFacingError::LimitBox(LimitBoxKind::Channels),
        _ => UserFacingError::Silent,
    }
}

/// `messages.toggleDialogFilterTags` (`data/data_chat_filters.cpp:483-488`): no message.
#[must_use]
pub fn toggle_folder_tags(raw: &str) -> UserFacingError {
    silent("messages.toggleDialogFilterTags", raw)
}

/// An emoji set download (`storage/storage_cloud_blob.cpp:96-97`, `160`): "Failed".
#[must_use]
pub fn emoji_set_download(raw: &str) -> UserFacingError {
    let _ = ApiFailure::parse("emoji set download", raw);
    toast(tr::lng_attach_failed())
}

/// `messages.getPreparedInlineMessage` (`inline_bots/bot_attach_web_view.cpp:2139-2141`): only
/// the Mini App hears about it.
#[must_use]
pub fn prepared_message(raw: &str) -> UserFacingError {
    silent("messages.getPreparedInlineMessage", raw)
}

/// `messages.requestWebView` / `requestMainWebView`
/// (`inline_bots/bot_attach_web_view.cpp:1271-1277`): the error type.
#[must_use]
pub fn open_mini_app(raw: &str) -> UserFacingError {
    if raw.contains("BOT_NOT_IN_MENU") {
        return toast(tr::lng_bot_menu_not_supported());
    }
    error_type_toast("messages.requestWebView", raw)
}

/// `payments.getBankCardData` (`core/bank_card_click_handler.cpp:71-73`): the menu shows
/// "Failed".
#[must_use]
pub fn bank_card_data(raw: &str) -> UserFacingError {
    let _ = ApiFailure::parse("payments.getBankCardData", raw);
    toast(tr::lng_attach_failed())
}

/// `account.confirmPhone` (`api/api_confirm_phone.cpp:129-141`): the error line under the code
/// field.
#[must_use]
pub fn confirm_phone(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("account.confirmPhone", raw);
    toast(if failure.is_flood() {
        tr::lng_flood_error()
    } else if failure.is("PHONE_CODE_EMPTY") || failure.is("PHONE_CODE_INVALID") {
        tr::lng_bad_code()
    } else {
        tg_lang::hardcoded::server_error().to_owned()
    })
}

/// `payments.sendPaymentForm` (`payments/payments_checkout_process.cpp:565-592`).
#[must_use]
pub fn send_payment_form(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("payments.sendPaymentForm", raw);
    let Some(id) = failure.error_type() else {
        return UserFacingError::Silent;
    };
    toast(match id {
        "INVOICE_ALREADY_PAID" => tr::lng_payments_already_paid(),
        "PAYMENT_FAILED"
        | "REQUESTED_INFO_INVALID"
        | "SHIPPING_OPTION_INVALID"
        | "PAYMENT_CREDENTIALS_INVALID"
        | "PAYMENT_CREDENTIALS_ID_INVALID" => tr::lng_payments_payment_failed(),
        "BOT_PRECHECKOUT_FAILED" => tr::lng_payments_precheckout_failed(),
        "BOT_PRECHECKOUT_TIMEOUT" => tr::lng_payments_precheckout_timeout(),
        _ => server_refusal(id),
    })
}

/// `payments.validateRequestedInfo` (`payments/payments_checkout_process.cpp:489-535`). Field
/// errors highlight fields in tdesktop; here they name the field.
#[must_use]
pub fn validate_requested_info(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("payments.validateRequestedInfo", raw);
    let field = match failure.error_type() {
        Some("SHIPPING_BOT_TIMEOUT") => {
            return toast("The shop did not answer. Try again.".to_owned());
        }
        Some("SHIPPING_NOT_AVAILABLE") => return toast(tr::lng_payments_shipping_not_available()),
        Some("REQ_INFO_NAME_INVALID") => tr::lng_payments_info_name(),
        Some("REQ_INFO_EMAIL_INVALID") => tr::lng_payments_info_email(),
        Some("REQ_INFO_PHONE_INVALID") => tr::lng_payments_info_phone(),
        Some("ADDRESS_STREET_LINE1_INVALID") => tr::lng_payments_address_street1(),
        Some("ADDRESS_CITY_INVALID") => tr::lng_payments_address_city(),
        Some("ADDRESS_STATE_INVALID") => tr::lng_payments_address_state(),
        Some("ADDRESS_COUNTRY_INVALID") => tr::lng_payments_address_country(),
        Some("ADDRESS_POSTCODE_INVALID") => tr::lng_payments_address_postcode(),
        Some(id) => return toast(server_refusal(id)),
        None => return UserFacingError::Silent,
    };
    toast(format!(
        "The shop does not take what is in this field: {field}."
    ))
}

/// `payments.getPaymentForm` and the other payment screens' loads
/// (`payments/payments_checkout_process.cpp:478-487`).
#[must_use]
pub fn load_payment_screen(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("payments.getPaymentForm", raw);
    match failure.error_type() {
        Some("INVOICE_ALREADY_PAID") => toast(tr::lng_payments_already_paid()),
        Some(id) => toast(server_refusal(id)),
        None => UserFacingError::Silent,
    }
}

/// A 1:1 call failed: `error_type` is the RPC error name (`Call::handleRequestError`,
/// `calls/calls_call.cpp:1660-1679`) or a controller error (`handleControllerError`,
/// `1681-1698`). tdesktop shows an inform box; `user` is the other side's name.
#[must_use]
pub fn call_error(error_type: &str, user: &str) -> UserFacingError {
    tracing::debug!(target: "user_error", error_type, "call failed");
    match error_type {
        "USER_PRIVACY_RESTRICTED" => inform(tr::lng_call_error_not_available(user)),
        "PARTICIPANT_VERSION_OUTDATED" => inform(tr::lng_call_error_outdated(user)),
        "CALL_PROTOCOL_LAYER_INVALID" | "ERROR_INCOMPATIBLE" => {
            inform(tg_lang::hardcoded::call_error_incompatible().replace("{user}", user))
        }
        "ERROR_AUDIO_IO" => inform(tr::lng_call_error_audio_io()),
        // Other controller errors show nothing.
        name if name.starts_with("ERROR_") || name.is_empty() => UserFacingError::Silent,
        name => {
            // A request error is an RPC name; anything else is a local failure text.
            if name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                inform(server_refusal(name))
            } else {
                UserFacingError::Silent
            }
        }
    }
}

/// Group-call requests with no failure UI in tdesktop: `messages.getDhConfig`,
/// `phone.createGroupCall`, `phone.createConferenceCall`, in-call messages, title and recording
/// edits (`calls/calls_instance.cpp:535-541`, `calls/group/calls_group_call.cpp:1320-1325`,
/// `1772-1777`, `2955-2995`, `calls/group/calls_group_messages.cpp:484-499`).
#[must_use]
pub fn call_silent(site: &str, raw: &str) -> UserFacingError {
    silent(site, raw)
}

/// `phone.joinGroupCall` (`calls/group/calls_group_call.cpp:1863-1886`, `joinFail`).
#[must_use]
pub fn join_group_call(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("phone.joinGroupCall", raw);
    match failure.error_type() {
        Some("CONF_WRITE_CHAIN_INVALID" | "GROUPCALL_SSRC_DUPLICATE_MUCH") => {
            UserFacingError::Silent
        }
        Some("GROUPCALL_FORBIDDEN" | "GROUPCALL_INVALID") => {
            toast(tr::lng_confcall_not_accessible())
        }
        Some(name) => toast(server_refusal(name)),
        None => UserFacingError::Silent,
    }
}

/// `account.updateBusinessGreetingMessage` / `updateBusinessAwayMessage`
/// (`settings/business/settings_greeting.cpp:271-277`, `settings_away_message.cpp:353-358`).
#[must_use]
pub fn business_auto_message(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("account.updateBusinessGreeting/AwayMessage", raw);
    match failure.error_type() {
        Some("BUSINESS_RECIPIENTS_EMPTY") => toast(tr::lng_greeting_recipients_empty()),
        Some("SHORTCUT_INVALID") | None => UserFacingError::Silent,
        Some(name) => toast(server_refusal(name)),
    }
}

/// `account.updateConnectedBot` (`data/business/data_business_chatbots.cpp:120-126`).
#[must_use]
pub fn business_chatbot(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("account.updateConnectedBot", raw);
    match failure.error_type() {
        Some("BUSINESS_RECIPIENTS_EMPTY") => toast(tr::lng_greeting_recipients_empty()),
        Some("BOT_BUSINESS_MISSING") => toast(tr::lng_chatbots_not_supported()),
        _ => UserFacingError::Silent,
    }
}

/// `account.updateBusinessLocation` / `updateBusinessIntro` and the chat-link saves: tdesktop's
/// fail handlers are empty (`settings/business/settings_location.cpp:281-285`,
/// `settings_chat_intro.cpp:633-638`, `api/api_chat_links.cpp`). Rustgram's own local check
/// texts (no RPC error inside) still show, since tdesktop prevents those inputs in the fields.
#[must_use]
pub fn business_silent(site: &str, raw: &str) -> UserFacingError {
    if ApiFailure::parse(site, raw).rpc().is_some() {
        UserFacingError::Silent
    } else {
        toast(raw.to_owned())
    }
}

/// `messages.editQuickReplyShortcut` (`data/business/data_shortcut_messages.cpp:561-572`).
#[must_use]
pub fn rename_quick_reply(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.editQuickReplyShortcut", raw);
    match failure.error_type() {
        Some("SHORTCUT_OCCUPIED") => toast(tr::lng_replies_error_occupied()),
        Some("SHORTCUT_ID_INVALID") | None => UserFacingError::Silent,
        Some(name) => toast(server_refusal(name)),
    }
}

/// Editing a quick-reply message (`settings/business/settings_shortcut_messages.cpp:1292-1307`).
#[must_use]
pub fn edit_quick_reply_message(raw: &str) -> UserFacingError {
    let failure = ApiFailure::parse("messages.editMessage", raw);
    match failure.error_type() {
        Some("MESSAGE_NOT_MODIFIED" | "MESSAGE_EMPTY") | None => UserFacingError::Silent,
        Some(_) => toast(tr::lng_edit_error()),
    }
}
