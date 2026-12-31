//! Privacy and Security settings section, with the boxes of the account's self-destruction and of
//! the saved payment info. The boxes of the rules are in [`super::privacy_box`].
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_privacy_security.cpp` and
//! `Telegram/SourceFiles/boxes/self_destruction_box.cpp`.

use egui::{Context, Ui};
use tg_lang::tr;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;

use super::backend::{
    ACCOUNT_TTL_OPTIONS, GlobalPrivacySettings, PrivacyKey, PrivacyOption, PrivacyRule,
    SettingsBackend, SettingsQueue, SettingsRead,
};
use super::boxes::{self, BoxButton, Pressed, SettingsBox};
use super::people::PeoplePicker;
use super::privacy_box::{self, RuleExtras, WhoWrites};
use super::refused;
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, settings_checkbox_row, settings_divider,
    settings_divider_text, settings_radio_row, settings_row, settings_section_divider,
    settings_toggle_row, subsection_title,
};
use super::work::{self, CARD, Page, PageWork, Task};

/// The box over the page "Privacy and Security".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PrivacyEditor {
    /// No box.
    #[default]
    None,
    /// Editing a specific [`PrivacyKey`] (`EditPrivacyBox`).
    EditRule {
        key: PrivacyKey,
        draft: PrivacyRule,
        /// The list of exceptions that is chosen in a box over this one.
        editing_exceptions: Option<ExceptionKind>,
    },
    /// Who may write (`EditMessagesPrivacyBox`).
    Messages {
        who: WhoWrites,
        /// The price of a message in Stars.
        stars: i64,
    },
    /// Selecting account self-destruction TTL (`SelfDestructionBox`).
    AccountTtl { selected_days: i32 },
    /// Clearing saved payment & shipping info (`ClearPaymentInfoBox`).
    ClearPaymentInfo {
        clear_shipping: bool,
        clear_credentials: bool,
        /// The second question is shown.
        sure: bool,
    },
}

/// Which exception list is currently being edited inside [`PrivacyEditor::EditRule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionKind {
    /// Users always allowed regardless of base option.
    AlwaysAllow,
    /// Users never allowed regardless of base option.
    NeverAllow,
}

/// A box under the open one.
#[derive(Debug, Clone)]
pub(super) struct UnderBox {
    editor: PrivacyEditor,
    rule_before: Option<(PrivacyKey, PrivacyRule)>,
    extras: RuleExtras,
}

/// Persistent UI state for the Privacy and Security section.
#[derive(Debug, Clone)]
pub struct PrivacyState {
    /// The open box.
    pub editor: PrivacyEditor,
    /// Current state of `"Suggest frequent contacts"` (`contacts.toggleTopPeers`).
    pub top_peers_enabled: bool,
    /// Why the open box was not saved.
    pub error: Option<String>,
    /// The warning about hiding one's last seen time was read (`Core::Settings`).
    pub last_seen_warning_seen: bool,
    /// The rule of the open box as the account had it when it was opened.
    pub(super) rule_before: Option<(PrivacyKey, PrivacyRule)>,
    /// What the open box changes besides its rule.
    pub(super) extras: RuleExtras,
    /// The list of people over the open box.
    pub(super) picker: Option<PeoplePicker>,
    /// The boxes under the open one.
    pub(super) under: Vec<UnderBox>,
    /// The question of [`Self::last_seen_warning_seen`] is shown.
    pub(super) asks_last_seen: bool,
    /// The row of the open box a link leads to, and since when it is shown.
    pub(super) mark: Option<(String, f64)>,
    /// The place of a link that is not opened yet.
    link: Option<String>,
    /// Switches as they were clicked, until the server answered, each with a number.
    pub(super) clicked: Vec<(i64, GlobalSwitch)>,
    last_click: i64,
    pub(super) work: PageWork<Self>,
}

impl Default for PrivacyState {
    fn default() -> Self {
        Self {
            editor: PrivacyEditor::None,
            top_peers_enabled: true,
            error: None,
            last_seen_warning_seen: true,
            rule_before: None,
            extras: RuleExtras::default(),
            picker: None,
            under: Vec::new(),
            asks_last_seen: false,
            mark: None,
            link: None,
            clicked: Vec::new(),
            last_click: 0,
            work: PageWork::default(),
        }
    }
}

