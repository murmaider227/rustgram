use super::*;

fn rpc(code: i32, name: &str) -> String {
    // The text a live backend hands the UI: `map_err(|e| e.to_string())` on an `ApiError`.
    tg_api::ApiError::Invocation(tg_api::RpcError::new(code, name).into()).to_string()
}

fn assert_clean(shown: &UserFacingError) {
    if let Some(text) = shown.text() {
        for raw in ["RpcError", "RPC error", "invocation error", "_"] {
            assert!(!text.contains(raw), "raw error text {raw:?} in {text:?}");
        }
    }
}

#[test]
fn import_chat_invite_maps_like_submit_chat_invite() {
    assert_eq!(
        import_chat_invite(&rpc(400, "USERS_TOO_MUCH"), true),
        UserFacingError::Toast(tr::lng_group_invite_no_room())
    );
    assert_eq!(
        import_chat_invite(&rpc(400, "INVITE_HASH_EXPIRED"), true),
        UserFacingError::Toast(tr::lng_group_invite_bad_link())
    );
    assert_eq!(
        import_chat_invite(&rpc(400, "INVITE_REQUEST_SENT"), false),
        UserFacingError::Toast(tr::lng_group_request_sent_channel())
    );
    let limit = import_chat_invite(&rpc(400, "CHANNELS_TOO_MUCH"), true);
    assert_eq!(limit, UserFacingError::LimitBox(LimitBoxKind::Channels));
    assert!(!limit.clone().into_text().unwrap_or_default().contains("**"));
    for shown in [
        import_chat_invite(&rpc(400, "USERS_TOO_MUCH"), true),
        import_chat_invite("transport error: reset", true),
        limit,
    ] {
        assert_clean(&shown);
    }
}

#[test]
fn check_chat_invite_flood_and_bad_link_boxes() {
    assert_eq!(
        check_chat_invite(&rpc(420, "FLOOD_WAIT_30")),
        UserFacingError::Inform {
            title: None,
            text: tr::lng_flood_error(),
        }
    );
    assert_eq!(
        check_chat_invite(&rpc(400, "INVITE_HASH_INVALID")),
        UserFacingError::Inform {
            title: None,
            text: tr::lng_group_invite_bad_link(),
        }
    );
    assert_eq!(
        check_chat_invite(&rpc(500, "INTERNAL")),
        UserFacingError::Silent
    );
}

#[test]
fn error_type_toast_shows_a_sentence_or_nothing() {
    assert_eq!(
        error_type_toast("t", &rpc(400, "STICKERSET_INVALID")),
        UserFacingError::Toast(tr::lng_stickers_not_found())
    );
    assert_eq!(
        error_type_toast("t", "Sticker set preview is unavailable."),
        UserFacingError::Silent
    );
}

#[test]
fn toast_sink_reduces_unmapped_rpc_text_to_a_sentence() {
    let raw = format!(
        "Could not load Telegram Business: {}",
        rpc(400, "PREMIUM_ACCOUNT_REQUIRED")
    );
    assert_eq!(
        visible_toast_text(raw),
        Some(tr::lng_passkey_cable_error_title())
    );
    let old_debug =
        "Could not join chat: RPC error RpcError { code: 400, name: \"X_Y\", value: None }";
    assert_eq!(
        visible_toast_text(old_debug.to_owned()),
        Some(tr::lng_passkey_cable_error_title())
    );
    assert_eq!(visible_toast_text(rpc(406, "CHANNEL_PRIVATE")), None);
    assert_eq!(
        visible_toast_text("Joined chat".to_owned()),
        Some("Joined chat".to_owned())
    );
}

