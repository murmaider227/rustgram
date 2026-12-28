//! The boxes of the page "Privacy and Security": who may see or do something, with its exceptions,
//! and who may write.
//!
//! Port origin: `Telegram/SourceFiles/boxes/edit_privacy_box.cpp` (`EditPrivacyBox`,
//! `EditMessagesPrivacyBox`) and `Telegram/SourceFiles/settings/settings_privacy_controllers.cpp`
//! (the texts and the additional parts of every rule).

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Key, Modifiers, Pos2, Rect, Role, Sense,
    Shape, Stroke, Ui, Vec2, WidgetInfo,
};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Colors, MediaSliderStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;
use tg_ui::widgets::sliders::MediaSlider;

use super::backend::{
    GlobalPrivacySettings, MessagePrices, PeerRef, PrivacyKey, PrivacyOption, PrivacyRule,
    ProfilePhotoUpload, RefusedGifts, SettingsBackend, SettingsRead,
};
use super::boxes::{self, BoxButton, Pressed, SettingsBox, box_error};
use super::people::{PeoplePicker, Picked, PickerLook, SpecialRow};
use super::privacy::{ExceptionKind, PrivacyEditor, PrivacyOutput, PrivacyState};
use super::widgets::{
    SETTINGS_LIST_SKIP, settings_divider_text, settings_radio_row, settings_row,
    settings_row_pad_x, settings_section_divider, settings_toggle_row, subsection_title,
};
use super::work::{self, CARD, lock_fields};

/// `kDefaultPrivateMessagesPrice`.
const DEFAULT_MESSAGE_PRICE: i64 = 10;
/// How long the row a link leads to is marked, in seconds.
const MARK_TIME: f64 = 1.6;

/// The texts of one rule (`EditPrivacyController`).
struct RuleTexts {
    title: String,
    header: String,
    always: String,
    never: String,
    always_title: String,
    never_title: String,
    about: String,
    warning: Option<String>,
}

fn texts(key: PrivacyKey, option: PrivacyOption) -> RuleTexts {
    macro_rules! texts {
        ($title:ident, $header:ident, $always:ident, $never:ident, $always_title:ident, $never_title:ident, $about:expr, $warning:expr) => {
            RuleTexts {
                title: tr::$title(),
                header: tr::$header(),
                always: tr::$always(),
                never: tr::$never(),
                always_title: tr::$always_title(),
                never_title: tr::$never_title(),
                about: $about,
                warning: $warning,
            }
        };
    }
    match key {
        // "Who can find me by my number" is a part of the box of the phone number.
        PrivacyKey::PhoneNumber | PrivacyKey::AddedByPhone => texts!(
            lng_edit_privacy_phone_number_title,
            lng_edit_privacy_phone_number_header,
            lng_edit_privacy_phone_number_always_empty,
            lng_edit_privacy_phone_number_never_empty,
            lng_edit_privacy_phone_number_always_title,
            lng_edit_privacy_phone_number_never_title,
            tr::lng_edit_privacy_phone_number_exceptions(),
            None
        ),
        PrivacyKey::LastSeen => texts!(
            lng_edit_privacy_lastseen_title,
            lng_edit_privacy_lastseen_header,
            lng_edit_privacy_lastseen_always_empty,
            lng_edit_privacy_lastseen_never_empty,
            lng_edit_privacy_lastseen_always_title,
            lng_edit_privacy_lastseen_never_title,
            tr::lng_edit_privacy_lastseen_exceptions(),
            Some(tr::lng_edit_privacy_lastseen_warning())
        ),
        PrivacyKey::ProfilePhoto => texts!(
            lng_edit_privacy_profile_photo_title,
            lng_edit_privacy_profile_photo_header,
            lng_edit_privacy_profile_photo_always_empty,
            lng_edit_privacy_profile_photo_never_empty,
            lng_edit_privacy_profile_photo_always_title,
            lng_edit_privacy_profile_photo_never_title,
            match option {
                PrivacyOption::Everybody => tr::lng_edit_privacy_forwards_exceptions_everyone(),
                PrivacyOption::Contacts => tr::lng_edit_privacy_forwards_exceptions(),
                PrivacyOption::Nobody => tr::lng_edit_privacy_forwards_exceptions_nobody(),
            },
            None
        ),
        PrivacyKey::Forwards => texts!(
            lng_edit_privacy_forwards_title,
            lng_edit_privacy_forwards_header,
            lng_edit_privacy_forwards_always_empty,
            lng_edit_privacy_forwards_never_empty,
            lng_edit_privacy_forwards_always_title,
            lng_edit_privacy_forwards_never_title,
            tr::lng_edit_privacy_forwards_exceptions(),
            Some(tr::lng_edit_privacy_forwards_warning())
        ),
        PrivacyKey::Calls => texts!(
            lng_edit_privacy_calls_title,
            lng_edit_privacy_calls_header,
            lng_edit_privacy_calls_always_empty,
            lng_edit_privacy_calls_never_empty,
            lng_edit_privacy_calls_always_title,
            lng_edit_privacy_calls_never_title,
            tr::lng_edit_privacy_calls_exceptions(),
            None
        ),
        PrivacyKey::CallsPeer2Peer => texts!(
            lng_edit_privacy_calls_p2p_title,
            lng_edit_privacy_calls_p2p_header,
            lng_edit_privacy_calls_p2p_always_empty,
            lng_edit_privacy_calls_p2p_never_empty,
            lng_edit_privacy_calls_p2p_always_title,
            lng_edit_privacy_calls_p2p_never_title,
            tr::lng_edit_privacy_calls_p2p_exceptions(),
            Some(tr::lng_settings_peer_to_peer_about())
        ),
        PrivacyKey::GroupsInvite => texts!(
            lng_edit_privacy_groups_title,
            lng_edit_privacy_groups_header,
            lng_edit_privacy_groups_always_empty,
            lng_edit_privacy_groups_never_empty,
            lng_edit_privacy_groups_always_title,
            lng_edit_privacy_groups_never_title,
            tr::lng_edit_privacy_groups_exceptions(),
            None
        ),
        PrivacyKey::VoiceMessages => texts!(
            lng_edit_privacy_voices_title,
            lng_edit_privacy_voices_header,
            lng_edit_privacy_voices_always_empty,
            lng_edit_privacy_voices_never_empty,
            lng_edit_privacy_voices_always_title,
            lng_edit_privacy_voices_never_title,
            tr::lng_edit_privacy_voices_exceptions(),
            None
        ),
        PrivacyKey::About => texts!(
            lng_edit_privacy_about_title,
            lng_edit_privacy_about_header,
            lng_edit_privacy_about_always_empty,
            lng_edit_privacy_about_never_empty,
            lng_edit_privacy_about_always_title,
            lng_edit_privacy_about_never_title,
            tr::lng_edit_privacy_about_exceptions(),
            None
        ),
        PrivacyKey::Birthday => texts!(
            lng_edit_privacy_birthday_title,
            lng_edit_privacy_birthday_header,
            lng_edit_privacy_birthday_always_empty,
            lng_edit_privacy_birthday_never_empty,
            lng_edit_privacy_birthday_always_title,
            lng_edit_privacy_birthday_never_title,
            tr::lng_edit_privacy_birthday_exceptions(),
            None
        ),
        PrivacyKey::GiftsAutoSave => texts!(
            lng_edit_privacy_gifts_title,
            lng_edit_privacy_gifts_header,
            lng_edit_privacy_gifts_always_empty,
            lng_edit_privacy_gifts_never_empty,
            lng_edit_privacy_gifts_always_title,
            lng_edit_privacy_gifts_never_title,
            tr::lng_edit_privacy_lastseen_exceptions(),
            None
        ),
        // Only its list "Remove Fee" is shown, in the box of the messages.
        PrivacyKey::SavedMusic | PrivacyKey::NoPaidMessages => texts!(
            lng_edit_privacy_saved_music_title,
            lng_edit_privacy_saved_music_header,
            lng_edit_privacy_saved_music_always_empty,
            lng_edit_privacy_saved_music_never_empty,
            lng_edit_privacy_saved_music_always_title,
            lng_edit_privacy_saved_music_never_title,
            tr::lng_edit_privacy_saved_music_exceptions(),
            None
        ),
    }
}

