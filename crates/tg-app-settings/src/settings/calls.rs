//! Speakers, Microphone, Camera, and Call settings backed by `tg-audio` [`DeviceManager`].
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_calls.cpp`.

use egui::Ui;
use tg_audio::{DEFAULT_DEVICE_ID, DeviceInfo, DeviceManager, DeviceType};
use tg_core::CoreSettings;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, MediaSliderStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::sliders::MediaSlider;

use super::backend::{ActiveSession, SettingsBackend, SettingsRead};
use super::boxes::panel_box;
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, settings_card, settings_radio_row, settings_row, settings_row_pad_x,
    settings_section_divider, settings_toggle_row, subsection_title,
};
use super::work;

/// Which audio/video device picker is currently expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevicePickerTarget {
    Playback,
    Capture,
    CallPlayback,
    CallCapture,
    Camera,
}

/// Persistent UI state for the Calls / Speakers & Camera settings section.
#[derive(Debug, Clone)]
pub struct CallsSettingsState {
    /// Cached playback (speaker/headphone) devices from `tg-audio`.
    pub playback_devices: Vec<DeviceInfo>,
    /// Cached capture (microphone) devices from `tg-audio`.
    pub capture_devices: Vec<DeviceInfo>,
    /// Available camera device names (mock/platform list).
    pub camera_devices: Vec<(String, String)>,
    /// Whether `tg-audio` devices have been enumerated at least once.
    pub initialized: bool,
    /// Currently open device selection picker.
    pub open_picker: Option<DevicePickerTarget>,
}

impl Default for CallsSettingsState {
    fn default() -> Self {
        Self {
            playback_devices: Vec::new(),
            capture_devices: Vec::new(),
            camera_devices: vec![(
                DEFAULT_DEVICE_ID.to_owned(),
                strings::CALLS_DEFAULT_CAMERA.to_owned(),
            )],
            initialized: false,
            open_picker: None,
        }
    }
}

impl CallsSettingsState {
    /// Enumerates live audio playback and capture devices through [`tg_audio::DeviceManager`].
    pub fn refresh_devices(&mut self) {
        let manager = DeviceManager::new();
        self.playback_devices = manager.devices(DeviceType::Playback).unwrap_or_default();
        self.capture_devices = manager.devices(DeviceType::Capture).unwrap_or_default();
        self.initialized = true;
    }

    /// Resolves a human-readable device name from `devices` (falling back to localized `"Default"`).
    #[must_use]
    pub fn device_display_name(devices: &[DeviceInfo], saved_id: &str) -> String {
        if saved_id.is_empty() || saved_id == DEFAULT_DEVICE_ID {
            return tr::lng_settings_call_device_default();
        }
        devices
            .iter()
            .find(|d| d.id == saved_id && !d.inactive)
            .map_or_else(tr::lng_settings_call_device_default, |d| d.name.clone())
    }
}

/// Renders the Speakers and Camera / Calls section (`settings_calls.cpp`).
pub fn render_calls_section(
    ui: &mut Ui,
    state: &mut CallsSettingsState,
    core: &mut CoreSettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let toast = None;
    let signed_in = backend.is_signed_in_account();
    let pad_x = settings_row_pad_x();
    if !state.initialized {
        state.refresh_devices();
    }

    // 1. Speakers & Headphones (`BuildOutputSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_call_section_output(), colors);
    let playback_name =
        CallsSettingsState::device_display_name(&state.playback_devices, &core.playback_device_id);
    let output_lbl = tr::lng_settings_call_output_device();
    if settings_row(
        ui,
        &output_lbl,
        None,
        Some(&playback_name),
        None,
        false,
        false,
        colors,
    )
    .clicked()
    {
        state.refresh_devices();
        toggle_picker(&mut state.open_picker, DevicePickerTarget::Playback);
    }
    if state.open_picker == Some(DevicePickerTarget::Playback) {
        let title = tr::lng_settings_call_section_output();
        let closed = panel_box(ui.ctx(), "calls_device", &title, colors, |ui| {
            render_audio_device_picker(
                ui,
                &state.playback_devices,
                &mut core.playback_device_id,
                "",
                colors,
            );
        });
        if closed {
            state.open_picker = None;
        }
    }

    section_break(ui, colors);

    // 2. Microphone (`BuildInputSection`).
    subsection_title(ui, &tr::lng_settings_call_section_input(), colors);
    let capture_name =
        CallsSettingsState::device_display_name(&state.capture_devices, &core.capture_device_id);
    let input_lbl = tr::lng_settings_call_input_device();
    if settings_row(
        ui,
        &input_lbl,
        None,
        Some(&capture_name),
        None,
        false,
        false,
        colors,
    )
    .clicked()
    {
        state.refresh_devices();
        toggle_picker(&mut state.open_picker, DevicePickerTarget::Capture);
    }
    if state.open_picker == Some(DevicePickerTarget::Capture) {
        let title = tr::lng_settings_call_section_input();
        let closed = panel_box(ui.ctx(), "calls_device", &title, colors, |ui| {
            render_audio_device_picker(
                ui,
                &state.capture_devices,
                &mut core.capture_device_id,
                "",
                colors,
            );
        });
        if closed {
            state.open_picker = None;
        }
    }

    section_break(ui, colors);

    // 3. Call Devices & Volume (`BuildCallDevicesSection`).
    subsection_title(ui, &tr::lng_settings_devices_calls(), colors);
    let mut same_as_default =
        core.call_playback_device_id.is_empty() && core.call_capture_device_id.is_empty();
    if settings_toggle_row(
        ui,
        &tr::lng_settings_devices_calls_same(),
        None,
        None,
        &mut same_as_default,
        true,
        colors,
    ) {
        if same_as_default {
            core.call_playback_device_id.clear();
            core.call_capture_device_id.clear();
        } else {
            core.call_playback_device_id = DEFAULT_DEVICE_ID.to_owned();
            core.call_capture_device_id = DEFAULT_DEVICE_ID.to_owned();
        }
    }

    if !same_as_default {
        let call_out = CallsSettingsState::device_display_name(
            &state.playback_devices,
            &core.call_playback_device_id,
        );
        if settings_row(
            ui,
            &tr::lng_group_call_speakers(),
            None,
            Some(&call_out),
            None,
            false,
            false,
            colors,
        )
        .clicked()
        {
            toggle_picker(&mut state.open_picker, DevicePickerTarget::CallPlayback);
        }
        if state.open_picker == Some(DevicePickerTarget::CallPlayback) {
            let title = tr::lng_settings_call_section_output();
            let closed = panel_box(ui.ctx(), "calls_device", &title, colors, |ui| {
                render_audio_device_picker(
                    ui,
                    &state.playback_devices,
                    &mut core.call_playback_device_id,
                    DEFAULT_DEVICE_ID,
                    colors,
                );
            });
            if closed {
                state.open_picker = None;
            }
        }

        let call_in = CallsSettingsState::device_display_name(
            &state.capture_devices,
            &core.call_capture_device_id,
        );
        if settings_row(
            ui,
            &tr::lng_group_call_microphone(),
            None,
            Some(&call_in),
            None,
            false,
            false,
            colors,
        )
        .clicked()
        {
            toggle_picker(&mut state.open_picker, DevicePickerTarget::CallCapture);
        }
        if state.open_picker == Some(DevicePickerTarget::CallCapture) {
            let title = tr::lng_settings_call_section_input();
            let closed = panel_box(ui.ctx(), "calls_device", &title, colors, |ui| {
                render_audio_device_picker(
                    ui,
                    &state.capture_devices,
                    &mut core.call_capture_device_id,
                    DEFAULT_DEVICE_ID,
                    colors,
                );
            });
            if closed {
                state.open_picker = None;
            }
        }
    }

    // Output & Input volume sliders (`0..=200%`).
    render_volume_slider(
        ui,
        strings::CALLS_SPEAKER_VOLUME,
        &mut core.call_output_volume,
        colors,
    );
    render_volume_slider(
        ui,
        strings::CALLS_MIC_GAIN,
        &mut core.call_input_volume,
        colors,
    );

    // Ducking and the group call switches are read by nobody yet: not shown to a signed-in account
    // (the panel of a group call has its own noise suppression and push-to-talk).
    if !signed_in {
        settings_toggle_row(
            ui,
            strings::CALLS_AUDIO_DUCKING,
            None,
            None,
            &mut core.call_audio_ducking_enabled,
            true,
            colors,
        );
    }

    section_break(ui, colors);

    // 4. Camera.
    subsection_title(ui, &tr::lng_settings_call_camera(), colors);
    let cam_name = state
        .camera_devices
        .iter()
        .find(|(id, _)| {
            id == if core.camera_device_id.is_empty() {
                DEFAULT_DEVICE_ID
            } else {
                &core.camera_device_id
            }
        })
        .map_or(strings::CALLS_DEFAULT_CAMERA, |(_, n)| n.as_str());
    if settings_row(
        ui,
        &tr::lng_settings_call_input_device(),
        None,
        Some(cam_name),
        None,
        false,
        false,
        colors,
    )
    .clicked()
    {
        toggle_picker(&mut state.open_picker, DevicePickerTarget::Camera);
    }
    if state.open_picker == Some(DevicePickerTarget::Camera) {
        let title = strings::CALLS_VIDEO_INPUT;
        let closed = panel_box(ui.ctx(), "calls_device", title, colors, |ui| {
            settings_card(ui, colors, |ui| {
                let cur = if core.camera_device_id.is_empty() {
                    DEFAULT_DEVICE_ID.to_owned()
                } else {
                    core.camera_device_id.clone()
                };
                for (idx, (id, name)) in state.camera_devices.iter().enumerate() {
                    let mut selected_idx = state
                        .camera_devices
                        .iter()
                        .position(|(cid, _)| cid == &cur)
                        .unwrap_or(0);
                    if settings_radio_row(ui, &mut selected_idx, idx, name, true, colors).changed()
                    {
                        core.camera_device_id = id.clone();
                    }
                }
            });
        });
        if closed {
            state.open_picker = None;
        }
    }

    section_break(ui, colors);
    show_other_settings(ui, backend, colors);
    if signed_in {
        return toast;
    }
    section_break(ui, colors);

    // 5. Group Calls / Voice Chats (Push-to-Talk & Noise Suppression).
    subsection_title(ui, strings::CALLS_GROUP_CALLS_TITLE, colors);
    settings_toggle_row(
        ui,
        &tr::lng_group_call_noise_suppression(),
        Some(strings::CALLS_NOISE_SUBTITLE),
        None,
        &mut core.group_call_noise_suppression,
        true,
        colors,
    );
    settings_toggle_row(
        ui,
        strings::CALLS_PUSH_TO_TALK,
        Some(strings::CALLS_PTT_SUBTITLE),
        None,
        &mut core.group_call_push_to_talk,
        true,
        colors,
    );
    if core.group_call_push_to_talk {
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(strings::CALLS_PTT_DELAY)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
            for ms in [0_i64, 20, 100, 300, 500] {
                if ui
                    .selectable_label(core.group_call_push_to_talk_delay == ms, format!("{ms} ms"))
                    .clicked()
                {
                    core.group_call_push_to_talk_delay = ms;
                }
            }
        });
    }

    ui.add_space(16.0);
    toast
}

