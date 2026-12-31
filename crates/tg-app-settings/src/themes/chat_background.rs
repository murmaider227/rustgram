//! Chat background renderer, procedural GPL-safe pattern masks, and `history/` integration API.
//!
//! Port of `Telegram/SourceFiles/window/themes/window_theme.cpp` (`ChatBackground`)
//! and `Telegram/SourceFiles/ui/chat/chat_theme.cpp`.
//!
//! # Integration contract for `history/`
//!
//! `history/` does not need to know how wallpapers, gradients, patterns, blur, or motion
//! are rendered. Obtain a mutable reference to [`ChatBackground`] (or use the context-local
//! shared handle [`active_chat_background`]) and call [`ChatBackground::paint`]:
//!
//! ```ignore
//! use crate::themes::ChatBackground;
//!
//! // Inside history canvas painting:
//! chat_background.paint(ui, canvas_rect, Some(peer_id));
//! ```
//!
//! When a message is sent or received in a chat with motion enabled, call
//! [`ChatBackground::trigger_motion_step`] to advance the complex 4-color gradient phase
//! smoothly just like Telegram Desktop.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};

use egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Pos2, Rect, TextureHandle, TextureOptions, Ui,
};
use image::{Rgba, RgbaImage};
use tg_theme::svg_pattern::{
    PatternTileMode, SvgPatternError, TGV_MAX_DECOMPRESSED_BYTES,
    composite_pattern_on_gradient_opaque, decode_svg_or_tgv_bytes, is_gzip_bytes, is_svg_bytes,
    rasterize_svg_pattern_mask, rasterize_tgv_pattern_mask, render_tiled_pattern_wallpaper,
    tile_pattern_mask,
};
use tg_theme::{
    ADJUSTABLE_COLOR_KEYS, BACKGROUND_PIXEL_LIMIT, Color, DEFAULT_BACKGROUND_COLOR, Palette,
    ThemeError, WallPaper, WallPaperFlags, compose_pattern_on_gradient,
    compute_chat_background_rects, compute_real_progress, compute_real_rotation,
    count_average_color_image, count_average_color_slice, dither_image, generate_background_image,
    generate_gradient, prepare_blurred_background, prepare_image_for_tiled,
    preprocess_background_image, theme_adjusted_color,
};
use tg_ui::tg_style::st;
use tg_ui::theme::theme_color_to_egui;

/// Default render dimension for cached gradient/pattern chat background textures.
const DEFAULT_RENDER_SIZE: u32 = 384;
/// Dimension of procedurally generated tileable pattern masks.
const PATTERN_MASK_SIZE: u32 = 256;
/// Width / height of Telegram's pattern wallpapers (the 1440x2960 `.tgv` canvas).
const PATTERN_ASPECT: f32 = 1440.0 / 2960.0;
/// Largest side a full-size pattern wallpaper texture is rendered at.
const MAX_PATTERN_RENDER_SIDE: f32 = 2048.0;
/// Most GPU textures [`ChatBackground`] keeps (least recently used are dropped first).
const MAX_CACHED_TEXTURES: usize = 24;
/// Most photos and area-sized pattern textures kept among [`MAX_CACHED_TEXTURES`] (each can be
/// 2048 px and more).
const MAX_CACHED_SIZED_TEXTURES: usize = 6;
/// Night-mode default chat background (`night.tdesktop-theme` ships a 1x1 `#0e1621`).
const NIGHT_DEFAULT_BACKGROUND: Color = Color::rgb(0x0e, 0x16, 0x21);

/// tdesktop's default "Classic" pattern (`Telegram/Resources/art/background.tgv`, GPL-3.0).
const CLASSIC_PATTERN_TGV: &[u8] = include_bytes!("assets/background.tgv");

/// Shared bytes of the Classic pattern (one allocation for every default config).
fn classic_pattern_bytes() -> Arc<Vec<u8>> {
    static BYTES: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
    Arc::clone(BYTES.get_or_init(|| Arc::new(CLASSIC_PATTERN_TGV.to_vec())))
}

/// Procedural GPL-safe pattern mask styles composited over chat gradients.
///
/// Every pattern is generated algorithmically as a black-on-transparent `RgbaImage` mask
/// compatible with [`tg_theme::compose_pattern_on_gradient`] (both positive soft-light
/// intensity and negative dark-mode inverted mask intensity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PatternKind {
    /// No pattern overlay.
    None,
    /// Telegram-inspired geometric doodle motifs (stars, paper planes, moons, diamonds, bubbles).
    #[default]
    Doodles,
    /// Flowing diagonal wave ribbons.
    Waves,
    /// Subtle honeycomb hexagonal lattice.
    Hexagons,
    /// Botanical leaf & petal silhouettes.
    Botanical,
    /// Minimalist constellation dots and fine rings.
    Constellation,
}

impl PatternKind {
    /// All selectable non-empty pattern kinds.
    pub const ALL: &'static [Self] = &[
        Self::Doodles,
        Self::Waves,
        Self::Hexagons,
        Self::Botanical,
        Self::Constellation,
    ];

    /// Human-readable label for UI selectors.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Doodles => "Doodles",
            Self::Waves => "Waves",
            Self::Hexagons => "Hexagons",
            Self::Botanical => "Botanical",
            Self::Constellation => "Constellation",
        }
    }

    /// Stable slug identifier used in wallpaper metadata and caching.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Doodles => "doodles",
            Self::Waves => "waves",
            Self::Hexagons => "hexagons",
            Self::Botanical => "botanical",
            Self::Constellation => "constellation",
        }
    }

    /// Resolves a pattern kind from a wallpaper slug or emoji hint.
    #[must_use]
    pub fn from_slug(slug: &str) -> Self {
        let lower = slug.to_ascii_lowercase();
        if lower.contains("wave") || lower.contains("ocean") || lower.contains("aqua") {
            Self::Waves
        } else if lower.contains("hex") || lower.contains("tech") || lower.contains("grid") {
            Self::Hexagons
        } else if lower.contains("botan") || lower.contains("leaf") || lower.contains("meadow") {
            Self::Botanical
        } else if lower.contains("star")
            || lower.contains("night")
            || lower.contains("constel")
            || lower.contains("astro")
        {
            Self::Constellation
        } else if lower == "none" {
            Self::None
        } else {
            Self::Doodles
        }
    }
}

/// Complete configuration for one chat background (global or per-peer override).
#[derive(Debug, Clone)]
pub struct BackgroundConfig {
    /// Core `tg-theme` wallpaper descriptor (colors, rotation, intensity, blurred, flags, slug).
    pub wallpaper: WallPaper,
    /// Procedural pattern mask fallback to overlay when `wallpaper.is_pattern()` is true and
    /// [`Self::pattern_bytes`] is `None`.
    pub pattern: PatternKind,
    /// Optional raw SVG or gzipped `.tgv` vector pattern wallpaper bytes (WP-45 rasterizer).
    ///
    /// When present and `wallpaper.is_pattern()` is `true`, [`ChatBackground`] rasterizes and
    /// composites this vector pattern via `tg_theme::svg_pattern` instead of procedural
    /// [`PatternKind`].
    pub pattern_bytes: Option<Arc<Vec<u8>>>,
    /// Optional custom image loaded from disk or bundled inside a `.tdesktop-theme`.
    pub custom_image: Option<Arc<RgbaImage>>,
    /// The drawn mask of a pattern (alpha is the pattern), for a wallpaper that was read from
    /// `tdata`: Telegram Desktop stores the drawn picture there, not the vector file.
    pub pattern_image: Option<Arc<RgbaImage>>,
    /// Whether image/pattern rendering tiles across the viewport.
    pub tiled: bool,
    /// Whether smooth complex-gradient motion animation is enabled.
    pub motion: bool,
    /// Dark-mode dimming percentage (`0..=100`, applied when rendering image wallpapers in dark mode).
    pub dark_dimming: u8,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self::classic_meadow()
    }
}

/// Size of the drawn pattern that goes to `tdata`: the page of Telegram's pattern files.
const SAVED_PATTERN_SIZE: (u32, u32) = (1440, 2960);

impl BackgroundConfig {
    /// The background of the theme, whatever theme is applied (`Data::ThemeWallPaper`).
    #[must_use]
    pub fn of_theme() -> Self {
        Self {
            wallpaper: WallPaper::theme(),
            pattern_bytes: None,
            pattern: PatternKind::None,
            tiled: false,
            ..Self::classic_meadow()
        }
    }

    /// The picture a theme file brings along. The one-pixel pictures of the built-in themes are
    /// plain colours.
    #[must_use]
    pub fn from_theme_image(image: RgbaImage, tiled: bool) -> Self {
        let mono = tg_theme::calculate_image_mono_color(&image);
        let mut config = match mono {
            Some(color) => Self::solid(color),
            None => Self::from_image(image, tiled, false),
        };
        config.wallpaper = WallPaper {
            background_colors: config.wallpaper.background_colors,
            ..WallPaper::theme()
        };
        config.dark_dimming = 0;
        config
    }