/// One of the global privacy settings and its new value. Only this one is changed: the others can
/// be changed by another device meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GlobalSwitch {
    ArchiveAndMuteNew(bool),
    /// `Api::UnarchiveOnNewMessage`: what stays in the archive when a message comes.
    KeepArchived {
        unmuted: bool,
        folders: bool,
    },
    Sensitive(bool),
}

impl GlobalSwitch {
    pub(super) const fn apply(self, settings: &mut GlobalPrivacySettings) {
        match self {
            Self::ArchiveAndMuteNew(on) => settings.archive_and_mute_new = on,
            Self::KeepArchived { unmuted, folders } => {
                settings.keep_archived_unmuted = unmuted;
                settings.keep_archived_folders = folders;
            }
            Self::Sensitive(on) => settings.disable_sensitive_content_filtering = on,
        }
    }

    /// Changes this setting of the account.
    fn save(self, backend: &mut dyn SettingsBackend) -> Result<(), String> {
        let mut settings = backend.global_privacy();
        self.apply(&mut settings);
        backend.set_global_privacy(settings)
    }
}

impl Page for PrivacyState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, text: String) {
        self.error = Some(text);
    }
}

impl PrivacyState {
    /// Shows another box, or none. What the one before saves goes on.
    pub(super) fn open(&mut self, editor: PrivacyEditor) {
        self.under.clear();
        self.show_box(editor);
    }

    fn show_box(&mut self, editor: PrivacyEditor) {
        self.work.forget(CARD);
        self.error = None;
        self.extras = RuleExtras::default();
        self.picker = None;
        self.asks_last_seen = false;
        self.mark = None;
        self.rule_before = match &editor {
            PrivacyEditor::EditRule { key, draft, .. } => Some((*key, draft.clone())),
            _ => None,
        };
        self.editor = editor;
    }

    /// Shows the rule of `key` over the open box.
    pub(super) fn open_over(&mut self, key: PrivacyKey, backend: &dyn SettingsBackend) {
        let under = UnderBox {
            editor: std::mem::take(&mut self.editor),
            rule_before: self.rule_before.take(),
            extras: std::mem::take(&mut self.extras),
        };
        let mut boxes = std::mem::take(&mut self.under);
        boxes.push(under);
        self.open_rule(key, backend);
        self.under = boxes;
    }

    /// Closes the open box; the one under it is shown again as it was.
    pub(super) fn close(&mut self) {
        let under = self.under.pop();
        self.show_box(PrivacyEditor::None);
        if let Some(under) = under {
            self.swap_box(under);
        }
    }

    /// Puts another box in the place of the open one, which is returned.
    pub(super) fn swap_box(&mut self, other: UnderBox) -> UnderBox {
        UnderBox {
            editor: std::mem::replace(&mut self.editor, other.editor),
            rule_before: std::mem::replace(&mut self.rule_before, other.rule_before),
            extras: std::mem::replace(&mut self.extras, other.extras),
        }
    }

    /// Opens the list of exceptions over the box of a rule.
    pub(super) fn pick_exceptions(&mut self, kind: ExceptionKind) {
        self.picker = None;
        if let PrivacyEditor::EditRule {
            editing_exceptions, ..
        } = &mut self.editor
        {
            *editing_exceptions = Some(kind);
        }
    }

    /// Opens what a link `tg://settings/privacy/…` leads to, once it is known.
    pub fn follow_link(&mut self, path: &str) {
        let path = path.strip_prefix("privacy/").unwrap_or(path);
        self.link = Some(path.to_owned());
    }

