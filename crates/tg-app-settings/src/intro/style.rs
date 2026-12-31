//! Layout constants, colors, animations, and Rustgram icon rasterization for Intro.
//!
//! Port origin: `Telegram/SourceFiles/intro/intro.style`,
//! `Telegram/SourceFiles/intro/intro_step.cpp`,
//! `Telegram/SourceFiles/ui/effects/shake_animation.cpp`,
//! `Telegram/lib_ui/ui/basic.style`, and `resources/colors.palette`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::epaint::Mesh;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Color32, ColorImage, Pos2, Rect, Response, TextureHandle, TextureOptions, Ui, UiBuilder,
    Vec2, WidgetInfo,
};
use resvg::{tiny_skia, usvg};
use tg_ui::icons::paint_style_icon;
use tg_ui::style::{
    FlatLabelStyle, InputFieldStyle, LinkButtonStyle, RoundButtonStyle, px, resolve_color,
};
use tg_ui::tg_style::structs::{
    FlatLabel, InputField as InputFieldSt, RoundButton as RoundButtonSt,
};
use tg_ui::tg_style::types::Pixels;
use tg_ui::tg_style::{DefaultPaletteResolver, st};
use tg_ui::theme::Colors as _;
use tg_ui::widgets::buttons::{LinkButton, RoundButton};
use tg_ui::widgets::input_field::InputField;

use tg_app_core::stand_in::theme::Palette;

/// Maximum QR image logical size (`st::introQrMaxSize`).
pub const INTRO_QR_MAX_SIZE: u32 = st::intro_qr_max_size.raw() as u32;
/// Center logo badge diameter on the QR image (`st::introQrCenterSize`).
pub const INTRO_QR_CENTER_SIZE: u32 = st::intro_qr_center_size.raw() as u32;
/// Horizontal shake amplitude in pixels (`st::shakeShift`).
pub const SHAKE_SHIFT: f32 = st::shake_shift.raw() as f32;
/// Horizontal shake total duration in milliseconds (`st::shakeDuration`).
pub const SHAKE_DURATION_MS: u64 = st::shake_duration as u64;

/// Where a step puts its controls: `Step::contentLeft` and `Step::contentTop`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepPlace {
    /// The whole page of the login.
    pub page: Rect,
    left: f32,
    top: f32,
}

impl StepPlace {
    /// The place in `page`; `slide` moves the step sideways while it comes in.
    #[must_use]
    pub fn new(page: Rect, has_cover: bool, slide: f32) -> Self {
        let mut top = ((page.height() - px(st::intro_height)) / 2.0)
            .floor()
            .max(px(st::intro_step_top_min));
        if has_cover {
            let height_full = top + px(st::intro_next_top) + px(st::intro_content_top_add);
            let min_height = px(st::window_min_height);
            let hidden = (height_full - min_height) / (px(st::intro_step_height_full) - min_height);
            top += ((1.0 - hidden.clamp(0.0, 1.0)) * px(st::intro_content_top_add)).round();
        }
        let page = page.translate(Vec2::new(slide, 0.0));
        let left = ((page.width() - px(st::intro_next_button.width)) / 2.0).floor();
        Self {
            page,
            left: (page.left() + left).round(),
            top: (page.top() + top).round(),
        }
    }

    /// The left edge of the fields and of the button, `top` below the top of the step.
    #[must_use]
    pub fn field(&self, top: Pixels) -> Pos2 {
        Pos2::new(self.left, self.top + px(top))
    }

    /// The left edge of the labels and links (`contentLeft() + st::buttonRadius`).
    #[must_use]
    pub fn label(&self, top: Pixels) -> Pos2 {
        self.field(top) + Vec2::new(px(st::button_radius), 0.0)
    }

    /// The middle of the page, `top` below the top of the step.
    #[must_use]
    pub fn center(&self, top: Pixels) -> Pos2 {
        Pos2::new(self.page.center().x.round(), self.top + px(top))
    }
}

/// Embedded GPL-compatible Rustgram icon SVG (`assets/icon.svg`).
pub const TGFORK_ICON_SVG: &[u8] = include_bytes!("../../../../assets/icon.svg");

