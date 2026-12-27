//! "Draw to Reply": the photo of a message opens in the photo editor, and the drawing goes into the
//! send files box as a reply to that message.
//!
//! Port of `history/view/history_view_draw_to_reply.cpp` and
//! `HistoryWidget::handleDrawToReplyRequest`.

use std::sync::Arc;

use egui::Ui;
use image::RgbaImage;
use tg_app_core::core_types::platform_call::{
    PLATFORM_CALL_REPAINT_INTERVAL, PlatformCall, PlatformCallState,
};
use tg_app_core::history::backend::{HistoryBackend, HistoryMedia};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_editor::DrawToReplyRequest;

use super::HistoryWidget;
use super::attach_files::picture_to_edit;
use super::compose_boxes::PhotoEditorModalState;
use super::file_entry::FilePlace;
use super::theme::HistoryColors;

const NOT_LOADED: &str = "This photo could not be loaded.";

/// A photo that is drawn on.
#[derive(Debug)]
pub(super) struct Drawing {
    /// Where the drawing is sent.
    place: FilePlace,
    msg_id: MsgId,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    /// The photo is read.
    Loading(String, PlatformCall<Result<RgbaImage, String>>),
    Editor(Box<PhotoEditorModalState>),
}

impl HistoryWidget {
    /// Reads the photo of `msg_id` and opens it in the editor once it is there.
    pub(super) fn start_drawing(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        if let Some(note) = self.why_not_here() {
            self.show_toast(note, now_secs);
            return;
        }
        let Some(read) = backend.photo_reader(peer_id, msg_id) else {
            self.show_toast(NOT_LOADED, now_secs);
            return;
        };
        let file_name = match self.find_loaded_message(msg_id).map(|m| &m.media) {
            Some(Some(HistoryMedia::Photo(photo))) => photo.file_name.clone(),
            _ => String::new(),
        };
        let call = PlatformCall::spawn("draw-to-reply", None, move || {
            let bytes = read()?;
            picture_to_edit("", Some(Arc::new(bytes))).ok_or_else(|| "not a picture".to_owned())
        });
        self.drawing = Some(Drawing {
            place: FilePlace::of(self.field_place()),
            msg_id,
            stage: Stage::Loading(file_name, call),
        });
    }

    /// Shows the editor. A finished drawing is handed to the send files box.
    pub(super) fn show_drawing(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        now_secs: f64,
        colors: &HistoryColors,
    ) {
        let Some(mut drawing) = self.drawing.take() else {
            return;
        };
        if drawing.place != FilePlace::of(self.field_place()) {
            return;
        }
        if let Stage::Loading(file_name, call) = &mut drawing.stage {
            match call.poll() {
                PlatformCallState::Pending => {
                    ui.ctx()
                        .request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
                }
                PlatformCallState::Done(Ok(picture)) => {
                    let request = DrawToReplyRequest {
                        peer_id: peer_id.0,
                        reply_to_msg_id: drawing.msg_id.0,
                        photo_id: None,
                        document_id: None,
                        file_name: std::mem::take(file_name),
                    };
                    let editor = PhotoEditorModalState::for_draw_to_reply(request, picture);
                    drawing.stage = Stage::Editor(Box::new(editor));
                }
                PlatformCallState::Done(Err(err)) => {
                    tracing::warn!(%err, "draw to reply");
                    self.show_toast(NOT_LOADED, now_secs);
                    return;
                }
                PlatformCallState::Lost => return,
            }
        }
        let result = match &mut drawing.stage {
            Stage::Loading(..) => None,
            Stage::Editor(editor) => editor.show(ui, colors),
        };
        match result {
            None => self.drawing = Some(drawing),
            Some(None) => {}
            Some(Some(png)) => {
                // The reply would end the edit, and its text would go out as a new message.
                if let Some(note) = self.why_not_here() {
                    self.show_toast(note, now_secs);
                    return;
                }
                if let Some(target) = self.find_loaded_message(drawing.msg_id) {
                    let (id, author) = (target.id, target.sender_name.clone());
                    let preview = target.preview_snippet();
                    self.compose.start_reply(id, author, preview);
                }
                self.desk.entry.add_picture(drawing.place, Arc::new(png));
                ui.ctx().request_repaint();
            }
        }
    }
}