    /// A wallpaper read from `tdata` (`Local::readBackground`, `ChatBackground::set`).
    #[must_use]
    pub fn from_saved(paper: WallPaper, image: Option<RgbaImage>, tiled: bool) -> Self {
        if paper.is_theme() {
            return Self::of_theme();
        }
        if paper.is_default_wallpaper()
            || paper.is_legacy1_default()
            || (image.is_none() && paper.background_colors.is_empty())
        {
            return Self::classic_meadow();
        }
        let motion = paper.background_colors.len() >= 3;
        match image {
            Some(mask) if paper.is_pattern() => Self {
                wallpaper: paper,
                pattern: PatternKind::None,
                pattern_bytes: None,
                custom_image: None,
                // Not wider than 40 to 1: the mask is blown up to the height of the window.
                pattern_image: Some(Arc::new(preprocess_background_image(&mask))),
                tiled: true,
                motion,
                dark_dimming: 0,
            },
            Some(image) => {
                let usual = Self::from_image(image, tiled, paper.blurred);
                Self {
                    dark_dimming: match paper.intensity {
                        saved @ -100..=0 => saved.unsigned_abs() as u8,
                        _ => usual.dark_dimming,
                    },
                    wallpaper: paper,
                    ..usual
                }
            }
            None => Self {
                wallpaper: paper,
                pattern: PatternKind::None,
                pattern_bytes: None,
                custom_image: None,
                pattern_image: None,
                tiled: false,
                motion,
                dark_dimming: 0,
            },
        }
    }

    /// The description that goes to `tdata`. Telegram Desktop has no place for the dimming of a
    /// photo there; the strength of the pattern, which a photo does not have, takes it, below zero
    /// to tell it from Telegram Desktop's value.
    #[must_use]
    pub fn paper_to_save(&self) -> WallPaper {
        let mut paper = self.wallpaper.clone();
        if self.custom_image.is_some() && !paper.is_pattern() && !paper.is_theme() {
            paper.intensity = -i32::from(self.dark_dimming.min(100));
        }
        paper
    }

    /// The picture that goes to `tdata` with this wallpaper: the photo, or the drawn pattern.
    #[must_use]
    pub fn image_to_save(&self) -> Option<RgbaImage> {
        let paper = &self.wallpaper;
        if paper.is_theme() || paper.is_default_wallpaper() {
            return None;
        }
        if let Some(image) = &self.custom_image {
            return Some((**image).clone());
        }
        if !paper.is_pattern() {
            return None;
        }
        if let Some(mask) = &self.pattern_image {
            return Some((**mask).clone());
        }
        let (width, height) = SAVED_PATTERN_SIZE;
        if let Some(bytes) = self.pattern_bytes.as_ref().filter(|b| !b.is_empty()) {
            return rasterize_svg_pattern_mask(bytes, Some(SAVED_PATTERN_SIZE)).ok();
        }
        (self.pattern != PatternKind::None).then(|| {
            let tile = generate_pattern_mask(self.pattern, PATTERN_MASK_SIZE * 2);
            tile_pattern_mask(&tile, width, height, PatternTileMode::Repeat)
        })
    }

    /// Telegram's default "Classic" wallpaper: tdesktop's `background.tgv` doodle pattern over
    /// the 4-color green-yellow gradient (`Data::DefaultWallPaper`, intensity 50).
    #[must_use]
    pub fn classic_meadow() -> Self {
        Self {
            wallpaper: WallPaper::construct_default(),
            pattern: PatternKind::Doodles,
            pattern_bytes: Some(classic_pattern_bytes()),
            custom_image: None,
            pattern_image: None,
            tiled: true,
            motion: false,
            dark_dimming: 0,
        }
    }

    /// Telegram-style dark starry gradient wallpaper suited for Night mode.
    #[must_use]
    pub fn night_aurora() -> Self {
        let mut wp = WallPaper::custom()
            .with_background_colors(vec![
                Color::rgb(0x13, 0x20, 0x33),
                Color::rgb(0x1E, 0x3B, 0x52),
                Color::rgb(0x18, 0x26, 0x3A),
                Color::rgb(0x28, 0x37, 0x54),
            ])
            .with_pattern_intensity(-42);
        wp.flags = WallPaperFlags::PATTERN.union(WallPaperFlags::DARK);
        wp.slug = "night_aurora".to_owned();
        Self {
            wallpaper: wp,
            pattern: PatternKind::Constellation,
            pattern_bytes: None,
            custom_image: None,
            pattern_image: None,
            tiled: true,
            motion: true,
            dark_dimming: 0,
        }
    }

    /// Creates a solid-color background configuration.
    #[must_use]
    pub fn solid(color: Color) -> Self {
        let mut wp = WallPaper::custom().with_background_colors(vec![color]);
        wp.slug = color.to_rgb_hex();
        Self {
            wallpaper: wp,
            pattern: PatternKind::None,
            pattern_bytes: None,
            custom_image: None,
            pattern_image: None,
            tiled: false,
            motion: false,
            dark_dimming: 0,
        }
    }

    /// Creates a 2-to-4-color gradient background configuration with optional pattern.
    #[must_use]
    pub fn gradient(
        colors: Vec<Color>,
        rotation: i32,
        pattern: PatternKind,
        intensity: i32,
        motion: bool,
    ) -> Self {
        let mut wp = WallPaper::custom()
            .with_background_colors(colors)
            .with_pattern_intensity(intensity.clamp(-100, 100));
        wp.rotation = (rotation.rem_euclid(360) / 45) * 45;
        if pattern != PatternKind::None {
            wp.flags = wp.flags.union(WallPaperFlags::PATTERN);
        }
        Self {
            wallpaper: wp,
            pattern,
            pattern_bytes: None,
            custom_image: None,
            pattern_image: None,
            tiled: pattern != PatternKind::None,
            motion,
            dark_dimming: 0,
        }
    }

    /// Creates a vector SVG or gzipped `.tgv` pattern wallpaper configuration backed by
    /// `tg_theme::svg_pattern` (no procedural [`PatternKind`] fallback).
    pub fn from_svg_pattern(
        mut wallpaper: WallPaper,
        svg_or_tgv_bytes: Vec<u8>,
        motion: bool,
    ) -> Result<Self, SvgPatternError> {
        let _ = decode_svg_or_tgv_bytes(&svg_or_tgv_bytes, TGV_MAX_DECOMPRESSED_BYTES)?;
        wallpaper.flags = wallpaper.flags.union(WallPaperFlags::PATTERN);
        wallpaper.intensity = wallpaper.intensity.clamp(-100, 100);
        if wallpaper.background_colors.is_empty() {
            wallpaper.background_colors = WallPaper::construct_default().background_colors;
        }
        Ok(Self {
            wallpaper,
            pattern: PatternKind::None,
            pattern_bytes: Some(Arc::new(svg_or_tgv_bytes)),
            custom_image: None,
            pattern_image: None,
            tiled: true,
            motion,
            dark_dimming: 0,
        })
    }

    /// Attaches raw SVG or gzipped `.tgv` pattern wallpaper bytes to this configuration,
    /// setting `WallPaperFlags::PATTERN` and disabling procedural fallback.
    #[must_use]
    pub fn with_pattern_bytes(mut self, svg_or_tgv_bytes: Vec<u8>) -> Self {
        self.wallpaper.flags = self.wallpaper.flags.union(WallPaperFlags::PATTERN);
        self.pattern = PatternKind::None;
        self.pattern_bytes = Some(Arc::new(svg_or_tgv_bytes));
        self.tiled = true;
        self
    }

    /// Returns `true` when this configuration carries real SVG or `.tgv` pattern bytes.
    #[must_use]
    pub fn has_real_pattern(&self) -> bool {
        self.pattern_image.is_some() || self.has_svg_pattern()
    }

    /// Whether a vector pattern file is attached.
    #[must_use]
    pub fn has_svg_pattern(&self) -> bool {
        self.pattern_bytes
            .as_ref()
            .is_some_and(|bytes| !bytes.is_empty())
    }

    /// Creates a custom image background configuration after preprocessing dimensions.
    #[must_use]
    pub fn from_image(image: RgbaImage, tiled: bool, blurred: bool) -> Self {
        let processed = preprocess_background_image(&image);
        let wp = WallPaper::custom().with_blurred(blurred);
        Self {
            wallpaper: wp,
            pattern: PatternKind::None,
            pattern_bytes: None,
            custom_image: Some(Arc::new(processed)),
            pattern_image: None,
            tiled,
            motion: false,
            dark_dimming: 25,
        }
    }

    /// Returns `true` when this background supports complex-gradient motion animation
    /// (3 or 4 gradient colors and no opaque full photo overriding it).
    #[must_use]
    pub fn supports_motion(&self) -> bool {
        self.custom_image.is_none() && self.wallpaper.background_colors.len() >= 3
    }

    /// Returns `true` when blur toggle is meaningful (non-pattern photo/image background).
    #[must_use]
    pub fn supports_blur(&self) -> bool {
        self.custom_image.is_some() && !self.wallpaper.is_pattern()
    }