/// Computes tdesktop's 6-segment horizontal shake shift for normalized `progress` in `0.0..=1.0`.
///
/// Port of `Ui::DefaultShakeCallback` in `Telegram/SourceFiles/ui/effects/shake_animation.cpp`.
#[must_use]
pub fn shake_offset_at(progress: f32) -> f32 {
    const SHIFT_PROGRESS: f32 = 6.0;
    const SEGMENTS_COUNT: i32 = 5;

    let value = progress.clamp(0.0, 1.0);
    let full_progress = value * SHIFT_PROGRESS;
    let segment = (full_progress.floor() as i32).clamp(0, SEGMENTS_COUNT);
    let part = full_progress - segment as f32;
    let from = match segment {
        0 => 0.0,
        1 | 3 | 5 => 1.0,
        _ => -1.0,
    };
    let to = match segment {
        0 | 2 | 4 => 1.0,
        1 | 3 => -1.0,
        _ => 0.0,
    };
    let shift = from * (1.0 - part) + to * part;
    (shift * SHAKE_SHIFT).round()
}

/// Stateful horizontal error shake animation (`st::shakeDuration = 300ms`).
#[derive(Debug, Default, Clone)]
pub struct ShakeAnimation {
    started_at: Option<Instant>,
}

impl ShakeAnimation {
    /// Starts (or restarts) the 300ms shake animation from `now`.
    pub fn trigger(&mut self, now: Instant) {
        self.started_at = Some(now);
    }

    /// Stops any active shake animation immediately.
    pub fn stop(&mut self) {
        self.started_at = None;
    }

    /// Returns `true` if the animation is still active at `now`.
    #[must_use]
    pub fn is_animating(&self, now: Instant) -> bool {
        self.started_at.is_some_and(|start| {
            now.saturating_duration_since(start) < Duration::from_millis(SHAKE_DURATION_MS)
        })
    }

    /// Evaluates the current pixel shift and clears the animation once completed.
    pub fn offset(&mut self, now: Instant) -> f32 {
        let Some(start) = self.started_at else {
            return 0.0;
        };
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        let total = Duration::from_millis(SHAKE_DURATION_MS).as_secs_f32();
        if elapsed >= total {
            self.started_at = None;
            0.0
        } else {
            shake_offset_at(elapsed / total)
        }
    }
}

/// Smooth reveal/hide transition for the top welcome cover (`_coverShownAnimation` in `intro_widget.cpp`).
#[derive(Debug, Clone)]
pub struct CoverTransition {
    showing: bool,
    started_at: Instant,
    duration: Duration,
}

impl CoverTransition {
    /// Starts a cover transition (`showing = true` reveals the cover, `false` slides it out).
    #[must_use]
    pub fn start(showing: bool, now: Instant) -> Self {
        Self {
            showing,
            started_at: now,
            duration: Duration::from_millis(st::intro_cover_duration as u64),
        }
    }

    /// Returns the cover visibility fraction (`0.0` hidden .. `1.0` fully visible).
    #[must_use]
    pub fn visibility(&self, now: Instant) -> f32 {
        let raw = (now.saturating_duration_since(self.started_at).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0.0, 1.0);
        if self.showing {
            // easeOutCirc: sqrt(1 - (t - 1)^2)
            let shifted = raw - 1.0;
            (1.0 - shifted * shifted).max(0.0).sqrt()
        } else {
            // linear hide (matching `intro_step.cpp:340`)
            1.0 - raw
        }
    }

    /// Returns `true` once the transition has finished.
    #[must_use]
    pub fn is_finished(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) >= self.duration
    }
}

