//! Settings pages without demo texts for a signed-in account.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::core_types::window_types::{ChatLayout, ColumnLayout, WindowLayout};
use tg_app_core::stand_in::types::ConnectionStatus;
use tg_lang::tr;

use super::mock::MockSettingsBackend;
use super::{SettingsController, SettingsSection};

pub(super) const ONE_COLUMN: ColumnLayout = ColumnLayout {
    filters_width: 0,
    body_width: 520,
    dialogs_width: 0,
    chat_width: 520,
    third_width: 0,
    window_layout: WindowLayout::OneColumn,
    chat_layout: ChatLayout::Normal,
    dialogs_small_column: false,
};

fn page(section: SettingsSection) -> Harness<'static, SettingsController> {
    let mut controller = SettingsController::new(Box::new(MockSettingsBackend::new()));
    controller.push_section(section);
    Harness::builder()
        .with_size(Vec2::new(520.0, 6000.0))
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, controller: &mut SettingsController| {
                controller.show(ui, ConnectionStatus::Connected, ONE_COLUMN);
            },
            controller,
        )
}

#[test]
fn the_calls_page_lists_no_invented_camera_and_no_fake_microphone_test() {
    let mut h = page(SettingsSection::Calls);
    h.step();
    assert!(h.query_by_label("Refresh Devices").is_some());
    assert!(h.query_by_label("Test Microphone").is_none());
    let cameras = &h.state().calls.camera_devices;
    assert_eq!(cameras.len(), 1, "only the default camera: {cameras:?}");
}

#[test]
fn the_code_prompt_of_two_step_verification_names_no_code() {
    assert!(!tr::lng_cloud_password_waiting_code("a@b.c").contains("123456"));
    let source = include_str!("cloud_password.rs");
    assert!(!source.contains("MOCK_EMAIL_CONFIRM_CODE"));
}

#[test]
fn default_for_calls_is_the_default_device_not_the_one_above() {
    let mut h = page(SettingsSection::Calls);
    h.step();
    let settings = h.state_mut();
    settings.core_settings.capture_device_id = "desk".to_owned();
    settings.core_settings.call_capture_device_id = "headset".to_owned();
    settings.core_settings.call_playback_device_id = "headset".to_owned();
    settings.calls.capture_devices = vec![tg_audio::DeviceInfo {
        id: "headset".to_owned(),
        name: "Headset".to_owned(),
        device_type: tg_audio::DeviceType::Capture,
        is_default: false,
        inactive: false,
    }];
    settings.calls.open_picker = Some(super::calls::DevicePickerTarget::CallCapture);
    // The box is measured before it is shown.
    h.run_steps(3);
    let label = tr::lng_settings_call_device_default();
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, &label)
        .click();
    h.step();
    h.step();
    // Empty would mean "the same as above": a call would then listen to the desk microphone.
    assert_eq!(h.state().core_settings.call_capture_device_id, "default");
}