    /// Computes a deterministic cache key capturing every visual parameter.
    #[must_use]
    fn cache_key(
        &self,
        rotation_add: i32,
        width: u32,
        height: u32,
        dark_mode: bool,
    ) -> BackgroundCacheKey {
        let image_ptr = self
            .custom_image
            .as_ref()
            .map_or(0usize, |img| Arc::as_ptr(img) as usize);
        let pattern_bytes_hash = self
            .pattern_bytes
            .as_ref()
            .map_or(0u64, pattern_bytes_hash_cached);
        let pattern_image_ptr = self
            .pattern_image
            .as_ref()
            .map_or(0usize, |img| Arc::as_ptr(img) as usize);
        BackgroundCacheKey {
            pattern_image_ptr,
            colors: self.wallpaper.background_colors.clone(),
            rotation: self.wallpaper.rotation,
            rotation_add,
            intensity: self.wallpaper.intensity,
            is_pattern: self.wallpaper.is_pattern(),
            pattern: self.pattern,
            pattern_bytes_hash,
            blurred: self.wallpaper.blurred,
            tiled: self.tiled,
            image_ptr,
            width,
            height,
            dark_mode,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BackgroundCacheKey {
    pattern_image_ptr: usize,
    colors: Vec<Color>,
    rotation: i32,
    rotation_add: i32,
    intensity: i32,
    is_pattern: bool,
    pattern: PatternKind,
    pattern_bytes_hash: u64,
    blurred: bool,
    tiled: bool,
    image_ptr: usize,
    width: u32,
    height: u32,
    dark_mode: bool,
}

impl BackgroundCacheKey {
    /// Same wallpaper, colours and mode, rendered at any size.
    fn same_look(&self, other: &Self) -> bool {
        Self {
            width: other.width,
            height: other.height,
            ..self.clone()
        } == *other
    }
}

/// A cached GPU texture and when it was last drawn.
struct CachedTexture {
    handle: TextureHandle,
    /// Large: a photo, or rendered at the chat area's size (pattern wallpapers), not the square
    /// motion size.
    sized: bool,
    last_used: u64,
    /// The pictures the key names by their address: while the texture is kept, no other picture
    /// can get the same address.
    _pictures: [Option<Arc<RgbaImage>>; 2],
}

/// A pattern wallpaper being rendered at a new area size on a worker thread.
struct PendingRender {
    key: BackgroundCacheKey,
    config: BackgroundConfig,
    result: mpsc::Receiver<ColorImage>,
}

fn hash_pattern_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut hasher);
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// [`hash_pattern_bytes`] of `bytes`, computed once per buffer.
///
/// The cache key is built on every painted frame and the Classic pattern is 184 KB, so hashing
/// it each time cost more than painting the messages of the chat (TGB-2930). A pattern buffer
/// is a shared `Arc` whose bytes do not change, so its hash is kept. The cache holds the `Arc`
/// itself: the address it is compared by cannot be reused by another buffer, and a buffer
/// modified through `Arc::make_mut` becomes a new allocation with its own entry.
fn pattern_bytes_hash_cached(bytes: &Arc<Vec<u8>>) -> u64 {
    /// Most buffers remembered (the global wallpaper plus per-chat and preview ones).
    const KEPT: usize = 8;
    thread_local! {
        static KNOWN: std::cell::RefCell<Vec<(Arc<Vec<u8>>, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        if let Some((_, hash)) = known.iter().find(|(kept, _)| Arc::ptr_eq(kept, bytes)) {
            return *hash;
        }
        let hash = hash_pattern_bytes(bytes);
        if known.len() >= KEPT {
            known.remove(0);
        }
        known.push((Arc::clone(bytes), hash));
        hash
    })
}

/// Live chat background manager exposing a clean rendering API for `history/` and previews.
///
/// Manages:
/// - Global wallpaper + per-chat (`peer_id: i64`) wallpaper overrides
/// - Procedural GPL-safe pattern mask caching
/// - GPU `egui::TextureHandle` caching (rebuilt only when visual state or motion phase changes)
/// - Adjustable palette color derivation (`msgServiceBg`, `historyScrollBg`, etc.)
/// - Motion animation phase stepping for 3- and 4-color Telegram freeform gradients
pub struct ChatBackground {
    /// The chosen wallpaper; `BackgroundConfig::of_theme` means the theme's own.
    global: BackgroundConfig,
    /// The background the applied theme brings along. `None` before a window said which theme it
    /// has: then the plain colour of the Night theme is used in the dark.
    theme: Option<BackgroundConfig>,
    classic: BackgroundConfig,
    night: BackgroundConfig,
    /// Grows with every change of [`Self::global`].
    global_changes: u64,
    /// The wallpaper was chosen by the person and is not saved yet.
    global_unsaved: bool,
    /// Last answer of [`Self::service_tone`] with its generation and chat.
    service_tone: Option<(u64, Option<i64>, Option<Color>)>,
    per_peer: HashMap<i64, BackgroundConfig>,
    pattern_masks: HashMap<PatternKind, Arc<RgbaImage>>,
    svg_pattern_masks: HashMap<(u64, u32), Arc<RgbaImage>>,
    texture_cache: HashMap<BackgroundCacheKey, CachedTexture>,
    use_tick: u64,
    pending_render: Option<PendingRender>,
    queued_render: Option<(BackgroundConfig, BackgroundCacheKey)>,
    /// Area-sized renders done on the UI thread (tests check resizes add none).
    #[cfg(test)]
    sync_renders: u64,
    motion_rotation_add: i32,
    motion_anim_progress: f32,
    motion_animating: bool,
    dark_mode: bool,
    generation: u64,
}

impl Default for ChatBackground {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatBackground {
    /// Creates a new `ChatBackground` initialized to Telegram's Classic Meadow wallpaper.
    #[must_use]
    pub fn new() -> Self {
        Self {
            global: BackgroundConfig::of_theme(),
            theme: None,
            classic: BackgroundConfig::classic_meadow(),
            night: BackgroundConfig {
                wallpaper: WallPaper::theme()
                    .with_background_colors(vec![NIGHT_DEFAULT_BACKGROUND]),
                ..BackgroundConfig::solid(NIGHT_DEFAULT_BACKGROUND)
            },
            global_changes: 0,
            global_unsaved: false,
            service_tone: None,
            per_peer: HashMap::new(),
            pattern_masks: HashMap::new(),
            svg_pattern_masks: HashMap::new(),
            texture_cache: HashMap::new(),
            use_tick: 0,
            pending_render: None,
            queued_render: None,
            #[cfg(test)]
            sync_renders: 0,
            motion_rotation_add: 0,
            motion_anim_progress: 1.0,
            motion_animating: false,
            dark_mode: false,
            generation: 1,
        }
    }

    /// Returns the monotonically increasing generation counter (bumped on every change).
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns whether dark mode rendering hints (dimming, negative pattern fallback) are active.
    #[must_use]
    pub const fn is_dark_mode(&self) -> bool {
        self.dark_mode
    }

    /// Updates dark mode state (does not overwrite a user-chosen wallpaper, only dimming hints).
    pub fn set_dark_mode(&mut self, dark: bool) {
        if self.dark_mode != dark {
            self.dark_mode = dark;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Returns the global default chat background configuration.
    #[must_use]
    pub fn global_config(&self) -> &BackgroundConfig {
        if !self.global.wallpaper.is_theme() {
            return &self.global;
        }
        match &self.theme {
            Some(theme) => theme,
            None if self.dark_mode => &self.night,
            None => &self.classic,
        }
    }

    /// The chosen wallpaper as it is saved, without looking up the theme's own.
    #[must_use]
    pub const fn chosen(&self) -> &BackgroundConfig {
        &self.global
    }

    /// A number that grows with every change of the wallpaper of all chats.
    #[must_use]
    pub const fn global_changes(&self) -> u64 {
        self.global_changes
    }

    /// The average color of the wallpaper of the chat when it is not the one its theme was made
    /// for: the service bubbles take their tone from it (`adjustPaletteRequired`).
    pub fn service_tone(&mut self, peer_id: Option<i64>) -> Option<Color> {
        if let Some((generation, peer, tone)) = self.service_tone
            && generation == self.generation
            && peer == peer_id
        {
            return tone;
        }
        let paper = &self.resolve_for_peer(peer_id).wallpaper;
        let stock = paper.is_theme() || (paper.is_default_wallpaper() && !self.dark_mode);
        let tone = (!stock).then(|| self.average_color(peer_id));
        self.service_tone = Some((self.generation, peer_id, tone));
        tone
    }

    /// Tells which background the applied theme brings along (`setThemeData`); `None` is the
    /// Classic theme, whose background is the default wallpaper.
    pub fn set_theme_background(&mut self, background: Option<BackgroundConfig>) {
        self.theme = Some(background.unwrap_or_else(BackgroundConfig::classic_meadow));
        self.global_changes += 1;
        self.generation = self.generation.wrapping_add(1);
    }

    /// The background of the applied theme, if a window told.
    #[must_use]
    pub const fn theme_background(&self) -> Option<&BackgroundConfig> {
        self.theme.as_ref()
    }

    /// Shows a wallpaper that is saved already (start, night mode, revert).
    pub fn restore_global(&mut self, config: BackgroundConfig) {
        self.set_global(config);
        self.global_unsaved = false;
    }

    /// The wallpaper the person chose since the last call, to be saved.
    pub fn take_unsaved_global(&mut self) -> Option<BackgroundConfig> {
        std::mem::take(&mut self.global_unsaved).then(|| self.global.clone())
    }

    /// Replaces the global background applied to all chats without a per-chat override.
    pub fn set_global(&mut self, config: BackgroundConfig) {
        self.global = config;
        self.global_changes += 1;
        self.global_unsaved = true;
        self.generation = self.generation.wrapping_add(1);
        self.trim_cache();
    }

    /// Sets or replaces a per-chat background override for `peer_id`.
    pub fn set_peer(&mut self, peer_id: i64, config: BackgroundConfig) {
        self.per_peer.insert(peer_id, config);
        self.generation = self.generation.wrapping_add(1);
        self.trim_cache();
    }

    /// Removes any per-chat background override for `peer_id`, falling back to global.
    pub fn clear_peer(&mut self, peer_id: i64) -> bool {
        let removed = self.per_peer.remove(&peer_id).is_some();
        if removed {
            self.generation = self.generation.wrapping_add(1);
        }
        removed
    }

    /// Takes the wallpapers of all chats away.
    pub(super) fn clear_peers(&mut self) {
        self.per_peer.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// The wallpaper `peer_id` has of its own.
    #[must_use]
    pub fn peer_override(&self, peer_id: i64) -> Option<&BackgroundConfig> {
        self.per_peer.get(&peer_id)
    }

    /// Returns whether `peer_id` has a custom per-chat wallpaper override.
    #[must_use]
    pub fn has_peer_override(&self, peer_id: i64) -> bool {
        self.per_peer.contains_key(&peer_id)
    }

    /// Resolves the effective [`BackgroundConfig`] for `peer_id` (falling back to global).
    #[must_use]
    pub fn resolve_for_peer(&self, peer_id: Option<i64>) -> &BackgroundConfig {
        peer_id
            .and_then(|id| self.per_peer.get(&id))
            .unwrap_or_else(|| self.global_config())
    }

    /// Loads an image file from disk (PNG, JPEG, WebP, GIF) and returns a preprocessed
    /// [`BackgroundConfig`] ready for previewing or applying.
    pub fn load_config_from_file(path: &Path) -> Result<BackgroundConfig, ThemeError> {
        let bytes = std::fs::read(path)?;
        Self::load_config_from_bytes(&bytes)
    }

    /// Decodes an image from raw bytes with pixel-limit validation matching `tdesktop`.
    pub fn load_config_from_bytes(bytes: &[u8]) -> Result<BackgroundConfig, ThemeError> {
        let mut rgba = Self::decode_picture(bytes)?;
        for px in rgba.pixels_mut() {
            let a = u16::from(px.0[3]);
            if a < 255 {
                let inv = 255 - a;
                px.0[0] = ((u16::from(px.0[0]) * a + 255 * inv + 127) / 255) as u8;
                px.0[1] = ((u16::from(px.0[1]) * a + 255 * inv + 127) / 255) as u8;
                px.0[2] = ((u16::from(px.0[2]) * a + 255 * inv + 127) / 255) as u8;
                px.0[3] = 255;
            }
        }
        Ok(BackgroundConfig::from_image(rgba, false, false))
    }

    /// The picture as it is in the file: the alpha of a pattern says what is drawn.
    pub(super) fn decode_picture(bytes: &[u8]) -> Result<RgbaImage, ThemeError> {
        let trimmed = bytes
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .map_or(bytes, |i| &bytes[i..]);
        if trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml") {
            return Err(ThemeError::BackgroundImage(
                "SVG files cannot be used as raster photo backgrounds".to_owned(),
            ));
        }
        let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| ThemeError::BackgroundImage(e.to_string()))?;
        let (w, h) = reader
            .into_dimensions()
            .map_err(|e| ThemeError::BackgroundImage(e.to_string()))?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > BACKGROUND_PIXEL_LIMIT {
            return Err(ThemeError::BackgroundImage(format!(
                "invalid background image dimensions {w}x{h}"
            )));
        }
        let decoded = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| ThemeError::BackgroundImage(e.to_string()))?
            .decode()
            .map_err(|e| ThemeError::BackgroundImage(e.to_string()))?;
        Ok(decoded.to_rgba8())
    }

    /// Advances the complex freeform gradient animation by one 45-degree motion step
    /// (called when sending/receiving messages or pressing the Motion preview trigger).
    pub fn trigger_motion_step(&mut self) {
        self.motion_rotation_add = (self.motion_rotation_add + 45).rem_euclid(720);
        self.motion_anim_progress = 0.0;
        self.motion_animating = true;
    }

    /// Advances ongoing motion interpolation by `dt_seconds`. Returns `true` if still animating.
    pub fn tick_motion(&mut self, dt_seconds: f32) -> bool {
        if !self.motion_animating {
            return false;
        }
        self.motion_anim_progress = (self.motion_anim_progress + dt_seconds * 2.5).min(1.0);
        if self.motion_anim_progress >= 1.0 {
            self.motion_animating = false;
        }
        self.motion_animating
    }

    /// Current motion rotation offset in `0..720` (for testing and diagnostics).
    #[must_use]
    pub const fn motion_rotation_add(&self) -> i32 {
        self.motion_rotation_add
    }

    /// Loads a raw SVG or gzipped `.tgv` vector pattern wallpaper from disk.
    pub fn load_pattern_from_file(
        path: &Path,
        wallpaper: WallPaper,
    ) -> Result<BackgroundConfig, ThemeError> {
        let bytes = std::fs::read(path)?;
        Self::load_pattern_from_bytes(&bytes, wallpaper)
            .map_err(|e| ThemeError::BackgroundImage(e.to_string()))
    }

    /// Validates and wraps raw SVG or gzipped `.tgv` vector pattern wallpaper bytes into a
    /// [`BackgroundConfig`] rendered via `tg_theme::svg_pattern`.
    pub fn load_pattern_from_bytes(
        bytes: &[u8],
        wallpaper: WallPaper,
    ) -> Result<BackgroundConfig, SvgPatternError> {
        let motion = wallpaper.background_colors.len() >= 3;
        BackgroundConfig::from_svg_pattern(wallpaper, bytes.to_vec(), motion)
    }

    /// Returns `true` if `bytes` looks like a raw SVG or gzipped `.tgv` pattern wallpaper.
    #[must_use]
    pub fn is_svg_or_tgv_pattern_bytes(bytes: &[u8]) -> bool {
        is_gzip_bytes(bytes) || is_svg_bytes(bytes)
    }

    /// Rasterizes (and caches) raw SVG or gzipped `.tgv` pattern bytes into a canonical
    /// black-on-transparent alpha mask using `tg_theme::svg_pattern`.
    pub fn rasterize_pattern_bytes(
        &mut self,
        bytes: &[u8],
        tile_size: u32,
    ) -> Result<Arc<RgbaImage>, SvgPatternError> {
        let dim = tile_size.clamp(16, 1024);
        let key = (hash_pattern_bytes(bytes), dim);
        if let Some(existing) = self.svg_pattern_masks.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let mask = if is_gzip_bytes(bytes) {
            rasterize_tgv_pattern_mask(bytes, Some((dim, dim)), TGV_MAX_DECOMPRESSED_BYTES)?
        } else {
            rasterize_svg_pattern_mask(bytes, Some((dim, dim)))?
        };
        let arc = Arc::new(mask);
        if self.svg_pattern_masks.len() >= 32 {
            self.svg_pattern_masks.clear();
        }
        self.svg_pattern_masks.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    /// Returns (and lazily caches) the procedural pattern mask image for `kind`.
    pub fn pattern_mask(&mut self, kind: PatternKind) -> Option<Arc<RgbaImage>> {
        if kind == PatternKind::None {
            return None;
        }
        let mask = self
            .pattern_masks
            .entry(kind)
            .or_insert_with(|| Arc::new(generate_pattern_mask(kind, PATTERN_MASK_SIZE)));
        Some(Arc::clone(mask))
    }

    /// Renders `config` into an `RgbaImage` of `(width, height)` using `tg-theme`'s
    /// SVG/`.tgv` rasterizer (`tg_theme::svg_pattern`), gradient, dithering, pattern
    /// compositing, and StackBlur renderers.
    pub fn render_image(
        &mut self,
        config: &BackgroundConfig,
        width: u32,
        height: u32,
        rotation_add: i32,
    ) -> RgbaImage {
        let w = width.max(1);
        let h = height.max(1);

        // 1. Custom photo/image background
        if let Some(ref img) = config.custom_image {
            let base = if config.wallpaper.blurred {
                prepare_blurred_background(img)
            } else {
                (**img).clone()
            };
            return if config.tiled {
                prepare_image_for_tiled(&base)
            } else {
                base
            };
        }

        // 2. Gradient / solid + SVG/`.tgv` vector pattern OR procedural pattern overlay
        let colors = if config.wallpaper.background_colors.is_empty() {
            vec![DEFAULT_BACKGROUND_COLOR]
        } else {
            config.wallpaper.background_colors.clone()
        };
        let eff_rot = compute_real_rotation(colors.len(), config.wallpaper.rotation, rotation_add);
        let eff_progress = if config.motion && colors.len() >= 3 {
            compute_real_progress(colors.len(), config.wallpaper.rotation, rotation_add)
        } else {
            1.0
        };

        // 2a. Real SVG / gzipped `.tgv` server pattern wallpaper via WP-45 `tg_theme::svg_pattern`
        if config.wallpaper.is_pattern()
            && let Some(ref raw_pattern) = config.pattern_bytes
            && !raw_pattern.is_empty()
        {
            let tile_dim = PATTERN_MASK_SIZE.min(w.max(h)).max(32);
            let tile_mode = PatternTileMode::Centered;
            // `CacheBackgroundByRequest`: the pattern is scaled to the area height (keeping its
            // aspect) and tiled in an odd number of columns centered horizontally.
            let tile_h = h.max(16);
            let tile_w = ((tile_h as f32 * PATTERN_ASPECT).round() as u32).max(8);

            if rotation_add == 0 || !(config.motion && colors.len() >= 3) {
                if let Ok(rendered) = render_tiled_pattern_wallpaper(
                    raw_pattern,
                    w,
                    h,
                    &colors,
                    eff_rot,
                    config.wallpaper.intensity,
                    Some((tile_w, tile_h)),
                    tile_mode,
                ) {
                    return rendered;
                }
            } else if let Ok(mask_tile) = self.rasterize_pattern_bytes(raw_pattern, tile_dim) {
                let tiled_mask = tile_pattern_mask(&mask_tile, w, h, tile_mode);
                let mut grad = generate_gradient(w, h, &colors, eff_rot, eff_progress);
                if colors.len() > 1 && config.wallpaper.intensity >= 0 {
                    grad = dither_image(&grad);
                }
                return composite_pattern_on_gradient_opaque(
                    &grad,
                    &tiled_mask,
                    &colors,
                    config.wallpaper.intensity,
                );
            }
        }

        // 2b. The drawn pattern from `tdata`, scaled and tiled as the vector one.
        if config.wallpaper.is_pattern()
            && let Some(mask) = &config.pattern_image
        {
            let aspect = mask.width() as f32 / mask.height().max(1) as f32;
            let tile_h = h.max(16);
            let tile_w = ((tile_h as f32 * aspect).round() as u32).max(8);
            let tile = image::imageops::resize(
                &**mask,
                tile_w,
                tile_h,
                image::imageops::FilterType::Triangle,
            );
            let tiled_mask = tile_pattern_mask(&tile, w, h, PatternTileMode::Centered);
            let mut grad = generate_gradient(w, h, &colors, eff_rot, eff_progress);
            if colors.len() > 1 && config.wallpaper.intensity >= 0 {
                grad = dither_image(&grad);
            }
            return composite_pattern_on_gradient_opaque(
                &grad,
                &tiled_mask,
                &colors,
                config.wallpaper.intensity,
            );
        }

        // 2c. Procedural pattern fallback when no SVG/`.tgv` bytes are supplied
        let pattern_mask = if config.wallpaper.is_pattern() && config.pattern != PatternKind::None {
            self.pattern_mask(config.pattern)
        } else {
            None
        };

        if let Some(mask) = pattern_mask {
            let mut grad = generate_gradient(w, h, &colors, eff_rot, eff_progress);
            if colors.len() > 1 && config.wallpaper.pattern_opacity() >= 0.0 {
                grad = dither_image(&grad);
            }
            let composited = compose_pattern_on_gradient(
                &grad,
                &mask,
                &colors,
                config.wallpaper.pattern_opacity(),
            );
            // For negative intensity (dark mode masked pattern), composite over black so opaque.
            if config.wallpaper.pattern_opacity() < 0.0 {
                composite_over_black(&composited)
            } else {
                composited
            }
        } else {
            generate_background_image(w, h, &colors, eff_rot, 0.0, None)
        }
    }

    /// Renders the active background for `peer_id` at `(width, height)` (used for theme export).
    pub fn create_current_image(
        &mut self,
        peer_id: Option<i64>,
        width: u32,
        height: u32,
    ) -> RgbaImage {
        let cfg = self.resolve_for_peer(peer_id).clone();
        self.render_image(&cfg, width, height, 0)
    }

    /// Obtains (or lazily renders and uploads) the `egui::TextureHandle` for `config`.
    pub fn texture_for_config(
        &mut self,
        ctx: &Context,
        config: &BackgroundConfig,
        render_size: u32,
    ) -> TextureHandle {
        let rot_add = if config.motion && config.supports_motion() {
            self.motion_rotation_add
        } else {
            0
        };
        let key = config.cache_key(rot_add, render_size, render_size, self.dark_mode);
        if let Some(existing) = self.cached_texture(&key) {
            return existing;
        }
        let rgba = self.render_image(config, render_size, render_size, rot_add);
        let color_image = rgba_to_color_image(&rgba);
        let options = if config.tiled {
            TextureOptions {
                wrap_mode: egui::TextureWrapMode::Repeat,
                ..TextureOptions::LINEAR
            }
        } else {
            TextureOptions::LINEAR
        };
        let name = format!(
            "tg_chat_bg_{}_{}",
            self.generation,
            self.texture_cache.len()
        );
        let handle = ctx.load_texture(name, color_image, options);
        // A photo is as large as a pattern of the whole area.
        let large = config.custom_image.is_some();
        self.insert_texture(key, handle.clone(), large, config);
        handle
    }

    /// Obtains a `width`x`height` texture for `config`; used for pattern wallpapers, which
    /// tdesktop renders at the real area size. Returns the texture and whether it has exactly
    /// that size.
    ///
    /// The first size of a wallpaper renders here. A later size (the area was resized, or a chat
    /// with other bars opened) renders on a worker thread while the closest cached size of the
    /// same wallpaper stands in, so the frame does not wait 35-50 ms for the rasterizer.
    fn texture_for_config_sized(
        &mut self,
        ctx: &Context,
        config: &BackgroundConfig,
        width: u32,
        height: u32,
    ) -> (TextureHandle, bool) {
        self.poll_background_render(ctx);
        let key = config.cache_key(0, width, height, self.dark_mode);
        if let Some(existing) = self.cached_texture(&key) {
            return (existing, true);
        }
        if let Some(stand_in) = self.closest_same_look(&key) {
            self.request_background_render(ctx, config, key);
            return (stand_in, false);
        }
        #[cfg(test)]
        {
            self.sync_renders += 1;
        }
        let rgba = self.render_image(config, width, height, 0);
        let handle = self.upload_sized(ctx, rgba_to_color_image(&rgba));
        self.insert_texture(key, handle.clone(), true, config);
        (handle, true)
    }

    fn upload_sized(&self, ctx: &Context, image: ColorImage) -> TextureHandle {
        let name = format!(
            "tg_chat_bg_{}_{}",
            self.generation,
            self.texture_cache.len()
        );
        ctx.load_texture(name, image, TextureOptions::LINEAR)
    }

    fn cached_texture(&mut self, key: &BackgroundCacheKey) -> Option<TextureHandle> {
        self.use_tick += 1;
        let tick = self.use_tick;
        self.texture_cache.get_mut(key).map(|entry| {
            entry.last_used = tick;
            entry.handle.clone()
        })
    }

    /// The cached size of the same wallpaper closest to `key`'s size.
    fn closest_same_look(&mut self, key: &BackgroundCacheKey) -> Option<TextureHandle> {
        let distance =
            |k: &BackgroundCacheKey| k.width.abs_diff(key.width) + k.height.abs_diff(key.height);
        let found = self
            .texture_cache
            .keys()
            .filter(|k| k.same_look(key))
            .min_by_key(|k| distance(k))?
            .clone();
        self.cached_texture(&found)
    }

    fn insert_texture(
        &mut self,
        key: BackgroundCacheKey,
        handle: TextureHandle,
        sized: bool,
        config: &BackgroundConfig,
    ) {
        self.use_tick += 1;
        self.texture_cache.insert(
            key,
            CachedTexture {
                handle,
                sized,
                last_used: self.use_tick,
                _pictures: [config.custom_image.clone(), config.pattern_image.clone()],
            },
        );
        self.trim_cache();
    }

    /// Renders `key`'s size of `config` on a worker thread; while one render runs, only the
    /// latest further request is kept.
    fn request_background_render(
        &mut self,
        ctx: &Context,
        config: &BackgroundConfig,
        key: BackgroundCacheKey,
    ) {
        if let Some(pending) = &self.pending_render {
            if pending.key != key {
                self.queued_render = Some((config.clone(), key));
            }
            return;
        }
        self.start_background_render(ctx, config.clone(), key);
    }

    fn start_background_render(
        &mut self,
        ctx: &Context,
        config: BackgroundConfig,
        key: BackgroundCacheKey,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let (width, height) = (key.width, key.height);
        let shown = config.clone();
        let spawned = std::thread::Builder::new()
            .name("tg-chat-bg-render".to_owned())
            .spawn(move || {
                let rgba = ChatBackground::new().render_image(&config, width, height, 0);
                if tx.send(rgba_to_color_image(&rgba)).is_ok() {
                    ctx.request_repaint();
                }
            });
        if spawned.is_ok() {
            self.pending_render = Some(PendingRender {
                key,
                config: shown,
                result: rx,
            });
        }
    }

    /// Uploads a finished worker render and starts the queued one, if any.
    fn poll_background_render(&mut self, ctx: &Context) {
        if let Some(pending) = &self.pending_render {
            match pending.result.try_recv() {
                Ok(image) => {
                    let handle = self.upload_sized(ctx, image);
                    if let Some(done) = self.pending_render.take() {
                        self.insert_texture(done.key, handle, true, &done.config);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.pending_render = None,
            }
        }
        if let Some((config, key)) = self.queued_render.take()
            && !self.texture_cache.contains_key(&key)
        {
            self.start_background_render(ctx, config, key);
        }
    }

    /// Paints a scaled-down preview of the global background (as it looks in a chat area of
    /// `area_side` x `area_side` points) into `rect` (`BackgroundRow` thumbnail).
    pub fn paint_thumbnail(&mut self, ui: &mut Ui, rect: Rect, area_side: f32) {
        let config = self.global_config().clone();
        let is_drawn = config.custom_image.is_none()
            && config.wallpaper.is_pattern()
            && config.has_real_pattern();
        let radius = CornerRadius::same(st::round_radius_small.scaled() as u8);
        if !is_drawn {
            self.paint_config(ui, rect, &config, self.dark_mode);
            return;
        }
        let scale = ui.ctx().pixels_per_point();
        let side = (rect.width() * scale).round().max(1.0) as u32;
        let area = (area_side.clamp(64.0, MAX_PATTERN_RENDER_SIDE) * scale).round() as u32;
        // No wallpaper is turned by this much: the key is of the thumbnail alone.
        const THUMBNAIL: i32 = i32::MIN;
        let key = config.cache_key(THUMBNAIL, side, area, self.dark_mode);
        let texture = self.cached_texture(&key).unwrap_or_else(|| {
            let image = self.thumbnail_image(&config, side, area);
            let texture = self.upload_sized(ui.ctx(), rgba_to_color_image(&image));
            self.insert_texture(key, texture.clone(), true, &config);
            texture
        });
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let shape = egui::epaint::RectShape::filled(rect, radius, Color32::WHITE);
        ui.painter().add(shape.with_texture(texture.id(), uv));
    }

    /// `BackgroundRow::updateImage`: all of the gradient in a square of `side` pixels, and over
    /// it the middle of the pattern, as large as in a chat `area` pixels high.
    fn thumbnail_image(&mut self, config: &BackgroundConfig, side: u32, area: u32) -> RgbaImage {
        let area = area.max(side);
        let colors = if config.wallpaper.background_colors.is_empty() {
            vec![DEFAULT_BACKGROUND_COLOR]
        } else {
            config.wallpaper.background_colors.clone()
        };
        let turn = compute_real_rotation(colors.len(), config.wallpaper.rotation, 0);
        let mut result = generate_gradient(side, side, &colors, turn, 1.0);
        let chat = self.render_image(config, area, area, 0);
        let plain = generate_gradient(area, area, &colors, turn, 1.0);
        let skip = (area - side) / 2;
        for (x, y, pixel) in result.enumerate_pixels_mut() {
            let drawn = chat.get_pixel_checked(x + skip, y + skip);
            let under = plain.get_pixel_checked(x + skip, y + skip);
            let (Some(drawn), Some(under)) = (drawn, under) else {
                continue;
            };
            for channel in 0..3 {
                let change = i16::from(drawn[channel]) - i16::from(under[channel]);
                let value = i16::from(pixel[channel]) + change;
                pixel[channel] = value.clamp(0, 255) as u8;
            }
        }
        result
    }

    /// Paints the active chat background for `peer_id` into `rect`.
    ///
    /// This is the primary entry point intended for `crates/tg-app/src/history/`.
    /// Handles aspect-fill cropping (`compute_chat_background_rects`), seamless tiling,
    /// and dark-mode dimming automatically.
    pub fn paint(&mut self, ui: &mut Ui, rect: Rect, peer_id: Option<i64>) {
        let cfg = self.resolve_for_peer(peer_id).clone();
        self.paint_config(ui, rect, &cfg, self.dark_mode);
    }

    /// Paints an explicit [`BackgroundConfig`] into `rect` (used by `BackgroundPreviewBox`
    /// and chat theme previews with independent Day/Night preview mode).
    pub fn paint_config(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        config: &BackgroundConfig,
        dark_mode: bool,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        // Fast path: solid opaque color with no pattern and no custom image.
        if config.custom_image.is_none()
            && !config.wallpaper.is_pattern()
            && !config.has_real_pattern()
            && config.wallpaper.background_colors.len() == 1
        {
            let fill = theme_color_to_egui(config.wallpaper.background_colors[0]);
            ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
            return;
        }

        // Vector pattern wallpapers render at the real area size (pattern scaled to the area
        // height), like tdesktop's `CacheBackgroundByRequest`.
        if config.custom_image.is_none()
            && config.wallpaper.is_pattern()
            && config.has_real_pattern()
            && !(config.motion && self.motion_rotation_add != 0)
        {
            let ppp = ui.ctx().pixels_per_point();
            let mut px_w = rect.width() * ppp;
            let mut px_h = rect.height() * ppp;
            let longest = px_w.max(px_h);
            if longest > MAX_PATTERN_RENDER_SIDE {
                let k = MAX_PATTERN_RENDER_SIDE / longest;
                px_w *= k;
                px_h *= k;
            }
            // Quantize so small resizes reuse the cached texture.
            let quant = |v: f32| (((v.max(16.0) / 16.0).ceil()) * 16.0) as u32;
            let (tex, exact) =
                self.texture_for_config_sized(ui.ctx(), config, quant(px_w), quant(px_h));
            ui.painter()
                .image(tex.id(), rect, sized_uv(rect, &tex, exact), Color32::WHITE);
            return;
        }

        let tex = self.texture_for_config(ui.ctx(), config, DEFAULT_RENDER_SIZE);
        let [tw, th] = tex.size();
        let uv = if config.tiled && config.custom_image.is_none() && config.wallpaper.is_pattern() {
            // Patterned gradient covers the rect cleanly while keeping aspect ratio.
            aspect_fill_uv(rect.width(), rect.height(), tw as f32, th as f32)
        } else if config.tiled && config.custom_image.is_some() {
            Rect::from_min_max(
                Pos2::ZERO,
                Pos2::new(
                    rect.width() / (tw.max(1) as f32),
                    rect.height() / (th.max(1) as f32),
                ),
            )
        } else {
            aspect_fill_uv(rect.width(), rect.height(), tw as f32, th as f32)
        };

        ui.painter().image(tex.id(), rect, uv, Color32::WHITE);

        // Dark-mode dimming overlay for photo wallpapers.
        if dark_mode && config.custom_image.is_some() && config.dark_dimming > 0 {
            let alpha = ((u16::from(config.dark_dimming.min(100)) * 255) / 100) as u8;
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, alpha),
            );
        }
    }

    /// Computes the average background color used to harmonize service pills and scrollbars.
    #[must_use]
    pub fn average_color(&self, peer_id: Option<i64>) -> Color {
        let cfg = self.resolve_for_peer(peer_id);
        if let Some(ref img) = cfg.custom_image {
            count_average_color_image(img)
        } else if !cfg.wallpaper.background_colors.is_empty() {
            count_average_color_slice(&cfg.wallpaper.background_colors)
        } else {
            DEFAULT_BACKGROUND_COLOR
        }
    }

    /// Computes the 6 Telegram adjustable palette colors (`msgServiceBg`, `msgServiceBgSelected`,
    /// `historyScrollBg`, `historyScrollBgOver`, `historyScrollBarBg`, `historyScrollBarBgOver`)
    /// shifted to harmonize with the active background (`ChatBackground::adjustPaletteUsingColor`).
    #[must_use]
    pub fn adjustable_colors(
        &self,
        base: &Palette,
        peer_id: Option<i64>,
    ) -> Vec<(&'static str, Color)> {
        let avg = self.average_color(peer_id);
        ADJUSTABLE_COLOR_KEYS
            .iter()
            .filter_map(|&key| {
                let orig = base.color_by_name(key)?;
                Some((key, theme_adjusted_color(orig, avg)))
            })
            .collect()
    }

    /// Applies [`Self::adjustable_colors`] directly onto `palette`.
    pub fn apply_adjustable_colors(&self, palette: &mut Palette, peer_id: Option<i64>) {
        for (key, adjusted) in self.adjustable_colors(palette, peer_id) {
            palette.set_color(key, adjusted);
        }
    }

    /// Drops least recently used textures above [`MAX_CACHED_TEXTURES`], and area-sized ones
    /// above [`MAX_CACHED_SIZED_TEXTURES`].
    fn trim_cache(&mut self) {
        loop {
            let sized = self.texture_cache.values().filter(|t| t.sized).count();
            let only_sized = sized > MAX_CACHED_SIZED_TEXTURES;
            if !only_sized && self.texture_cache.len() <= MAX_CACHED_TEXTURES {
                return;
            }
            let Some(oldest) = self
                .texture_cache
                .iter()
                .filter(|(_, t)| t.sized || !only_sized)
                .min_by_key(|(_, t)| t.last_used)
                .map(|(k, _)| k.clone())
            else {
                return;
            };
            self.texture_cache.remove(&oldest);
        }
    }
}

/// UV rect for an area-sized texture: all of it when it has the requested size, else the
/// centred part that covers `rect` at the texture's own aspect (scaled evenly, never stretched).
fn sized_uv(rect: Rect, tex: &TextureHandle, exact: bool) -> Rect {
    if exact {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let [tw, th] = tex.size();
    aspect_fill_uv(rect.width(), rect.height(), tw as f32, th as f32)
}

/// Converts an `image::RgbaImage` into an `egui::ColorImage`.
#[must_use]
pub fn rgba_to_color_image(img: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

/// Computes centered aspect-fill UV coordinates using `tg_theme::compute_chat_background_rects`.
#[must_use]
pub fn aspect_fill_uv(fill_w: f32, fill_h: f32, img_w: f32, img_h: f32) -> Rect {
    if fill_w <= 0.0 || fill_h <= 0.0 || img_w <= 0.0 || img_h <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let rects = compute_chat_background_rects(
        fill_w.round().max(1.0) as u32,
        fill_h.round().max(1.0) as u32,
        img_w.round().max(1.0) as u32,
        img_h.round().max(1.0) as u32,
    );
    let (fx, fy, fw, fh) = rects.from;
    let u0 = (fx.max(0) as f32 / img_w).clamp(0.0, 1.0);
    let v0 = (fy.max(0) as f32 / img_h).clamp(0.0, 1.0);
    let u1 = ((fx.max(0) as f32 + fw as f32) / img_w).clamp(0.0, 1.0);
    let v1 = ((fy.max(0) as f32 + fh as f32) / img_h).clamp(0.0, 1.0);
    Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u1, v1))
}

fn composite_over_black(img: &RgbaImage) -> RgbaImage {
    let mut out = RgbaImage::new(img.width(), img.height());
    for (x, y, p) in img.enumerate_pixels() {
        let a = u16::from(p.0[3]);
        let r = ((u16::from(p.0[0]) * a + 127) / 255) as u8;
        let g = ((u16::from(p.0[1]) * a + 127) / 255) as u8;
        let b = ((u16::from(p.0[2]) * a + 127) / 255) as u8;
        out.put_pixel(x, y, Rgba([r, g, b, 255]));
    }
    out
}

/// Returns a context-scoped shared [`ChatBackground`] handle stored in `egui::Context` temp data.
///
/// This lets `history/` paint the live chat background chosen in the Background Picker or
/// Theme Editor without needing extra constructor wiring:
///
/// ```ignore
/// if let Ok(mut bg) = crate::themes::active_chat_background(ui.ctx()).lock() {
///     bg.paint(ui, canvas_rect, Some(peer_id));
/// }
/// ```
#[must_use]
pub fn active_chat_background(ctx: &Context) -> Arc<Mutex<ChatBackground>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(Id::unique("tg_app_active_chat_background"), || {
            Arc::new(Mutex::new(ChatBackground::new()))
        })
        .clone()
    })
}

// --- Procedural GPL-safe pattern mask generator ---

/// Generates a seamless tileable black-on-transparent pattern mask of `size x size` pixels.
///
/// Output format matches `tg_theme::compose_pattern_on_gradient`: RGB = `(0, 0, 0)` with
/// smooth anti-aliased alpha in `0..=255`.
#[must_use]
pub fn generate_pattern_mask(kind: PatternKind, size: u32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    if size == 0 || kind == PatternKind::None {
        return img;
    }

    match kind {
        PatternKind::None => {}
        PatternKind::Doodles => render_doodles_pattern(&mut img),
        PatternKind::Waves => render_waves_pattern(&mut img),
        PatternKind::Hexagons => render_hexagons_pattern(&mut img),
        PatternKind::Botanical => render_botanical_pattern(&mut img),
        PatternKind::Constellation => render_constellation_pattern(&mut img),
    }

    img
}

fn stamp_alpha(img: &mut RgbaImage, x: i32, y: i32, alpha: u8) {
    if alpha == 0 {
        return;
    }
    let w = img.width() as i32;
    let h = img.height() as i32;
    let wx = x.rem_euclid(w) as u32;
    let wy = y.rem_euclid(h) as u32;
    let px = img.get_pixel_mut(wx, wy);
    px.0 = [0, 0, 0, px.0[3].max(alpha)];
}

fn draw_ring_aa(
    img: &mut RgbaImage,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    max_alpha: f32,
) {
    let bound = (radius + thickness + 2.0).ceil() as i32;
    let half_t = thickness * 0.5;
    for dy in -bound..=bound {
        for dx in -bound..=bound {
            let d = ((dx as f32).hypot(dy as f32) - radius).abs();
            if d < half_t + 1.0 {
                let cov = (1.0 - (d - half_t).max(0.0)).clamp(0.0, 1.0);
                let a = (cov * max_alpha).round().clamp(0.0, 255.0) as u8;
                stamp_alpha(img, cx.round() as i32 + dx, cy.round() as i32 + dy, a);
            }
        }
    }
}

fn draw_disc_aa(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, max_alpha: f32) {
    let bound = (radius + 2.0).ceil() as i32;
    for dy in -bound..=bound {
        for dx in -bound..=bound {
            let d = (dx as f32).hypot(dy as f32);
            if d < radius + 1.0 {
                let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
                let a = (cov * max_alpha).round().clamp(0.0, 255.0) as u8;
                stamp_alpha(img, cx.round() as i32 + dx, cy.round() as i32 + dy, a);
            }
        }
    }
}

fn draw_segment_aa(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    max_alpha: f32,
) {
    let min_x = x0.min(x1) - thickness - 2.0;
    let max_x = x0.max(x1) + thickness + 2.0;
    let min_y = y0.min(y1) - thickness - 2.0;
    let max_y = y0.max(y1) + thickness + 2.0;
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = (vx * vx + vy * vy).max(1e-4);
    let half_t = thickness * 0.5;

    for y in (min_y.floor() as i32)..=(max_y.ceil() as i32) {
        for x in (min_x.floor() as i32)..=(max_x.ceil() as i32) {
            let px = x as f32 - x0;
            let py = y as f32 - y0;
            let t = ((px * vx + py * vy) / len_sq).clamp(0.0, 1.0);
            let d = (px - vx * t).hypot(py - vy * t);
            if d < half_t + 1.0 {
                let cov = (1.0 - (d - half_t).max(0.0)).clamp(0.0, 1.0);
                let a = (cov * max_alpha).round().clamp(0.0, 255.0) as u8;
                stamp_alpha(img, x, y, a);
            }
        }
    }
}

fn draw_star_outline(
    img: &mut RgbaImage,
    cx: f32,
    cy: f32,
    outer_r: f32,
    inner_r: f32,
    angle_offset: f32,
) {
    let mut pts = [(0.0f32, 0.0f32); 10];
    for (i, slot) in pts.iter_mut().enumerate() {
        let a = angle_offset + (i as f32) * std::f32::consts::TAU / 10.0;
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        *slot = (cx + a.cos() * r, cy + a.sin() * r);
    }
    for i in 0..10 {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % 10];
        draw_segment_aa(img, x0, y0, x1, y1, 2.0, 195.0);
    }
}