    fn open_link(&mut self, ctx: &Context, backend: &dyn SettingsBackend, out: &mut PrivacyOutput) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let (mut place, mut row) = link.split_once('/').unwrap_or((&link, ""));
        let mut over = None;
        if let ("calls", Some(rest)) = (place, row.strip_prefix("p2p")) {
            over = Some(PrivacyKey::CallsPeer2Peer);
            row = rest.trim_start_matches('/');
        } else if place == "phone_privacy" {
            place = "phone-number";
        }
        let mut reads = Vec::new();
        let key = match place {
            "phone-number" => Some(PrivacyKey::PhoneNumber),
            "last-seen" => Some(PrivacyKey::LastSeen),
            "profile-photos" => Some(PrivacyKey::ProfilePhoto),
            "bio" => Some(PrivacyKey::About),
            "gifts" => Some(PrivacyKey::GiftsAutoSave),
            "birthday" => Some(PrivacyKey::Birthday),
            "saved-music" => Some(PrivacyKey::SavedMusic),
            "forwards" => Some(PrivacyKey::Forwards),
            "calls" => Some(PrivacyKey::Calls),
            "voice" => Some(PrivacyKey::VoiceMessages),
            "invites" => Some(PrivacyKey::GroupsInvite),
            _ => None,
        };
        reads.extend(key.into_iter().chain(over).map(SettingsRead::Privacy));
        match place {
            "messages" => reads.push(SettingsRead::GlobalPrivacy),
            "self-destruct" => reads.push(SettingsRead::AccountTtl),
            _ => {}
        }
        // The getters ask for what is not known.
        let _ = (
            backend.privacy_rules(),
            backend.global_privacy(),
            backend.account_ttl_days(),
        );
        let is_known = |read| work::missing(backend, read).is_none();
        if !reads.into_iter().all(is_known) {
            return;
        }
        self.link = None;
        match (key, place, row) {
            (Some(PrivacyKey::Birthday), _, "add") => out.open_birthday = true,
            (Some(key), ..) => {
                self.open_rule(key, backend);
                if let Some(over) = over {
                    self.open_over(over, backend);
                }
            }
            (None, "messages", _) => self.open_messages(backend),
            (None, "self-destruct", _) => self.open_account_ttl(backend),
            (None, "data-settings", "clear-payment-info") => self.open_payment_info(),
            _ => {}
        }
        if self.editor != PrivacyEditor::None && !row.is_empty() {
            self.mark = Some((row.to_owned(), ctx.input(|i| i.time)));
        }
    }

    fn open_account_ttl(&mut self, backend: &dyn SettingsBackend) {
        // `SelfDestructionBox::gotCurrent`: the nearest of the choices.
        let days = backend.account_ttl_days();
        let near = ACCOUNT_TTL_OPTIONS.into_iter();
        let selected_days = near.min_by_key(|there| (there - days).abs());
        self.open(PrivacyEditor::AccountTtl {
            selected_days: selected_days.unwrap_or(days),
        });
    }

    fn open_payment_info(&mut self) {
        self.open(PrivacyEditor::ClearPaymentInfo {
            clear_shipping: true,
            clear_credentials: true,
            sure: false,
        });
    }

    /// A rule nobody touched in its card follows the account.
    /// While its list of exceptions is open it stays: the list is of the rule as it was then.
    fn follow_rule(&mut self, now: &PrivacyRule) {
        if let PrivacyEditor::EditRule {
            draft,
            editing_exceptions: None,
            ..
        } = &mut self.editor
            && let Some((_, before)) = &mut self.rule_before
            && draft == before
            && before != now
        {
            draft.clone_from(now);
            before.clone_from(now);
        }
    }

    /// Saves what was changed in the box of `key`: on top of what the account has by then, so that
    /// an exception made meanwhile stays.
    pub(super) fn save_rule(
        &mut self,
        key: PrivacyKey,
        after: PrivacyRule,
        backend: &mut dyn SettingsBackend,
    ) {
        let before = self.rule_before.clone().filter(|(of, _)| *of == key);
        let mut extras = self.extras.clone();
        extras.keep_shown(key, &after);
        self.save_card(backend, move |backend| {
            let rule = match before {
                Some((_, before)) => backend.privacy_rule(key).with_change(&before, &after),
                None => after,
            };
            backend.set_privacy_rule(key, rule)?;
            extras.save(backend)
        });
    }

    /// Saves who may write and for how many Stars.
    pub(super) fn save_messages(
        &mut self,
        who: WhoWrites,
        stars: i64,
        backend: &mut dyn SettingsBackend,
    ) {
        self.save_card(backend, move |backend| {
            let mut settings = backend.global_privacy();
            settings.new_noncontact_peers_require_premium = who == WhoWrites::Premium;
            let price = if who == WhoWrites::Paid { stars } else { 0 };
            settings.noncontact_peers_paid_stars = Some(price);
            backend.set_global_privacy(settings)
        });
    }

    /// Opens the list of people who write without a fee.
    pub(super) fn open_free_list(&mut self, rule: PrivacyRule) {
        self.error = None;
        self.picker = Some(PeoplePicker::new(rule.always_allow.clone(), None));
        self.rule_before = Some((PrivacyKey::NoPaidMessages, rule));
    }

    pub(super) fn close_free_list(&mut self) {
        self.work.forget(CARD);
        self.error = None;
        self.picker = None;
    }

    pub(super) fn save_free_list(&mut self, chosen: Vec<i64>, backend: &mut dyn SettingsBackend) {
        const KEY: PrivacyKey = PrivacyKey::NoPaidMessages;
        let before = self.rule_before.clone().map(|(_, rule)| rule);
        let before = before.unwrap_or_default();
        // A rule for everybody has no list.
        let option = match before.option {
            PrivacyOption::Everybody => PrivacyOption::Nobody,
            option => option,
        };
        let after = PrivacyRule {
            option,
            always_allow: chosen,
            ..before.clone()
        };
        self.error = None;
        work::save(
            self,
            backend,
            SettingsQueue::Privacy,
            CARD,
            move |backend| {
                let rule = backend.privacy_rule(KEY).with_change(&before, &after);
                backend.set_privacy_rule(KEY, rule)
            },
            |state, (), is_open| {
                if is_open {
                    state.close_free_list();
                }
                None
            },
        );
    }

    /// Saves what the open box shows. Telegram Desktop tells nothing: the row shows the new value.
    fn save_card(
        &mut self,
        backend: &mut dyn SettingsBackend,
        ask: impl FnOnce(&mut dyn SettingsBackend) -> Result<(), String> + Send + 'static,
    ) {
        self.error = None;
        work::save(
            self,
            backend,
            SettingsQueue::Privacy,
            CARD,
            ask,
            |state, (), is_open| {
                if is_open {
                    state.close();
                }
                None
            },
        );
    }

    /// Shows the new state of a switch at once; it goes back with a note when the server does not
    /// agree.
    pub(super) fn switch(&mut self, switch: GlobalSwitch, backend: &mut dyn SettingsBackend) {
        self.last_click += 1;
        let click = self.last_click;
        self.clicked.push((click, switch));
        work::ask(
            self,
            backend,
            SettingsQueue::Privacy,
            ("switch", click),
            move |backend| switch.save(backend),
            move |_, answer, _| refused("account.setGlobalPrivacySettings", answer),
        );
    }
}

