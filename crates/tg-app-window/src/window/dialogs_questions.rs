//! The questions and boxes of the chat list, drawn over the window.
//!
//! Port of `Selection::confirm` in `Telegram/SourceFiles/dialogs/dialogs_selection.cpp`,
//! `RemoveAllConfirm` in `dialogs/ui/dialogs_suggestions.cpp` and the boxes of
//! `Filler::fillArchiveActions` in `window/window_peer_menu.cpp`.

use egui::{Context, Ui};
use tg_app_core::dialogs::removal::{ArchivedChats, ChatsRemoval};
use tg_app_core::history::peer_menu::ChannelMove;
use tg_app_core::session_api::AppSession;
use tg_app_core::stand_in::types::PeerId;
use tg_app_info::dialogs::backend::DialogsBackend;
use tg_app_info::dialogs::inner::{ArchiveRequest, archive_menu_rows};
use tg_app_info::dialogs::selection::SelectionOperation;
use tg_app_info::dialogs::widget::DialogsQuestion;
use tg_app_settings::settings::archive_box::HintAnswer;
use tg_app_settings::settings::boxes::{BoxButton, Pressed, box_row, confirm_box};
use tg_lang::tr;
use tg_ui::stand_in::{CheckStyle, CheckboxStyle, Colors};
use tg_ui::tg_style::st;
use tg_ui::widgets::checkbox::Checkbox;

use super::main_menu::MainMenuArchive;
use super::main_widget::{MainWidget, MainWidgetAction};
use super::section::SectionShow;
use super::session_controller::SessionController;

/// The archive for the main menu, when it is there and has chats (`checkArchive`).
pub(super) fn archive_of_main_menu(backend: &dyn AppSession) -> Option<MainMenuArchive> {
    if !DialogsBackend::archive_in_main_menu(backend) {
        return None;
    }
    let summary = DialogsBackend::archive_summary(backend)?;
    Some(MainMenuArchive {
        unread: summary.unread_count,
        rows: archive_menu_rows(backend),
    })
}

impl MainWidget {
    /// Deletes, leaves or clears chats with an "Undo" (`DeleteChatsWithUndo`, `ClearWithUndo`).
    pub(super) fn remove_chats(
        &mut self,
        removal: ChatsRemoval,
        session: &mut SessionController,
        backend: &mut dyn AppSession,
    ) -> Result<(), String> {
        let active = session.active_peer();
        let peers: Vec<PeerId> = removal.chats.iter().map(|chat| chat.peer_id).collect();
        let just_clear = removal.just_clear;
        self.undo_toast.remove(removal, active, backend)?;
        if !just_clear && peers.contains(&active) {
            // `Core::App().closeChatFromWindows(peer)`.
            session.clear_section_stack(SectionShow::clear_stack());
        } else {
            for peer in peers {
                self.notify_external_message(peer, backend);
            }
        }
        self.dialogs_mut().inner.reread_list();
        Ok(())
    }

    /// `Window::ToggleHistoryArchived`; what is told of a chat that left the archive.
    pub(crate) fn toggle_archived(
        &mut self,
        peer: PeerId,
        active: PeerId,
        backend: &mut dyn AppSession,
    ) -> Option<String> {
        if let Some(chats) = ArchivedChats::archive(backend, &[peer]) {
            self.undo_toast.archived(chats, active, backend);
            return None;
        }
        DialogsBackend::toggle_archive(backend, peer);
        Some(tr::lng_archived_removed())
    }

    /// Asks it over the window.
    pub(crate) fn ask_dialogs_question(
        &mut self,
        question: DialogsQuestion,
        backend: &dyn AppSession,
    ) {
        if let DialogsQuestion::Archive(ArchiveRequest::Settings | ArchiveRequest::Hint) = question
        {
            let settings = self.ensure_settings(backend.create_settings_backend());
            settings.preload_archive_settings();
        }
        self.dialogs_question = Some(question);
    }