fn draw_diamond_outline(img: &mut RgbaImage, cx: f32, cy: f32, rx: f32, ry: f32) {
    let pts = [(cx, cy - ry), (cx + rx, cy), (cx, cy + ry), (cx - rx, cy)];
    for i in 0..4 {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % 4];
        draw_segment_aa(img, x0, y0, x1, y1, 2.0, 185.0);
    }
}

fn draw_paper_plane(img: &mut RgbaImage, cx: f32, cy: f32, scale: f32) {
    let p_tip = (cx + 12.0 * scale, cy - 8.0 * scale);
    let p_left = (cx - 12.0 * scale, cy - 1.0 * scale);
    let p_mid = (cx - 2.0 * scale, cy + 3.0 * scale);
    let p_bot = (cx + 4.0 * scale, cy + 10.0 * scale);
    draw_segment_aa(img, p_left.0, p_left.1, p_tip.0, p_tip.1, 2.1, 200.0);
    draw_segment_aa(img, p_tip.0, p_tip.1, p_bot.0, p_bot.1, 2.1, 200.0);
    draw_segment_aa(img, p_left.0, p_left.1, p_mid.0, p_mid.1, 1.9, 190.0);
    draw_segment_aa(img, p_mid.0, p_mid.1, p_tip.0, p_tip.1, 1.7, 175.0);
    draw_segment_aa(img, p_mid.0, p_mid.1, p_bot.0, p_bot.1, 1.9, 190.0);
}

