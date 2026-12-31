//! Clicks in the chat view that once showed only a toast, or nothing.

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_bots::stand_in::{FullMsgId, UserId};
use tg_ui::fonts::register_tdesktop_fonts;

use super::mock::MockHistoryStore;
use super::sponsored::ADS_PLATFORM_URL;
use super::{HistoryAction, HistoryWidget};
use crate::bots::inline_keyboard::InlineKeyboardActivation;
use tg_app_core::history::backend::HistoryBackend;

/// The demo "dev log" channel, which the demo account only reads.
const CHANNEL: PeerId = PeerId::from_channel(3001);

struct Chat {
    widget: HistoryWidget,
    store: MockHistoryStore,
    actions: Vec<HistoryAction>,
}

fn open(peer: PeerId) -> Harness<'static, Chat> {
    let mut harness = HarnessBuilder::default()
        .with_size(Vec2::new(900.0, 640.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            register_tdesktop_fonts(ctx);
        })
        .build_ui_state(
            move |ui, chat: &mut Chat| {
                chat.actions.extend(chat.widget.show_with_backend(
                    ui,
                    peer,
                    &mut chat.store,
                    true,
                    false,
                    false,
                    &Palette::day(),
                    &EnglishStrings,
                ));
            },
            Chat {
                widget: HistoryWidget::new(),
                store: MockHistoryStore::new(),
                actions: Vec::new(),
            },
        );
    harness.step();
    harness.step();
    harness
}

#[test]
fn the_ads_platform_link_opens() {
    let mut harness = open(CHANNEL);
    harness.state_mut().widget.open_about_sponsored_box();
    harness.step();
    harness.step();
    harness.get_by_label(ADS_PLATFORM_URL).click();
    harness.step();
    harness.step();
    assert!(
        harness
            .state()
            .actions
            .contains(&HistoryAction::OpenLink(ADS_PLATFORM_URL.to_owned()))
    );
}

#[test]
fn a_profile_button_of_a_bot_opens_the_profile() {
    let mut harness = open(CHANNEL);
    let ctx = harness.ctx.clone();
    let chat = harness.state_mut();
    let info = chat.store.peer_info(CHANNEL).expect("channel");
    let user_id = UserId(1002);
    let action = chat.widget.handle_inline_keyboard_activation(
        &ctx,
        InlineKeyboardActivation {
            msg_id: FullMsgId::default(),
            row: 0,
            col: 0,
            button: tg_bots::markup::MarkupButton::new(
                "Profile",
                tg_bots::markup::ButtonKind::UserProfile { user_id },
            ),
            action: tg_bots::callback::BotButtonAction::OpenUserProfile { user_id },
        },
        CHANNEL,
        &info,
        None,
        &mut chat.store,
        0.0,
        0,
    );
    assert_eq!(
        action,
        Some(HistoryAction::OpenPeerProfile(PeerId::from_user(1002)))
    );
}

#[test]
fn the_button_under_a_channel_has_the_notifications_in_its_menu() {
    let mut harness = open(CHANNEL);
    let muted = |h: &Harness<'static, Chat>| {
        let info = h.state().store.peer_info(CHANNEL).expect("channel");
        info.summary.muted
    };
    let before = muted(&harness);
    let added = tg_lang::tr::lng_channel_added_to_chats().to_uppercase();
    harness.get_by_label(&added).click();
    harness.step();
    harness.step();
    assert_eq!(muted(&harness), before, "the button only opens the menu");
    let row = if before {
        tg_lang::tr::lng_channel_notify()
    } else {
        tg_lang::tr::lng_channel_do_not_notify()
    };
    harness.get_by_label(&row).click();
    harness.step();
    harness.step();
    assert_eq!(muted(&harness), !before);
}

fn press(harness: &mut Harness<'static, Chat>, label: &str) {
    harness.get_by_label(label).click();
    harness.step();
    harness.step();
}

#[test]
fn a_joined_channel_is_archived_and_removed_from_chats_in_its_menu() {
    use tg_app_core::history::peer_menu::ChannelMove;
    use tg_lang::tr;

    let mut harness = open(CHANNEL);
    let added = tr::lng_channel_added_to_chats().to_uppercase();
    press(&mut harness, &added);
    press(&mut harness, &tr::lng_archived_add());
    let archive = HistoryAction::ToggleArchive(CHANNEL);
    assert!(harness.state().actions.contains(&archive));
    harness.state_mut().store.ext.archived.insert(CHANNEL);
    press(&mut harness, &added);
    assert!(harness.query_by_label(&tr::lng_archived_add()).is_none());
    press(&mut harness, &tr::lng_channel_remove_from_chats());
    let moved = (CHANNEL, ChannelMove::OutOfChats);
    assert_eq!(harness.state().store.ext.channel_moves, [moved]);
    // The channel is only in News now, and may come back.
    press(
        &mut harness,
        &tr::lng_channel_added_to_news().to_uppercase(),
    );
    press(&mut harness, &tr::lng_channel_add_to_chats());
    assert!(harness.query_by_label(&added).is_some());
    // The window asks before a private one is left.
    press(&mut harness, &added);
    press(&mut harness, &tr::lng_channel_remove_from_chats());
    let news = tr::lng_channel_added_to_news().to_uppercase();
    press(&mut harness, &news);
    press(&mut harness, &tr::lng_channel_remove_from_news());
    let leave = HistoryAction::LeaveNews(CHANNEL);
    assert!(harness.state().actions.contains(&leave));
}

