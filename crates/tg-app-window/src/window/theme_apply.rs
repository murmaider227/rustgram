//! Theme apply path of the window: choosing a built-in theme in Chat settings, the night-mode
//! toggle, and following the system dark mode.
//!
//! Port of `settings/sections/settings_chat.cpp` (`SetupDefaultThemes`, its `apply` lambda),
//! `window/themes/window_theme.cpp` (`KeepApplied`, `reapplyWithNightMode`, `ToggleNightMode`, `ToggleNightModeWithConfirmation`,
//! `ChatBackground::nightModeChangeAllowed`), `core/application.cpp` (`checkSystemDarkMode`)
//! and the night toggle of `window/window_main_menu.cpp`.
//!
//! The rules are [`tg_theme::NightModeState`], owned by the window's `ThemeManager`. This
//! module feeds it the follow-system setting and the OS value and applies what it decides.
//! Unlike tdesktop's reactive streams, the two inputs are compared once per frame (two
//! equality checks) and the rules run only when one of them changed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tg_theme::{Color as ThemeColor, EmbeddedType, ToggleDecision};

use tg_app_core::stand_in::settings::ShellSettings;
use tg_app_core::themes::store::ThemeStore;
use tg_app_settings::settings::theme_bridge::{core_color_to_theme, theme_to_core_embedded};
use tg_app_settings::themes::{
    BackgroundConfig, ChatBackground, LoadedTheme, embedded_background, embedded_type_of,
};
use tg_theme::SavedTheme;

use super::WindowController;
use crate::window::layer_stack::ModalBox;

/// How often the OS dark-mode value is re-read while it comes from the platform.
const SYSTEM_DARK_POLL: Duration = Duration::from_secs(2);

/// `Core::Settings::_systemDarkModeEnabled` starts as `true`; used until the settings
/// controller (which owns the stored value) exists.
const FOLLOW_SYSTEM_DEFAULT: bool = true;

/// Whether this process is the real app, whose live windows read the OS dark mode.
static PLATFORM_DARK_MODE: AtomicBool = AtomicBool::new(false);

/// Lets the windows of live accounts read the system dark mode from the platform. The app
/// calls it once at start-up. Without it (tests, tools) no window reads the OS, so nothing
/// depends on the machine's theme.
pub fn follow_platform_dark_mode() {
    PLATFORM_DARK_MODE.store(true, Ordering::Relaxed);
}

/// Where the OS dark-mode value (`Core::Settings::systemDarkMode`) comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemDarkSource {
    /// A live window of the real app (see [`follow_platform_dark_mode`]) reads
    /// `tg_platform::system_info::is_dark_mode()` every [`SYSTEM_DARK_POLL`]. Any other
    /// window (the mock demo, tests) has no value, so nothing follows the OS.
    Auto,
    /// A given value; `None` means the OS gives no signal.
    Fixed(Option<bool>),
}

/// A night-mode change waiting for the "disable auto-night mode" confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingNightSwitch {
    /// The night-mode toggle: switch to the theme saved for the other mode.
    Toggle,
    /// A theme card of the other mode: switch to exactly this theme.
    Theme {
        kind: EmbeddedType,
        accent: Option<ThemeColor>,
    },
}

/// Which wallpaper the chats get together with a theme.
#[derive(Debug, Clone)]
enum WallpaperChoice {
    /// The chosen one stays.
    Stay,
    /// The background of the theme (`setTestingTheme`, `setTestingDefaultTheme`).
    OfTheme,
    /// The one saved for the mode, else the background of the theme (`readBackground`).
    Saved,
    /// Exactly this one.
    This(Box<BackgroundConfig>),
}

/// The background a theme brings along, on its way to the chats.
#[derive(Debug, Clone)]
struct BackgroundChange {
    of_theme: Option<BackgroundConfig>,
    choice: WallpaperChoice,
}

/// The look before a theme went on trial ("Keep this theme?", TGB-2984).
#[derive(Debug)]
struct Trial {
    palette: tg_theme::Palette,
    file_theme: Option<Box<SavedTheme>>,
    /// The background of that theme and the chosen wallpaper.
    background: Option<(Option<BackgroundConfig>, BackgroundConfig)>,
    /// What to save when the theme is kept.
    kept: Option<Box<SavedTheme>>,
}