/// The kind of people an exception of this rule can name (`allowPremiumsToggle`,
/// `allowMiniAppsToggle`).
const fn special_of(key: PrivacyKey, kind: ExceptionKind) -> Option<SpecialRow> {
    match (key, kind) {
        (PrivacyKey::GroupsInvite, ExceptionKind::AlwaysAllow) => Some(SpecialRow::Premiums),
        (PrivacyKey::GiftsAutoSave, _) => Some(SpecialRow::MiniApps),
        _ => None,
    }
}

/// What a box of a rule changes besides the rule.
#[derive(Debug, Clone, Default)]
pub(super) struct RuleExtras {
    /// Who can find the account by its number, as it was chosen here.
    find_me: Option<PrivacyOption>,
    /// "Hide read time", as it was clicked here.
    hide_read: Option<bool>,
    /// The switches of the gifts, as they were clicked here.
    gift_button: Option<bool>,
    refused_gifts: Option<RefusedGifts>,
    /// The public photo: another file, or none.
    public_photo: Option<Option<std::path::PathBuf>>,
    /// People with Premium, or Mini Apps, were offered as an exception.
    suggested: bool,
}

impl RuleExtras {
    /// Forgets what was clicked in a part that the box does not show with this rule
    /// (`LastSeenPrivacyController::saveAdditional`).
    pub(super) fn keep_shown(&mut self, key: PrivacyKey, rule: &PrivacyRule) {
        if key == PrivacyKey::LastSeen && !restricts(rule) {
            self.hide_read = None;
        }
    }

    /// Saves what was changed, on top of what the account has by then.
    pub(super) fn save(&self, backend: &mut dyn SettingsBackend) -> Result<(), String> {
        if let Some(option) = self.find_me {
            let mut rule = backend.privacy_rule(PrivacyKey::AddedByPhone);
            if rule.option != option {
                rule.option = option;
                backend.set_privacy_rule(PrivacyKey::AddedByPhone, rule)?;
            }
        }
        let before = backend.global_privacy();
        let now = GlobalPrivacySettings {
            hide_read_time: self.hide_read.unwrap_or(before.hide_read_time),
            show_gift_button: self.gift_button.unwrap_or(before.show_gift_button),
            refused_gifts: self.refused_gifts.unwrap_or(before.refused_gifts),
            ..before.clone()
        };
        if now != before {
            backend.set_global_privacy(now)?;
        }
        match &self.public_photo {
            Some(Some(path)) => {
                let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                let name = path.file_name().and_then(|name| name.to_str());
                let name = name.unwrap_or("photo.jpg").to_owned();
                let photo = ProfilePhotoUpload::static_photo(name, bytes, true);
                backend.start_profile_photo(photo, super::strings::PHOTO_UPDATED_TOAST)?;
            }
            Some(None) if backend.has_public_photo() => backend.remove_public_photo()?,
            _ => {}
        }
        Ok(())
    }
}

/// Whether somebody is kept out by `rule`.
fn restricts(rule: &PrivacyRule) -> bool {
    rule.option != PrivacyOption::Everybody || !rule.never_allow.is_empty()
}

/// Which messages come from people who are not contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhoWrites {
    /// Everybody.
    All,
    /// Contacts and people with Telegram Premium.
    Premium,
    /// Everybody who pays.
    Paid,
}

impl PrivacyState {
    /// Opens the box of `key` with the rule the account has.
    pub(super) fn open_rule(&mut self, key: PrivacyKey, backend: &dyn SettingsBackend) {
        self.open(PrivacyEditor::EditRule {
            key,
            draft: backend.privacy_rule(key),
            editing_exceptions: None,
        });
    }

    /// Opens "Messages".
    pub(super) fn open_messages(&mut self, backend: &dyn SettingsBackend) {
        let settings = backend.global_privacy();
        let price = settings.noncontact_peers_paid_stars.unwrap_or(0);
        let may_change = backend.am_premium() || backend.message_prices().free_for_all;
        let who = if !may_change {
            WhoWrites::All
        } else if settings.new_noncontact_peers_require_premium {
            WhoWrites::Premium
        } else if price > 0 {
            WhoWrites::Paid
        } else {
            WhoWrites::All
        };
        let stars = if price > 0 {
            price
        } else {
            DEFAULT_MESSAGE_PRICE
        };
        self.open(PrivacyEditor::Messages { who, stars });
    }
}