#[test]
fn the_gift_beside_the_button_is_only_where_gifts_are_taken() {
    let gift = tg_lang::tr::lng_gift_channel_title();
    let mut harness = open(CHANNEL);
    assert!(harness.query_by_label(&gift).is_none());
    harness.state_mut().store.ext.takes_gifts = true;
    harness.step();
    press(&mut harness, &gift);
    let wanted = HistoryAction::PeerMenu {
        peer_id: CHANNEL,
        command: super::peer_menu::PeerMenuCommand::SendGift,
    };
    assert!(harness.state().actions.contains(&wanted));
}

#[test]
fn a_shortcut_pressed_without_a_field_does_nothing_later() {
    use super::compose::ComposeShortcut;

    let mut harness = open(PeerId::from_user(1002));
    harness.state_mut().widget.open_chat_search();
    harness.step();
    let widget = &mut harness.state_mut().widget;
    // Ctrl+R while the search covers the field. It must not start the microphone in the chat
    // that is shown when the field is back.
    widget.compose_mut().pending_shortcut = Some(ComposeShortcut::RecordVoice);
    harness.step();
    let widget = &mut harness.state_mut().widget;
    assert_eq!(widget.compose_mut().pending_shortcut, None);
}

#[test]
fn the_translation_settings_are_followed() {
    use super::tests_w5_copy_snap::{FIRST_MSG, copy_harness, right_click, text_start};

    // "Show Translate button": an entry in the menu of a message.
    let translate = tg_lang::tr::lng_context_translate();
    for shown in [true, false] {
        let mut harness = copy_harness();
        harness
            .state_mut()
            .inner
            .apply_core_settings(&tg_core::CoreSettings {
                translate_button_enabled: shown,
                ..tg_core::CoreSettings::default()
            });
        let at = text_start(&harness, FIRST_MSG);
        right_click(&mut harness, at);
        harness.step();
        assert!(
            harness
                .query_by_label(&tg_lang::tr::lng_context_copy_text())
                .is_some()
        );
        assert_eq!(harness.query_by_label(&translate).is_some(), shown);
    }

    // "Translate Entire Chats": the bar over the chat.
    let mut harness = open(CHANNEL);
    for shown in [true, false] {
        let widget = &mut harness.state_mut().widget;
        widget.translate_bar.manually_shown = true;
        widget.apply_core_settings(&tg_core::CoreSettings {
            translate_chat_enabled: shown,
            ..tg_core::CoreSettings::default()
        });
        harness.step();
        harness.step();
        assert_eq!(
            harness.query_by_label("Translation options").is_some(),
            shown
        );
    }

    // It can have been hidden on another device (`translationFlag() != Flag::Enabled`).
    for unknown in [true, false] {
        let mut harness = open(CHANNEL);
        harness.state_mut().store.ext.translations_unknown = unknown;
        let widget = &mut harness.state_mut().widget;
        widget.translate_bar.manually_shown = true;
        widget.apply_core_settings(&tg_core::CoreSettings {
            translate_chat_enabled: true,
            ..tg_core::CoreSettings::default()
        });
        harness.step();
        harness.step();
        let bar = harness.query_by_label("Translation options");
        assert_eq!(bar.is_none(), unknown);
    }
}

/// Opens the menu of the send button over the text "hi" in the chat `peer`.
fn open_send_menu(peer: PeerId) -> Harness<'static, Chat> {
    let mut harness = open(peer);
    harness.state_mut().widget.compose_mut().text = "hi".to_owned();
    harness.step();
    harness.get_by_label("Send").click_secondary();
    for _ in 0..3 {
        harness.step();
    }
    harness
}

#[test]
fn the_menu_of_the_send_button_is_as_wide_as_its_rows() {
    use tg_lang::tr;
    let person = PeerId::from_user(1001);
    let mut harness = open_send_menu(person);
    let send = harness.get_by_label("Send").rect();
    for label in [
        tr::lng_send_silent_message(),
        tr::lng_schedule_message(),
        tr::lng_scheduled_send_until_online(),
        tr::lng_effect_add_title(),
    ] {
        let row = harness.get_by_label(&label).rect();
        assert!(row.width() < 260.0, "{label}: {row:?} in a chat of 900");
        assert!(row.right() <= send.right(), "{label}: {row:?} {send:?}");
        assert!(row.bottom() <= send.top(), "{label}: {row:?} {send:?}");
    }

    // The other menu made of the same rows.
    harness.state_mut().widget.compose_mut().send_menu_open = false;
    harness.state_mut().widget.compose_mut().attach_menu_open = true;
    for _ in 0..3 {
        harness.step();
    }
    let row = harness.get_by_label(&tr::lng_polls_create()).rect();
    assert!(row.width() < 260.0, "{row:?}");
}

#[test]
fn the_menu_of_the_send_button_offers_what_the_chat_has() {
    use tg_lang::tr;
    let offered = |peer| {
        let harness = open_send_menu(peer);
        [
            tr::lng_send_silent_message(),
            tr::lng_schedule_message(),
            tr::lng_reminder_message(),
            tr::lng_scheduled_send_until_online(),
            tr::lng_effect_add_title(),
        ]
        .map(|label| harness.query_by_label(&label).is_some())
    };
    let store = MockHistoryStore::new();
    let is_saved = |peer| {
        store
            .peer_info(peer)
            .is_some_and(|info| info.summary.is_saved_messages)
    };
    let saved = PeerId::from_user(1000);
    assert!(is_saved(saved), "the chat with oneself");
    // Nobody hears a message to oneself.
    assert_eq!(offered(saved), [false, false, true, false, true]);
    let person = PeerId::from_user(1001);
    assert_eq!(offered(person), [true, true, false, true, true]);
    let group = PeerId::from_chat(2001);
    assert_eq!(offered(group), [true, true, false, false, false]);
}