/// Rasterizes `assets/icon.svg` to a square `size x size` straight-alpha RGBA buffer using `resvg`.
///
/// Never uses Telegram's paper-plane trademark; renders Rustgram's own GPL-clean icon.
#[must_use]
pub fn render_tgfork_icon_rgba(size: u32) -> Vec<u8> {
    let size = size.clamp(16, 512);
    let mut options = usvg::Options::default();
    {
        let db = options.fontdb_mut();
        db.load_system_fonts();
        for family in [
            "Segoe UI",
            "Arial",
            "Liberation Sans",
            "DejaVu Sans",
            "Noto Sans",
        ] {
            if db.faces().any(|f| {
                f.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(family))
            }) {
                db.set_sans_serif_family(family);
                break;
            }
        }
    }

    if let Ok(tree) = usvg::Tree::from_data(TGFORK_ICON_SVG, &options)
        && let Some(mut pixmap) = tiny_skia::Pixmap::new(size, size)
    {
        let tree_size = tree.size();
        let sx = size as f32 / tree_size.width().max(1.0);
        let sy = size as f32 / tree_size.height().max(1.0);
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(sx, sy),
            &mut pixmap.as_mut(),
        );

        let mut straight = Vec::with_capacity((size * size * 4) as usize);
        for px in pixmap.pixels() {
            let c = px.demultiply();
            straight.push(c.red());
            straight.push(c.green());
            straight.push(c.blue());
            straight.push(c.alpha());
        }
        return straight;
    }

    // Pure-geometric fallback if system font DB is unavailable in a minimal container.
    let mut fallback = vec![0u8; (size * size * 4) as usize];
    let r = (size as f32) * 0.22;
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let dx = (x as f32 - r).max(0.0).min((size as f32 - 1.0) - 2.0 * r);
            let dy = (y as f32 - r).max(0.0).min((size as f32 - 1.0) - 2.0 * r);
            let cx = x as f32 - (r + dx);
            let cy = y as f32 - (r + dy);
            if cx * cx + cy * cy <= r * r {
                fallback[idx] = 0x08;
                fallback[idx + 1] = 0x91;
                fallback[idx + 2] = 0xB2;
                fallback[idx + 3] = 0xFF;
            }
        }
    }
    fallback
}

/// Cache of `resvg`-rasterized Rustgram icons uploaded as `egui::TextureHandle`s.
#[derive(Default)]
pub struct TgforkIconCache {
    textures: HashMap<u32, TextureHandle>,
    raw_rgba: HashMap<u32, Vec<u8>>,
}

impl std::fmt::Debug for TgforkIconCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TgforkIconCache")
            .field("cached_sizes", &self.textures.len())
            .finish()
    }
}

impl TgforkIconCache {
    /// Returns cached straight-alpha RGBA bytes for `assets/icon.svg` at `size x size`.
    pub fn rgba(&mut self, size: u32) -> &[u8] {
        self.raw_rgba
            .entry(size)
            .or_insert_with(|| render_tgfork_icon_rgba(size))
    }

    /// Returns (or creates) an `egui::TextureHandle` for `assets/icon.svg` at `size x size`.
    pub fn texture(&mut self, ctx: &egui::Context, size: u32) -> TextureHandle {
        if let Some(tex) = self.textures.get(&size) {
            return tex.clone();
        }
        let rgba = self.rgba(size).to_vec();
        let img = ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &rgba);
        let tex = ctx.load_texture(
            format!("rustgram_intro_icon_{size}"),
            img,
            TextureOptions::LINEAR,
        );
        self.textures.insert(size, tex.clone());
        tex
    }
}