/// Draws the open box of the page.
pub(super) fn show(
    ctx: &Context,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut PrivacyOutput,
) {
    match state.editor.clone() {
        PrivacyEditor::EditRule {
            key,
            draft,
            editing_exceptions,
        } => {
            // The box under the one of the peer-to-peer calls.
            if key == PrivacyKey::CallsPeer2Peer && !state.under.is_empty() {
                show_rule_under(ctx, state, backend, colors);
            }
            show_rule(ctx, state, key, draft, backend, colors, out);
            if let Some(kind) = editing_exceptions {
                show_exceptions(ctx, state, kind, backend, colors);
            }
            if state.asks_last_seen {
                show_last_seen_question(ctx, state, backend, colors);
            }
        }
        PrivacyEditor::Messages { who, stars } => {
            show_messages(ctx, state, who, stars, backend, colors, out);
            if state.picker.is_some() {
                show_free_of_charge(ctx, state, backend, colors);
            }
        }
        _ => {}
    }
}

/// The box a second one was opened from: it is only looked at.
fn show_rule_under(
    ctx: &Context,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let Some(under) = state.under.pop() else {
        return;
    };
    let over = state.swap_box(under);
    if let PrivacyEditor::EditRule { key, draft, .. } = state.editor.clone() {
        let mut ignored = PrivacyOutput::default();
        show_rule(ctx, state, key, draft, backend, colors, &mut ignored);
    }
    let under = state.swap_box(over);
    state.under.push(under);
}

/// `EditPrivacyBox`.
fn show_rule(
    ctx: &Context,
    state: &mut PrivacyState,
    key: PrivacyKey,
    mut draft: PrivacyRule,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut PrivacyOutput,
) {
    let busy = state.is_saving();
    let words = texts(key, draft.option);
    let premium = backend.am_premium();
    let locked = key == PrivacyKey::VoiceMessages && !premium;
    let error = state.error.clone();
    let mut wanted = None;
    let mut picks = None;
    let id = if key == PrivacyKey::CallsPeer2Peer {
        "privacy_p2p"
    } else {
        "privacy_rule"
    };
    let pressed = SettingsBox::new(id, words.title.clone())
        .button(BoxButton::new(tr::lng_settings_save()).busy(busy))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |ui| box_error(ui, error.as_deref(), colors),
            |ui| {
                lock_fields(ui, busy);
                match key {
                    PrivacyKey::Forwards => forward_sample(ui, draft.option, backend, colors),
                    PrivacyKey::Birthday => {
                        let is_known = work::missing(backend, SettingsRead::OwnProfile).is_none();
                        if is_known && backend.profile().birthday.is_none() {
                            let text = tr::lng_edit_privacy_birthday_yet("{link}");
                            let text = text.replace("{link}", "").trim().to_owned();
                            settings_divider_text(ui, &text, colors);
                            let add = tr::lng_edit_privacy_birthday_yet_link();
                            if settings_row(ui, &add, None, None, None, false, false, colors)
                                .clicked()
                            {
                                wanted = Some(Wanted::Birthday);
                            }
                        }
                    }
                    PrivacyKey::GiftsAutoSave => {
                        let asks_for_premium = gift_button(ui, state, premium, backend, colors);
                        if asks_for_premium {
                            wanted = Some(Wanted::Premium);
                        }
                    }
                    _ => {}
                }
                ui.add_space(st::settings_privacy_skip_top.scaled() as f32);
                subsection_title(ui, &words.header, colors);
                for option in [
                    PrivacyOption::Everybody,
                    PrivacyOption::Contacts,
                    PrivacyOption::Nobody,
                ] {
                    let label = option.localized_label_for(key);
                    let is_locked = locked && option != PrivacyOption::Everybody;
                    if option_row(ui, &mut draft.option, option, &label, is_locked, colors) {
                        out.toast = Some(tr::lng_settings_privacy_premium(
                            &tr::lng_settings_privacy_premium_link(),
                        ));
                    }
                }
                if draft.option != rule_option(&state.editor) {
                    suggest_special(key, state, &mut draft);
                }
                ui.add_space(SETTINGS_LIST_SKIP + st::settings_privacy_skip_top.scaled() as f32);
                let warning = match key {
                    PrivacyKey::PhoneNumber => Some(phone_warning(state, &draft, backend)),
                    _ => words.warning.clone(),
                };
                if let Some(text) = warning {
                    settings_divider_text(ui, &text, colors);
                } else {
                    settings_section_divider(ui, colors);
                }
                match key {
                    PrivacyKey::PhoneNumber if draft.option == PrivacyOption::Nobody => {
                        who_finds_me(ui, state, backend, colors);
                    }
                    PrivacyKey::ProfilePhoto
                        if draft.option != PrivacyOption::Everybody
                            || !draft.never_allow.is_empty() =>
                    {
                        if let Some(asked) = public_photo(ui, state, backend, colors) {
                            wanted = Some(asked);
                        }
                    }
                    _ => {}
                }

                ui.add_space(SETTINGS_LIST_SKIP);
                subsection_title(ui, &tr::lng_edit_privacy_exceptions(), colors);
                if draft.option != PrivacyOption::Everybody {
                    let label = exceptions_label(&draft, ExceptionKind::AlwaysAllow, backend);
                    let row = state.marked(ui, "always", colors, |ui| {
                        settings_row(
                            ui,
                            &words.always,
                            None,
                            Some(&label),
                            None,
                            false,
                            false,
                            colors,
                        )
                    });
                    if row.clicked() {
                        picks = Some(ExceptionKind::AlwaysAllow);
                    }
                }
                if draft.option != PrivacyOption::Nobody {
                    let label = exceptions_label(&draft, ExceptionKind::NeverAllow, backend);
                    let row = state.marked(ui, "never", colors, |ui| {
                        settings_row(
                            ui,
                            &words.never,
                            None,
                            Some(&label),
                            None,
                            false,
                            false,
                            colors,
                        )
                    });
                    if row.clicked() {
                        picks = Some(ExceptionKind::NeverAllow);
                    }
                }
                ui.add_space(SETTINGS_LIST_SKIP);
                settings_divider_text(ui, &words.about, colors);

                let below = match key {
                    PrivacyKey::LastSeen if restricts(&draft) => {
                        hide_read_time(ui, state, premium, backend, colors)
                    }
                    PrivacyKey::Calls => peer_to_peer(ui, state, backend, colors),
                    PrivacyKey::GiftsAutoSave => gift_types(ui, state, premium, backend, colors),
                    PrivacyKey::VoiceMessages if !premium => premium_row(
                        ui,
                        &tr::lng_messages_privacy_premium_button(),
                        &tr::lng_messages_privacy_premium_about(),
                        colors,
                    ),
                    _ => None,
                };
                wanted = below.or(wanted);
            },
        );

    if let PrivacyEditor::EditRule { draft: shown, .. } = &mut state.editor {
        shown.clone_from(&draft);
    }
    if busy {
        // "Cancel" and Escape do not stop what is being saved.
        if pressed.closes(1) {
            state.close();
        }
        return;
    }
    match wanted {
        Some(Wanted::Premium) => out.open_premium = true,
        Some(Wanted::Birthday) => {
            state.close();
            out.open_birthday = true;
        }
        Some(Wanted::PublicPhoto) => {
            let title = tr::lng_edit_privacy_profile_photo_public_set();
            if let Some(path) = rfd::FileDialog::new()
                .set_title(title)
                .add_filter(
                    tg_lang::tr::lng_local_storage_image_title(),
                    &["png", "jpg", "jpeg", "webp"],
                )
                .pick_file()
            {
                state.extras.public_photo = Some(Some(path));
            }
        }
        Some(Wanted::NoPublicPhoto) => state.extras.public_photo = Some(None),
        Some(Wanted::PeerToPeer) => state.open_over(PrivacyKey::CallsPeer2Peer, backend),
        None => {}
    }
    if let Some(kind) = picks {
        state.pick_exceptions(kind);
    }
    match pressed {
        Pressed::Button(0) => {
            if key == PrivacyKey::LastSeen
                && restricts(&draft)
                && !premium
                && !state.last_seen_warning_seen
            {
                state.asks_last_seen = true;
            } else {
                state.save_rule(key, draft, backend);
            }
        }
        pressed if pressed.closes(1) => state.close(),
        _ => {}
    }
}