#[test]
fn window_and_deep_link_sites_follow_tdesktop() {
    assert_eq!(
        join_chatlist(&rpc(400, "INVITE_SLUG_EXPIRED")),
        UserFacingError::Toast(tr::lng_group_invite_bad_link())
    );
    assert_eq!(
        join_chatlist(&rpc(420, "FLOOD_WAIT_10")),
        UserFacingError::Toast(tr::lng_flood_error())
    );
    assert_eq!(
        attached_stickers(&rpc(400, "MEDIA_EMPTY")),
        UserFacingError::Inform {
            title: None,
            text: tr::lng_stickers_not_found(),
        }
    );
    assert_eq!(
        forward_media(&rpc(400, "CHAT_WRITE_FORBIDDEN"), "Chat"),
        UserFacingError::Silent
    );
    assert_eq!(
        switch_language(&rpc(400, "LANG_CODE_NOT_SUPPORTED")),
        UserFacingError::Inform {
            title: None,
            text: tr::lng_language_not_found(),
        }
    );
    assert_eq!(
        apply_gift_code(&rpc(400, "GIFT_SLUG_EXPIRED")),
        UserFacingError::Toast(server_refusal("GIFT_SLUG_EXPIRED"))
    );
    assert_eq!(
        check_gift_code(&rpc(400, "GIFT_SLUG_INVALID")),
        UserFacingError::Toast(tr::lng_gift_link_expired())
    );
    assert_eq!(
        resolve_cloud_theme(&rpc(400, "THEME_INVALID")),
        UserFacingError::Silent
    );
    assert_eq!(
        resolve_business_chat_link(&rpc(400, "LINK_INVALID")),
        UserFacingError::Toast(tr::lng_confirm_phone_link_invalid())
    );
    assert_eq!(
        import_no_paid_token(&rpc(400, "NO_PAID_MESSAGES_TOKEN_INVALID")),
        UserFacingError::Toast(tr::lng_no_paid_token_invalid())
    );
    assert_eq!(
        save_ai_tone(&rpc(406, "TONE_SOMETHING"), false, false),
        UserFacingError::Silent
    );
    assert_eq!(
        save_ai_tone(&rpc(400, "TONES_SAVED_TOO_MANY"), false, true),
        UserFacingError::Toast(tr::lng_ai_compose_tone_saved_limit_final(20).replace("**", ""))
    );
    assert_eq!(
        send_message(&rpc(400, "SCHEDULE_TOO_MUCH"), SendTarget::User),
        UserFacingError::Toast(tr::lng_error_schedule_limit())
    );
    assert_eq!(
        send_message(&rpc(420, "SLOWMODE_WAIT_5"), SendTarget::Group),
        UserFacingError::Silent
    );
    assert_eq!(
        sticker_set_owner_edit(&rpc(400, "STICKERSET_INVALID")),
        UserFacingError::Toast(server_refusal("STICKERSET_INVALID"))
    );
}

#[test]
fn screen_sites_follow_tdesktop() {
    assert_eq!(
        bot_callback(&rpc(400, "DATA_INVALID")),
        UserFacingError::Silent
    );
    assert_eq!(
        transcribe_audio(&rpc(400, "MSG_VOICE_TOO_LONG")),
        UserFacingError::Silent
    );
    assert_eq!(
        save_cloud_theme(&rpc(400, "THEME_SLUG_OCCUPIED")),
        UserFacingError::Toast(tr::lng_create_channel_link_occupied())
    );
    // Each says which field is wrong.
    let theme = |name| save_cloud_theme(&rpc(400, name)).into_text();
    let general = Some(tr::lng_passkey_cable_error_title());
    let told = [
        "THEME_TITLE_INVALID",
        "THEME_SLUG_INVALID",
        "THEME_FILE_INVALID",
    ]
    .map(theme);
    assert!(told.iter().all(|text| text.is_some() && *text != general));
    assert_eq!(told[1], Some(tr::lng_create_channel_link_invalid()));
    assert_eq!(told[2], Some(tr::lng_theme_preview_invalid()));
    assert_eq!(
        share_theme_or_qr("t", &rpc(420, "FLOOD_WAIT_3")),
        UserFacingError::Toast(tr::lng_flood_error())
    );
    assert_eq!(
        confirm_phone(&rpc(400, "PHONE_CODE_INVALID")),
        UserFacingError::Toast(tr::lng_bad_code())
    );
    assert_eq!(
        send_payment_form(&rpc(400, "PAYMENT_FAILED")),
        UserFacingError::Toast(tr::lng_payments_payment_failed())
    );
    assert_eq!(
        join_group_call(&rpc(400, "GROUPCALL_FORBIDDEN")),
        UserFacingError::Toast(tr::lng_confcall_not_accessible())
    );
    assert_eq!(
        call_error("USER_PRIVACY_RESTRICTED", "Mira"),
        UserFacingError::Inform {
            title: None,
            text: tr::lng_call_error_not_available("Mira"),
        }
    );
    assert_eq!(call_error("ERROR_UNKNOWN", "Mira"), UserFacingError::Silent);
    assert_eq!(
        business_chatbot(&rpc(400, "BOT_BUSINESS_MISSING")),
        UserFacingError::Toast(tr::lng_chatbots_not_supported())
    );
    assert_eq!(
        business_silent("t", &rpc(400, "LOCATION_INVALID")),
        UserFacingError::Silent
    );
    assert_eq!(
        business_silent("t", "Intro title is too long."),
        UserFacingError::Toast("Intro title is too long.".to_owned())
    );
}

