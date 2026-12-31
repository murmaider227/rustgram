//! `vendor/epaint/src/batch.rs`: fewer draw calls, the same pixels.

use std::sync::Arc;

use egui::emath::TSTransform;
use egui::epaint::{
    CircleShape, ClippedPrimitive, ClippedShape, PaintCallback, Primitive, RectShape,
    TessellationOptions, Tessellator, TextShape,
};
use egui::{
    Color32, ColorImage, Context, FontId, Galley, Pos2, Rect, Shape, Stroke, StrokeKind,
    TextureHandle, TextureId, Vec2, pos2, vec2,
};

use crate::soft_raster::{RenderOptions, TextureStore, rasterize};

const SIZE: Vec2 = vec2(160.0, 120.0);
const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(SIZE.x, SIZE.y));

/// What the scenes are made of, and the textures they need.
struct Kit {
    ctx: Context,
    images: Vec<TextureHandle>,
    galleys: Vec<Arc<Galley>>,
    textures: TextureStore,
}

impl Kit {
    fn new() -> Self {
        let ctx = Context::default();
        let mut textures = TextureStore::default();
        let (mut images, mut galleys) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                if images.is_empty() {
                    for at in 0..3_u8 {
                        let pixels = (0..64_u8)
                            .map(|p| {
                                Color32::from_rgba_unmultiplied(p * 4, at * 80, 200, 90 + p * 2)
                            })
                            .collect();
                        let image = ColorImage::new([8, 8], pixels);
                        let name = format!("image {at}");
                        images.push(ui.ctx().load_texture(name, image, Default::default()));
                    }
                }
                galleys = ["Hello", "12:34", "a longer line of text"]
                    .into_iter()
                    .map(|text| {
                        let font = FontId::proportional(12.0);
                        ui.painter()
                            .layout_no_wrap(text.to_owned(), font, Color32::BLACK)
                    })
                    .collect();
            });
            textures.apply(&output.textures_delta);
            output.textures_delta.clear();
        }
        Self {
            ctx,
            images,
            galleys,
            textures,
        }
    }

    fn tessellator(&self, ppp: f32) -> Tessellator {
        let font_size = self.ctx.fonts(|fonts| fonts.font_image_size());
        Tessellator::new(ppp, TessellationOptions::default(), font_size, Vec::new())
    }

    fn image(&self, at: usize, rect: Rect) -> Shape {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        Shape::image(self.images[at].id(), rect, uv, Color32::WHITE)
    }

    /// The meshes as upstream makes them, and as they are made here.
    fn both(&self, ppp: f32, shapes: &[ClippedShape]) -> [Vec<ClippedPrimitive>; 2] {
        let (mut one_by_one, mut upstream) = (self.tessellator(ppp), Vec::new());
        for shape in shapes {
            one_by_one.tessellate_clipped_shape(shape.clone(), &mut upstream);
        }
        let merged = self.tessellator(ppp).tessellate_shapes(shapes.to_vec());
        [upstream, merged]
    }

    fn textures_of(&self, shapes: Vec<Shape>) -> Vec<Option<TextureId>> {
        let shapes: Vec<ClippedShape> = shapes.into_iter().map(on_screen).collect();
        let [_, merged] = self.both(1.0, &shapes);
        let texture = |one: &ClippedPrimitive| match &one.primitive {
            Primitive::Mesh(mesh) => {
                assert!(mesh.is_valid() && !mesh.is_empty());
                Some(mesh.texture_id)
            }
            Primitive::Callback(_) => None,
        };
        merged.iter().map(texture).collect()
    }
}

const fn on_screen(shape: Shape) -> ClippedShape {
    ClippedShape {
        clip_rect: SCREEN,
        shape,
        transform_after_tessellation: TSTransform::IDENTITY,
    }
}

fn plate(x: f32, y: f32, w: f32, h: f32) -> Shape {
    let rect = Rect::from_min_size(pos2(x, y), vec2(w, h));
    RectShape::filled(rect, 4.0, Color32::from_rgba_unmultiplied(200, 40, 40, 150)).into()
}