/// What a part of a box asks for besides changing the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Premium,
    Birthday,
    PublicPhoto,
    NoPublicPhoto,
    PeerToPeer,
}

const fn rule_option(editor: &PrivacyEditor) -> PrivacyOption {
    match editor {
        PrivacyEditor::EditRule { draft, .. } => draft.option,
        _ => PrivacyOption::Everybody,
    }
}

/// From an account's "Everybody" to less: people with Premium, or Mini Apps, are offered as an
/// exception, once
/// (`EditPrivacyBox::EditPrivacyBox`).
fn suggest_special(key: PrivacyKey, state: &mut PrivacyState, draft: &mut PrivacyRule) {
    let before = state.rule_before.as_ref();
    let was_everybody = before.is_some_and(|(_, rule)| rule.option == PrivacyOption::Everybody);
    if !was_everybody || std::mem::replace(&mut state.extras.suggested, true) {
        return;
    }
    match special_of(key, ExceptionKind::AlwaysAllow) {
        Some(SpecialRow::Premiums) => draft.always_premiums = true,
        Some(SpecialRow::MiniApps) if !draft.never_miniapps => draft.always_miniapps = true,
        _ => {}
    }
}

/// One choice of a rule. A locked one goes back and returns `true`: it needs Telegram Premium.
fn option_row<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    label: &str,
    locked: bool,
    colors: &dyn Colors,
) -> bool {
    let mut chosen = *current;
    let row = settings_radio_row(ui, &mut chosen, value, label, true, colors);
    if !locked {
        *current = chosen;
        return false;
    }
    // `CreateRadiobuttonLock`: a lock in the place of the circle.
    let size = st::default_radio.diameter.scaled() as f32;
    let circle = Rect::from_center_size(
        Pos2::new(row.rect.left() + size * 0.5, row.rect.center().y),
        Vec2::splat(size + 4.0),
    );
    ui.painter()
        .rect_filled(circle, CornerRadius::ZERO, colors.color("boxBg"));
    let resolver = ColorsResolver(colors);
    let lock = Rect::from_center_size(circle.center(), Vec2::splat(size));
    paint_style_icon(
        ui.painter(),
        lock,
        st::message_privacy_lock,
        &resolver,
        None,
    );
    row.clicked()
}

fn exceptions_label(
    rule: &PrivacyRule,
    kind: ExceptionKind,
    backend: &dyn SettingsBackend,
) -> String {
    let (peers, premiums, miniapps) = match kind {
        ExceptionKind::AlwaysAllow => (
            &rule.always_allow,
            rule.always_premiums,
            rule.always_miniapps,
        ),
        ExceptionKind::NeverAllow => (&rule.never_allow, false, rule.never_miniapps),
    };
    let count = backend.count_users(peers);
    let users = if peers.is_empty() {
        tr::lng_edit_privacy_exceptions_add()
    } else {
        tr::lng_edit_privacy_exceptions_count(count as i64)
    };
    match (premiums, miniapps, peers.is_empty()) {
        (true, _, true) => tr::lng_edit_privacy_premium(),
        (true, _, false) => tr::lng_edit_privacy_exceptions_premium_and(&users),
        (_, true, true) => tr::lng_edit_privacy_miniapps(),
        (_, true, false) => tr::lng_edit_privacy_exceptions_miniapps_and(&users),
        _ => users,
    }
}

