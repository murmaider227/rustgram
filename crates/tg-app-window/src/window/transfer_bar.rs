//! Files that are saved, opened or uploaded while the window goes on: a row for each one at the
//! bottom of the window with its progress and a cancel button, and what to tell when it ends.
//!
//! Port origin: `ui/controls/download_bar.cpp` (the bar under the chat list) and
//! `DocumentData::handleLoaderUpdates` (`data/data_document.cpp`, the failure boxes).

use egui::{Align2, Area, FontId, Id, Order, Pos2, Rect, Sense, Vec2};
use tg_app_core::info::values::format_file_size;
use tg_app_core::media::backend::MediaRef;
use tg_app_core::media::transfers::{
    FileTarget, FinishedTransfer, Transfer, TransferError, TransferKind,
};
use tg_app_core::stand_in::theme::Palette;
use tg_app_info::boxes::BoxKind;
use tg_app_info::boxes::confirm::{ConfirmBoxState, ConfirmTag};
use tg_lang::tr;

use super::WindowController;

const BAR_WIDTH: f32 = 280.0;
const ROW_HEIGHT: f32 = 46.0;
const MARGIN: f32 = 10.0;
/// More transfers than this run without a row of their own.
const MAX_ROWS: usize = 4;

/// "3.1 MB / 8.4 MB", or how much is through when the size is not known.
fn progress_text(transfer: &Transfer) -> String {
    match (transfer.done, transfer.total) {
        (0, 0) => String::new(),
        (done, 0) => format_file_size(done),
        (done, total) => format!("{} / {}", format_file_size(done), format_file_size(total)),
    }
}

/// Paints the rows; returns the transfer whose cancel button was clicked.
pub(super) fn show_transfer_bar(
    ctx: &egui::Context,
    window: Rect,
    transfers: &[Transfer],
    palette: &Palette,
) -> Option<u64> {
    if transfers.is_empty() {
        return None;
    }
    let shown = &transfers[..transfers.len().min(MAX_ROWS)];
    let size = Vec2::new(BAR_WIDTH, ROW_HEIGHT * shown.len() as f32);
    let place = Pos2::new(window.left() + MARGIN, window.bottom() - MARGIN - size.y);
    let mut cancelled = None;
    // Above the media viewer too, which starts downloads of its own.
    Area::new(Id::unique("tg_transfer_bar"))
        .order(Order::Tooltip)
        .fixed_pos(place)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter().clone();
            painter.rect(
                rect,
                egui::CornerRadius::same(8),
                palette.window_bg,
                egui::Stroke::new(1.0, palette.divider),
                egui::StrokeKind::Inside,
            );
            for (index, transfer) in shown.iter().enumerate() {
                let top = rect.top() + ROW_HEIGHT * index as f32;
                let row = Rect::from_min_size(
                    Pos2::new(rect.left(), top),
                    Vec2::new(BAR_WIDTH, ROW_HEIGHT),
                );
                let text_width = BAR_WIDTH - 60.0;
                let mut name = egui::text::LayoutJob::simple_singleline(
                    transfer.name.clone(),
                    FontId::proportional(13.0),
                    palette.window_bold_fg,
                );
                name.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
                let name = painter.layout_job(name);
                painter.galley(row.min + Vec2::new(12.0, 6.0), name, palette.window_bold_fg);
                painter.text(
                    row.min + Vec2::new(12.0, 23.0),
                    Align2::LEFT_TOP,
                    progress_text(transfer),
                    FontId::proportional(12.0),
                    palette.window_sub_text_fg,
                );
                if transfer.total > 0 {
                    let part = (transfer.done as f32 / transfer.total as f32).clamp(0.0, 1.0);
                    let line = Rect::from_min_size(
                        Pos2::new(row.left() + 12.0, row.bottom() - 4.0),
                        Vec2::new(text_width * part, 2.0),
                    );
                    painter.rect_filled(line, 1.0, palette.window_bg_active);
                }
                let close = Rect::from_center_size(
                    Pos2::new(row.right() - 24.0, row.center().y),
                    Vec2::splat(28.0),
                );
                let resp = ui
                    .interact(
                        close,
                        ui.scope_id().with(("cancel", transfer.id)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let label = format!("{}: {}", tr::lng_cancel(), transfer.name);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if resp.hovered() {
                    painter.circle_filled(close.center(), 14.0, palette.window_bg_over);
                }
                let stroke = egui::Stroke::new(1.5, palette.window_sub_text_fg);
                let cross = close.shrink(9.0);
                painter.line_segment([cross.left_top(), cross.right_bottom()], stroke);
                painter.line_segment([cross.right_top(), cross.left_bottom()], stroke);
                if resp.clicked() {
                    cancelled = Some(transfer.id);
                }
            }
        });
    cancelled
}

impl WindowController {
    /// Downloads the file of `item` without waiting for it.
    pub(super) fn start_transfer(&mut self, item: MediaRef, target: FileTarget) {
        if let Some(done) = self.session_backend().start_file_transfer(item, target) {
            self.transfer_ended(done);
        }
    }

    /// Shows the transfers that run and tells of those that ended.
    pub(super) fn sync_transfers(&mut self, ctx: &egui::Context, window: Rect, palette: &Palette) {
        for done in self.session_backend().take_finished_transfers() {
            self.transfer_ended(done);
        }
        self.media_overlay
            .refresh_profile_photos(&*self.session_backend);
        let running = self.session_backend().transfers();
        if let Some(id) = show_transfer_bar(ctx, window, &running, palette) {
            self.session_backend().cancel_transfer(id);
        }
    }

    fn transfer_ended(&mut self, done: FinishedTransfer) {
        if self.media_overlay().is_open() && matches!(done.kind, TransferKind::File { .. }) {
            let now_ms = self.elapsed_ms();
            let _ = self.media_overlay_mut().file_done(&done, now_ms);
            return;
        }
        match (done.kind, done.result) {
            (TransferKind::Photo { done_text }, Ok(_)) => {
                if !done_text.is_empty() {
                    self.show_toast(done_text);
                }
            }
            (
                TransferKind::Photo { .. },
                Err(
                    TransferError::Refused(err)
                    | TransferError::NotWritten(err)
                    | TransferError::Broken(err),
                ),
            ) => {
                self.show_user_error(tg_app_core::user_error::error_type_toast(
                    "photo upload",
                    &err,
                ));
            }
            (TransferKind::File { target, .. }, Ok(path)) => {
                let path = path.unwrap_or_default();
                self.show_toast(match target {
                    FileTarget::Save(_) | FileTarget::Replace(_) => {
                        format!("Saved to {}", path.display())
                    }
                    FileTarget::Open { .. } => format!("Opening {}", path.display()),
                });
            }
            (TransferKind::File { .. }, Err(TransferError::Refused(err))) => {
                self.show_user_error(tg_app_core::user_error::open_media(&err));
            }
            (TransferKind::File { .. }, Err(TransferError::NotWritten(err))) => {
                tracing::warn!("a file could not be created: {err}");
                self.show_user_error(tg_app_core::user_error::UserFacingError::Inform {
                    title: None,
                    text: tr::lng_download_path_failed(),
                });
            }
            (TransferKind::File { item, target }, Err(TransferError::Broken(err))) => {
                tracing::warn!("a download broke off: {err}");
                self.push_box(BoxKind::Confirm(ConfirmBoxState::new(
                    "",
                    tr::lng_download_finish_failed(),
                    tr::lng_box_ok(),
                    ConfirmTag::RetryDownload { item, target },
                )));
            }
        }
    }
}