/// Theme state of one window that is not in its `ThemeManager`.
pub(super) struct ThemeFollow {
    trial: Option<Box<Trial>>,
    /// `tdata`, where the theme and the wallpaper are saved. `None` in the demo and in tests.
    store: Option<ThemeStore>,
    /// The applied theme when it is a file or cloud theme.
    file_theme: Option<Box<SavedTheme>>,
    /// The chats still have to be told.
    background_change: Option<BackgroundChange>,
    source: SystemDarkSource,
    /// Last value read from the platform.
    platform_dark: Option<bool>,
    platform_accent: Option<ThemeColor>,
    /// The theme shows the accent color of the desktop and not its own.
    shows_system_accent: bool,
    platform_read_at: Option<Instant>,
    pending: Option<PendingNightSwitch>,
    /// The chats were told the background of the theme once.
    background_known: bool,
    /// Theme generation a repaint was last requested for.
    repaint_generation: u64,
}

impl ThemeFollow {
    pub(super) const fn new() -> Self {
        Self {
            trial: None,
            store: None,
            file_theme: None,
            background_change: None,
            background_known: false,
            source: SystemDarkSource::Auto,
            platform_dark: None,
            platform_accent: None,
            shows_system_accent: false,
            platform_read_at: None,
            pending: None,
            repaint_generation: 0,
        }
    }

    fn system_dark(&mut self, live_window: bool) -> Option<bool> {
        match self.source {
            SystemDarkSource::Fixed(value) => value,
            SystemDarkSource::Auto => {
                if !(live_window && PLATFORM_DARK_MODE.load(Ordering::Relaxed)) {
                    return None;
                }
                let now = tg_app_core::clock::now();
                // On Linux the answer is in memory, and a change of it draws this frame.
                let stale = cfg!(target_os = "linux")
                    || self
                        .platform_read_at
                        .is_none_or(|at| now.saturating_duration_since(at) >= SYSTEM_DARK_POLL);
                if stale {
                    self.platform_dark = tg_platform::system_info::is_dark_mode();
                    self.platform_accent = tg_platform::system_info::system_accent_color()
                        .map(|c| ThemeColor::rgb(c.r, c.g, c.b));
                    self.platform_read_at = Some(now);
                }
                self.platform_dark
            }
        }
    }
}

impl WindowController {
    /// Applies a theme change made in the Theme Studio and keeps the studio on the window's
    /// theme (TGB-2984). Called once per frame after the studio was drawn.
    pub fn exchange_studio_theme(&mut self, ctx: &egui::Context) {
        use tg_app_settings::themes::{AppThemesHost, StudioThemeChange};
        match AppThemesHost::take_app_theme_change(ctx) {
            Some(StudioThemeChange::Live(palette)) => {
                self.theme_manager.set_palette(*palette);
                AppThemesHost::note_window_theme(ctx, self.theme_manager.generation());
            }
            Some(StudioThemeChange::Test(theme)) => {
                self.start_file_theme_trial(*theme);
                AppThemesHost::note_window_theme(ctx, self.theme_manager.generation());
            }
            Some(StudioThemeChange::Keep(theme)) => {
                self.keep_file_theme(*theme);
                AppThemesHost::note_window_theme(ctx, self.theme_manager.generation());
            }
            Some(StudioThemeChange::Embedded(kind)) => self.choose_embedded_theme(kind, None),
            Some(StudioThemeChange::ToggleNight) => self.request_night_mode_toggle(),
            None => {
                let theme = &self.theme_manager;
                AppThemesHost::sync_window_theme(ctx, theme.generation(), || {
                    theme.palette().clone()
                });
            }
        }
    }

    /// Shows `palette` on trial with "Keep this theme?" (`Window::Theme::Apply` of a theme
    /// file, then `WarningWidget`). A trial started during another one keeps the first
    /// theme to revert to.
    pub(super) fn start_theme_trial(&mut self, palette: tg_theme::Palette) {
        if self.theme_follow.trial.is_none() {
            self.theme_follow.trial = Some(Box::new(Trial {
                palette: self.theme_manager.palette().clone(),
                file_theme: self.theme_follow.file_theme.clone(),
                background: None,
                kept: None,
            }));
        }
        self.theme_manager.set_palette(palette);
        self.layer_stack.show_box(ModalBox::KeepTheme {
            started: tg_app_core::clock::now(),
        });
    }