/// `PrivacyExceptionsBoxController` over the box of the rule.
fn show_exceptions(
    ctx: &Context,
    state: &mut PrivacyState,
    kind: ExceptionKind,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let PrivacyEditor::EditRule {
        key,
        draft,
        editing_exceptions,
    } = &mut state.editor
    else {
        return;
    };
    let words = texts(*key, draft.option);
    let picker = state
        .picker
        .get_or_insert_with(|| picker_for(*key, draft, kind));
    let look = PickerLook {
        id: "privacy_exceptions",
        title: match kind {
            ExceptionKind::AlwaysAllow => words.always_title,
            ExceptionKind::NeverAllow => words.never_title,
        },
        done: tr::lng_settings_save(),
        busy: false,
        error: None,
    };
    let list = backend.people_and_groups();
    let more = names_of(&picker.chosen, &list, backend);
    let picked = picker.show(ctx, &look, &list, &more, colors);
    if picked == Picked::Nothing {
        return;
    }
    *editing_exceptions = None;
    let Some(picker) = state.picker.take().filter(|_| picked == Picked::Saved) else {
        return;
    };
    let special = picker.special.is_some_and(|(_, on)| on);
    let is_premium = matches!(picker.special, Some((SpecialRow::Premiums, _)));
    let chosen = picker.chosen;
    match kind {
        ExceptionKind::AlwaysAllow => {
            draft.never_allow.retain(|id| !chosen.contains(id));
            draft.always_allow = chosen;
            draft.always_premiums = special && is_premium;
            draft.always_miniapps = special && !is_premium;
            draft.never_miniapps &= !draft.always_miniapps;
        }
        ExceptionKind::NeverAllow => {
            draft.always_allow.retain(|id| !chosen.contains(id));
            draft.never_allow = chosen;
            draft.never_miniapps = special && !is_premium;
            draft.always_miniapps &= !draft.never_miniapps;
        }
    }
}

fn picker_for(key: PrivacyKey, rule: &PrivacyRule, kind: ExceptionKind) -> PeoplePicker {
    let (chosen, premiums, miniapps) = match kind {
        ExceptionKind::AlwaysAllow => (
            &rule.always_allow,
            rule.always_premiums,
            rule.always_miniapps,
        ),
        ExceptionKind::NeverAllow => (&rule.never_allow, false, rule.never_miniapps),
    };
    let set = if premiums {
        Some(SpecialRow::Premiums)
    } else if miniapps {
        Some(SpecialRow::MiniApps)
    } else {
        None
    };
    let special = special_of(key, kind).or(set);
    PeoplePicker::new(
        chosen.clone(),
        special.map(|kind| (kind, premiums || miniapps)),
    )
}

/// Those of `ids` who are not in `list`: chosen on another device, and in no chat of this one.
fn names_of(ids: &[i64], list: &[PeerRef], backend: &dyn SettingsBackend) -> Vec<PeerRef> {
    let missing: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|id| !list.iter().any(|peer| peer.id == *id))
        .collect();
    if missing.is_empty() {
        Vec::new()
    } else {
        backend.people(&missing)
    }
}

/// `LastSeenPrivacyController::confirmSave`: asked once.
fn show_last_seen_question(
    ctx: &Context,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let pressed = boxes::confirm_box(
        ctx,
        "privacy_last_seen_sure",
        "",
        &tr::lng_edit_privacy_lastseen_warning(),
        BoxButton::new(tr::lng_continue()),
        |_| {},
        colors,
    );
    if pressed == Pressed::Nothing {
        return;
    }
    state.asks_last_seen = false;
    if pressed == Pressed::Button(0)
        && let PrivacyEditor::EditRule { key, draft, .. } = state.editor.clone()
    {
        state.last_seen_warning_seen = true;
        state.save_rule(key, draft, backend);
    }
}

/// `PhoneNumberPrivacyController::warning`.
fn phone_warning(
    state: &PrivacyState,
    draft: &PrivacyRule,
    backend: &dyn SettingsBackend,
) -> String {
    let found_by = state.extras.find_me;
    let found_by =
        found_by.unwrap_or_else(|| backend.privacy_rule(PrivacyKey::AddedByPhone).option);
    if draft.option == PrivacyOption::Nobody && found_by != PrivacyOption::Everybody {
        return tr::lng_edit_privacy_phone_number_contacts();
    }
    let digits: String = backend
        .profile()
        .phone
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let warning = tr::lng_edit_privacy_phone_number_warning();
    if digits.is_empty() {
        return warning;
    }
    format!(
        "{warning}\n\n{}\nhttps://t.me/+{digits}",
        tr::lng_username_link()
    )
}

/// `PhoneNumberPrivacyController::setupMiddleWidget`.
fn who_finds_me(
    ui: &mut Ui,
    state: &mut PrivacyState,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) {
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_edit_privacy_phone_number_find(), colors);
    let key = PrivacyKey::AddedByPhone;
    if let Some(text) = work::missing(backend, SettingsRead::Privacy(key)) {
        settings_divider_text(ui, &text, colors);
        return;
    }
    let before = state.extras.find_me;
    let mut option = before.unwrap_or_else(|| backend.privacy_rule(key).option);
    let was = option;
    for choice in [PrivacyOption::Everybody, PrivacyOption::Contacts] {
        // The names tell the two groups of choices apart for a screen reader.
        ui.push_id(("find_me", choice == PrivacyOption::Contacts), |ui| {
            let label = choice.localized_label_for(key);
            settings_radio_row(ui, &mut option, choice, &label, true, colors);
        });
    }
    if option != was {
        state.extras.find_me = Some(option);
    }
    ui.add_space(SETTINGS_LIST_SKIP + st::settings_privacy_skip_top.scaled() as f32);
    settings_section_divider(ui, colors);
}