/// Paints the top gradient welcome cover (`Step::paintCover` in `intro_step.cpp`) with the
/// Rustgram icon instead of Telegram's paper-plane trademark.
pub fn paint_intro_cover(
    ui: &Ui,
    page: Rect,
    cover_visibility: f32,
    icon_cache: &mut TgforkIconCache,
    palette: &Palette,
) {
    let full_height = px(st::intro_cover_height);
    let shown = cover_visibility.clamp(0.0, 1.0);
    let top = (-full_height * (1.0 - shown)).round();
    let height = top + full_height;
    if height <= 0.0 {
        return;
    }
    let cover = Rect::from_min_size(page.min, Vec2::new(page.width(), height));
    let painter = ui.painter_at(cover);

    // The gradient keeps its full height and moves up with the cover.
    let gradient = Rect::from_min_size(
        Pos2::new(page.left(), page.top() + top),
        Vec2::new(page.width(), full_height),
    );
    let (from, to) = (
        palette.color("introCoverTopBg"),
        palette.color("introCoverBottomBg"),
    );
    let mut mesh = Mesh::default();
    mesh.colored_vertex(gradient.left_top(), from);
    mesh.colored_vertex(gradient.right_top(), from);
    mesh.colored_vertex(gradient.right_bottom(), to);
    mesh.colored_vertex(gradient.left_bottom(), to);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));

    let icon_size = |icon: tg_ui::tg_style::Icon| {
        icon.scaled_size().map_or(Vec2::ZERO, |size| {
            Vec2::new(size.width as f32, size.height as f32)
        })
    };
    let left_size = icon_size(st::intro_cover_left);
    let right_size = icon_size(st::intro_cover_right);
    let (mut left, mut right) = (0.0, 0.0);
    let max_width = px(st::intro_cover_max_width);
    if page.width() < max_width {
        let min_skip = px(st::intro_cover_icons_min_skip);
        let max_skip = max_width - left_size.x - right_size.x;
        let step_width = px(st::intro_step_width);
        let skip = min_skip
            + ((max_skip - min_skip) * (page.width() - step_width) / (max_width - step_width))
                .trunc();
        let outside = skip + left_size.x + right_size.x - page.width();
        left = (-outside / 2.0).trunc();
        right = -outside - left;
    }
    if top < 0.0 {
        let shown = height / full_height;
        left = (shown * (left + left_size.x)).round() - left_size.x;
        right = (shown * (right + right_size.x)).round() - right_size.x;
    }
    let color = palette.color("introCoverIconsFg");
    let pictures = [
        (st::intro_cover_left, cover.left() + left, left_size),
        (
            st::intro_cover_right,
            cover.right() - right - right_size.x,
            right_size,
        ),
    ];
    for (icon, x, size) in pictures {
        let rect = Rect::from_min_size(Pos2::new(x, cover.bottom() - size.y), size);
        paint_style_icon(&painter, rect, icon, &DefaultPaletteResolver, Some(color));
    }

    // Our icon where the plane is; as high as the plane.
    let plane = icon_size(st::intro_cover_icon);
    let center = Pos2::new(
        page.center().x.round(),
        page.top() + top + px(st::intro_cover_icon_top) + (plane.y / 2.0).round(),
    );
    let texture = icon_cache.texture(ui.ctx(), 184);
    painter.image(
        texture.id(),
        Rect::from_center_size(center, Vec2::splat(92.0)),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// How [`step_label`] reads its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSide {
    /// The place is the top left corner.
    Left,
    /// The place is the middle of the top edge.
    Center,
}

/// Stands on both sides of a semibold part of a label. Not the `**` of the language file: a hidden
/// address like `m***@example.org` has them too.
const BOLD_MARK: &str = "\u{1}";

/// The text of the language file with its `**bold**` parts for [`step_label`] (`tr::rich`).
pub fn rich_step_text(text: &str) -> String {
    text.replace("**", BOLD_MARK)
}

/// A `FlatLabel` of a step; parts marked by [`rich_step_text`] are semibold.
pub fn step_label(
    ui: &mut Ui,
    place: Pos2,
    side: LabelSide,
    max_width: f32,
    text: &str,
    style: &FlatLabel,
    palette: &Palette,
) -> Rect {
    let color = resolve_color(style.text_fg, palette);
    colored_step_label(ui, place, side, max_width, text, style, color, palette)
}

/// [`step_label`] in its own color.
#[allow(clippy::too_many_arguments)]
pub fn colored_step_label(
    ui: &mut Ui,
    place: Pos2,
    side: LabelSide,
    max_width: f32,
    text: &str,
    style: &FlatLabel,
    color: Color32,
    palette: &Palette,
) -> Rect {
    let label = FlatLabelStyle::from_tg(style, palette);
    let normal = TextFormat {
        font_id: label.style.font.font_id(),
        color,
        line_height: (label.style.line_height > 0.0).then_some(label.style.line_height),
        ..Default::default()
    };
    let bold = TextFormat {
        font_id: tg_ui::style::FontSpec::semibold(label.style.font.size).font_id(),
        ..normal.clone()
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width;
    if side == LabelSide::Center {
        job.halign = Align::Center;
    }
    for (index, part) in text.split(BOLD_MARK).enumerate() {
        let format = if index % 2 == 1 { &bold } else { &normal };
        job.append(part, 0.0, format.clone());
    }
    let galley = ui.painter().layout_job(job);
    let rect = galley.rect.translate(place.to_vec2());
    let name = text.replace(BOLD_MARK, "");
    let response = ui.interact(
        rect,
        ui.scope_id().with(("step_label", &name)),
        egui::Sense::hover(),
    );
    response.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Label, true, name.clone()));
    ui.painter().galley(place, galley, color);
    rect
}