#[test]
fn a_refused_article_never_shows_the_raw_failure() {
    for map in [
        (|raw| send_rich_message(raw, SendTarget::User)) as fn(&str) -> UserFacingError,
        edit_rich_message,
    ] {
        assert_eq!(
            map("RPC error 400: RICH_MESSAGE_INVALID"),
            UserFacingError::Toast(server_refusal("RICH_MESSAGE_INVALID"))
        );
        assert_eq!(
            map("the connection was closed"),
            UserFacingError::Toast(tr::lng_edit_error())
        );
    }
    assert_eq!(
        edit_rich_message("RPC error 400: MESSAGE_NOT_MODIFIED"),
        UserFacingError::Silent
    );
}

#[test]
fn a_request_without_an_answer_shows_no_technical_words() {
    let plain = tg_lang::hardcoded::server_error();
    for raw in [
        "messages.migrateChat failed: request dropped",
        "request timed out after 30s",
        "Could not save: transport error: connection reset",
    ] {
        assert_eq!(visible_toast_text(raw.to_owned()).as_deref(), Some(plain));
        assert_eq!(group_setting(raw), UserFacingError::Toast(plain.to_owned()));
    }
    let own = "Your request was sent to the administrators.";
    assert_eq!(visible_toast_text(own.to_owned()).as_deref(), Some(own));
}

#[test]
fn a_failure_in_the_background_is_told_in_plain_words() {
    let text = |error| match error {
        UserFacingError::Toast(text) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        text(unsent_message("RPC error 420: SLOWMODE_WAIT_30")),
        "A message was not sent. Slow mode is on. Its text is kept where you wrote it."
    );
    assert_eq!(
        text(unsent_message("the connection was closed")),
        "A message was not sent. Its text is kept where you wrote it."
    );
    assert_eq!(
        text(delete_messages(
            "RPC error 403: MESSAGE_DELETE_FORBIDDEN",
            1,
            false
        )),
        "The message was not deleted. You don't have the right to delete it. It is back in the \
         chat."
    );
    assert_eq!(
        text(delete_messages("the connection was closed", 3, false)),
        "3 messages were not deleted. They are back in the chat."
    );
    assert_eq!(
        text(delete_messages("the connection was closed", 1, true)),
        "The message was not deleted. It is back in the list of scheduled messages."
    );
}