    /// Draws the open question and does what was agreed to.
    pub(super) fn show_dialogs_question(
        &mut self,
        ctx: &Context,
        session: &mut SessionController,
        backend: &mut dyn AppSession,
        colors: &dyn Colors,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let Some(mut question) = self.dialogs_question.take() else {
            return;
        };
        let answer = match &mut question {
            DialogsQuestion::Chats(chats) => {
                let label = match chats.operation {
                    SelectionOperation::Clear => tr::lng_profile_clear_history(),
                    SelectionOperation::Block => tr::lng_blocked_list_confirm_ok(),
                    SelectionOperation::Delete => tr::lng_box_delete(),
                };
                let (revoke, stop) = (&mut chats.revoke, &mut chats.stop_bots);
                let button = BoxButton::attention(label);
                let more = |ui: &mut Ui| {
                    let options = [
                        (revoke, tr::lng_dialogs_delete_for_all()),
                        (stop, tr::lng_dialogs_stop_bots()),
                    ];
                    for (option, label) in options {
                        if let Some(checked) = option {
                            option_row(ui, checked, &label, colors);
                        }
                    }
                };
                confirm_box(ctx, "chosen_chats", "", &chats.text, button, more, colors)
            }
            DialogsQuestion::LeaveNews(_) => {
                let text = tr::lng_channel_remove_from_news_sure();
                let title = tr::lng_channel_remove_from_news();
                let button = BoxButton::attention(tr::lng_box_remove());
                confirm_box(ctx, "leave_news", &title, &text, button, |_| {}, colors)
            }
            DialogsQuestion::ClearRecent => {
                let text = tr::lng_recent_clear_sure();
                let button = BoxButton::attention(tr::lng_recent_clear());
                confirm_box(ctx, "clear_recent", "", &text, button, |_| {}, colors)
            }
            DialogsQuestion::Archive(ArchiveRequest::ConfirmRead) => {
                let text = tr::lng_context_mark_read_archive_sure();
                let button = BoxButton::new(tr::lng_box_ok());
                confirm_box(ctx, "read_archive", "", &text, button, |_| {}, colors)
            }
            DialogsQuestion::Archive(ArchiveRequest::Settings) => {
                let settings = self.ensure_settings(backend.create_settings_backend());
                if settings.show_archive_settings(ctx) {
                    self.dialogs_question = Some(question);
                }
                return;
            }
            DialogsQuestion::Archive(ArchiveRequest::Hint) => {
                let settings = self.ensure_settings(backend.create_settings_backend());
                self.dialogs_question = match settings.show_archive_hint(ctx) {
                    HintAnswer::Open => Some(question),
                    HintAnswer::Closed => None,
                    HintAnswer::Settings => {
                        Some(DialogsQuestion::Archive(ArchiveRequest::Settings))
                    }
                };
                return;
            }
        };
        match answer {
            Pressed::Nothing => self.dialogs_question = Some(question),
            Pressed::Button(0) => match question {
                DialogsQuestion::Chats(chats) => {
                    self.dialogs_mut().inner.clear_selection();
                    let done = match chats.removal(&*backend) {
                        Some(removal) => self.remove_chats(removal, session, backend),
                        None => chats.block(backend),
                    };
                    if let Err(err) = done {
                        let text = tg_app_core::user_error::toast_error("dialogs", &err);
                        actions.push(MainWidgetAction::Toast(text));
                    }
                }
                DialogsQuestion::LeaveNews(peer) => {
                    let now = ctx.input(|i| i.time);
                    self.history_mut()
                        .move_channel(backend, peer, ChannelMove::OutOfNews, now);
                }
                DialogsQuestion::ClearRecent => {
                    DialogsBackend::clear_recent_search_peers(backend);
                }
                DialogsQuestion::Archive(_) => DialogsBackend::mark_archive_read(backend),
            },
            _ => {}
        }
    }
}

fn option_row(ui: &mut Ui, checked: &mut bool, label: &str, colors: &dyn Colors) {
    ui.add_space(st::box_medium_skip.scaled() as f32);
    box_row(ui, |ui| {
        let style = CheckboxStyle::box_checkbox(colors);
        let check = CheckStyle::default_check(colors);
        Checkbox::new(checked, label, style, check).show(ui);
    });
}

#[cfg(test)]
mod tests {
    use egui::Vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use tg_app_info::dialogs::selection::SelectionQuestion;
    use tg_ui::theme::DayPalette;

    use super::*;
    use crate::mock_session::MockSession;

    struct Asked {
        main: MainWidget,
        controller: SessionController,
        session: MockSession,
        actions: Vec<MainWidgetAction>,
    }

