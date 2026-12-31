//! The small stars that fly around the Premium and Stars icons of the settings
//! (`Ui::Premium::StarParticles`, `ui/effects/premium_star_particles.cpp`, as `AddPremiumStar` in
//! `settings_common.cpp` sets them up).

use std::collections::hash_map::RandomState;
use std::f32::consts::TAU;
use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

use egui::{Color32, Pos2, Rect, TextureHandle, Vec2};
use tg_ui::tg_style::scale::{convert_scale_exact_f64, scale};

/// `kParticleCount` of `AddPremiumStar`.
const COUNT: usize = 16;
/// `kParticleScale` of `AddPremiumStar`.
const SCALE: f32 = 0.5;
const MIN_DELTA: f32 = 4.0;
const MAX_DELTA: f32 = 50.0;
const LIFE_MIN: f32 = 2000.0;
const LIFE_RAND: f32 = 1000.0;
const APPEAR_MS: f32 = 200.0;
const FADE_OUT_MS: f32 = 150.0;
const BOUNDS_FACTOR: f32 = 1.6;
const DRIFT: f64 = 4.0;
const DRIFT_DIVISOR: f32 = 660.0;
const SPRITE_ALPHA: f32 = 200.0 / 255.0;
const FATNESS: f32 = 0.98;
const SOFT_SCALE: f32 = 0.66;
const ROUND: f64 = 0.8;
const SIZES: [f64; 3] = [3.0, 8.0, 7.0];
const GLYPH_SIZES: [f64; 3] = [8.0, 9.0, 10.0];
const DEGREES_PER_SECOND: [f32; 3] = [9.0, 7.2, 6.0];
/// The stars move some 3 px in a second.
const FRAME: Duration = Duration::from_millis(33);

fn scaled(value: f64) -> f32 {
    convert_scale_exact_f64(value, scale()) as f32
}

/// `Overshoot`.
fn overshoot(t: f32) -> f32 {
    let u = t - 1.0;
    u * u * 3.0f32.mul_add(u, 2.0) + 1.0
}

#[derive(Debug, Clone)]
struct Particle {
    age: f32,
    life: f32,
    angle: f32,
    /// From the middle, of the radius of the field.
    from: f32,
    alpha: f32,
    distance: f32,
    size: usize,
    /// Between the two colors.
    color: f32,
}

#[derive(Debug, Clone)]
struct Random(u64);

impl Random {
    /// `0.0..1.0`.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1_u64 << 24) as f32
    }

    fn particle(&mut self) -> Particle {
        Particle {
            age: 0.0,
            life: LIFE_MIN + LIFE_RAND * self.next(),
            angle: TAU * self.next(),
            from: self.next(),
            alpha: 0.5 + 0.5 * self.next(),
            distance: 0.0,
            size: ((self.next() * 3.0) as usize).min(2),
            color: self.next(),
        }
    }
}

/// The stars of one icon.
#[derive(Debug, Clone)]
struct StarParticles {
    random: Random,
    particles: Vec<Particle>,
    field_angle: [f32; 3],
    at: f64,
}

impl StarParticles {
    fn new(seed: u64, now: f64) -> Self {
        let mut random = Random(seed | 1);
        let drift = scaled(DRIFT) / DRIFT_DIVISOR;
        let particles = (0..COUNT)
            .map(|_| {
                let mut particle = random.particle();
                particle.age = particle.life * random.next();
                particle.distance = drift * particle.age;
                particle
            })
            .collect();
        Self {
            random,
            particles,
            field_angle: [0.0; 3],
            at: now,
        }
    }

    /// `StarParticles::tick`.
    fn tick(&mut self, now: f64, radius: f32) {
        let delta = (((now - self.at) * 1000.0) as f32).clamp(MIN_DELTA, MAX_DELTA);
        self.at = now;
        let step = scaled(DRIFT) * (delta / DRIFT_DIVISOR);
        for particle in &mut self.particles {
            particle.age += delta;
            particle.distance += step;
            if particle.age >= particle.life
                || particle.from * radius + particle.distance > radius * BOUNDS_FACTOR
            {
                *particle = self.random.particle();
            }
        }
        for (angle, speed) in self.field_angle.iter_mut().zip(DEGREES_PER_SECOND) {
            *angle = (*angle + (speed * delta / 1000.0).to_radians()) % TAU;
        }
    }
}