    /// "Keep changes" (`KeepApplied`) or "Revert" (`Revert`) for a theme on trial.
    pub(super) fn finish_theme_trial(&mut self, keep: bool) {
        let Some(trial) = self.theme_follow.trial.take() else {
            return;
        };
        if keep {
            if let Some(kept) = trial.kept {
                self.save_theme(&kept);
                self.theme_follow.file_theme = Some(kept);
            }
            return;
        }
        let (kind, accent) = (
            self.theme_manager.embedded_type(),
            self.theme_manager.accent(),
        );
        let built_in = tg_theme::prepare_embedded_palette(kind, accent);
        if built_in.is_ok_and(|palette| palette == trial.palette) {
            self.theme_manager.set_embedded(kind, accent);
        } else {
            self.theme_manager.set_palette(trial.palette);
        }
        self.theme_follow.file_theme = trial.file_theme;
        self.theme_follow.background_change =
            trial.background.map(|(of_theme, chosen)| BackgroundChange {
                of_theme,
                choice: WallpaperChoice::This(Box::new(chosen)),
            });
    }

    /// Tries a theme file that was opened from a chat; `false`: it is not a theme.
    pub(super) fn try_theme_file(&mut self, bytes: &[u8], file_name: &str) -> bool {
        match LoadedTheme::from_file(bytes, file_name, tg_theme::CloudTheme::default()) {
            Ok(theme) => {
                self.start_file_theme_trial(theme);
                true
            }
            Err(err) => {
                tracing::warn!(%err, "the theme file does not load");
                false
            }
        }
    }

    /// `Window::Theme::Apply` of a theme file with "Keep this theme?".
    fn start_file_theme_trial(&mut self, theme: LoadedTheme) {
        self.start_theme_trial(theme.palette);
        self.theme_follow.background_change = Some(BackgroundChange {
            choice: if theme.background.is_some() {
                WallpaperChoice::OfTheme
            } else {
                WallpaperChoice::Stay
            },
            of_theme: theme.background,
        });
        if let Some(trial) = &mut self.theme_follow.trial {
            trial.kept = Some(Box::new(theme.saved));
        }
    }

    /// Applies a theme and saves it at once (`Apply` + `KeepApplied`).
    fn keep_file_theme(&mut self, theme: LoadedTheme) {
        self.theme_follow.trial = None;
        self.theme_manager.set_palette(theme.palette);
        self.save_theme(&theme.saved);
        self.theme_follow.file_theme = Some(Box::new(theme.saved));
        self.theme_follow.background_change = Some(BackgroundChange {
            choice: match (theme.wallpaper, &theme.background) {
                (Some(wallpaper), _) => WallpaperChoice::This(Box::new(wallpaper)),
                (None, Some(_)) => WallpaperChoice::OfTheme,
                (None, None) => WallpaperChoice::Stay,
            },
            of_theme: theme.background,
        });
    }

    /// Writes the theme of the present mode (`Local::writeTheme`).
    fn save_theme(&mut self, theme: &SavedTheme) {
        let night = self.theme_manager.night_mode_state().is_night_mode();
        if embedded_type_of(theme).is_none() {
            // The screens before the account is open know the built-in themes only: they take
            // the one of the same mode.
            let near = self.theme_manager.saved_embedded(night);
            self.settings.record_theme(near.kind, near.accent);
            self.mark_settings_dirty();
        }
        if let Some(store) = &self.theme_follow.store {
            store.write_theme(night, theme);
            store.set_night_mode(night);
        }
    }

    /// Applies a built-in theme with its own background and saves both.
    pub fn apply_theme(&mut self, kind: EmbeddedType, accent: Option<ThemeColor>) {
        self.theme_manager.set_embedded(kind, accent);
        self.settings.record_theme(kind, accent);
        self.mark_settings_dirty();
        self.theme_follow.trial = None;
        self.theme_follow.file_theme = None;
        self.theme_follow.background_change = Some(BackgroundChange {
            of_theme: embedded_background(kind, accent),
            choice: WallpaperChoice::OfTheme,
        });
        if self.theme_follow.store.is_some() {
            self.save_theme(&LoadedTheme::embedded(kind, accent).saved);
        }
    }

    /// Connects the window to `tdata` and shows the theme and the wallpaper that are saved
    /// there. A profile that has none keeps the theme of the window.
    pub fn set_theme_store(&mut self, store: ThemeStore) {
        let saved = store.has_saved_look();
        let (kind, accent) = (
            self.theme_manager.embedded_type(),
            self.theme_manager.accent(),
        );
        self.theme_follow.store = Some(store);
        if saved {
            self.load_saved_look(WallpaperChoice::Saved);
        } else if (kind, accent) != (EmbeddedType::Default, None) {
            self.save_theme(&LoadedTheme::embedded(kind, accent).saved);
        }
    }

