//! "Auto-Delete Messages": the timer of the messages in new chats.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_global_ttl.cpp` and
//! `Telegram/SourceFiles/menu/menu_ttl.cpp` (`TTLBox`).

use egui::{Context, Ui};
use tg_lang::tr;
use tg_ui::stand_in::Colors;

use super::backend::{GLOBAL_TTL_OPTIONS_SECS, SettingsBackend, SettingsQueue, SettingsRead};
use super::boxes::{BoxButton, Pressed, SettingsBox, confirm_box};
use super::people::{PeoplePicker, Picked, PickerLook};
use super::privacy_box::link_row;
use super::refused;
use super::widgets::{
    SETTINGS_LIST_SKIP, settings_divider_text, settings_radio_row, settings_row, subsection_title,
};
use super::work::{self, CARD, Page, PageWork, Task};

const DAY: i32 = 86_400;
/// `TTLMenu::TTLBox`: the periods "Set Custom Time" offers.
const CUSTOM: [i32; 17] = [
    DAY,
    2 * DAY,
    3 * DAY,
    4 * DAY,
    5 * DAY,
    6 * DAY,
    7 * DAY,
    14 * DAY,
    21 * DAY,
    31 * DAY,
    62 * DAY,
    93 * DAY,
    124 * DAY,
    155 * DAY,
    186 * DAY,
    365 * DAY,
    730 * DAY,
];

/// Persistent state of the page.
#[derive(Debug, Clone, Default)]
pub struct AutoDeleteState {
    /// The period that was clicked, until the server answered.
    clicked: Option<i32>,
    /// The period the question is about.
    asks: Option<i32>,
    /// The box "Set Custom Time" and what is chosen in it.
    pub custom: Option<i32>,
    /// A link leads to that box, and the period is not known yet.
    opens_custom: bool,
    /// The box of the chats that get the timer now.
    pub chats: Option<PeoplePicker>,
    error: Option<String>,
    work: PageWork<Self>,
}

impl Page for AutoDeleteState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, text: String) {
        self.error = Some(text);
    }
}

/// `Ui::FormatTTLAfter`: "1 week" of "After 1 week".
#[must_use]
pub fn period(seconds: i32) -> String {
    let days = i64::from(seconds / DAY);
    match days {
        ..=0 => tr::lng_settings_ttl_after_hours(i64::from(seconds / 3600)),
        365.. => tr::lng_settings_ttl_after_years(days / 365),
        30.. => tr::lng_settings_ttl_after_months(days / 30),
        _ if days % 7 == 0 => tr::lng_settings_ttl_after_weeks(days / 7),
        _ => tr::lng_settings_ttl_after_days(days),
    }
}

/// The value of the row on the page "Privacy and Security".
#[must_use]
pub fn summary(seconds: i32) -> String {
    if seconds <= 0 {
        tr::lng_settings_ttl_after_off()
    } else {
        period(seconds)
    }
}

impl AutoDeleteState {
    /// Opens what a link leads to.
    pub fn follow_link(&mut self, path: &str) {
        if path.ends_with("set-custom") {
            self.opens_custom = true;
        }
    }

    /// The first timer is asked about: it changes every new chat (`showSure`).
    fn choose(&mut self, seconds: i32, now: i32, backend: &mut dyn SettingsBackend) {
        if seconds == now {
            return;
        }
        if seconds > 0 && now <= 0 {
            self.asks = Some(seconds);
        } else {
            self.save(seconds, backend);
        }
    }

    /// Shows the new period at once; it goes back with a note when the server does not agree.
    fn save(&mut self, seconds: i32, backend: &mut dyn SettingsBackend) {
        self.clicked = Some(seconds);
        // Only the last click counts.
        self.work.forget(CARD);
        work::ask(
            self,
            backend,
            SettingsQueue::Privacy,
            CARD,
            move |backend| {
                let mut settings = backend.global_privacy();
                settings.global_ttl_seconds = seconds;
                backend.set_global_privacy(settings)
            },
            move |state, answer, is_last| {
                if is_last {
                    state.clicked = None;
                }
                refused("messages.setDefaultHistoryTTL", answer).or_else(|| {
                    let text = || tr::lng_settings_ttl_after_toast(&period(seconds));
                    (seconds > 0 && is_last).then(text)
                })
            },
        );
    }

