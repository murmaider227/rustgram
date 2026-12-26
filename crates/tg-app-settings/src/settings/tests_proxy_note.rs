//! The proxy settings say that an MTProto or Web proxy does not hide the address from GitHub and the wallet.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::stand_in::types::ConnectionStatus;
use tg_core::CoreSettings;
use tg_core::settings_proxy::{ProxyData, ProxySettingsMode, ProxyType};

use super::advanced::{AdvancedOutput, AdvancedState, ProxyFormDraft, render_proxy_editor};
use super::mock::MockSettingsBackend;
use super::strings::PROXY_ONLY_TELEGRAM_NOTE;
use super::theme_bridge::LiveThemeColors;

fn notes(core: CoreSettings, state: AdvancedState) -> usize {
    let colors = LiveThemeColors::default();
    let mut backend = MockSettingsBackend::new();
    let mut h = Harness::builder()
        .with_size(Vec2::new(480.0, 1200.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        // `InputField` gives its fields no accessible name yet.
        .with_accessibility_check(false)
        .build_ui_state(
            move |ui, (core, state): &mut (CoreSettings, AdvancedState)| {
                render_proxy_editor(
                    ui,
                    state,
                    core,
                    ConnectionStatus::Connected,
                    &mut backend,
                    &colors,
                    &mut AdvancedOutput::default(),
                );
            },
            (core, state),
        );
    h.run();
    let found: Vec<_> = h.query_all_by_label(PROXY_ONLY_TELEGRAM_NOTE).collect();
    for note in &found {
        assert!(
            note.rect().right() <= 480.0,
            "the note wraps in a narrow window"
        );
    }
    found.len()
}

fn using(proxy_type: ProxyType, mode: ProxySettingsMode) -> CoreSettings {
    let proxy = ProxyData {
        proxy_type,
        host: "proxy.example.test".to_owned(),
        port: 443,
        password: "dd000102030405060708090a0b0c0d0e0f".to_owned(),
        ..ProxyData::default()
    };
    let mut core = CoreSettings::new();
    core.proxy.add_to_list(proxy.clone());
    core.proxy.set_selected(proxy);
    core.proxy.set_settings(mode);
    core
}

fn adding(proxy_type: ProxyType) -> AdvancedState {
    AdvancedState {
        adding_proxy: true,
        proxy_form: ProxyFormDraft {
            proxy_type,
            ..ProxyFormDraft::default()
        },
        ..AdvancedState::default()
    }
}

#[test]
fn note_is_shown_while_a_telegram_only_proxy_is_in_use() {
    for proxy_type in [ProxyType::Mtproto, ProxyType::Web] {
        let core = using(proxy_type, ProxySettingsMode::Enabled);
        assert_eq!(notes(core, AdvancedState::default()), 1);
    }
    for proxy_type in [ProxyType::Socks5, ProxyType::Http] {
        let core = using(proxy_type, ProxySettingsMode::Enabled);
        assert_eq!(notes(core, AdvancedState::default()), 0);
    }
    let off = using(ProxyType::Mtproto, ProxySettingsMode::Disabled);
    assert_eq!(notes(off, AdvancedState::default()), 0);
}

#[test]
fn note_is_shown_before_such_a_proxy_is_added_and_never_twice() {
    assert_eq!(notes(CoreSettings::new(), adding(ProxyType::Mtproto)), 1);
    assert_eq!(notes(CoreSettings::new(), adding(ProxyType::Socks5)), 0);
    let core = using(ProxyType::Mtproto, ProxySettingsMode::Enabled);
    assert_eq!(notes(core, adding(ProxyType::Mtproto)), 1);
}