/// `ProfilePhotoPrivacyController::setupMiddleWidget`.
fn public_photo(
    ui: &mut Ui,
    state: &PrivacyState,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<Wanted> {
    let mut wanted = None;
    let has_photo = match &state.extras.public_photo {
        Some(chosen) => chosen.is_some(),
        None => backend.has_public_photo(),
    };
    ui.add_space(SETTINGS_LIST_SKIP);
    let set = if has_photo {
        tr::lng_edit_privacy_profile_photo_public_update()
    } else {
        tr::lng_edit_privacy_profile_photo_public_set()
    };
    if link_row(ui, &set, colors) {
        wanted = Some(Wanted::PublicPhoto);
    }
    if has_photo {
        let remove = tr::lng_edit_privacy_profile_photo_public_remove();
        if settings_row(ui, &remove, None, None, None, true, false, colors).clicked() {
            wanted = Some(Wanted::NoPublicPhoto);
        }
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(
        ui,
        &tr::lng_edit_privacy_profile_photo_public_about(),
        colors,
    );
    wanted
}

/// `LastSeenPrivacyController::setupBelowWidget`.
fn hide_read_time(
    ui: &mut Ui,
    state: &mut PrivacyState,
    premium: bool,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<Wanted> {
    ui.add_space(SETTINGS_LIST_SKIP);
    let is_known = work::missing(backend, SettingsRead::GlobalPrivacy).is_none();
    let mut on = state
        .extras
        .hide_read
        .unwrap_or_else(|| backend.global_privacy().hide_read_time);
    let label = tr::lng_edit_lastseen_hide_read_time();
    let clicked = state.marked(ui, "hide-read-time", colors, |ui| {
        settings_toggle_row(ui, &label, None, None, &mut on, is_known, colors)
    });
    if clicked {
        state.extras.hide_read = Some(on);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_edit_lastseen_hide_read_time_about(), colors);
    if premium {
        return None;
    }
    premium_row(
        ui,
        &tr::lng_edit_lastseen_subscribe(),
        &tr::lng_edit_lastseen_subscribe_about(),
        colors,
    )
}

/// The way to Telegram Premium under a setting that needs it.
fn premium_row(ui: &mut Ui, button: &str, about: &str, colors: &dyn Colors) -> Option<Wanted> {
    ui.add_space(SETTINGS_LIST_SKIP);
    let clicked = link_row(ui, button, colors);
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, about, colors);
    clicked.then_some(Wanted::Premium)
}

/// `st::settingsButtonLightNoIcon`: a row that is a link.
pub(super) fn link_row(ui: &mut Ui, text: &str, colors: &dyn Colors) -> bool {
    let height = super::widgets::SETTINGS_ROW_HEIGHT_NO_ICON;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if response.hovered() || response.has_focus() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let over = colors.color("lightButtonBgOver");
        ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
    }
    let color = colors.color("lightButtonFg");
    let font = font_id_from_style(st::settings_button.style.font);
    let at = Pos2::new(rect.left() + settings_row_pad_x(), rect.center().y);
    ui.painter()
        .text(at, Align2::LEFT_CENTER, text, font, color);
    response.clicked()
}

/// `CallsPrivacyController::setupBelowWidget`.
fn peer_to_peer(
    ui: &mut Ui,
    state: &PrivacyState,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<Wanted> {
    ui.add_space(st::settings_peer_to_peer_skip.scaled() as f32);
    subsection_title(ui, &tr::lng_settings_calls_peer_to_peer_title(), colors);
    let key = PrivacyKey::CallsPeer2Peer;
    let missing = work::missing(backend, SettingsRead::Privacy(key));
    let is_known = missing.is_none();
    let value = missing.unwrap_or_else(|| super::privacy::row_summary(key, backend));
    let title = tr::lng_settings_calls_peer_to_peer_button();
    let icon = Some(super::widgets::SettingsIconKind::Network);
    let row = state.marked(ui, "p2p", colors, |ui| {
        settings_row(ui, &title, None, Some(&value), icon, false, false, colors)
    });
    ui.add_space(SETTINGS_LIST_SKIP);
    (row.clicked() && is_known).then_some(Wanted::PeerToPeer)
}

/// "Show Gift Icon in Chats" (`GiftsAutoSavePrivacyController::setupAboveWidget`); `true`: it was
/// clicked and needs Telegram Premium.
fn gift_button(
    ui: &mut Ui,
    state: &mut PrivacyState,
    premium: bool,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> bool {
    let is_known = work::missing(backend, SettingsRead::GlobalPrivacy).is_none();
    let saved = backend.global_privacy().show_gift_button;
    let mut on = premium && state.extras.gift_button.unwrap_or(saved);
    let label = tr::lng_edit_privacy_gifts_show_icon();
    let clicked = state.marked(ui, "show-icon", colors, |ui| {
        settings_toggle_row(ui, &label, None, None, &mut on, is_known, colors)
    });
    if clicked && premium {
        state.extras.gift_button = Some(on);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    // The picture of the gift stands in the text of Telegram Desktop.
    let about = tr::lng_edit_privacy_gifts_show_icon_about("");
    settings_divider_text(ui, &about, colors);
    clicked && !premium
}

/// "Accepted Gift Types" (`GiftsAutoSavePrivacyController::setupBelowWidget`).
fn gift_types(
    ui: &mut Ui,
    state: &mut PrivacyState,
    premium: bool,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<Wanted> {
    ui.add_space(st::settings_peer_to_peer_skip.scaled() as f32);
    state.marked(ui, "accepted-types", colors, |ui| {
        subsection_title(ui, &tr::lng_edit_privacy_gifts_types(), colors);
    });
    let is_known = work::missing(backend, SettingsRead::GlobalPrivacy).is_none();
    let saved = backend.global_privacy().refused_gifts;
    let mut refused = state.extras.refused_gifts.unwrap_or(saved);
    let mut wanted = None;
    let rows: [(String, &mut bool); 5] = [
        (tr::lng_edit_privacy_gifts_limited(), &mut refused.limited),
        (
            tr::lng_edit_privacy_gifts_unlimited(),
            &mut refused.unlimited,
        ),
        (tr::lng_edit_privacy_gifts_unique(), &mut refused.unique),
        (
            tr::lng_edit_privacy_gifts_channels(),
            &mut refused.from_channels,
        ),
        (tr::lng_edit_privacy_gifts_premium(), &mut refused.premium),
    ];
    let mut changed = false;
    for (label, refuses) in rows {
        let mut accepts = !premium || !*refuses;
        if settings_toggle_row(ui, &label, None, None, &mut accepts, is_known, colors) {
            if premium {
                *refuses = !accepts;
                changed = true;
            } else {
                wanted = Some(Wanted::Premium);
            }
        }
    }
    if changed {
        state.extras.refused_gifts = Some(refused);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_edit_privacy_gifts_types_about(), colors);
    wanted
}

/// A forwarded message as others see it (`ForwardsPrivacyController::setupAboveWidget`).
fn forward_sample(
    ui: &mut Ui,
    option: PrivacyOption,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let name = backend.profile().full_name();
    let from = tr::lng_forwarded(&name);
    let hint = match option {
        PrivacyOption::Everybody => tr::lng_edit_privacy_forwards_sample_everyone(),
        PrivacyOption::Contacts => tr::lng_edit_privacy_forwards_sample_contacts(),
        PrivacyOption::Nobody => tr::lng_edit_privacy_forwards_sample_nobody(),
    };
    let painter = ui.painter().clone();
    let width = ui.available_width();
    let pad = 11.0;
    let inner = (width - 2.0 * (16.0 + pad)).min(st::msg_max_width.scaled() as f32);
    let blue = colors.color("msgInServiceFg");
    let text = colors.color("historyTextInFg");
    let font = font_id_from_style(st::normal_font);
    let from = painter.layout(from, font.clone(), blue, inner);
    let sample = tr::lng_edit_privacy_forwards_sample_message();
    let sample_text = painter.layout(sample.clone(), font.clone(), text, inner);
    let tip_fg = colors.color("toastFg");
    let tip = painter.layout_no_wrap(hint.clone(), font, tip_fg);
    let arrow = st::settings_forward_privacy_arrow_size.scaled() as f32;
    let tip_pad = Vec2::new(12.0, 7.0);
    let tip_size = tip.size() + 2.0 * tip_pad;
    let bubble = Vec2::new(
        from.size().x.max(sample_text.size().x) + 2.0 * pad,
        from.size().y + sample_text.size().y + 16.0,
    );
    let height = 10.0 + tip_size.y + arrow + 4.0 + bubble.y + 14.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Label,
            true,
            format!("{}. {sample}. {hint}", from.text()),
        )
    });
    painter.rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
    let left = rect.left() + 16.0;
    let top = rect.top() + 10.0 + tip_size.y + arrow + 4.0;
    let bubble = Rect::from_min_size(Pos2::new(left, top), bubble);
    let round = CornerRadius::same(st::bubble_radius_large.scaled().clamp(0, 32) as u8);
    painter.rect_filled(bubble, round, colors.color("msgInBg"));
    let next = top + 7.0 + from.size().y + 2.0;
    painter.galley(Pos2::new(left + pad, top + 7.0), from, blue);
    painter.galley(Pos2::new(left + pad, next), sample_text, text);

    let tip_bg = colors.color("toastBg");
    let place = Rect::from_min_size(Pos2::new(left + pad, rect.top() + 10.0), tip_size);
    painter.rect_filled(place, CornerRadius::same(6), tip_bg);
    let at = place.left()
        + (st::settings_forward_privacy_arrow_skip.scaled() as f32).min(place.width() * 0.5);
    painter.add(Shape::convex_polygon(
        vec![
            Pos2::new(at - arrow, place.bottom()),
            Pos2::new(at + arrow, place.bottom()),
            Pos2::new(at, place.bottom() + arrow),
        ],
        tip_bg,
        Stroke::NONE,
    ));
    painter.galley(place.min + tip_pad, tip, tip_fg);
}

/// `EditMessagesPrivacyBox`.
#[allow(clippy::too_many_arguments)]
fn show_messages(
    ctx: &Context,
    state: &mut PrivacyState,
    mut who: WhoWrites,
    mut stars: i64,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut PrivacyOutput,
) {
    let busy = state.is_saving() && state.picker.is_none();
    let prices = backend.message_prices();
    let allowed = backend.am_premium() || prices.free_for_all;
    let error = state.error.clone().filter(|_| state.picker.is_none());
    let mut opens_list = false;
    let modal = SettingsBox::new("privacy_messages", tr::lng_messages_privacy_title());
    let modal = if allowed {
        modal
            .button(BoxButton::new(tr::lng_settings_save()).busy(busy))
            .button(BoxButton::new(tr::lng_cancel()))
    } else {
        modal.button(BoxButton::new(tr::lng_about_done()))
    };
    let pressed = modal.show(
        ctx,
        colors,
        |ui| box_error(ui, error.as_deref(), colors),
        |ui| {
            lock_fields(ui, busy);
            ui.add_space(st::message_privacy_top_skip.scaled() as f32);
            subsection_title(ui, &tr::lng_messages_privacy_subtitle(), colors);
            let mut refused = false;
            let all = tr::lng_messages_privacy_everyone();
            option_row(ui, &mut who, WhoWrites::All, &all, false, colors);
            ui.add_space(4.0);
            let some = tr::lng_messages_privacy_restricted();
            refused |= option_row(ui, &mut who, WhoWrites::Premium, &some, !allowed, colors);
            ui.add_space(SETTINGS_LIST_SKIP);
            settings_divider_text(ui, &tr::lng_messages_privacy_about(), colors);
            if prices.available {
                ui.add_space(SETTINGS_LIST_SKIP);
                let paid = tr::lng_messages_privacy_charge();
                refused |= state.marked(ui, "set-price", colors, |ui| {
                    option_row(ui, &mut who, WhoWrites::Paid, &paid, !allowed, colors)
                });
                ui.add_space(SETTINGS_LIST_SKIP);
                settings_divider_text(ui, &tr::lng_messages_privacy_charge_about(), colors);
                if who == WhoWrites::Paid {
                    price(ui, &mut stars, &prices, colors);
                    ui.add_space(SETTINGS_LIST_SKIP);
                    subsection_title(ui, &tr::lng_messages_privacy_exceptions(), colors);
                    let key = PrivacyKey::NoPaidMessages;
                    let rule = backend.privacy_rule(key);
                    let missing = work::missing(backend, SettingsRead::Privacy(key));
                    let is_known = missing.is_none();
                    let label = missing.unwrap_or_else(|| {
                        exceptions_label(&rule, ExceptionKind::AlwaysAllow, backend)
                    });
                    let title = tr::lng_messages_privacy_remove_fee();
                    let row = state.marked(ui, "remove-fee", colors, |ui| {
                        settings_row(ui, &title, None, Some(&label), None, false, false, colors)
                    });
                    opens_list = row.clicked() && is_known;
                    ui.add_space(SETTINGS_LIST_SKIP);
                    settings_divider_text(ui, &tr::lng_messages_privacy_remove_about(), colors);
                }
            }
            if refused {
                out.toast = Some(tr::lng_messages_privacy_premium(
                    &tr::lng_messages_privacy_premium_link(),
                ));
            }
            if !allowed {
                let button = tr::lng_messages_privacy_premium_button();
                let about = tr::lng_messages_privacy_premium_about();
                out.open_premium |= premium_row(ui, &button, &about, colors).is_some();
            }
        },
    );
    if let PrivacyEditor::Messages {
        who: shown,
        stars: price,
    } = &mut state.editor
    {
        (*shown, *price) = (who, stars);
    }
    if opens_list {
        let rule = backend.privacy_rule(PrivacyKey::NoPaidMessages);
        state.open_free_list(rule);
    }
    match pressed {
        Pressed::Button(0) if allowed => state.save_messages(who, stars, backend),
        Pressed::Nothing => {}
        _ => state.close(),
    }
}

/// The prices the slider stops at (`SetupChargeSlider`).
fn price_steps(current: i64, max: i64) -> Vec<i64> {
    let mut steps: Vec<i64> = (1..100.min(max))
        .chain((100..1000.min(max)).step_by(10))
        .chain((1000..=max).step_by(100))
        .collect();
    if let Err(at) = steps.binary_search(&current)
        && current > 0
    {
        steps.insert(at, current);
    }
    if steps.is_empty() {
        steps.push(1);
    }
    steps
}

/// `SetupChargeSlider`.
fn price(ui: &mut Ui, stars: &mut i64, prices: &MessagePrices, colors: &dyn Colors) {
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_messages_privacy_price(), colors);
    let steps = price_steps(*stars, prices.max);
    let last = steps.len() - 1;
    let at = steps.partition_point(|step| step < stars).min(last);
    boxes::box_row(ui, |ui| {
        let font = font_id_from_style(st::normal_font);
        let size = Vec2::new(ui.available_width(), 22.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let gray = colors.color("windowSubTextFg");
        let blue = colors.color("windowActiveTextFg");
        let painter = ui.painter();
        painter.text(
            rect.left_top(),
            Align2::LEFT_TOP,
            steps[0],
            font.clone(),
            gray,
        );
        painter.text(
            rect.right_top(),
            Align2::RIGHT_TOP,
            steps[last],
            font.clone(),
            gray,
        );
        let now = tr::lng_action_gift_for_stars(*stars);
        painter.text(rect.center_top(), Align2::CENTER_TOP, &now, font, blue);
        let mut value = if last == 0 {
            0.0
        } else {
            at as f64 / last as f64
        };
        let style = MediaSliderStyle::from_tg(&st::settings_scale, colors);
        let slider = MediaSlider::new(&mut value, style)
            .always_display_marker(true)
            .show(ui);
        slider.widget_info(|| WidgetInfo::slider(true, *stars as f64, &now));
        if slider.changed() {
            *stars = steps[((value * last as f64).round() as usize).min(last)];
        }
        if slider.has_focus() {
            let key = |key| ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, key));
            if key(Key::ArrowLeft) {
                *stars = steps[at.saturating_sub(1)];
            }
            if key(Key::ArrowRight) {
                *stars = steps[(at + 1).min(last)];
            }
        }
        if slider.clicked() {
            slider.request_focus();
        }
    });
    ui.add_space(2.0 * SETTINGS_LIST_SKIP);
    let percent = format!("{}%", prices.commission_permille as f64 / 10.0);
    let cents = (*stars as f64 * prices.cents_per_star).round();
    let amount = format!("~${:.2}", cents / 100.0);
    let about = tr::lng_messages_privacy_price_about(&percent, &amount);
    settings_divider_text(ui, &about, colors);
}