/// `BuildOtherSection`: "Accept calls on this device".
fn show_other_settings(ui: &mut Ui, backend: &mut dyn SettingsBackend, colors: &dyn Colors) {
    subsection_title(ui, &tr::lng_settings_call_section_other(), colors);
    let current = backend
        .active_sessions()
        .into_iter()
        .find(ActiveSession::is_current);
    let is_known = work::missing(backend, SettingsRead::ActiveSessions).is_none();
    let mut accept_calls = current.as_ref().is_none_or(|s| s.accept_calls);
    if settings_toggle_row(
        ui,
        &tr::lng_settings_call_accept_calls(),
        None,
        None,
        &mut accept_calls,
        is_known,
        colors,
    ) {
        let accept_secret = current.as_ref().is_none_or(|s| s.accept_secret_chats);
        backend.update_session_permissions(0, accept_calls, accept_secret);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
}

/// `addSkip()`, `addDivider()`, `addSkip()` between two sections.
fn section_break(ui: &mut Ui, colors: &dyn Colors) {
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);
}

fn toggle_picker(slot: &mut Option<DevicePickerTarget>, target: DevicePickerTarget) {
    if *slot == Some(target) {
        *slot = None;
    } else {
        *slot = Some(target);
    }
}

/// `default_id` is what "Default" saves: for the devices of calls an empty id means "the same as
/// above", so there it is [`DEFAULT_DEVICE_ID`].
fn render_audio_device_picker(
    ui: &mut Ui,
    devices: &[DeviceInfo],
    saved_id: &mut String,
    default_id: &str,
    colors: &dyn Colors,
) {
    ui.add_space(4.0);
    settings_card(ui, colors, |ui| {
        let mut options: Vec<(String, String)> = vec![(
            DEFAULT_DEVICE_ID.to_owned(),
            tr::lng_settings_call_device_default(),
        )];
        for dev in devices {
            if !dev.inactive {
                let label = if dev.is_default {
                    format!("{} ({})", dev.name, tr::lng_settings_call_device_default())
                } else {
                    dev.name.clone()
                };
                options.push((dev.id.clone(), label));
            }
        }
        let effective = if saved_id.is_empty() {
            DEFAULT_DEVICE_ID
        } else {
            saved_id.as_str()
        };
        let mut selected = options
            .iter()
            .position(|(id, _)| id == effective)
            .unwrap_or(0);
        for (idx, (id, label)) in options.iter().enumerate() {
            if settings_radio_row(ui, &mut selected, idx, label, true, colors).changed() {
                *saved_id = if id == DEFAULT_DEVICE_ID {
                    default_id.to_owned()
                } else {
                    id.clone()
                };
            }
        }
    });
    ui.add_space(4.0);
}

fn render_volume_slider(ui: &mut Ui, label: &str, volume_pct: &mut i32, colors: &dyn Colors) {
    let pad_x = settings_row_pad_x();
    *volume_pct = (*volume_pct).clamp(0, 200);
    let mut norm = f64::from(*volume_pct) / 200.0;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        ui.label(
            egui::RichText::new(label)
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowFg")),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(format!("{volume_pct}%"))
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowActiveTextFg")),
            );
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        let avail = (ui.available_width() - pad_x).max(140.0);
        if MediaSlider::new(&mut norm, MediaSliderStyle::default_media_slider(colors))
            .always_display_marker(true)
            .width(avail)
            .show(ui)
            .changed()
        {
            *volume_pct = (norm * 200.0).round().clamp(0.0, 200.0) as i32;
        }
    });
}
