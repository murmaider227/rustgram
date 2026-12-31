//! The dimming of the window under boxes (`Ui::LayerStackWidget::BackgroundWidget`).
//!
//! Telegram Desktop has one background for all layers and boxes of a window: it lies under the top one
//! and over all others, and is never darker than `layerBg`. Our layers are drawn apart from each other, so
//! each of them asks for a background with [`dim`], and at the end of the frame every one but the top one
//! gives way.

use egui::layers::ShapeIdx;
use egui::{Color32, Context, CornerRadius, Id, LayerId, Painter, Rect, Shape, ViewportIdMap};

/// `layerBg` of the default palette.
const DEFAULT: Color32 = Color32::from_black_alpha(0x7f);

/// One background that a layer asked for on this frame.
#[derive(Debug, Clone, Copy)]
struct Asked {
    layer: LayerId,
    shape: ShapeIdx,
    clip: Rect,
    rect: Rect,
    opacity: f32,
}

type AllAsked = ViewportIdMap<Vec<Asked>>;

fn asked_key() -> Id {
    Id::unique("tg_dim_asked")
}

fn color_key() -> Id {
    Id::unique("tg_dim_color")
}

/// Sets `layerBg` of the theme.
pub fn set_dim_color(ctx: &Context, color: Color32) {
    ctx.data_mut(|d| d.insert_temp(color_key(), color));
}

/// Dims `rect` under the box that is drawn next. `opacity` is the progress of its appearing.
pub fn dim(painter: &Painter, rect: Rect, opacity: f32) {
    if !painter.is_visible() {
        // The first pass of a new area only measures it.
        return;
    }
    let ctx = painter.ctx();
    let asked = Asked {
        layer: painter.layer_id(),
        shape: painter.add(Shape::Noop),
        clip: painter.clip_rect(),
        rect,
        opacity: (opacity * painter.opacity()).clamp(0.0, 1.0),
    };
    let viewport = ctx.viewport_id();
    let first = ctx.data_mut(|d| {
        let known = d.get_temp::<AllAsked>(asked_key()).is_some();
        let all: &mut AllAsked = d.get_temp_mut_or_default(asked_key());
        all.entry(viewport).or_default().push(asked);
        !known
    });
    if first {
        ctx.on_end_pass("tg_dim", std::sync::Arc::new(|ui| paint(ui.ctx())));
    }
}

/// How dark one background is painted (a share of 1) so that together with the ones over it, which make
/// `above` of `full`, it comes to `wanted` of `full`.
fn share(wanted: f32, above: f32, full: f32) -> f32 {
    if wanted <= above {
        return 0.0;
    }
    1.0 - (1.0 - wanted * full) / (1.0 - above * full).max(f32::EPSILON)
}

fn paint(ctx: &Context) {
    let viewport = ctx.viewport_id();
    let mut asked = ctx.data_mut(|d| {
        let all: &mut AllAsked = d.get_temp_mut_or_default(asked_key());
        all.remove(&viewport).unwrap_or_default()
    });
    if asked.is_empty() {
        return;
    }
    let layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    asked.sort_by_key(|a| {
        let place = layers.iter().position(|l| *l == a.layer);
        (a.layer.order, place, a.shape.0)
    });
    let color = ctx.data(|d| d.get_temp(color_key())).unwrap_or(DEFAULT);
    let [r, g, b, full] = color.to_srgba_unmultiplied();
    let full = f32::from(full) / 255.0;
    for (at, one) in asked.iter().enumerate() {
        let covers = |over: &&Asked| {
            let over = over.rect.intersect(over.clip);
            over.expand(1.0).contains_rect(one.rect.intersect(one.clip))
        };
        let above = asked[at + 1..].iter().filter(covers);
        let above = above.map(|over| over.opacity).fold(0.0, f32::max);
        let alpha = share(one.opacity.max(above), above, full);
        let alpha = (alpha * 255.0).round() as u8;
        if alpha > 0 {
            let color = Color32::from_rgba_unmultiplied(r, g, b, alpha);
            let shape = Shape::rect_filled(one.rect, CornerRadius::ZERO, color);
            Painter::new(ctx.clone(), one.layer, one.clip).set(one.shape, shape);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Area, Order, RawInput, Vec2};

    fn alphas(ctx: &Context, boxes: &[(&'static str, Order, f32)]) -> Vec<u8> {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 100.0));
        let input = RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            for (name, order, opacity) in boxes {
                Area::new(Id::unique(*name))
                    .order(*order)
                    .fade_in(false)
                    .fixed_pos(screen.min)
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(screen.size());
                        dim(ui.painter(), screen, *opacity);
                    });
            }
        });
        output.textures_delta.clear();
        let shapes = output.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Rect(r) if r.rect == screen => Some(r.fill.a()),
            _ => None,
        });
        shapes.collect()
    }

    #[test]
    fn boxes_over_each_other_dim_the_window_once() {
        let ctx = Context::default();
        let one = [("settings", Order::Middle, 1.0)];
        drop(alphas(&ctx, &one));
        for _ in 0..3 {
            assert_eq!(alphas(&ctx, &one), [0x7f]);
        }
        for _ in 0..3 {
            let three = [
                ("settings", Order::Middle, 1.0),
                ("font", Order::Middle, 1.0),
                ("question", Order::Foreground, 1.0),
            ];
            assert_eq!(alphas(&ctx, &three), [0x7f]);
        }
    }

    #[test]
    fn a_box_that_appears_does_not_change_the_window_around() {
        let ctx = Context::default();
        let two = [
            ("settings", Order::Middle, 1.0),
            ("font", Order::Foreground, 0.5),
        ];
        drop(alphas(&ctx, &two));
        let painted = alphas(&ctx, &two);
        assert_eq!(painted.len(), 2);
        let light = |a: u8| 1.0 - f32::from(a) / 255.0;
        let through = light(painted[0]) * light(painted[1]);
        assert!((through - light(0x7f)).abs() < 0.01, "{through}");
    }
}
