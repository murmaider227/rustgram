//! The arc around the button of a file, a song or a video while it loads or is sent
//! (`Document::draw`, `Gif::draw`: `_animation->radial`).

use std::collections::HashMap;
use tg_app_core::core_types::dto::inline_media::{FileLoadState, VoiceLoadState};

use egui::{Color32, Painter, Rect, Vec2};
use tg_app_core::stand_in::types::MsgId;

use super::downloads::circle_bg;
use super::{
    HistoryMediaRuntime, PHOTO_RADIAL_LINE, PHOTO_RADIAL_SIZE, RADIAL_FRAME, paint_cancel_cross,
};

/// What is on its way, by message.
pub(super) type Transfers = HashMap<MsgId, FileTransfer>;

impl HistoryMediaRuntime {
    /// Draws the arc of `msg_id` inside `circle` at `progress`; `None` lets a running arc close
    /// and fade out. Returns how visible it is. While it is painted it asks for the next frame.
    pub(in crate::history) fn paint_file_radial(
        &mut self,
        painter: &Painter,
        msg_id: MsgId,
        circle: Rect,
        progress: Option<f32>,
        color: Color32,
        now_secs: f64,
    ) -> f32 {
        let now_ms = now_secs * 1000.0;
        let progress = progress.map(|p| f64::from(p.clamp(0.0, 1.0)));
        if let Some(progress) = progress {
            let radial = self.file_radials.entry(msg_id).or_default();
            if !radial.animating() {
                radial.start(progress, now_ms);
            }
        }
        let Some(radial) = self.file_radials.get_mut(&msg_id) else {
            return 0.0;
        };
        radial.update(progress.unwrap_or(1.0), progress.is_none(), now_ms);
        if !radial.animating() {
            self.file_radials.remove(&msg_id);
            return 0.0;
        }
        radial.draw(
            painter,
            circle.shrink(PHOTO_RADIAL_LINE),
            PHOTO_RADIAL_LINE,
            color,
        );
        painter.ctx().request_repaint_after(RADIAL_FRAME);
        if progress.is_some() {
            1.0
        } else {
            radial.opacity() as f32
        }
    }
}

/// The file of a message on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileTransfer {
    /// Bytes that are through.
    pub done: u64,
    /// Bytes of the whole file, 0 when not known.
    pub total: u64,
    /// The file goes to the server; `Some` is the number of the upload.
    pub upload: Option<u64>,
}

impl FileTransfer {
    /// `DocumentData::progress`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// `Ui::FormatDownloadText`: `"1.1 / 3.0 MB"`.
    #[must_use]
    pub fn text(&self) -> String {
        download_text(self.done, self.total)
    }
}

/// `Ui::FormatDownloadText` (`ui/text/format_values.cpp`): both numbers in the unit of the whole.
fn download_text(ready: u64, total: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    let tenths = |bytes: u64, unit: u64| {
        let tenth = (bytes.saturating_mul(10) / unit) as f64;
        format!("{:.1}", tenth / 10.0)
    };
    if total == 0 {
        crate::history::media::format_file_size(ready)
    } else if total >= MB {
        format!("{} / {} MB", tenths(ready, MB), tenths(total, MB))
    } else if total >= KB {
        format!("{} / {} KB", ready / KB, total / KB)
    } else {
        format!("{ready} / {total} B")
    }
}

impl HistoryMediaRuntime {
    /// Takes what is on its way now. Returns the messages whose download ended since the last call.
    pub fn set_transfers(&mut self, now: Vec<(MsgId, FileTransfer)>) -> Vec<MsgId> {
        if now.is_empty() && self.transfers.is_empty() {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.transfers, now.into_iter().collect());
        before
            .into_iter()
            .filter(|(id, was)| was.upload.is_none() && !self.transfers.contains_key(id))
            .map(|(id, _)| id)
            .collect()
    }

    /// The messages whose files are downloaded now.
    pub fn transferring(&self) -> impl Iterator<Item = MsgId> + '_ {
        let running = self.transfers.iter().filter(|(_, t)| t.upload.is_none());
        running.map(|(id, _)| *id)
    }

    /// Whether the message shows that its video, GIF or song is not here.
    #[must_use]
    pub fn file_not_here(&self, msg_id: MsgId) -> bool {
        self.descriptor(msg_id).is_some_and(|d| {
            d.file_load == Some(FileLoadState::NotLoaded)
                || d.music_duration_secs.is_some()
                    && matches!(
                        d.voice_load,
                        Some(VoiceLoadState::NotLoaded | VoiceLoadState::Loading)
                    )
        })
    }

    /// The file of `msg_id` that is downloaded or sent.
    #[must_use]
    pub fn transfer(&self, msg_id: MsgId) -> Option<FileTransfer> {
        self.transfers.get(&msg_id).copied()
    }

    /// The circle in the middle of a photo, a video or a GIF whose file is on its way: the cancel
    /// cross and the arc (`Gif::draw`, `Photo::draw` with `uploading()`). Returns whether it is
    /// there; after the end the arc closes and fades out.
    pub(in crate::history) fn paint_media_transfer(
        &mut self,
        painter: &Painter,
        msg_id: MsgId,
        rect: Rect,
        now_secs: f64,
        over: f32,
    ) -> bool {
        let progress = self.transfer(msg_id).map(|t| t.progress());
        if progress.is_none() && !self.file_radials.contains_key(&msg_id) {
            return false;
        }
        let size = PHOTO_RADIAL_SIZE.min(rect.width().min(rect.height()) - 8.0);
        let circle = Rect::from_center_size(rect.center(), Vec2::splat(size.max(16.0)));
        let opacity = match progress {
            Some(_) => 1.0,
            None => self
                .file_radials
                .get(&msg_id)
                .map_or(0.0, |radial| radial.opacity() as f32),
        };
        painter.circle_filled(
            circle.center(),
            circle.width() / 2.0,
            circle_bg(over).gamma_multiply(opacity),
        );
        let white = Color32::WHITE.gamma_multiply(opacity);
        paint_cancel_cross(painter, circle.center(), white);
        self.paint_file_radial(painter, msg_id, circle, progress, Color32::WHITE, now_secs);
        progress.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::download_text;

    #[test]
    fn both_numbers_have_the_unit_of_the_whole_file() {
        assert_eq!(download_text(1_153_434, 3_145_728), "1.1 / 3.0 MB");
        assert_eq!(download_text(0, 3_145_728), "0.0 / 3.0 MB");
        assert_eq!(download_text(10_240, 204_800), "10 / 200 KB");
        assert_eq!(download_text(3, 900), "3 / 900 B");
    }
}