/// Navigation/event outputs from [`render_privacy_section`].
#[derive(Debug, Clone, Default)]
pub struct PrivacyOutput {
    /// Open Local Passcode settings section.
    pub open_local_passcode: bool,
    /// Open Two-Step Verification (Cloud Password) section.
    pub open_cloud_password: bool,
    /// Open Passkeys settings section (`Settings::Passkeys`).
    pub open_passkeys: bool,
    /// Open Active Sessions section.
    pub open_active_sessions: bool,
    /// Open Connected Websites section (`settings_websites.cpp`).
    pub open_connected_websites: bool,
    /// Open the page of the blocked people (`settings_blocked_peers.cpp`).
    pub open_blocked: bool,
    /// Open "Auto-Delete Messages" (`settings_global_ttl.cpp`).
    pub open_auto_delete: bool,
    /// Open Telegram Premium.
    pub open_premium: bool,
    /// Open the box of the own birthday.
    pub open_birthday: bool,
    /// Emitted when the user toggles `"Suggest frequent contacts"` (`contacts.toggleTopPeers`).
    pub toggled_top_peers: Option<bool>,
    /// Optional toast feedback.
    pub toast: Option<String>,
}

/// Formats an account/session TTL in days into a localized tdesktop label
/// (e.g. `"6 months"`, `"1 year"`).
#[must_use]
pub fn format_ttl_days(days: i32) -> String {
    match days {
        7 => tr::lng_weeks(1),
        30 => tr::lng_months(1),
        90 => tr::lng_months(3),
        180 => tr::lng_months(6),
        365 => tr::lng_years(1),
        548 => tr::lng_months(18),
        720 => tr::lng_years(2),
        other => tr::lng_days(i64::from(other)),
    }
}

/// Formats global auto-delete message TTL seconds into a localized label.
#[must_use]
pub fn format_global_ttl(secs: i32) -> String {
    match secs {
        0 => tr::lng_settings_cloud_password_off(),
        86_400 => tr::lng_days(1),
        604_800 => tr::lng_weeks(1),
        2_592_000 => tr::lng_months(1),
        other => tr::lng_days(i64::from(other / 86_400)),
    }
}

/// Skip above the Security / Privacy titles (`st::settings_privacy_skip`).
fn privacy_top_skip() -> f32 {
    st::settings_privacy_skip.scaled() as f32
}

/// One row of the Privacy list (`BuildPrivacySection`).
#[derive(Debug, Clone, Copy)]
enum PrivacyRow {
    /// A privacy key row that opens `EditPrivacyBox`.
    Key(PrivacyKey),
    /// "Messages" (`EditMessagesPrivacyBox`, backed by the global privacy settings).
    Messages,
}