/// The three pictures of the stars, white: the color comes when they are drawn.
#[derive(Clone)]
struct Sprites([TextureHandle; 3]);

/// Paints the stars around `center` into a field `side` high, the first one with the colors
/// `from..=to`. With `glyph` the svg some of them have its form (`Glyph::Star`).
pub(super) fn paint(
    painter: &egui::Painter,
    center: Pos2,
    side: f32,
    (from, to): (Color32, Color32),
    glyph: Option<&str>,
) {
    let ctx = painter.ctx();
    let Some(Sprites(sprites)) = sprites(ctx, glyph) else {
        return;
    };
    let radius = side / 2.0;
    let id = egui::Id::unique(("tg_settings_star_particles", glyph.is_some()));
    let (now, focused) = ctx.input(|i| (i.time, i.focused));
    let mut stars = ctx
        .data(|d| d.get_temp::<StarParticles>(id))
        .unwrap_or_else(|| StarParticles::new(RandomState::new().build_hasher().finish(), now));
    // `isPaused() || anim::Disabled()`.
    if focused && !tg_ui::anim::disabled() {
        if stars.at < now {
            stars.tick(now, radius);
        }
        ctx.request_repaint_after(FRAME);
    } else {
        stars.at = now;
    }
    for particle in &stars.particles {
        let grown = overshoot((particle.age / APPEAR_MS).clamp(0.0, 1.0));
        let left = particle.life - particle.age;
        if grown <= 0.0 || left <= 0.0 {
            continue;
        }
        let fade = (left / FADE_OUT_MS).clamp(0.0, 1.0);
        let away = particle.from.mul_add(radius, particle.distance);
        let turned = particle.angle + stars.field_angle[particle.size];
        let at = center + Vec2::angled(turned) * away * SCALE;
        let sprite = &sprites[particle.size];
        let size = sprite.size_vec2() / sprite_ratio(ctx) * grown * SCALE;
        let color = from.lerp_to_gamma(to, particle.color);
        painter.image(
            sprite.id(),
            Rect::from_center_size(at, size),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            color.gamma_multiply(SPRITE_ALPHA * particle.alpha * fade),
        );
    }
    ctx.data_mut(|d| d.insert_temp(id, stars));
}

/// The pixels of a sprite in a point, two at least (`kMinSoftRatio`).
fn sprite_ratio(ctx: &egui::Context) -> f32 {
    ctx.pixels_per_point().ceil().max(2.0)
}