fn draw_chat_bubble(img: &mut RgbaImage, cx: f32, cy: f32, w: f32, h: f32) {
    let hw = w * 0.5;
    let hh = h * 0.5;
    draw_segment_aa(
        img,
        cx - hw + 3.0,
        cy - hh,
        cx + hw - 3.0,
        cy - hh,
        2.0,
        190.0,
    );
    draw_segment_aa(
        img,
        cx + hw,
        cy - hh + 3.0,
        cx + hw,
        cy + hh - 3.0,
        2.0,
        190.0,
    );
    draw_segment_aa(
        img,
        cx - hw + 4.0,
        cy + hh,
        cx + hw - 3.0,
        cy + hh,
        2.0,
        190.0,
    );
    draw_segment_aa(
        img,
        cx - hw,
        cy - hh + 3.0,
        cx - hw,
        cy + hh - 3.0,
        2.0,
        190.0,
    );
    // Small tail
    draw_segment_aa(
        img,
        cx - hw + 2.0,
        cy + hh,
        cx - hw - 3.0,
        cy + hh + 4.0,
        1.8,
        185.0,
    );
    // Two message text lines inside
    draw_segment_aa(
        img,
        cx - hw + 5.0,
        cy - 2.0,
        cx + hw - 5.0,
        cy - 2.0,
        1.5,
        160.0,
    );
    draw_segment_aa(img, cx - hw + 5.0, cy + 3.0, cx + 2.0, cy + 3.0, 1.5, 160.0);
}