    /// Whether [`Self::set_theme_store`] was called.
    #[must_use]
    pub const fn has_theme_store(&self) -> bool {
        self.theme_follow.store.is_some()
    }

    fn load_saved_look(&mut self, wallpaper: WallpaperChoice) {
        let Some(store) = self.theme_follow.store.clone() else {
            return;
        };
        let night = store.night_mode();
        self.show_saved_theme(&store, night, wallpaper);
    }

    /// Shows the theme saved for the mode (`InitialLoadTheme`, `reapplyWithNightMode`).
    fn show_saved_theme(&mut self, store: &ThemeStore, night: bool, wallpaper: WallpaperChoice) {
        let saved = store.read_theme(night);
        let missing = saved.is_none();
        self.theme_follow.trial = None;
        self.theme_follow.file_theme = None;
        let embedded = match &saved {
            None => Some(if night {
                EmbeddedType::Night
            } else {
                EmbeddedType::Default
            }),
            Some(saved) => embedded_type_of(saved),
        };
        let of_theme = if let Some(kind) = embedded {
            let accent = store.accent(kind);
            self.theme_manager.set_embedded(kind, accent);
            embedded_background(kind, accent)
        } else if let Some(theme) = saved.and_then(|saved| LoadedTheme::from_saved(saved, night)) {
            self.theme_manager.set_palette(theme.palette);
            self.theme_follow.file_theme = Some(Box::new(theme.saved));
            theme.background
        } else {
            let near = self.theme_manager.saved_embedded(night);
            self.theme_manager.set_embedded(near.kind, near.accent);
            embedded_background(near.kind, near.accent)
        };
        self.theme_manager
            .night_mode_state_mut()
            .set_night_mode(night);
        if night && missing {
            // `reapplyWithNightMode`: the first switch to night writes the default night theme.
            self.save_theme(&LoadedTheme::embedded(EmbeddedType::Night, None).saved);
        }
        self.theme_follow.background_change = Some(BackgroundChange {
            of_theme,
            choice: wallpaper,
        });
    }

    /// Hands the background of a new theme to the chats and saves a wallpaper that was chosen.
    fn sync_wallpaper(&mut self, background: &mut ChatBackground) {
        let night = self.theme_manager.night_mode_state().is_night_mode();
        let follow = &mut self.theme_follow;
        if !std::mem::replace(&mut follow.background_known, true)
            && follow.background_change.is_none()
            && background.theme_background().is_none()
        {
            let theme = &self.theme_manager;
            background
                .set_theme_background(embedded_background(theme.embedded_type(), theme.accent()));
        }
        if let Some(change) = follow.background_change.take() {
            if let Some(trial) = &mut follow.trial
                && trial.background.is_none()
            {
                trial.background = Some((
                    background.theme_background().cloned(),
                    background.chosen().clone(),
                ));
            }
            background.set_theme_background(change.of_theme);
            match change.choice {
                WallpaperChoice::Stay => {}
                WallpaperChoice::OfTheme => background.set_global(BackgroundConfig::of_theme()),
                WallpaperChoice::This(config) => background.set_global(*config),
                WallpaperChoice::Saved => {
                    let saved = follow.store.as_ref().map(|store| {
                        store.read_background(night).map_or_else(
                            BackgroundConfig::of_theme,
                            |saved| {
                                let tile = store.tile(night);
                                BackgroundConfig::from_saved(saved.paper, saved.image, tile)
                            },
                        )
                    });
                    if let Some(saved) = saved {
                        background.restore_global(saved);
                    }
                }
            }
        }
        // While a theme is on trial nothing is saved: "Revert" takes its wallpaper back too.
        if follow.trial.is_none()
            && let Some(chosen) = background.take_unsaved_global()
            && let Some(store) = &follow.store
        {
            let image = chosen.image_to_save();
            store.set_tile(night, background.global_config().tiled && image.is_some());
            store.write_background(night, &chosen.paper_to_save(), image.as_ref());
        }
    }

    /// A built-in theme or accent colour was picked in Chat settings (`SetupDefaultThemes`,
    /// `apply`): a theme of the current mode is applied at once; a theme of the other mode
    /// is a night-mode switch, which asks first while auto-night mode forbids it.
    pub fn choose_embedded_theme(&mut self, kind: EmbeddedType, accent: Option<ThemeColor>) {
        if self.theme_manager.night_mode_state().is_night_mode() == kind.is_dark() {
            self.apply_theme(kind, accent);
        } else {
            self.switch_night_mode_with_confirmation(PendingNightSwitch::Theme { kind, accent });
        }
    }