/// What the person can do something about is told, also after the last look at a toast.
#[test]
fn a_refusal_names_what_the_person_can_change() {
    let shown = |error| match error {
        UserFacingError::Toast(text) => visible_toast_text(text).expect("a note"),
        other => panic!("{other:?}"),
    };
    let field = |name: &str| shown(validate_requested_info(&rpc(400, name)));
    assert!(field("REQ_INFO_EMAIL_INVALID").contains(&tr::lng_payments_info_email()));
    assert!(field("ADDRESS_POSTCODE_INVALID").contains(&tr::lng_payments_address_postcode()));
    assert_eq!(
        shown(send_payment_form(&rpc(400, "PAYMENT_CREDENTIALS_INVALID"))),
        tr::lng_payments_payment_failed()
    );
    assert_eq!(
        shown(payments_link(
            PaymentsLinkKind::Passport,
            &rpc(400, "BOT_INVALID")
        )),
        tr::lng_passport_form_error()
    );
    let general = tr::lng_passkey_cable_error_title();
    for name in [
        "BALANCE_TOO_LOW",
        "STARGIFT_USAGE_LIMITED",
        "USER_NOT_MUTUAL_CONTACT",
        "USER_KICKED",
        "YOU_BLOCKED_USER",
    ] {
        assert_ne!(toast_error("t", &rpc(400, name)), general, "{name}");
    }
}

/// The texts of a request without an answer, as the live backend hands them on.
const NO_ANSWER: [&str; 4] = [
    "request timed out",
    "request dropped (cancelled, or the connection shut down)",
    "transport error: connection reset",
    "deserialization error: unexpected constructor",
];

#[test]
fn the_error_line_of_a_box_has_no_technical_words() {
    for raw in NO_ANSWER {
        let text = box_error("create channel", raw);
        assert_eq!(text, no_answer_text(), "{raw}");
        assert_eq!(toast_error("create channel", raw), text, "{raw}");
    }
    assert_eq!(
        box_error("create channel", &rpc(420, "FLOOD_WAIT_30")),
        tr::lng_flood_error()
    );
    let refused = box_error("create channel", &rpc(400, "CHANNELS_TOO_MUCH"));
    assert_eq!(refused, tr::lng_passkey_cable_error_title());
    // A check made here.
    assert_eq!(
        box_error("create channel", "Enter a name."),
        "Enter a name."
    );
}

#[test]
fn a_box_tells_an_error_a_toast_leaves_out() {
    let ignored = rpc(406, "UPDATE_APP_TO_LOGIN");
    assert_eq!(
        box_error("share", &ignored),
        tr::lng_passkey_cable_error_title()
    );
    assert_eq!(visible_toast_text(toast_error("share", &ignored)), None);
}

#[test]
fn an_error_loses_its_technical_words_and_keeps_the_others() {
    let general = tr::lng_passkey_cable_error_title();
    for (raw, shown) in [
        (
            "Could not save the file: No space left on device (os error 28)",
            "Could not save the file: No space left on device.",
        ),
        (
            "Failed to load photo: messages.getHistory failed: dropped",
            "Failed to load photo.",
        ),
        ("Peer not found in session for messages.readMentions.", ""),
        ("MTProto wallet session is not attached", ""),
        ("Server response missing srp_B for SRP check.", ""),
        ("tg-video open file failed: no stream", ""),
    ] {
        let shown = if shown.is_empty() { &general } else { shown };
        assert_eq!(box_error("t", raw), shown, "{raw}");
    }
    // What a person wrote stays as it is.
    for text in [
        "@DEEP_LINK_BOT was added to eBay fans",
        "Sent to iPhone 17",
        "Saved as IMG_2024_01.jpg",
        "JSON lovers was archived",
        "Link copied: https://t.me/PEER_FLOOD",
        "Background applied for WORK_TEAM, only for you",
        "WORK_TEAM was archived",
    ] {
        assert_eq!(visible_toast_text(text.to_owned()).as_deref(), Some(text));
    }
    let peer_flood = server_refusal("PEER_FLOOD");
    assert!(
        peer_flood.contains(&tr::lng_cant_more_info()),
        "{peer_flood}"
    );
}

