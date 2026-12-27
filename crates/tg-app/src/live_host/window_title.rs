//! The title of the main window (`MainWindow::updateTitle`, `window/main_window.cpp`), as the task
//! bar and Alt+Tab show it.

use tg_core::settings::WindowTitleContent;

use super::multi_account::MultiAccountWorkspaceHost;

/// What the title is made of.
#[derive(Debug, Clone, Default)]
pub struct TitleParts {
    /// The open chat and its unread messages.
    pub chat: Option<(String, u32)>,
    /// The account, when there are several.
    pub account: Option<String>,
    /// Unread messages of everything.
    pub unread: u32,
}

/// `MainWindow::updateTitle` with the check boxes of Settings > Advanced.
#[must_use]
pub fn compose_title(parts: &TitleParts, hide: WindowTitleContent) -> String {
    let added = match parts.unread {
        0 => String::new(),
        _ if hide.hide_total_unread => String::new(),
        count => format!(" ({count})"),
    };
    let user = parts.account.as_deref().filter(|_| !hide.hide_account_name);
    let Some((name, unread)) = parts.chat.as_ref().filter(|_| !hide.hide_chat_name) else {
        return format!("{}{added}", user.unwrap_or("Rustgram"));
    };
    let primary = match unread {
        0 => name.clone(),
        count => format!("({count}) {name}"),
    };
    let middle = match user {
        Some(user) => format!(" @ {user}"),
        None if !added.is_empty() => " \u{2013}".to_owned(),
        None => String::new(),
    };
    format!("{primary}{middle}{added}")
}

/// The title of the window of `host`.
#[must_use]
pub fn window_title(host: &MultiAccountWorkspaceHost) -> String {
    let controller = host.active_workspace().map(|ws| ws.controller());
    let hide = controller
        .and_then(|c| c.main_widget().settings())
        .map(|s| s.core_settings.window_title_content)
        .unwrap_or_default();
    let mut parts = TitleParts {
        unread: host.total_unread_badge().count,
        ..TitleParts::default()
    };
    if let Some(controller) = controller.filter(|c| !c.is_passcode_locked()) {
        parts.account = (host.slot_indices().len() > 1).then(|| host.active_display_name());
        parts.chat = controller.active_focused_peer().and_then(|peer| {
            let session = controller.session_backend();
            let summary = session.peer_summary(peer)?;
            let name = if summary.is_saved_messages {
                tg_lang::tr::lng_saved_messages()
            } else {
                summary.title
            };
            let info = tg_app_core::history::backend::HistoryBackend::peer_info(session, peer)?;
            Some((name, info.unread_count))
        });
    }
    compose_title(&parts, hide)
}