    /// The Night Mode switch of the main menu (`ToggleNightModeWithConfirmation`).
    pub fn request_night_mode_toggle(&mut self) {
        self.switch_night_mode_with_confirmation(PendingNightSwitch::Toggle);
    }

    /// Sets the OS dark-mode value directly (`None`: the OS gives no signal).
    pub fn set_system_dark_mode(&mut self, system_dark: Option<bool>) {
        self.theme_follow.source = SystemDarkSource::Fixed(system_dark);
    }

    /// Takes over the theme of another window of the app. The theme is app-wide in tdesktop;
    /// here every account workspace has its own window controller, so the one that becomes
    /// active adopts the theme the previous one had.
    pub fn adopt_theme(&mut self, from: &ShellSettings) {
        let theirs = from.restored_theme_manager();
        self.settings.day_theme.clone_from(&from.day_theme);
        self.settings.night_theme.clone_from(&from.night_theme);
        if self.theme_follow.store.is_some() {
            self.settings.theme_mode = from.theme_mode;
            self.settings
                .embedded_theme
                .clone_from(&from.embedded_theme);
            self.settings.accent_rgb = from.accent_rgb;
            self.load_saved_look(WallpaperChoice::Stay);
            return;
        }
        for night in [false, true] {
            self.theme_manager.remember(theirs.saved_embedded(night));
        }
        let (kind, accent) = (theirs.embedded_type(), theirs.accent());
        if (kind, accent)
            != (
                self.theme_manager.embedded_type(),
                self.theme_manager.accent(),
            )
        {
            self.apply_theme(kind, accent);
        }
    }

    /// Whether auto-night mode (follow the system dark mode) is enabled.
    #[must_use]
    pub fn follows_system_dark_mode(&self) -> bool {
        self.follow_system_setting()
            .unwrap_or(FOLLOW_SYSTEM_DEFAULT)
    }

    /// `Application::checkSystemDarkMode`, run when the OS value or the auto-night setting
    /// changed since the last frame: switches night mode to match the OS if the setting is on.
    pub(super) fn sync_system_dark_mode(&mut self) {
        let live_window = self.session_backend.is_live_session();
        let system_dark = self.theme_follow.system_dark(live_window);
        // Chat settings shows the "Auto-night mode" row only while the system has a value.
        self.main_widget.system_dark_mode = system_dark;
        let Some(enabled) = self.follow_system_setting().or_else(|| {
            // A live account's setting is loaded from its `tdata`; never guess it.
            (!live_window).then_some(FOLLOW_SYSTEM_DEFAULT)
        }) else {
            return;
        };
        let state = self.theme_manager.night_mode_state_mut();
        if state.system_dark_mode_enabled() == enabled && state.system_dark_mode() == system_dark {
            return;
        }
        let _ = state.set_system_dark_mode_enabled(enabled);
        let switch = state.on_system_dark_mode_changed(system_dark);
        if let Some(switch) = switch {
            self.set_night_mode_and_keep(switch.target_night_mode);
        }
    }

    /// `ColorizerForTheme` with `ChatBackground::applyAccentColor`: while the setting is on and the
    /// desktop has an accent color, a built-in theme has that color; else its own.
    pub(super) fn sync_system_accent(&mut self) {
        let system = self.theme_follow.platform_accent;
        self.main_widget.system_accent = system;
        let Some(settings) = self.main_widget.settings() else {
            return;
        };
        let core = &settings.core_settings;
        let system = system.filter(|_| core.system_accent_color_enabled);
        let shown = std::mem::replace(&mut self.theme_follow.shows_system_accent, system.is_some());
        if system.is_none() && !shown {
            return;
        }
        let kind = self.theme_manager.embedded_type();
        let own = || core.themes_accent_colors.get(theme_to_core_embedded(kind));
        let accent = system.or_else(|| own().map(core_color_to_theme));
        let is_built_in = self.theme_follow.file_theme.is_none()
            && self.theme_follow.trial.is_none()
            && self.theme_manager.custom_palette().is_none();
        if !is_built_in || self.theme_manager.accent() == accent {
            return;
        }
        self.theme_manager.set_embedded(kind, accent);
        self.theme_follow.background_change = Some(BackgroundChange {
            of_theme: embedded_background(kind, accent),
            choice: WallpaperChoice::Stay,
        });
    }