/// The string literals of `source` before its test module, each with the text of the statement
/// that leads to it.
fn literals(source: &str) -> Vec<(&str, &str)> {
    let end = source.find("#[cfg(test)]\nmod ").unwrap_or(source.len());
    let source = &source[..end];
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let (mut at, mut statement) = (0, 0);
    while at < bytes.len() {
        let rest = &source.as_bytes()[at..];
        if rest.starts_with(b"//") {
            at += source[at..].find('\n').unwrap_or(rest.len());
        } else if rest.starts_with(b"'\"'") || rest.starts_with(b"'\\\"'") {
            at += 3;
        } else if rest.starts_with(b"r#\"") {
            at += source[at..].find("\"#").map_or(rest.len(), |len| len + 2);
        } else if bytes[at] == b'"' {
            let mut close = at + 1;
            while close < bytes.len() && bytes[close] != b'"' {
                close += if bytes[close] == b'\\' { 2 } else { 1 };
            }
            let close = close.min(bytes.len());
            found.push((&source[statement..at], &source[at + 1..close]));
            at = close + 1;
        } else {
            if matches!(bytes[at], b';' | b'{' | b'}') {
                statement = at + 1;
            }
            at += 1;
        }
    }
    found
}

/// Words that only programmers know are in no text of the interface. Errors have them, for the log:
/// they are taken out where they are shown ([`in_plain_words`]).
#[test]
fn no_text_of_the_interface_has_the_words_of_a_programmer() {
    const WORDS: [&str; 22] = [
        "backend",
        "tdata",
        "tdlib",
        "pbkdf2",
        "winrt",
        "ffmpeg",
        "tokio",
        "rtmp",
        "rpc",
        "srp",
        "egui",
        "runtime",
        "mock",
        "live mode",
        "live session",
        "offline demo",
        "os authentication",
        "tg-app",
        "tg-platform",
        "tg-export",
        "tg-lang",
        "tg-webview",
    ];
    /// Not shown to anybody: the log, tests, and errors.
    const HIDDEN: [&str; 17] = [
        "warn!",
        "info!",
        "debug!",
        "error!",
        "trace!",
        "expect(",
        "assert",
        "panic!",
        "unreachable!",
        "println!",
        "writeln!",
        "Err(",
        "map_err(",
        "ok_or_else(",
        "ignore =",
        "reason =",
        "keywords:",
    ];
    /// Files that are for tests, for the demo and for the command line.
    const SKIPPED: [&str; 11] = [
        "test",
        "mock",
        "demo",
        "fake",
        "snap",
        "shots",
        "screenshot",
        "evidence",
        "stand_in",
        "startup",
        "video_stream_loop",
    ];
    /// The switch of the demo in the stories, a reason for the log, and the form of an error that
    /// [`ApiFailure::parse`] reads.
    const KNOWN: [&str; 3] = [
        "RPC error 400: ",
        "Mock Telegram Premium",
        "is not available on this machine",
    ];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent();
    let mut folders: Vec<_> = [
        "tg-app",
        "tg-app-core",
        "tg-app-history",
        "tg-app-info",
        "tg-app-media",
        "tg-app-settings",
        "tg-app-window",
        "tg-ui",
    ]
    .iter()
    .map(|name| crates.expect("the crates").join(name).join("src"))
    .collect();
    let mut read = 0;
    let mut wrong = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder").flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIPPED.iter().any(|part| name.contains(part)) {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if !name.ends_with(".rs") {
                continue;
            }
            read += 1;
            let source = std::fs::read_to_string(&path).expect("a source");
            let source = source.replace("\r\n", "\n");
            for (before, text) in literals(&source) {
                let small = text.to_lowercase();
                let is_shown = text.contains(' ')
                    && !HIDDEN.iter().any(|part| before.contains(part))
                    && !KNOWN.iter().any(|part| text.contains(part));
                let has_word = |word: &str| {
                    small.match_indices(word).any(|(at, _)| {
                        let is_letter = |c: char| c.is_alphanumeric() || c == '_';
                        !small[..at].ends_with(is_letter)
                            && !small[at + word.len()..].starts_with(is_letter)
                    })
                };
                if is_shown && WORDS.iter().any(|word| has_word(word)) {
                    wrong.push(format!("{name}: {text}"));
                }
            }
        }
    }
    assert!(read > 300, "only {read} files were read");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `CanSendStoryFromError`, `ShowCanSendStoryError`.