fn sprites(ctx: &egui::Context, glyph: Option<&str>) -> Option<Sprites> {
    let ratio = sprite_ratio(ctx);
    let key = (glyph.is_some(), ratio.to_bits(), scaled(100.0).to_bits());
    let id = egui::Id::unique(("tg_settings_star_sprites", key));
    if let Some(known) = ctx.data(|d| d.get_temp::<Option<Sprites>>(id)) {
        return known;
    }
    let sizes = if glyph.is_some() { GLYPH_SIZES } else { SIZES };
    let made: Option<Vec<TextureHandle>> = sizes
        .iter()
        .enumerate()
        .map(|(at, size)| {
            let side = (scaled(*size) * ratio).round().max(1.0);
            let image = match glyph {
                Some(svg) if at == 0 => glyph_sprite(svg, side, ratio),
                _ => star_sprite(side, ratio),
            }?;
            let name = format!("tg_settings_star_{key:?}_{at}");
            Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
        })
        .collect();
    let made = made
        .and_then(|list| <[TextureHandle; 3]>::try_from(list).ok())
        .map(Sprites);
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

fn sprite_pad(ratio: f32) -> f32 {
    (scaled(ROUND) * ratio).round() + ratio
}

/// `bakePath`: the star of four points, soft at its edges.
fn star_sprite(side: f32, ratio: f32) -> Option<egui::ColorImage> {
    use resvg::tiny_skia::{
        FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
        Stroke, Transform,
    };
    let pad = sprite_pad(ratio);
    let full = (side + 2.0 * pad) as u32;
    let half = side / 2.0;
    let mid = half * FATNESS;
    let mut path = PathBuilder::new();
    path.move_to(0.0, half);
    path.line_to(mid, mid);
    path.line_to(half, 0.0);
    path.line_to(side - mid, mid);
    path.line_to(side, half);
    path.line_to(side - mid, side - mid);
    path.line_to(half, side);
    path.line_to(mid, side - mid);
    path.close();
    let path = path.finish()?;
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(255, 255, 255, 255);
    let place = Transform::from_translate(pad, pad);
    let mut sharp = Pixmap::new(full, full)?;
    sharp.fill_path(&path, &paint, FillRule::Winding, place, None);
    let stroke = Stroke {
        width: scaled(ROUND) * ratio * 2.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    sharp.stroke_path(&path, &paint, &stroke, place, None);
    // Made smaller and large again.
    let small = (full as f32 * SOFT_SCALE).round().max(1.0);
    let resize = |from: &Pixmap, to: u32| {
        let mut result = Pixmap::new(to, to)?;
        let by = to as f32 / from.width() as f32;
        let quality = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        let scale = Transform::from_scale(by, by);
        result.draw_pixmap(0, 0, from.as_ref(), &quality, scale, None);
        Some(result)
    };
    let soft = resize(&resize(&sharp, small as u32)?, full)?;
    Some(egui::ColorImage::from_rgba_premultiplied(
        [full as usize; 2],
        soft.data(),
    ))
}

/// `bakeGlyph`: the star of the icon itself.
fn glyph_sprite(svg: &str, side: f32, ratio: f32) -> Option<egui::ColorImage> {
    let pad = sprite_pad(ratio) as usize;
    let star = super::widgets::rasterize_svg(svg, side as u32)?;
    let inner = star.size[0];
    let full = inner + 2 * pad;
    let mut image = egui::ColorImage::filled([full; 2], Color32::TRANSPARENT);
    for (y, row) in star.pixels.chunks(inner).enumerate() {
        let at = (y + pad) * full + pad;
        image.pixels[at..at + inner].copy_from_slice(row);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stars_stay_in_their_field_and_come_again() {
        let radius = 20.0;
        let mut stars = StarParticles::new(7, 0.0);
        assert_eq!(stars.particles.len(), COUNT);
        let first: Vec<f32> = stars.particles.iter().map(|star| star.life).collect();
        for frame in 1..300 {
            stars.tick(f64::from(frame) * 0.033, radius);
            for star in &stars.particles {
                assert!(star.age < star.life);
                assert!(star.from * radius + star.distance <= radius * BOUNDS_FACTOR);
            }
        }
        // Ten seconds are more than any of them lives.
        let now = stars.particles.iter().map(|star| star.life);
        assert!(now.zip(first).all(|(now, first)| now != first));
    }

    #[test]
    fn a_long_pause_moves_the_stars_by_one_step() {
        let mut stars = StarParticles::new(7, 0.0);
        let before = stars.particles[0].age;
        stars.particles[0].life = before + 1000.0;
        stars.tick(3600.0, 20.0);
        assert!((stars.particles[0].age - before - MAX_DELTA).abs() < 0.01);
    }

    #[test]
    fn the_pictures_of_the_stars_are_white_and_soft() {
        let image = star_sprite(16.0, 2.0).expect("a picture");
        let [width, height] = image.size;
        let middle = image.pixels[height / 2 * width + width / 2];
        assert!(middle.a() > 200, "{middle:?}");
        assert_eq!(image.pixels[0], Color32::TRANSPARENT);
        let soft = |pixel: &&Color32| (1..200).contains(&pixel.a());
        assert!(image.pixels.iter().filter(soft).count() > 8);
    }
}