    /// Sets the accent color of the desktop directly.
    #[cfg(test)]
    fn set_system_accent(&mut self, accent: Option<ThemeColor>) {
        self.theme_follow.platform_accent = accent;
    }

    /// Tells the shared chat wallpaper whether the app's theme is dark. The window owns this
    /// flag: the chat history is not painted while Settings covers it or no chat is open, and
    /// the wallpaper thumbnail in Chat settings must still follow the theme (TGB-2962).
    /// tdesktop's `ChatBackground` learns the theme through its own `ApplyingTheme` update.
    pub(super) fn sync_chat_background(&mut self, ctx: &egui::Context) {
        let dark = self.theme_manager.is_dark();
        if let Ok(mut background) = tg_app_settings::themes::active_chat_background(ctx).lock() {
            background.set_dark_mode(dark);
            self.sync_wallpaper(&mut background);
        }
    }

    /// Requests one more frame when the theme changed since the last call. The host applies
    /// a new palette to egui at the start of the next frame; without a request that frame
    /// would wait for the next input event and the window would stay in the old colours.
    pub(super) fn repaint_after_theme_change(&mut self, ctx: &egui::Context) {
        let generation = self.theme_manager.generation();
        if self.theme_follow.repaint_generation != generation {
            self.theme_follow.repaint_generation = generation;
            self.main_widget.custom_palette =
                self.theme_manager.custom_palette().cloned().map(Box::new);
            ctx.request_repaint();
        }
    }

    /// Switches to the theme saved for day or night mode and persists it
    /// (`Window::Theme::ToggleNightMode` + `KeepApplied`).
    pub(super) fn set_night_mode_and_keep(&mut self, night: bool) {
        if self.theme_manager.night_mode_state().is_night_mode() == night
            && self.theme_manager.is_dark() == night
        {
            return;
        }
        if let Some(store) = self.theme_follow.store.clone() {
            self.show_saved_theme(&store, night, WallpaperChoice::Saved);
            store.set_night_mode(night);
        } else {
            self.theme_manager.set_night_mode(night);
            self.theme_follow.trial = None;
            self.theme_follow.file_theme = None;
            self.theme_follow.background_change = Some(BackgroundChange {
                of_theme: embedded_background(
                    self.theme_manager.embedded_type(),
                    self.theme_manager.accent(),
                ),
                choice: WallpaperChoice::Stay,
            });
        }
        self.settings.record_theme(
            self.theme_manager.embedded_type(),
            self.theme_manager.accent(),
        );
        self.mark_settings_dirty();
    }

    /// "Disable" in the auto-night confirmation: turns the setting off, then makes the
    /// switch that was waiting (`ToggleNightModeWithConfirmation`, `disableAndToggle`).
    pub(super) fn disable_auto_night_and_switch(&mut self) {
        let Some(switch) = self.theme_follow.pending.take() else {
            return;
        };
        let backend = self.session_backend.create_settings_backend();
        self.main_widget
            .ensure_settings(backend)
            .core_settings
            .system_dark_mode_enabled = false;
        let _ = self
            .theme_manager
            .night_mode_state_mut()
            .set_system_dark_mode_enabled(false);
        self.perform_night_switch(switch);
    }

    fn follow_system_setting(&self) -> Option<bool> {
        self.main_widget
            .settings()
            .map(|settings| settings.core_settings.system_dark_mode_enabled)
    }

    fn switch_night_mode_with_confirmation(&mut self, switch: PendingNightSwitch) {
        // The setting may have been flipped in Chat settings during this frame.
        self.sync_system_dark_mode();
        match self.theme_manager.night_mode_state().evaluate_toggle() {
            ToggleDecision::Allowed { .. } => self.perform_night_switch(switch),
            ToggleDecision::NeedsDisableSystemDarkModeConfirmation => {
                self.theme_follow.pending = Some(switch);
                self.layer_stack.show_box(ModalBox::ConfirmDisableAutoNight);
            }
        }
    }

    fn perform_night_switch(&mut self, switch: PendingNightSwitch) {
        match switch {
            PendingNightSwitch::Toggle => self.toggle_night_mode(),
            PendingNightSwitch::Theme { kind, accent } => self.apply_theme(kind, accent),
        }
    }
}

#[cfg(test)]
mod tests {
    use tg_app_core::stand_in::theme::ThemeMode;

