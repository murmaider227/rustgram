//! The animated pictures of the settings pages and of the login (`Settings::CreateLottieIcon`).
//!
//! Port origin: `Telegram/SourceFiles/settings/settings_common.cpp`. The pictures are those of
//! Telegram Desktop (`Resources/animations`, GPL-3.0).

use std::sync::Arc;

use egui::{Color32, Id, Pos2, Rect, TextureHandle, TextureOptions, Ui};
use tg_lottie::{Composition, FrameBuffer, Size, render_composition_into};

/// The folders (`filters.tgs`).
pub const FOLDERS: &[u8] = include_bytes!("assets/filters.tgs");
/// The letter of the login email (`cloud_password/email.tgs`).
pub const EMAIL: &[u8] = include_bytes!("assets/email.tgs");

#[derive(Clone)]
struct Playing {
    composition: Option<Arc<Composition>>,
    started_at: f64,
    seen_at: f64,
    /// The frame that is in the texture, and its size in pixels.
    shown: Option<(u32, u32, TextureHandle)>,
}

fn parse(bytes: &[u8]) -> Option<Arc<Composition>> {
    let raw = tg_lottie::unpack_gzip(bytes).ok()?;
    let json = std::str::from_utf8(&raw).ok()?;
    Composition::from_json(json).ok().map(Arc::new)
}

/// Shows `picture` in `place`. It plays once when the page opens (`anim::repeat::once`) and
/// rests on its last frame.
pub fn show(ui: &Ui, place: Rect, name: &str, picture: &[u8]) {
    let ctx = ui.ctx();
    let id = Id::unique(("tg_settings_animation", name));
    let now = ctx.input(|i| i.time);
    let mut playing = ctx
        .data(|d| d.get_temp::<Playing>(id))
        .unwrap_or_else(|| Playing {
            composition: parse(picture),
            started_at: now,
            seen_at: now,
            shown: None,
        });
    // Not on the screen for a while: the page was opened again.
    if now - playing.seen_at > 0.5 {
        playing.started_at = now;
    }
    playing.seen_at = now;
    if let Some(composition) = playing.composition.clone() {
        let last = (composition.out_point - composition.in_point - 1.0).max(0.0);
        let is_still = ctx.global_style().animation_time <= 0.0;
        let at = if is_still {
            last
        } else {
            ((now - playing.started_at) * composition.frame_rate).clamp(0.0, last)
        };
        let frame = at as u32;
        let side = (place.width() * ctx.pixels_per_point()).round().max(1.0) as u32;
        let is_shown = playing
            .shown
            .as_ref()
            .is_some_and(|(f, s, _)| (*f, *s) == (frame, side));
        if !is_shown {
            let mut buffer = FrameBuffer::new(Size::new(side, side));
            let position = composition.in_point + f64::from(frame);
            render_composition_into(&composition, position, &mut buffer);
            let size = [buffer.width as usize, buffer.height as usize];
            let image = egui::ColorImage::from_rgba_premultiplied(size, &buffer.data);
            let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
            playing.shown = Some((frame, side, texture));
        }
        if at < last {
            ctx.request_repaint();
        }
    }
    if let Some((_, _, texture)) = &playing.shown {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(texture.id(), place, uv, Color32::WHITE);
    }
    ctx.data_mut(|d| d.insert_temp(id, playing));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_can_be_read_and_drawn() {
        for picture in [FOLDERS, EMAIL] {
            let composition = parse(picture).expect("a picture");
            assert!(composition.out_point > composition.in_point);
            let mut buffer = FrameBuffer::new(Size::new(74, 74));
            render_composition_into(&composition, composition.out_point - 1.0, &mut buffer);
            assert!(buffer.data.iter().any(|&byte| byte != 0));
        }
    }
}