/// Privacy rows in Telegram Desktop 7.4.6 order.
const PRIVACY_ROWS: [PrivacyRow; 12] = [
    PrivacyRow::Key(PrivacyKey::PhoneNumber),
    PrivacyRow::Key(PrivacyKey::LastSeen),
    PrivacyRow::Key(PrivacyKey::ProfilePhoto),
    PrivacyRow::Key(PrivacyKey::Forwards),
    PrivacyRow::Key(PrivacyKey::Calls),
    PrivacyRow::Key(PrivacyKey::VoiceMessages),
    PrivacyRow::Messages,
    PrivacyRow::Key(PrivacyKey::Birthday),
    PrivacyRow::Key(PrivacyKey::GiftsAutoSave),
    PrivacyRow::Key(PrivacyKey::About),
    PrivacyRow::Key(PrivacyKey::SavedMusic),
    PrivacyRow::Key(PrivacyKey::GroupsInvite),
];

/// Row title on the Privacy and Security page (`lng_settings_*_privacy`, sentence case).
fn privacy_row_title(key: PrivacyKey) -> String {
    match key {
        PrivacyKey::PhoneNumber => tr::lng_settings_phone_number_privacy(),
        PrivacyKey::LastSeen => tr::lng_settings_last_seen(),
        PrivacyKey::ProfilePhoto => tr::lng_settings_profile_photo_privacy(),
        PrivacyKey::Forwards => tr::lng_settings_forwards_privacy(),
        PrivacyKey::Calls => tr::lng_settings_calls(),
        PrivacyKey::VoiceMessages => tr::lng_settings_voices_privacy(),
        PrivacyKey::Birthday => tr::lng_settings_birthday_privacy(),
        PrivacyKey::GiftsAutoSave => tr::lng_settings_gifts_privacy(),
        PrivacyKey::About => tr::lng_settings_bio_privacy(),
        PrivacyKey::SavedMusic => tr::lng_settings_saved_music_privacy(),
        PrivacyKey::GroupsInvite => tr::lng_settings_groups_invite(),
        other => other.localized_title(),
    }
}

/// The value of the row of `key` (`PrivacyBase`, `PrivacyString`): `"Everybody (-2, +1)"`.
pub(super) fn row_summary(key: PrivacyKey, backend: &dyn SettingsBackend) -> String {
    use super::backend::PrivacyOption::{Contacts, Everybody, Nobody};
    let rule = backend.privacy_rule(key);
    let base = match rule.option {
        Everybody if rule.never_miniapps => tr::lng_edit_privacy_no_miniapps(),
        Contacts if rule.always_premiums => tr::lng_edit_privacy_contacts_and_premium(),
        Contacts if rule.always_miniapps => tr::lng_edit_privacy_contacts_and_miniapps(),
        Nobody if rule.always_premiums => tr::lng_edit_privacy_premium(),
        Nobody if rule.always_miniapps => tr::lng_edit_privacy_miniapps(),
        option => option.localized_label_for(key),
    };
    let mut parts = Vec::new();
    for (sign, peers) in [('-', &rule.never_allow), ('+', &rule.always_allow)] {
        let count = backend.count_users(peers);
        if count > 0 {
            parts.push(format!("{sign}{count}"));
        }
    }
    if parts.is_empty() {
        base
    } else {
        format!("{base} ({})", parts.join(", "))
    }
}