    use super::*;
    use crate::mock_session::MockSession;
    use crate::window::main_widget::MainWidgetAction;

    fn controller() -> (WindowController, tempfile::TempDir) {
        tg_app_core::clock::init_test_clock();
        let dir = tempfile::tempdir().expect("temp dir");
        let ctrl = WindowController::with_session(
            MockSession::new(true),
            ShellSettings::default(),
            dir.path().join("shell_state.json"),
        );
        (ctrl, dir)
    }

    fn restart(ctrl: &mut WindowController, dir: &tempfile::TempDir) -> WindowController {
        ctrl.flush_settings();
        let path = dir.path().join("shell_state.json");
        WindowController::with_session(
            MockSession::new(true),
            ShellSettings::load_from(&path),
            path,
        )
    }

    fn has_confirmation(ctrl: &WindowController) -> bool {
        ctrl.layer_stack.is_layer_shown()
    }

    /// The actions the settings screen emits for one click on a theme card of the other
    /// mode. Before TGB-2955 it emitted `ApplyTheme` and then `ToggleTheme`, and the toggle
    /// flipped the freshly applied dark theme straight back to Classic.
    #[test]
    fn dark_theme_card_switches_to_dark_and_survives_a_restart() {
        let (mut ctrl, dir) = controller();
        let ctx = egui::Context::default();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);