fn render_doodles_pattern(img: &mut RgbaImage) {
    let s = img.width() as f32 / 256.0;
    // Balanced tiled arrangement of geometric chat & sky motifs
    draw_star_outline(img, 36.0 * s, 38.0 * s, 14.0 * s, 6.0 * s, -0.3);
    draw_paper_plane(img, 118.0 * s, 44.0 * s, 1.15 * s);
    draw_chat_bubble(img, 206.0 * s, 46.0 * s, 26.0 * s, 18.0 * s);

    draw_diamond_outline(img, 64.0 * s, 114.0 * s, 11.0 * s, 15.0 * s);
    draw_ring_aa(img, 156.0 * s, 116.0 * s, 12.0 * s, 2.2 * s, 190.0);
    draw_disc_aa(img, 156.0 * s, 116.0 * s, 3.0 * s, 175.0);
    draw_star_outline(img, 224.0 * s, 124.0 * s, 11.0 * s, 4.8 * s, 0.25);

    draw_chat_bubble(img, 42.0 * s, 194.0 * s, 24.0 * s, 16.0 * s);
    draw_star_outline(img, 128.0 * s, 196.0 * s, 13.0 * s, 5.5 * s, 0.15);
    draw_paper_plane(img, 204.0 * s, 206.0 * s, 1.0 * s);

    // Subtle sparkle dots filling whitespace
    for &(px, py, r) in &[
        (82.0, 26.0, 2.2),
        (168.0, 28.0, 1.8),
        (20.0, 122.0, 2.0),
        (106.0, 142.0, 2.3),
        (188.0, 154.0, 1.9),
        (92.0, 232.0, 2.2),
        (166.0, 240.0, 1.8),
        (244.0, 74.0, 2.0),
    ] {
        draw_disc_aa(img, px * s, py * s, r * s, 170.0);
    }
}