/// Renders the Privacy and Security settings section (`settings_privacy_security.cpp`).
pub fn render_privacy_section(
    ui: &mut Ui,
    state: &mut PrivacyState,
    has_local_passcode: bool,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> PrivacyOutput {
    let mut out = PrivacyOutput::default();
    ui.spacing_mut().item_spacing.y = 0.0;

    // 1. Security (`BuildSecuritySection` in `settings_privacy_security.cpp`): Two-Step
    // Verification, Auto-Delete Messages, Local passcode, Passkeys, Blocked users, Connected
    // websites (only when there are any), Active sessions, then the sessions footer.
    ui.add_space(privacy_top_skip());
    subsection_title(ui, &tr::lng_settings_security(), colors);

    let cloud_state = backend.cloud_password_state();
    // `PasswordState::Loading`: "Loading..." and the row does nothing until the state is known.
    let cloud_missing = work::missing(backend, SettingsRead::CloudPassword);
    let cloud_loading = cloud_missing.is_some();
    let cloud_label = if let Some(text) = cloud_missing {
        text
    } else if cloud_state.has_password {
        tr::lng_settings_cloud_password_on()
    } else {
        tr::lng_settings_cloud_password_off()
    };
    let cloud_title = tr::lng_settings_cloud_password_start_title();
    if settings_row(
        ui,
        &cloud_title,
        None,
        Some(&cloud_label),
        Some(SettingsIconKind::TwoStep),
        false,
        false,
        colors,
    )
    .clicked()
        && !cloud_loading
    {
        out.open_cloud_password = true;
    }

    work::settle(state, backend);
    let mut global_priv = backend.global_privacy();
    let global_missing = work::missing(backend, SettingsRead::GlobalPrivacy);
    let work = &state.work;
    state
        .clicked
        .retain(|(click, _)| work.is_busy(("switch", *click)));
    for (_, switch) in &state.clicked {
        switch.apply(&mut global_priv);
    }
    let ttl_label = global_missing
        .clone()
        .unwrap_or_else(|| format_global_ttl(global_priv.global_ttl_seconds));
    if settings_row(
        ui,
        &tr::lng_settings_ttl_title(),
        None,
        Some(&ttl_label),
        Some(SettingsIconKind::Timer),
        false,
        false,
        colors,
    )
    .clicked()
        && global_missing.is_none()
    {
        out.open_auto_delete = true;
    }

    let passcode_label = if has_local_passcode {
        tr::lng_settings_cloud_password_on()
    } else {
        tr::lng_settings_cloud_password_off()
    };
    let passcode_title = tr::lng_settings_passcode_title();
    if settings_row(
        ui,
        &passcode_title,
        None,
        Some(&passcode_label),
        Some(SettingsIconKind::Lock),
        false,
        false,
        colors,
    )
    .clicked()
    {
        out.open_local_passcode = true;
    }

    let passkeys_count = backend.passkeys().len();
    let passkeys_label = if passkeys_count == 0 {
        tr::lng_settings_cloud_password_off()
    } else {
        passkeys_count.to_string()
    };
    let passkeys_title = tr::lng_settings_passkeys_title();
    if settings_row(
        ui,
        &passkeys_title,
        None,
        Some(&passkeys_label),
        Some(SettingsIconKind::Passkeys),
        false,
        false,
        colors,
    )
    .clicked()
    {
        out.open_passkeys = true;
    }

    let blocked_count = backend.blocked_users().len();
    // No label until the first `contacts.getBlocked` answer (`BlockedPeers::slice`).
    let blocked_label = if backend.settings_read_failed(SettingsRead::BlockedUsers) {
        strings::READ_FAILED.to_owned()
    } else if backend.settings_read_pending(SettingsRead::BlockedUsers) {
        String::new()
    } else if blocked_count == 0 {
        tr::lng_settings_no_blocked_users()
    } else {
        blocked_count.to_string()
    };
    let blocked_title = tr::lng_settings_blocked_users();
    if settings_row(
        ui,
        &blocked_title,
        None,
        Some(&blocked_label),
        Some(SettingsIconKind::Blocked),
        false,
        false,
        colors,
    )
    .clicked()
    {
        out.open_blocked = true;
    }

    let websites_count = backend.web_authorizations().len();
    if websites_count > 0 {
        let websites_title = tr::lng_settings_logged_in();
        if settings_row(
            ui,
            &websites_title,
            None,
            Some(&websites_count.to_string()),
            Some(SettingsIconKind::IpAddress),
            false,
            false,
            colors,
        )
        .clicked()
        {
            out.open_connected_websites = true;
        }
    }

    // `Authorizations::total`: without those that have no password.
    let sessions = backend.active_sessions();
    let sessions_count = sessions.iter().filter(|s| !s.incomplete).count();
    let sessions_label = if backend.settings_read_failed(SettingsRead::ActiveSessions) {
        strings::READ_FAILED.to_owned()
    } else if sessions_count == 0 {
        String::new()
    } else {
        sessions_count.to_string()
    };
    if settings_row(
        ui,
        &tr::lng_settings_show_sessions(),
        None,
        Some(&sessions_label),
        Some(SettingsIconKind::Sessions),
        false,
        false,
        colors,
    )
    .clicked()
    {
        out.open_active_sessions = true;
    }

    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_settings_sessions_about(), colors);

    // 2. Privacy (`BuildPrivacySection`): rows without icons, value label on the right.
    ui.add_space(privacy_top_skip());
    subsection_title(ui, &tr::lng_settings_privacy_title(), colors);
    let rules = backend.privacy_rules();
    let messages_label = if let Some(text) = global_missing.clone() {
        text
    } else if global_priv.noncontact_peers_paid_stars.unwrap_or(0) > 0 {
        tr::lng_edit_privacy_paid()
    } else if global_priv.new_noncontact_peers_require_premium {
        tr::lng_edit_privacy_contacts_and_premium()
    } else {
        tr::lng_edit_privacy_everyone()
    };
    let mut opened = None;
    for row in PRIVACY_ROWS {
        let (title, summary, is_known) = match row {
            PrivacyRow::Key(key) => {
                // A rule the server has not told is not shown, and cannot be changed.
                let missing = work::missing(backend, SettingsRead::Privacy(key));
                let is_known = missing.is_none();
                let summary = missing.unwrap_or_else(|| row_summary(key, backend));
                (privacy_row_title(key), summary, is_known)
            }
            PrivacyRow::Messages => (
                tr::lng_settings_messages_privacy(),
                messages_label.clone(),
                global_missing.is_none(),
            ),
        };
        let clicked =
            settings_row(ui, &title, None, Some(&summary), None, false, false, colors).clicked();
        if clicked && is_known {
            opened = Some(row);
        }
    }
    if let PrivacyEditor::EditRule { key, .. } = &state.editor
        && let Some(rule) = rules.get(key)
    {
        state.follow_rule(rule);
    }
    match opened {
        Some(PrivacyRow::Key(key)) => state.open_rule(key, backend),
        Some(PrivacyRow::Messages) => state.open_messages(backend),
        None => {}
    }

    ui.add_space(st::settings_privacy_security_padding.scaled() as f32);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);

    // 3. New Chats / Archive & Sensitive Content.
    subsection_title(ui, &tr::lng_settings_new_unknown(), colors);
    // Until the server has told the state of these switches, they do nothing.
    let global_known = global_missing.is_none();
    if let Some(text) = &global_missing {
        settings_divider(ui, Some(text), colors);
    }
    let mut switched = None;
    if settings_toggle_row(
        ui,
        &tr::lng_settings_auto_archive(),
        None,
        None,
        &mut global_priv.archive_and_mute_new,
        global_known,
        colors,
    ) {
        switched = Some(GlobalSwitch::ArchiveAndMuteNew(
            global_priv.archive_and_mute_new,
        ));
    }
    if let Some(switch) = switched {
        state.switch(switch, backend);
    }

    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_settings_auto_archive_about(), colors);

    // 4. Bots and websites (`BuildBotsAndWebsitesSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_security_bots(), colors);
    let clear_payment_lbl = tr::lng_settings_clear_payment_info();
    if settings_row(
        ui,
        &clear_payment_lbl,
        None,
        None,
        None,
        false,
        false,
        colors,
    )
    .clicked()
    {
        state.open_payment_info();
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_section_divider(ui, colors);

    // 5. Frequent contacts (`BuildTopPeersSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_top_peers_title(), colors);
    let top_peers_lbl = tr::lng_settings_top_peers_suggest();
    let top_peers_about = tr::lng_settings_top_peers_about();
    if let Some(suggests) = backend.suggests_frequent_contacts() {
        state.top_peers_enabled = suggests;
    }
    let top_peers_known = work::missing(backend, SettingsRead::TopPeers).is_none();
    if settings_toggle_row(
        ui,
        &top_peers_lbl,
        None,
        None,
        &mut state.top_peers_enabled,
        top_peers_known,
        colors,
    ) {
        out.toggled_top_peers = Some(state.top_peers_enabled);
    }

    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &top_peers_about, colors);

    // 6. Delete my account (`BuildSelfDestructionSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_destroy_title(), colors);
    let account_ttl = backend.account_ttl_days();
    // No label, and no box, until `account.getAccountTTL` answers (`daysAccountTTL`).
    let account_ttl_failed = backend.settings_read_failed(SettingsRead::AccountTtl);
    let account_ttl_loading =
        account_ttl_failed || backend.settings_read_pending(SettingsRead::AccountTtl);
    let account_ttl_str = if account_ttl_failed {
        strings::READ_FAILED.to_owned()
    } else if account_ttl_loading {
        String::new()
    } else {
        format_ttl_days(account_ttl)
    };
    if settings_row(
        ui,
        &tr::lng_settings_destroy_if(),
        None,
        Some(&account_ttl_str),
        None,
        false,
        false,
        colors,
    )
    .clicked()
        && !account_ttl_loading
    {
        state.open_account_ttl(backend);
    }

    ui.add_space(SETTINGS_LIST_SKIP);

    let ctx = ui.ctx().clone();
    state.open_link(&ctx, backend, &mut out);
    privacy_box::show(&ctx, state, backend, colors, &mut out);
    show_other_box(&ctx, state, backend, colors, &mut out);

    out.toast = out.toast.or_else(|| work::take_note(state, backend));
    out
}

