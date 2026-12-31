//! The picture and the words of a search that has nothing to show yet.
//!
//! Port origin: `Telegram/SourceFiles/dialogs/ui/chat_search_empty.cpp` (`Dialogs::SearchEmpty`)
//! and `setupEmptyRecent` in `Telegram/SourceFiles/dialogs/ui/dialogs_suggestions.cpp`.

use std::time::Duration;

use egui::text::LayoutJob;
use egui::{Color32, ColorImage, Id, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;

use crate::dialogs::layout::DialogColors;

/// The picture shown now, and since when it is there.
#[derive(Clone)]
struct Shown {
    texture: TextureHandle,
    frame: u32,
    since: f64,
    drawn: u64,
}

/// "Recent search results will appear here." under the magnifier, in what is left of the column.
pub(super) fn show_empty_recent(ui: &mut Ui, min_height: f32, colors: &DialogColors<'_>) {
    let label = &st::default_peer_list_about;
    let margin = st::recent_peers_empty_margin;
    let width = ui.available_width();
    let mut job = LayoutJob::simple(
        tg_lang::tr::lng_recent_none(),
        font_id_from_style(label.style.font),
        colors.color("membersAboutLimitFg"),
        (width - (margin.left.0 + margin.right.0) as f32).max(1.0),
    );
    job.halign = egui::Align::Center;
    for section in &mut job.sections {
        section.format.line_height = Some(label.style.line_height.0 as f32);
    }
    let text = ui.painter().layout_job(job);

    let icon = Vec2::new(
        (margin.left.0 + st::recent_peers_empty_size.0 + margin.right.0) as f32,
        (margin.top.0 + st::recent_peers_empty_size.0 + margin.bottom.0) as f32,
    );
    let skip = st::recent_peers_empty_skip.0 as f32;
    let height = min_height
        .max(st::recent_peers_empty_height_min.0 as f32)
        .max(icon.y + skip + text.size().y);
    let (place, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

    // `SearchEmpty::setup`: a third of the free height is above the picture.
    let top = ((height - icon.y) / 3.0).floor();
    let text_top = top + icon.y + skip;
    let up = (text_top + text.size().y - height).max(0.0);
    let picture = Rect::from_min_size(
        Pos2::new(
            place.left() + ((width - icon.x) / 2.0).floor() + margin.left.0 as f32,
            place.top() + top - up + margin.top.0 as f32,
        ),
        Vec2::splat(st::recent_peers_empty_size.0 as f32),
    );
    paint_magnifier(ui, picture);
    ui.painter().galley(
        Pos2::new(place.center().x, place.top() + text_top - up),
        text,
        colors.sub_text_fg(),
    );
}

/// `search.tgs`, which moves once when it comes (`anim::repeat::once`).
fn paint_magnifier(ui: &Ui, place: Rect) {
    const SEARCH_TGS: &[u8] = include_bytes!("../../assets/animations/search.tgs");
    thread_local! {
        static SEARCH: Option<tg_lottie::Instance> =
            tg_lottie::Instance::from_bytes(SEARCH_TGS, None).ok();
    }
    let ctx = ui.ctx();
    let key = Id::unique("tg_dialogs_search_empty");
    let side = (place.width() * ctx.pixels_per_point()).round().max(1.0) as u32;
    SEARCH.with(|search| {
        let Some(search) = search else {
            return;
        };
        let draw = |frame: u32| {
            let mut buffer = tg_lottie::FrameBuffer::new(tg_lottie::Size::new(side, side));
            search.render_to_prepared(&mut buffer, frame);
            let pixels = [buffer.width as usize, buffer.height as usize];
            ColorImage::from_rgba_premultiplied(pixels, &buffer.data)
        };
        let now = ctx.input(|i| i.time);
        let pass = ctx.cumulative_frame_nr();
        let last = search.frames_count().saturating_sub(1);
        let known = ctx.data(|d| d.get_temp::<Shown>(key));
        let mut shown = known.unwrap_or_else(|| Shown {
            texture: ctx.load_texture("tg_search_empty", draw(0), TextureOptions::LINEAR),
            frame: 0,
            since: now,
            drawn: pass,
        });
        if shown.drawn + 1 < pass {
            shown.since = now;
        }
        shown.drawn = pass;
        let frame = ((now - shown.since) * search.frame_rate().max(1.0)) as u32;
        let frame = frame.min(last);
        if frame < last {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if frame != shown.frame || shown.texture.size()[0] != side as usize {
            shown.texture.set(draw(frame), TextureOptions::LINEAR);
            shown.frame = frame;
        }
        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter()
            .image(shown.texture.id(), place, whole, Color32::WHITE);
        ctx.data_mut(|d| d.insert_temp(key, shown));
    });
}