fn render_waves_pattern(img: &mut RgbaImage) {
    let w = img.width() as f32;
    let h = img.height() as f32;
    let bands = 6;
    for y in 0..img.height() {
        for x in 0..img.width() {
            let u = (x as f32) / w * std::f32::consts::TAU;
            let v = (y as f32) / h;
            let wave = (u * 2.0).sin() * 0.035 + (u + 1.2).cos() * 0.015;
            let shifted = (v + wave).rem_euclid(1.0);
            let band_pos = (shifted * (bands as f32)).fract();
            let dist = (band_pos - 0.5).abs();
            let line = (1.0 - (dist / 0.085)).clamp(0.0, 1.0);
            let a = (line * 185.0).round() as u8;
            if a > 0 {
                img.put_pixel(x, y, Rgba([0, 0, 0, a]));
            }
        }
    }
}

fn render_hexagons_pattern(img: &mut RgbaImage) {
    let size = img.width() as f32;
    let r = size / 8.0;
    let dx = r * 1.5;
    let dy = r * 3.0f32.sqrt();
    let cols = ((size / dx).ceil() as i32) + 2;
    let rows = ((size / dy).ceil() as i32) + 2;

    for col in -1..cols {
        for row in -1..rows {
            let cx = (col as f32) * dx;
            let cy = (row as f32) * dy
                + if col.rem_euclid(2) == 1 {
                    dy * 0.5
                } else {
                    0.0
                };
            let mut pts = [(0.0f32, 0.0f32); 6];
            for (i, slot) in pts.iter_mut().enumerate() {
                let ang = (i as f32) * std::f32::consts::TAU / 6.0;
                *slot = (cx + ang.cos() * (r * 0.88), cy + ang.sin() * (r * 0.88));
            }
            for i in 0..6 {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % 6];
                draw_segment_aa(img, x0, y0, x1, y1, 1.8, 175.0);
            }
        }
    }
}