/// "Sensitive content" of Chat Settings (`SetupSensitiveContent`), when the account may change it.
pub fn render_sensitive_content(
    ui: &mut Ui,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    work::settle(state, backend);
    let is_known = work::missing(backend, SettingsRead::GlobalPrivacy).is_none();
    let mut settings = state.shown_switches(backend);
    if !is_known || !settings.sensitive_can_change {
        return;
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_settings_sensitive_title(), colors);
    if settings_toggle_row(
        ui,
        &tr::lng_settings_sensitive_disable_filtering(),
        None,
        None,
        &mut settings.disable_sensitive_content_filtering,
        true,
        colors,
    ) {
        let is_shown = settings.disable_sensitive_content_filtering;
        state.switch(GlobalSwitch::Sensitive(is_shown), backend);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_settings_sensitive_about(), colors);
}

/// The boxes that are about no rule.
fn show_other_box(
    ctx: &Context,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut PrivacyOutput,
) {
    match &mut state.editor {
        PrivacyEditor::AccountTtl { selected_days } => {
            let title = tr::lng_self_destruct_title();
            let about = tr::lng_self_destruct_description();
            let options = &ACCOUNT_TTL_OPTIONS;
            let id = "privacy_account_ttl";
            match days_box(ctx, id, &title, &about, options, selected_days, colors) {
                Pressed::Nothing => return,
                Pressed::Button(0) => {
                    let days = *selected_days;
                    backend.set_account_ttl_days(days);
                    out.toast = Some(format!("{title}: {}", format_ttl_days(days)));
                }
                _ => {}
            }
            state.close();
        }
        PrivacyEditor::ClearPaymentInfo {
            clear_shipping,
            clear_credentials,
            sure,
        } => {
            // `ClearPaymentInfoBoxBuilder`: what to clear, then whether to.
            let any = *clear_shipping || *clear_credentials;
            let text = if *sure {
                tr::lng_clear_payment_info_confirm()
            } else {
                tr::lng_clear_payment_info_sure()
            };
            let is_first = !*sure;
            let pressed = boxes::confirm_box(
                ctx,
                "privacy_payment_info",
                &tr::lng_clear_payment_info_title(),
                &text,
                BoxButton::attention(tr::lng_clear_payment_info_clear()).enabled(any),
                |ui| {
                    if is_first {
                        ui.add_space(st::box_row_padding.left.scaled() as f32);
                        let shipping = tr::lng_clear_payment_info_shipping();
                        settings_checkbox_row(ui, clear_shipping, &shipping, true, colors);
                        ui.add_space(st::box_row_padding.left.scaled() as f32);
                        let payment = tr::lng_clear_payment_info_payment();
                        settings_checkbox_row(ui, clear_credentials, &payment, true, colors);
                    }
                },
                colors,
            );
            match pressed {
                Pressed::Nothing => {}
                Pressed::Button(0) if is_first => *sure = true,
                Pressed::Button(0) => {
                    backend.clear_payment_info(*clear_shipping, *clear_credentials);
                    state.close();
                }
                // One step back: to the first question.
                Pressed::Back if !is_first => *sure = false,
                _ => state.close(),
            }
        }
        _ => {}
    }
}

/// `SelfDestructionBox`: a period out of `options`, saved with the first button.
pub(super) fn days_box(
    ctx: &Context,
    id: &str,
    title: &str,
    about: &str,
    options: &[i32],
    selected: &mut i32,
    colors: &dyn Colors,
) -> Pressed {
    SettingsBox::new(id, title)
        .narrow()
        .button(BoxButton::new(tr::lng_settings_save()))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                boxes::box_text(ui, about, colors);
                ui.add_space(st::box_medium_skip.scaled() as f32);
                for &days in options {
                    settings_radio_row(ui, selected, days, &format_ttl_days(days), true, colors);
                }
                ui.add_space(SETTINGS_LIST_SKIP);
            },
        )
}