/// A small generator of the same scenes on every run (`xorshift64`).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    /// Up to `max`, in quarters of a point: many edges meet.
    fn length(&mut self, max: u64) -> f32 {
        self.roll(max * 4) as f32 / 4.0
    }

    fn rect(&mut self) -> Rect {
        let at = pos2(self.length(170) - 10.0, self.length(130) - 10.0);
        Rect::from_min_size(at, vec2(self.length(40) + 1.0, self.length(25) + 1.0))
    }

    fn color(&mut self) -> Color32 {
        let mut part = || self.roll(256) as u8;
        Color32::from_rgba_unmultiplied(part(), part(), part(), part() | 64)
    }

    fn shape(&mut self, kit: &Kit) -> Shape {
        let (rect, color) = (self.rect(), self.color());
        let stroke = Stroke::new(self.length(3) + 0.5, self.color());
        match self.roll(9) {
            0 | 1 => RectShape::filled(rect, self.length(12), color).into(),
            2 => RectShape::new(rect, 3.0, color, stroke, StrokeKind::Outside).into(),
            3 => CircleShape::filled(rect.center(), rect.height() / 2.0, color).into(),
            4 => Shape::line_segment([rect.min, rect.max], stroke),
            5 | 6 => {
                let galley = Arc::clone(&kit.galleys[self.roll(3) as usize]);
                TextShape::new(rect.min, galley, color).into()
            }
            7 => Shape::Vec(vec![
                kit.image(self.roll(3) as usize, rect),
                Shape::Noop,
                RectShape::filled(rect.translate(vec2(rect.width(), 0.0)), 0.0, color).into(),
            ]),
            _ => kit.image(self.roll(3) as usize, rect),
        }
    }

    fn scene(&mut self, kit: &Kit) -> Vec<ClippedShape> {
        let clips = [SCREEN, self.rect().expand(20.0), self.rect().expand(30.0)];
        let count = 5 + self.roll(60);
        let one = |dice: &mut Self| ClippedShape {
            clip_rect: clips[dice.roll(4).saturating_sub(1) as usize],
            transform_after_tessellation: match dice.roll(6) {
                0 => TSTransform::new(vec2(dice.length(9), dice.length(9)), 0.75),
                _ => TSTransform::IDENTITY,
            },
            shape: dice.shape(kit),
        };
        (0..count).map(|_| one(self)).collect()
    }
}

#[test]
fn every_pixel_is_what_it_was() {
    let kit = Kit::new();
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut calls_before, mut calls_after) = (0, 0);
    for at in 0..200 {
        let ppp = [1.0, 1.25, 1.5, 2.0][at % 4];
        let scene = dice.scene(&kit);
        let options = RenderOptions {
            logical_size: SIZE,
            pixels_per_point: ppp,
            passes: 1,
            background: Color32::WHITE,
            central_panel: false,
        };
        let meshes = kit.both(ppp, &scene);
        calls_before += meshes[0].len();
        calls_after += meshes[1].len();
        let [before, after] = meshes.map(|meshes| rasterize(&options, &meshes, &kit.textures));
        assert!(before.pixels == after.pixels, "scene {at} at {ppp}");
    }
    assert!(
        calls_after < calls_before,
        "{calls_after} of {calls_before}"
    );
}

#[test]
fn rows_with_an_icon_each_are_two_draw_calls() {
    let kit = Kit::new();
    let row = |at: u8| {
        let y = 14.0 * f32::from(at);
        let icon = Rect::from_min_size(pos2(80.0, y + 3.0), vec2(8.0, 6.0));
        let text = TextShape::new(pos2(12.0, y), Arc::clone(&kit.galleys[1]), Color32::BLACK);
        [plate(10.0, y, 90.0, 12.0), text.into(), kit.image(0, icon)]
    };
    let textures = kit.textures_of((0..8).flat_map(row).collect());
    let icon = kit.images[0].id();
    assert_eq!(textures, [Some(TextureId::default()), Some(icon)]);
}

#[test]
fn what_covers_an_image_stays_over_it() {
    let kit = Kit::new();
    let image = |x: f32, y: f32| kit.image(0, Rect::from_min_size(pos2(x, y), vec2(12.0, 8.0)));
    let textures = kit.textures_of(vec![
        plate(10.0, 10.0, 100.0, 24.0),
        image(90.0, 18.0),
        plate(95.0, 20.0, 20.0, 20.0),
        image(100.0, 30.0),
    ]);
    let (plain, icon) = (Some(TextureId::default()), Some(kit.images[0].id()));
    assert_eq!(textures, [plain, icon, plain, icon]);
}

#[test]
fn nothing_moves_across_a_callback() {
    let kit = Kit::new();
    let callback = Shape::Callback(PaintCallback {
        rect: Rect::from_min_size(pos2(100.0, 100.0), vec2(5.0, 5.0)),
        callback: Arc::new(()),
    });
    let textures = kit.textures_of(vec![
        plate(10.0, 10.0, 20.0, 20.0),
        callback,
        plate(50.0, 10.0, 20.0, 20.0),
    ]);
    let plain = Some(TextureId::default());
    assert_eq!(textures, [plain, None, plain]);
}

#[test]
fn a_shape_out_of_sight_starts_no_draw_call() {
    let kit = Kit::new();
    let far = Rect::from_min_size(pos2(900.0, 900.0), vec2(5.0, 5.0));
    let textures = kit.textures_of(vec![
        plate(10.0, 10.0, 20.0, 20.0),
        RectShape::filled(far, 0.0, Color32::RED).into(),
        Shape::Noop,
        plate(50.0, 10.0, 20.0, 20.0),
    ]);
    assert_eq!(textures, [Some(TextureId::default())]);
}
