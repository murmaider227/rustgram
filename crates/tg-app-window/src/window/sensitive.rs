//! The question before media for adults is shown.
//!
//! Port of `ShowSensitiveConfirm`, `ShowAgeVerificationMobile` and `MakeSensitiveMediaLink`
//! (`history/view/media/history_view_media_common.cpp`).
//!
//! Differs from tdesktop: the age is verified in the phone app only (`lng_age_verify_mobile`), as
//! tdesktop does without a camera; media agreed to on a page of the profile opens at once, where
//! tdesktop uncovers the tile and waits for a second click.

use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::info::backend::SharedMediaTab;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_info::boxes::BoxKind;
use tg_app_info::boxes::confirm::{ConfirmBoxState, ConfirmTag};
use tg_lang::tr;

use super::{ModalBox, WindowController};

impl WindowController {
    /// Asks whether the media of a message for adults may be shown.
    pub(super) fn ask_sensitive(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        page: Option<SharedMediaTab>,
    ) {
        let offer = HistoryBackend::sensitive_media(&*self.session_backend);
        if offer.age_check {
            self.layer_stack.show_box(ModalBox::Inform {
                title: tr::lng_age_verify_title(),
                body: tr::lng_age_verify_mobile(),
            });
            return;
        }
        let mut question = ConfirmBoxState::new(
            tr::lng_sensitive_title(),
            tr::lng_sensitive_text(),
            tr::lng_sensitive_view(),
            ConfirmTag::ViewSensitive {
                peer_id,
                msg_id,
                page,
            },
        );
        if offer.can_change {
            question = question.with_checkbox(tr::lng_sensitive_always(), false);
        }
        self.push_box(BoxKind::Confirm(question));
    }

    /// "View Anyway". With "Always show 18+ media" the setting is saved in the background and the
    /// server's config uncovers everything.
    pub(super) fn sensitive_agreed(
        &mut self,
        ctx: &egui::Context,
        (peer_id, msg_id): (PeerId, MsgId),
        page: Option<SharedMediaTab>,
        always: bool,
    ) {
        if always {
            self.ask_session(
                ctx,
                "show 18+ media".to_owned(),
                None,
                |session| session.always_show_sensitive(),
                |window, _, done| match done {
                    Ok(()) => {
                        let told = tr::lng_sensitive_toast().replace("**", "");
                        window.layer_stack.show_toast(told);
                    }
                    Err(err) => window
                        .layer_stack
                        .show_toast(tg_app_core::user_error::toast_error("18+ media", &err)),
                },
            );
        }
        match page {
            Some(tab) => self.open_media_of_profile(peer_id, msg_id.0, tab),
            None => {
                let now = ctx.input(|i| i.time);
                let reveal = |view: &mut tg_app_history::history::HistoryWidget| {
                    view.media_runtime_mut().reveal_spoiler(msg_id, now);
                };
                // The media was clicked in the chat of this window or in one with its own window.
                if self.main_widget.history().active_peer() == peer_id {
                    reveal(self.main_widget.history_mut());
                }
                let windows = &mut self.shell_extras.saved_windows;
                if let Some(view) = windows.view_of(peer_id) {
                    reveal(view);
                }
            }
        }
        ctx.request_repaint();
    }
}