        ctrl.handle_main_widget_action(
            MainWidgetAction::ApplyTheme {
                kind: EmbeddedType::NightGreen,
                accent: None,
            },
            &ctx,
        );
        assert!(!has_confirmation(&ctrl));
        assert!(ctrl.theme_manager().is_dark());
        assert_eq!(
            ctrl.theme_manager().embedded_type(),
            EmbeddedType::NightGreen
        );
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);
        let bg = ctrl.palette().window_bg;
        assert!(u32::from(bg.r()) + u32::from(bg.g()) + u32::from(bg.b()) < 3 * 80);

        let restarted = restart(&mut ctrl, &dir);
        assert_eq!(
            restarted.theme_manager().embedded_type(),
            EmbeddedType::NightGreen
        );
        assert!(restarted.theme_manager().is_dark());
    }

    #[test]
    fn menu_night_toggle_returns_to_the_day_theme_that_was_chosen() {
        let (mut ctrl, dir) = controller();
        ctrl.choose_embedded_theme(EmbeddedType::DayBlue, None);
        ctrl.request_night_mode_toggle();
        assert_eq!(ctrl.theme_manager().embedded_type(), EmbeddedType::Night);
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);

        // The saved day theme survives a restart in night mode.
        let mut restarted = restart(&mut ctrl, &dir);
        assert_eq!(restarted.theme_mode(), ThemeMode::Night);
        restarted.request_night_mode_toggle();
        assert_eq!(
            restarted.theme_manager().embedded_type(),
            EmbeddedType::DayBlue
        );
        assert_eq!(restarted.theme_mode(), ThemeMode::Day);
    }

    /// "System accent color" of Chat settings: on, changed on the desktop, in the other theme, off.
    #[test]
    fn the_accent_color_of_the_desktop_is_followed_while_it_is_enabled() {
        let (mut ctrl, _dir) = controller();
        let blue = Some(ThemeColor::rgb(1, 2, 250));
        let red = Some(ThemeColor::rgb(250, 2, 1));
        let own_color = ThemeColor::rgb(9, 99, 9);
        let own = Some(own_color);
        let backend = ctrl.session_backend.create_settings_backend();
        ctrl.main_widget.ensure_settings(backend);
        let kind = ctrl.theme_manager.embedded_type();
        let set = |ctrl: &mut WindowController, enabled| {
            let core = &mut ctrl
                .main_widget
                .settings_mut()
                .expect("settings")
                .core_settings;
            core.system_accent_color_enabled = enabled;
            let color = tg_app_settings::settings::theme_bridge::theme_color_to_core;
            let accents = &mut core.themes_accent_colors;
            accents.set(theme_to_core_embedded(kind), color(own_color));
        };
        ctrl.apply_theme(kind, own);
        ctrl.set_system_accent(blue);
        set(&mut ctrl, false);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), own, "off");
        set(&mut ctrl, true);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), blue);
        ctrl.set_system_accent(red);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), red);
        ctrl.set_night_mode_and_keep(true);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), red, "the night theme too");
        ctrl.set_night_mode_and_keep(false);
        ctrl.set_system_accent(None);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), own, "the desktop has none");
        ctrl.set_system_accent(blue);
        ctrl.sync_system_accent();
        set(&mut ctrl, false);
        ctrl.sync_system_accent();
        assert_eq!(ctrl.theme_manager.accent(), own, "off again");
    }

    #[test]
    fn system_dark_mode_is_followed_only_while_auto_night_is_enabled() {
        let (mut ctrl, _dir) = controller();
        assert!(ctrl.follows_system_dark_mode());

        // No OS signal: nothing follows.
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);

        ctrl.set_system_dark_mode(Some(true));
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);
        assert_eq!(ctrl.theme_manager().embedded_type(), EmbeddedType::Night);
        ctrl.set_system_dark_mode(Some(false));
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);

        // Disabled: the OS value no longer changes the theme.
        let backend = ctrl.session_backend.create_settings_backend();
        ctrl.main_widget
            .ensure_settings(backend)
            .core_settings
            .system_dark_mode_enabled = false;
        ctrl.set_system_dark_mode(Some(true));
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);
        ctrl.request_night_mode_toggle();
        assert!(!has_confirmation(&ctrl));
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);

        // Enabling it again switches at once to the OS value.
        ctrl.set_system_dark_mode(Some(false));
        ctrl.main_widget
            .settings_mut()
            .expect("settings")
            .core_settings
            .system_dark_mode_enabled = true;
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);
    }

    /// Two account workspaces: the one switched to shows the theme chosen in the other.
    #[test]
    fn a_window_adopts_the_theme_of_the_window_it_replaces() {
        let (mut first, _dir_a) = controller();
        let (mut second, _dir_b) = controller();
        first.choose_embedded_theme(EmbeddedType::DayBlue, None);
        first.choose_embedded_theme(EmbeddedType::NightGreen, None);

        let generation = second.theme_generation();
        second.adopt_theme(first.settings());
        assert_eq!(
            second.theme_manager().embedded_type(),
            EmbeddedType::NightGreen
        );
        assert_eq!(second.theme_mode(), ThemeMode::Night);
        assert_ne!(
            second.theme_generation(),
            generation,
            "the host repaints egui"
        );
        second.request_night_mode_toggle();
        assert_eq!(
            second.theme_manager().embedded_type(),
            EmbeddedType::DayBlue
        );

        // Same theme already: nothing is rebuilt.
        let generation = first.theme_generation();
        let same = first.settings().clone();
        first.adopt_theme(&same);
        assert_eq!(first.theme_generation(), generation);
    }

    /// `ToggleNightModeWithConfirmation`: while auto-night mode is on, a switch away from
    /// the OS value asks to disable it first; "Disable" turns it off and switches.
    #[test]
    fn switch_against_the_system_asks_to_disable_auto_night_first() {
        let (mut ctrl, _dir) = controller();
        ctrl.set_system_dark_mode(Some(false));
        ctrl.sync_system_dark_mode();

        ctrl.choose_embedded_theme(EmbeddedType::NightGreen, None);
        assert!(has_confirmation(&ctrl));
        assert_eq!(
            ctrl.theme_mode(),
            ThemeMode::Day,
            "nothing changes before the answer"
        );
        // A theme of the current mode needs no confirmation.
        ctrl.layer_stack.hide_all();
        ctrl.choose_embedded_theme(EmbeddedType::DayBlue, None);
        assert!(!has_confirmation(&ctrl));
        assert_eq!(ctrl.theme_manager().embedded_type(), EmbeddedType::DayBlue);

        ctrl.choose_embedded_theme(EmbeddedType::NightGreen, None);
        assert!(has_confirmation(&ctrl));
        ctrl.handle_layer_action(crate::window::layer_stack::LayerAction::DisableAutoNight);
        assert!(!ctrl.follows_system_dark_mode());
        assert_eq!(
            ctrl.theme_manager().embedded_type(),
            EmbeddedType::NightGreen
        );
        // The OS still says light, and no longer wins.
        ctrl.sync_system_dark_mode();
        assert_eq!(ctrl.theme_mode(), ThemeMode::Night);

        // Towards the OS value the switch is allowed while auto-night is on.
        let (mut ctrl, _dir) = controller();
        ctrl.set_system_dark_mode(Some(false));
        ctrl.sync_system_dark_mode();
        ctrl.toggle_night_mode();
        ctrl.request_night_mode_toggle();
        assert!(!has_confirmation(&ctrl));
        assert_eq!(ctrl.theme_mode(), ThemeMode::Day);
    }
}