#[test]
fn a_refused_story_says_what_is_missing_or_too_much() {
    let free = StoryPoster {
        premium_possible: true,
        ..StoryPoster::default()
    };
    let premium = StoryPoster {
        is_premium: true,
        ..free
    };
    let told = |name: &str, poster| story_refused(&rpc(400, name), poster);
    for (name, free_limit, premium_limit) in [
        ("STORIES_TOO_MUCH", "50", "100"),
        ("STORY_SEND_FLOOD_WEEKLY_1795400000", "7", "70"),
        ("STORY_SEND_FLOOD_MONTHLY_1795400000", "30", "300"),
    ] {
        let text = told(name, free);
        assert!(
            text.contains(free_limit) && text.contains("Premium"),
            "{text}"
        );
        let text = told(name, premium);
        assert!(
            text.contains(premium_limit) && !text.contains("Premium"),
            "{text}"
        );
        // Nothing is offered where it is not sold.
        let text = told(name, StoryPoster::default());
        assert!(
            text.contains(free_limit) && !text.contains("Premium"),
            "{text}"
        );
    }
    assert!(told("PREMIUM_ACCOUNT_REQUIRED", free).contains("Premium"));
    let group = StoryPoster {
        is_group: true,
        ..free
    };
    assert_eq!(
        told("BOOSTS_REQUIRED", free),
        tr::lng_story_boosts_required()
    );
    assert_eq!(
        told("BOOSTS_REQUIRED", group),
        tr::lng_story_boosts_required_group()
    );
    let texts = ["MEDIA_INVALID", "PEER_FLOOD"].map(|name| told(name, free));
    assert!(
        texts
            .iter()
            .all(|text| !text.is_empty() && !text.contains("_"))
    );
}

/// `ShowAddParticipantsError`, `PeerFloodErrorText`.
#[test]
fn people_who_were_not_added_are_not_people_one_cannot_write_to() {
    let raw = rpc(400, "PEER_FLOOD");
    let more = tr::lng_cant_more_info();
    for (to_channel, expected) in [
        (false, tr::lng_cant_invite_not_contact(&more)),
        (true, tr::lng_cant_send_to_not_contact(&more)),
    ] {
        let told = people_not_added(&raw, to_channel);
        assert!(matches!(told, UserFacingError::InformRich { .. }), "a link");
        assert_eq!(told.into_text(), Some(expected));
    }
    let privacy = people_not_added(&rpc(403, "USER_PRIVACY_RESTRICTED"), false);
    assert_eq!(privacy.into_text(), Some(tr::lng_cant_invite_privacy()));
}

#[test]
fn a_private_channel_is_not_called_a_group() {
    let raw = rpc(400, "CHANNEL_PRIVATE");
    let told = |target| send_message(&raw, target).into_text();
    assert_eq!(
        told(SendTarget::Channel),
        Some(tr::lng_channel_not_accessible())
    );
    assert_eq!(
        told(SendTarget::Group),
        Some(tr::lng_group_not_accessible())
    );
    // Where nobody knows which one it is.
    let general = group_setting(&raw).into_text().expect("text");
    assert_eq!(general, tr::lng_restore_windows_unavailable());
}

#[test]
fn who_takes_no_voice_messages_is_named() {
    let raw = rpc(400, "VOICE_MESSAGES_FORBIDDEN");
    let told = |name| send_message_to(&raw, SendTarget::User, name).into_text();
    let named = told(Some("Mira"));
    assert_eq!(named, Some(tr::lng_restricted_send_voice_messages("Mira")));
    assert_eq!(told(None), Some(tr::lng_cant_do_this()));
}