/// The title and the description of a step without a cover (`Step::updateLabelsPosition`).
pub fn show_step_head(
    ui: &mut Ui,
    place: &StepPlace,
    title: &str,
    description: &str,
    palette: &Palette,
) {
    step_label(
        ui,
        place.label(st::intro_title_top),
        LabelSide::Left,
        place.page.width(),
        title,
        &st::intro_title,
        palette,
    );
    step_label(
        ui,
        place.label(st::intro_description_top),
        LabelSide::Left,
        px(st::intro_description.min_width),
        description,
        &st::intro_description,
        palette,
    );
}

/// The error of a step at `place`.
pub fn step_error(ui: &mut Ui, place: Pos2, side: LabelSide, text: &str, palette: &Palette) {
    if text.is_empty() {
        return;
    }
    let width = match side {
        LabelSide::Left => px(st::intro_next_button.width),
        LabelSide::Center => ui.max_rect().width(),
    };
    step_label(ui, place, side, width, text, &st::intro_error, palette);
}

/// A round button whose left top corner is at `place`.
pub fn step_button(
    ui: &mut Ui,
    place: Pos2,
    label: &str,
    style: &RoundButtonSt,
    is_uppercase: bool,
    palette: &Palette,
) -> Response {
    let style = RoundButtonStyle::from_tg(style, palette);
    let size = Vec2::new(ui.max_rect().width(), style.height);
    let rect = Rect::from_min_size(place, size);
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        RoundButton::new(label, style)
            .uppercase(is_uppercase)
            .show(ui)
    })
    .inner
}

/// The width of a round button with this text.
#[must_use]
pub fn step_button_width(
    ui: &Ui,
    label: &str,
    style: &RoundButtonSt,
    is_uppercase: bool,
    palette: &Palette,
) -> f32 {
    let style = RoundButtonStyle::from_tg(style, palette);
    let label = if is_uppercase {
        label.to_uppercase()
    } else {
        label.to_owned()
    };
    let font = style.style.font.font_id();
    let text = ui.painter().layout_no_wrap(label, font, style.text_fg);
    tg_ui::widgets::buttons::compute_round_button_width(text.size().x, &style, None)
}

/// The main button of the step (`Intro::Widget::_next`).
pub fn next_button(ui: &mut Ui, place: &StepPlace, label: &str, palette: &Palette) -> Response {
    let corner = place.field(st::intro_next_top);
    step_button(ui, corner, label, &st::intro_next_button, false, palette)
}

/// A link of a step (`st::introLink`) at `place`.
pub fn step_link(
    ui: &mut Ui,
    place: Pos2,
    side: LabelSide,
    label: &str,
    palette: &Palette,
) -> Response {
    let style = LinkButtonStyle::from_tg(&st::intro_link, palette);
    let font = style.font.font_id();
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, style.color);
    let left = match side {
        LabelSide::Left => place.x,
        LabelSide::Center => (place.x - text.size().x / 2.0).round(),
    };
    let rect = Rect::from_min_size(Pos2::new(left, place.y), text.size());
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        LinkButton::new(label, style).show(ui)
    })
    .inner
}

/// A link in a row of a box.
pub fn link_button(ui: &mut Ui, label: &str, palette: &Palette) -> Response {
    LinkButton::new(label, LinkButtonStyle::from_tg(&st::intro_link, palette)).show(ui)
}

/// A field of a step with its left top corner at `place`.
pub struct StepField<'a> {
    /// Names the field between frames.
    pub id: &'a str,
    /// What the person typed.
    pub value: &'a mut String,
    /// The hint that floats above the text.
    pub placeholder: &'a str,
    /// The style of the field.
    pub style: &'a InputFieldSt,
    /// Whether the text is hidden.
    pub is_password: bool,
    /// Whether the line is red.
    pub has_error: bool,
}

impl StepField<'_> {
    /// Shows the field, `shake` to the side of `place`.
    pub fn show(self, ui: &mut Ui, place: Pos2, shake: f32, palette: &Palette) -> Response {
        let style = InputFieldStyle::from_tg(self.style, palette);
        let width = px(self.style.width);
        let rect = Rect::from_min_size(
            place + Vec2::new(shake, 0.0),
            Vec2::new(width, px(self.style.height_min)),
        );
        ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(self.id), |ui| {
            InputField::single_line(self.id, self.value, self.placeholder, style)
                .password(self.is_password)
                .error(self.has_error)
                .width(width)
                .show(ui)
        })
        .inner
    }
}