    fn apply_to_chats(&mut self, seconds: i32, backend: &mut dyn SettingsBackend) {
        let Some(picker) = &self.chats else {
            return;
        };
        let peers = picker.chosen.clone();
        if peers.is_empty() {
            return;
        }
        self.error = None;
        let count = peers.len() as i64;
        work::save(
            self,
            backend,
            SettingsQueue::Privacy,
            APPLY,
            move |backend| backend.set_chats_ttl(&peers, seconds),
            move |state, (), is_open| {
                if is_open {
                    state.chats = None;
                }
                Some(if seconds > 0 {
                    tr::lng_settings_ttl_select_chats_toast(count, &period(seconds))
                } else {
                    tr::lng_settings_ttl_select_chats_disabled_toast(count)
                })
            },
        );
    }
}

/// Giving the timer to chats that are there already.
const APPLY: Task = ("apply", 0);

/// Draws the page; returns a note.
pub fn render_auto_delete_section(
    ui: &mut Ui,
    state: &mut AutoDeleteState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    work::settle(state, backend);
    let saved = backend.global_privacy().global_ttl_seconds;
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_ttl_after_subtitle(), colors);
    if let Some(text) = work::missing(backend, SettingsRead::GlobalPrivacy) {
        settings_divider_text(ui, &text, colors);
        return work::take_note(state, backend);
    }
    let now = state.clicked.unwrap_or(saved);
    let mut options = GLOBAL_TTL_OPTIONS_SECS.to_vec();
    if !options.contains(&now) {
        options.push(now);
        options.sort_unstable();
    }
    let mut chosen = now;
    for seconds in options {
        let label = if seconds > 0 {
            tr::lng_settings_ttl_after(&period(seconds))
        } else {
            tr::lng_settings_ttl_after_off()
        };
        settings_radio_row(ui, &mut chosen, seconds, &label, true, colors);
        ui.add_space(SETTINGS_LIST_SKIP);
    }
    state.choose(chosen, now, backend);
    let custom = tr::lng_settings_ttl_after_custom();
    let clicked = settings_row(ui, &custom, None, None, None, false, false, colors).clicked();
    if std::mem::take(&mut state.opens_custom) || clicked {
        let at = CUSTOM.into_iter().min_by_key(|there| (there - now).abs());
        state.custom = at;
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    let link = tr::lng_settings_ttl_after_about_link();
    settings_divider_text(ui, &tr::lng_settings_ttl_after_about(&link), colors);
    // The link of the text above.
    let mut capital = link.chars();
    let link: String = capital
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(capital)
        .collect();
    if link_row(ui, &link, colors) {
        state.error = None;
        state.chats = Some(PeoplePicker::default());
    }
    ui.add_space(16.0);
    show_boxes(ui.ctx(), state, now, backend, colors);
    work::take_note(state, backend)
}

fn show_boxes(
    ctx: &Context,
    state: &mut AutoDeleteState,
    now: i32,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    if let Some(chosen) = &mut state.custom {
        let pressed = SettingsBox::new("auto_delete_custom", tr::lng_settings_ttl_after_custom())
            .narrow()
            .button(BoxButton::new(tr::lng_settings_save()))
            .button(BoxButton::new(tr::lng_cancel()))
            .show(
                ctx,
                colors,
                |_| {},
                |ui| {
                    for seconds in CUSTOM {
                        settings_radio_row(ui, chosen, seconds, &period(seconds), true, colors);
                    }
                },
            );
        let chosen = *chosen;
        if pressed != Pressed::Nothing {
            state.custom = None;
        }
        if pressed == Pressed::Button(0) {
            state.choose(chosen, now, backend);
        }
    }
    if let Some(seconds) = state.asks {
        let pressed = confirm_box(
            ctx,
            "auto_delete_sure",
            "",
            &tr::lng_settings_ttl_after_sure(&period(seconds)),
            BoxButton::new(tr::lng_sure_enable()),
            |_| {},
            colors,
        );
        if pressed != Pressed::Nothing {
            state.asks = None;
        }
        if pressed == Pressed::Button(0) {
            state.save(seconds, backend);
        }
    }
    if let Some(picker) = &mut state.chats {
        let look = PickerLook {
            id: "auto_delete_chats",
            title: tr::lng_settings_ttl_title(),
            done: tr::lng_settings_apply(),
            busy: state.work.is_busy(APPLY),
            error: state.error.as_deref(),
        };
        let list = backend.people_and_groups();
        match picker.show(ctx, &look, &list, &[], colors) {
            Picked::Nothing => {}
            Picked::Cancelled => {
                state.work.forget(APPLY);
                state.chats = None;
            }
            Picked::Saved => state.apply_to_chats(now, backend),
        }
    }
}