    fn asked(question: DialogsQuestion) -> Harness<'static, Asked> {
        let mut state = Asked {
            main: MainWidget::new(),
            controller: SessionController::new(Default::default(), true),
            session: MockSession::new(true),
            actions: Vec::new(),
        };
        state.main.ask_dialogs_question(question, &state.session);
        let mut h = Harness::builder()
            .with_size(Vec2::new(500.0, 700.0))
            .with_accessibility_check(false)
            .with_context_setup(|ctx| {
                tg_ui::fonts::register_tdesktop_fonts(ctx);
                tg_ui::over::install(ctx);
            })
            .build_ui_state(
                |ui, state: &mut Asked| {
                    let (session, actions) = (&mut state.session, &mut state.actions);
                    let controller = &mut state.controller;
                    let colors = DayPalette::new();
                    state.main.show_dialogs_question(
                        ui.ctx(),
                        controller,
                        session,
                        &colors,
                        actions,
                    );
                },
                state,
            );
        h.run_steps(20);
        h
    }

    fn click(h: &mut Harness<'static, Asked>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(4);
    }

    fn users(session: &MockSession) -> Vec<PeerId> {
        use tg_app_info::dialogs::backend::{DialogListQuery, DialogPeerKind, SpecialRowKind};
        let all = DialogListQuery::Filter(tg_app_core::stand_in::types::FilterId::ALL);
        let rows = session.dialog_slice(all, 0, usize::MAX).entries;
        let is_person =
            |kind, special| kind == DialogPeerKind::User && special == SpecialRowKind::None;
        let users = rows.iter().filter(|row| is_person(row.kind, row.special));
        users.map(|row| row.peer_id).take(2).collect()
    }

    #[test]
    fn the_chosen_chats_are_deleted_only_with_yes() {
        let chats = users(&MockSession::new(true));
        let question = SelectionQuestion {
            operation: SelectionOperation::Delete,
            chats: chats.clone(),
            text: tr::lng_dialogs_delete_sure(2),
            revoke: Some(false),
            stop_bots: None,
        };
        let is_there = |h: &Harness<'static, Asked>| {
            let session = &h.state().session;
            chats
                .iter()
                .filter(|&&p| session.dialog_by_peer(p).is_some())
                .count()
        };
        let mut h = asked(DialogsQuestion::Chats(question.clone()));
        assert!(h.query_by_label(&tr::lng_dialogs_stop_bots()).is_none());
        click(&mut h, &tr::lng_cancel());
        assert!(h.state().main.dialogs_question.is_none());
        assert_eq!(is_there(&h), 2);
        let mut h = asked(DialogsQuestion::Chats(question));
        click(&mut h, &tr::lng_dialogs_delete_for_all());
        let shown = h.state().main.dialogs_question.clone();
        let Some(DialogsQuestion::Chats(shown)) = shown else {
            panic!("{shown:?}");
        };
        assert_eq!(shown.revoke, Some(true), "the check is kept");
        click(&mut h, &tr::lng_box_delete());
        assert!(h.state().main.dialogs_question.is_none());
        assert_eq!(is_there(&h), 0);
        assert!(h.state().actions.is_empty());
    }

    /// Nobody can come back into a private channel.
    #[test]
    fn a_private_channel_leaves_news_only_with_yes() {
        let channel = users(&MockSession::new(true))[0];
        for yes in [false, true] {
            let mut h = asked(DialogsQuestion::LeaveNews(channel));
            h.get_by_label(&tr::lng_channel_remove_from_news_sure());
            let button = if yes {
                tr::lng_box_remove()
            } else {
                tr::lng_cancel()
            };
            click(&mut h, &button);
            assert!(h.state().main.dialogs_question.is_none());
            let told = h.state().main.history().active_toast().is_some();
            assert_eq!(told, yes, "the demo refuses it, and says so");
        }
    }

    #[test]
    fn the_recent_searches_are_cleared_with_yes() {
        let mut h = asked(DialogsQuestion::ClearRecent);
        h.get_by_label(&tr::lng_recent_clear_sure());
        assert!(!h.state().session.recent_search_peers().is_empty());
        click(&mut h, &tr::lng_recent_clear());
        assert!(h.state().session.recent_search_peers().is_empty());
    }

    /// "How does it work?" leads to the settings, and a switch is saved.
    #[test]
    fn the_archive_keeps_what_its_settings_say() {
        let mut h = asked(DialogsQuestion::Archive(ArchiveRequest::Hint));
        h.get_by_label(&tr::lng_archive_hint_title());
        click(&mut h, &tr::lng_archive_hint_button());
        assert!(h.state().main.dialogs_question.is_none());

        let mut h = asked(DialogsQuestion::Archive(ArchiveRequest::Settings));
        let keeps = |h: &Harness<'static, Asked>| {
            let settings = h.state().main.settings().expect("settings");
            let privacy = settings.backend.global_privacy();
            (privacy.keep_archived_unmuted, privacy.keep_archived_folders)
        };
        let label = tr::lng_settings_always_in_archive();
        let before = keeps(&h);
        let count = |h: &Harness<'static, Asked>| h.query_all_by_label(&label).count();
        assert_eq!(count(&h), if before.0 { 1 } else { 2 });
        let first = h.query_all_by_label(&label).next().expect("switch");
        first.click();
        h.run_steps(4);
        assert_eq!(keeps(&h).0, !before.0);
        assert_eq!(count(&h), if before.0 { 2 } else { 1 });
        click(&mut h, &tr::lng_about_done());
        assert!(h.state().main.dialogs_question.is_none());
    }
}