/// `EditNoPaidMessagesExceptions`: saved by itself.
fn show_free_of_charge(
    ctx: &Context,
    state: &mut PrivacyState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let busy = state.is_saving();
    let error = state.error.clone();
    let Some(picker) = &mut state.picker else {
        return;
    };
    let list = backend.people_and_groups();
    let more = names_of(&picker.chosen, &list, backend);
    let look = PickerLook {
        id: "privacy_free_of_charge",
        title: tr::lng_messages_privacy_remove_fee(),
        done: tr::lng_settings_save(),
        busy,
        error: error.as_deref(),
    };
    match picker.show(ctx, &look, &list, &more, colors) {
        Picked::Nothing => {}
        Picked::Cancelled => state.close_free_list(),
        Picked::Saved => {
            let chosen = picker.chosen.clone();
            state.save_free_list(chosen, backend);
        }
    }
}

impl PrivacyState {
    fn is_saving(&self) -> bool {
        self.work.is_busy(CARD)
    }

    /// Draws a row, marked for a moment when a link leads to `place`.
    fn marked<R>(
        &self,
        ui: &mut Ui,
        place: &str,
        colors: &dyn Colors,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let Some((wanted, since)) = &self.mark else {
            return add(ui);
        };
        let now = ui.input(|i| i.time);
        let left = 1.0 - (now - since) / MARK_TIME;
        if wanted != place || left <= 0.0 {
            return add(ui);
        }
        let back = ui.painter().add(Shape::Noop);
        let from = ui.cursor().min;
        let result = add(ui);
        let end = Pos2::new(from.x + ui.available_width(), ui.min_rect().bottom());
        let rect = Rect::from_min_max(from, end);
        if left > 0.95 {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
        let color: Color32 = colors.color("windowBgActive");
        let color = color.gamma_multiply((left * 0.3) as f32);
        ui.painter()
            .set(back, Shape::rect_filled(rect, CornerRadius::ZERO, color));
        ui.ctx().request_repaint();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::price_steps;

    #[test]
    fn prices_go_in_the_steps_of_telegram_desktop() {
        let steps = price_steps(10, 10_000);
        assert_eq!(&steps[..3], [1, 2, 3]);
        assert_eq!(steps[98..101], [99, 100, 110]);
        assert_eq!(steps.last(), Some(&10_000));
        assert!(price_steps(123, 10_000).windows(2).any(|w| w == [120, 123]));
        assert!(price_steps(1, 0) == [1]);
    }
}