fn render_botanical_pattern(img: &mut RgbaImage) {
    let s = img.width() as f32 / 256.0;
    let leaves: [(f32, f32, f32, f32); 6] = [
        (48.0, 52.0, 0.55, 22.0),
        (168.0, 44.0, -0.65, 20.0),
        (114.0, 128.0, 0.25, 24.0),
        (222.0, 148.0, -0.45, 21.0),
        (58.0, 204.0, -0.35, 22.0),
        (174.0, 214.0, 0.65, 19.0),
    ];
    for (cx, cy, ang, len) in leaves {
        let cx = cx * s;
        let cy = cy * s;
        let len = len * s;
        let cos_a = ang.cos();
        let sin_a = ang.sin();
        // Central stem
        let x0 = cx - cos_a * len;
        let y0 = cy - sin_a * len;
        let x1 = cx + cos_a * len;
        let y1 = cy + sin_a * len;
        draw_segment_aa(img, x0, y0, x1, y1, 1.8 * s, 190.0);
        // Upper and lower curved leaf outlines sampled in 8 segments
        for side in [-1.0f32, 1.0f32] {
            let nx = -sin_a * side;
            let ny = cos_a * side;
            let steps = 8;
            for step in 0..steps {
                let t0 = (step as f32) / (steps as f32);
                let t1 = ((step + 1) as f32) / (steps as f32);
                let bulge0 = (t0 * std::f32::consts::PI).sin() * (len * 0.45);
                let bulge1 = (t1 * std::f32::consts::PI).sin() * (len * 0.45);
                let ax = x0 + (x1 - x0) * t0 + nx * bulge0;
                let ay = y0 + (y1 - y0) * t0 + ny * bulge0;
                let bx = x0 + (x1 - x0) * t1 + nx * bulge1;
                let by = y0 + (y1 - y0) * t1 + ny * bulge1;
                draw_segment_aa(img, ax, ay, bx, by, 1.9 * s, 185.0);
            }
        }
    }
}

fn render_constellation_pattern(img: &mut RgbaImage) {
    let s = img.width() as f32 / 256.0;
    let nodes: &[(f32, f32, f32)] = &[
        (32.0, 36.0, 3.0),
        (88.0, 24.0, 2.2),
        (134.0, 62.0, 3.4),
        (206.0, 34.0, 2.6),
        (238.0, 92.0, 2.4),
        (60.0, 114.0, 2.8),
        (114.0, 148.0, 2.3),
        (182.0, 132.0, 3.2),
        (40.0, 198.0, 2.5),
        (104.0, 224.0, 3.0),
        (172.0, 206.0, 2.4),
        (224.0, 234.0, 2.8),
    ];
    let edges: &[(usize, usize)] = &[
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 4),
        (0, 5),
        (5, 6),
        (2, 7),
        (6, 7),
        (5, 8),
        (8, 9),
        (6, 10),
        (9, 10),
        (10, 11),
    ];
    for &(a, b) in edges {
        let (x0, y0, _) = nodes[a];
        let (x1, y1, _) = nodes[b];
        draw_segment_aa(img, x0 * s, y0 * s, x1 * s, y1 * s, 1.3 * s, 125.0);
    }
    for &(x, y, r) in nodes {
        draw_disc_aa(img, x * s, y * s, r * s, 220.0);
        draw_ring_aa(img, x * s, y * s, (r + 3.5) * s, 1.2 * s, 130.0);
    }
}

#[cfg(test)]
#[path = "chat_background_tests.rs"]
#[cfg(test)]
mod tests;

#[cfg(test)]
mod pattern_hash_tests {
    use super::*;

    #[test]
    fn the_kept_hash_is_the_hash_of_the_bytes() {
        let classic = classic_pattern_bytes();
        let expected = hash_pattern_bytes(&classic);
        assert_eq!(pattern_bytes_hash_cached(&classic), expected);
        assert_eq!(pattern_bytes_hash_cached(&classic), expected);

        // Another buffer has its own hash, and more buffers than the cache keeps still do.
        for seed in 0u8..20 {
            let other = Arc::new(vec![seed; 64]);
            assert_eq!(
                pattern_bytes_hash_cached(&other),
                hash_pattern_bytes(&other)
            );
        }
        assert_eq!(pattern_bytes_hash_cached(&classic), expected);

        // Changing a buffer the cache knows makes a new allocation, so the old hash is not reused.
        let mut edited = Arc::new(vec![7u8; 64]);
        let before = pattern_bytes_hash_cached(&edited);
        Arc::make_mut(&mut edited)[0] = 8;
        let after = pattern_bytes_hash_cached(&edited);
        assert_eq!(after, hash_pattern_bytes(&edited));
        assert_ne!(before, after);
    }
}
