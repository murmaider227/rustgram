//! QR code login step and tdesktop-style rounded QR renderer with centered Rustgram icon.
//!
//! Port origin: `Telegram/SourceFiles/intro/intro_qr.cpp` and
//! `Telegram/lib_qr/qr/qr_generate.cpp`.

use std::time::{Duration, Instant};

use egui::{
    Color32, ColorImage, CornerRadius, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use qrcode::{Color as QrColor, EcLevel, QrCode};
use tg_api::login::QrLoginState;
use tg_lang::tr;
use tg_ui::style::{FontSpec, px};
use tg_ui::tg_style::st;

use crate::intro::style::{
    INTRO_QR_CENTER_SIZE, INTRO_QR_MAX_SIZE, LabelSide, StepPlace, TgforkIconCache,
    colored_step_label, step_error, step_label, step_link,
};
use tg_app_core::settings::backend::PasskeyHybridQrStatus;
use tg_app_core::stand_in::theme::Palette;

/// QR error-correction redundancy matching `Qr::Redundancy::Quartile` in `intro_qr.cpp:82`.
const QR_EC_LEVEL: EcLevel = EcLevel::Q;

/// How many pixels of the picture go to one pixel of the page.
const QR_DPR: u32 = 2;

/// Computes the cleared center module count matching `Qr::ReplaceElements` in `qr_generate.cpp:25-38`.
#[must_use]
pub const fn qr_replace_elements(size: usize) -> usize {
    let elements = size / 3;
    let shift = (size.saturating_sub(elements)) % 2;
    elements + shift
}

/// Encoded QR matrix paired with its dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    /// Width and height in modules.
    pub size: usize,
    /// Row-major module booleans (`true` = dark).
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Encodes `url` (e.g. `tg://login?token=...`) at Quartile error correction (`Qr::Encode`).
    #[must_use]
    pub fn encode(url: &str) -> Option<Self> {
        if url.is_empty() {
            return None;
        }
        let code = QrCode::with_error_correction_level(url.as_bytes(), QR_EC_LEVEL).ok()?;
        let size = code.width();
        let mut modules = Vec::with_capacity(size * size);
        for row in 0..size {
            for col in 0..size {
                modules.push(code[(col, row)] == QrColor::Dark);
            }
        }
        Some(Self { size, modules })
    }
}

/// Renders a QR code in Telegram Desktop's signature rounded-module style (`qr_generate.cpp`)
/// with the center area cleared and overlaid with Rustgram's `resvg`-rendered icon.
///
/// Returns `(straight_rgba, width, height)`.
#[must_use]
pub fn render_tdesktop_qr_rgba(
    url: &str,
    max_size_px: u32,
    dpr: u32,
    center_icon_rgba: Option<(&[u8], u32)>,
) -> Option<(Vec<u8>, u32, u32)> {
    let matrix = QrMatrix::encode(url)?;
    let size = matrix.size;
    if size == 0 {
        return None;
    }

    let dpr = dpr.clamp(1, 3);
    let logical_pixel = (max_size_px / size as u32).max(1);
    let pixel = (logical_pixel * dpr).max(2);
    let img_dim = size as u32 * pixel;

    let fg = [0x00u8, 0x00u8, 0x00u8, 0xFFu8];
    let bg = [0xFFu8, 0xFFu8, 0xFFu8, 0xFFu8];
    let mut canvas = vec![0xFFu8; (img_dim * img_dim * 4) as usize];

    let replace_elements = qr_replace_elements(size);
    let replace_from = (size - replace_elements) / 2;
    let replace_till = size - replace_from;

    let is_dark = |row: isize, col: isize| -> bool {
        if row < 0 || col < 0 || row >= size as isize || col >= size as isize {
            return false;
        }
        let r = row as usize;
        let c = col as usize;
        if r >= replace_from && r < replace_till && c >= replace_from && c < replace_till {
            return false;
        }
        matrix.modules[r * size + c]
    };

    let black_full = |row: isize, col: isize| -> bool {
        (is_dark(row - 1, col) && is_dark(row + 1, col))
            || (is_dark(row, col - 1) && is_dark(row, col + 1))
    };

    let white_corner = |row: isize, col: isize, dx: isize, dy: isize| -> bool {
        !is_dark(row + dy, col) || !is_dark(row, col + dx) || !is_dark(row + dy, col + dx)
    };

    let white_full = |row: isize, col: isize| -> bool {
        white_corner(row, col, -1, -1)
            && white_corner(row, col, 1, -1)
            && white_corner(row, col, 1, 1)
            && white_corner(row, col, -1, 1)
    };

    let p = pixel as i32;
    let half = p / 2;
    let skip = p - half;

    // Render all non-finder modules with tdesktop's rounded outer corners & concave inner fillets.
    for row in 0..size {
        for col in 0..size {
            if (row < 7 && (col < 7 || col >= size - 7)) || (col < 7 && row >= size - 7) {
                continue;
            }
            let x = (col as u32 * pixel) as i32;
            let y = (row as u32 * pixel) as i32;
            let r = row as isize;
            let c = col as isize;

            if is_dark(r, c) {
                if black_full(r, c) {
                    fill_rect(&mut canvas, img_dim, x, y, p, p, fg);
                } else {
                    fill_rounded_rect(&mut canvas, img_dim, x, y, p, p, p as f32 * 0.5, fg);
                    if is_dark(r - 1, c) {
                        fill_rect(&mut canvas, img_dim, x, y, p, half, fg);
                    } else if is_dark(r + 1, c) {
                        fill_rect(&mut canvas, img_dim, x, y + skip, p, half, fg);
                    }
                    if is_dark(r, c - 1) {
                        fill_rect(&mut canvas, img_dim, x, y, half, p, fg);
                    } else if is_dark(r, c + 1) {
                        fill_rect(&mut canvas, img_dim, x + skip, y, half, p, fg);
                    }
                }
            } else if !white_full(r, c) {
                // Concave inner rounding where dark modules meet orthogonally around this white cell.
                fill_rect(&mut canvas, img_dim, x, y, p, p, fg);
                fill_rounded_rect(&mut canvas, img_dim, x, y, p, p, p as f32 * 0.5, bg);
                if white_corner(r, c, -1, -1) && white_corner(r, c, 1, -1) {
                    fill_rect(&mut canvas, img_dim, x, y, p, half, bg);
                } else if white_corner(r, c, -1, 1) && white_corner(r, c, 1, 1) {
                    fill_rect(&mut canvas, img_dim, x, y + skip, p, half, bg);
                }
                if white_corner(r, c, -1, -1) && white_corner(r, c, -1, 1) {
                    fill_rect(&mut canvas, img_dim, x, y, half, p, bg);
                } else if white_corner(r, c, 1, -1) && white_corner(r, c, 1, 1) {
                    fill_rect(&mut canvas, img_dim, x + skip, y, half, p, bg);
                }
                if white_corner(r, c, -1, -1) {
                    fill_rect(&mut canvas, img_dim, x, y, half, half, bg);
                }
                if white_corner(r, c, 1, -1) {
                    fill_rect(&mut canvas, img_dim, x + skip, y, half, half, bg);
                }
                if white_corner(r, c, 1, 1) {
                    fill_rect(&mut canvas, img_dim, x + skip, y + skip, half, half, bg);
                }
                if white_corner(r, c, -1, 1) {
                    fill_rect(&mut canvas, img_dim, x, y + skip, half, half, bg);
                }
            }
        }
    }

    // Draw the 3 rounded finder patterns (`large` in `qr_generate.cpp:150-167`).
    let draw_finder = |canvas: &mut [u8], fx: i32, fy: i32| {
        fill_rounded_rect(canvas, img_dim, fx, fy, p * 7, p * 7, p as f32 * 2.0, fg);
        fill_rounded_rect(
            canvas,
            img_dim,
            fx + p,
            fy + p,
            p * 5,
            p * 5,
            p as f32 * 1.5,
            bg,
        );
        fill_rounded_rect(
            canvas,
            img_dim,
            fx + p * 2,
            fy + p * 2,
            p * 3,
            p * 3,
            p as f32,
            fg,
        );
    };
    draw_finder(&mut canvas, 0, 0);
    draw_finder(&mut canvas, ((size - 7) as u32 * pixel) as i32, 0);
    draw_finder(&mut canvas, 0, ((size - 7) as u32 * pixel) as i32);

    // Composite centered Rustgram icon badge (`introQrCenterSize = 44px` scaled by DPR).
    if let Some((icon_rgba, icon_dim)) = center_icon_rgba {
        let badge_dim = (INTRO_QR_CENTER_SIZE * dpr).min(img_dim / 2);
        let cx = img_dim as f32 * 0.5;
        let cy = img_dim as f32 * 0.5;
        let outer_r = badge_dim as f32 * 0.5 + (2 * dpr) as f32;
        fill_circle(&mut canvas, img_dim, cx, cy, outer_r, bg);
        blit_scaled_rgba(
            &mut canvas,
            img_dim,
            icon_rgba,
            icon_dim,
            ((img_dim - badge_dim) / 2) as i32,
            ((img_dim - badge_dim) / 2) as i32,
            badge_dim,
        );
    }

    Some((canvas, img_dim, img_dim))
}

fn fill_rect(canvas: &mut [u8], dim: u32, x0: i32, y0: i32, w: i32, h: i32, color: [u8; 4]) {
    let x_start = x0.max(0) as u32;
    let y_start = y0.max(0) as u32;
    let x_end = (x0 + w).min(dim as i32).max(0) as u32;
    let y_end = (y0 + h).min(dim as i32).max(0) as u32;
    for y in y_start..y_end {
        let row_off = (y * dim) as usize;
        for x in x_start..x_end {
            let idx = (row_off + x as usize) * 4;
            canvas[idx..idx + 4].copy_from_slice(&color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    canvas: &mut [u8],
    dim: u32,
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    radius: f32,
    color: [u8; 4],
) {
    let r = radius.min(w as f32 * 0.5).min(h as f32 * 0.5).max(0.0);
    let x_start = x0.max(0) as u32;
    let y_start = y0.max(0) as u32;
    let x_end = (x0 + w).min(dim as i32).max(0) as u32;
    let y_end = (y0 + h).min(dim as i32).max(0) as u32;

    let left = x0 as f32 + r;
    let right = (x0 + w) as f32 - r;
    let top = y0 as f32 + r;
    let bottom = (y0 + h) as f32 - r;

    for y in y_start..y_end {
        let py = y as f32 + 0.5;
        let row_off = (y * dim) as usize;
        for x in x_start..x_end {
            let px = x as f32 + 0.5;
            let dx = if px < left {
                left - px
            } else if px > right {
                px - right
            } else {
                0.0
            };
            let dy = if py < top {
                top - py
            } else if py > bottom {
                py - bottom
            } else {
                0.0
            };
            let dist = (dx * dx + dy * dy).sqrt();
            // 1px anti-aliased edge for crisp rounded dots
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = (row_off + x as usize) * 4;
                blend_pixel(&mut canvas[idx..idx + 4], color, cov);
            }
        }
    }
}

fn fill_circle(canvas: &mut [u8], dim: u32, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
    let x_start = (cx - radius - 1.0).floor().max(0.0) as u32;
    let y_start = (cy - radius - 1.0).floor().max(0.0) as u32;
    let x_end = (cx + radius + 1.0).ceil().min(dim as f32) as u32;
    let y_end = (cy + radius + 1.0).ceil().min(dim as f32) as u32;
    for y in y_start..y_end {
        let dy = (y as f32 + 0.5) - cy;
        let row_off = (y * dim) as usize;
        for x in x_start..x_end {
            let dx = (x as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = (row_off + x as usize) * 4;
                blend_pixel(&mut canvas[idx..idx + 4], color, cov);
            }
        }
    }
}

fn blit_scaled_rgba(
    canvas: &mut [u8],
    dim: u32,
    src: &[u8],
    src_dim: u32,
    dst_x: i32,
    dst_y: i32,
    dst_dim: u32,
) {
    if src_dim == 0 || dst_dim == 0 {
        return;
    }
    for y in 0..dst_dim {
        let ty = dst_y + y as i32;
        if ty < 0 || ty >= dim as i32 {
            continue;
        }
        let sy = ((y * src_dim) / dst_dim).min(src_dim - 1);
        for x in 0..dst_dim {
            let tx = dst_x + x as i32;
            if tx < 0 || tx >= dim as i32 {
                continue;
            }
            let sx = ((x * src_dim) / dst_dim).min(src_dim - 1);
            let sidx = ((sy * src_dim + sx) * 4) as usize;
            let sa = src[sidx + 3] as f32 / 255.0;
            if sa > 0.0 {
                let didx = ((ty as u32 * dim + tx as u32) * 4) as usize;
                blend_pixel(
                    &mut canvas[didx..didx + 4],
                    [src[sidx], src[sidx + 1], src[sidx + 2], 255],
                    sa,
                );
            }
        }
    }
}

fn blend_pixel(dst: &mut [u8], src: [u8; 4], alpha: f32) {
    let inv = 1.0 - alpha;
    dst[0] = (src[0] as f32 * alpha + dst[0] as f32 * inv).round() as u8;
    dst[1] = (src[1] as f32 * alpha + dst[1] as f32 * inv).round() as u8;
    dst[2] = (src[2] as f32 * alpha + dst[2] as f32 * inv).round() as u8;
    dst[3] = 255;
}

/// Actions emitted by [`QrStepState::show`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrStepAction {
    /// Token reached its expiry (`refresh_after_secs`); request a fresh token.
    RefreshToken,
    /// User clicked `"Log in using phone number"`.
    SwitchToPhone,
    /// User clicked `"Log in using passkey"` (`QrWidget::setupPasskeyLink`).
    LoginWithPasskey,
    /// User clicked `"Sign in with passkey on another device"` (caBLE hybrid QR).
    LoginWithPasskeyHybridQr,
    /// User cancelled the active passkey hybrid QR ceremony.
    CancelPasskeyHybridQr,
}

/// UI state for `LoginStep::QrLogin` (`Intro::QrWidget`).
pub struct QrStepState {
    cached_url: String,
    texture: Option<TextureHandle>,
    cached_hybrid_url: String,
    hybrid_texture: Option<TextureHandle>,
    /// Wall-clock deadline when the current token expires and must refresh.
    pub next_refresh_at: Option<Instant>,
    /// Start instant for the loading radial spinner when no token is loaded yet.
    spinner_started: Instant,
    /// Whether the `"Log in using passkey"` link should be shown below the phone link.
    pub passkey_supported: bool,
    /// Active cross-device caBLE / hybrid passkey QR URI (`"FIDO:/..."`), if open.
    pub hybrid_qr_uri: Option<String>,
    /// Live caBLEv2 BLE proximity status for [`Self::hybrid_qr_uri`].
    pub hybrid_qr_status: PasskeyHybridQrStatus,
}

impl std::fmt::Debug for QrStepState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrStepState")
            .field("cached_url", &self.cached_url)
            .field("has_texture", &self.texture.is_some())
            .field("hybrid_qr_uri", &self.hybrid_qr_uri)
            .field("hybrid_qr_status", &self.hybrid_qr_status)
            .field("next_refresh_at", &self.next_refresh_at)
            .finish()
    }
}

impl Default for QrStepState {
    fn default() -> Self {
        Self::new()
    }
}

impl QrStepState {
    /// Creates a new `QrStepState`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cached_url: String::new(),
            texture: None,
            cached_hybrid_url: String::new(),
            hybrid_texture: None,
            next_refresh_at: None,
            spinner_started: tg_app_core::clock::now(),
            passkey_supported: false,
            hybrid_qr_uri: None,
            hybrid_qr_status: PasskeyHybridQrStatus::Idle,
        }
    }

    /// Resets cached QR state when leaving or restarting the QR step.
    pub fn reset(&mut self) {
        self.cached_url.clear();
        self.texture = None;
        self.cached_hybrid_url.clear();
        self.hybrid_texture = None;
        self.hybrid_qr_uri = None;
        self.hybrid_qr_status = PasskeyHybridQrStatus::Idle;
        self.next_refresh_at = None;
        self.spinner_started = tg_app_core::clock::now();
    }

    /// Schedules the next token expiry refresh from `now + refresh_after_secs`.
    pub fn schedule_refresh(&mut self, refresh_after_secs: u64, now: Instant) {
        self.next_refresh_at = Some(now + Duration::from_secs(refresh_after_secs.max(1)));
    }

    /// Returns `true` if the token has expired at `now`.
    #[must_use]
    pub fn is_refresh_due(&self, now: Instant) -> bool {
        self.next_refresh_at.is_some_and(|deadline| now >= deadline)
    }

    /// Renders the QR login screen (`Intro::QrWidget`).
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        qr_state: &QrLoginState,
        error_text: &str,
        now: Instant,
        icon_cache: &mut TgforkIconCache,
        palette: &Palette,
    ) -> Option<QrStepAction> {
        let mut action = None;

        // If cross-device caBLE / hybrid passkey QR mode is active, render it (`cable_box.cpp`).
        if let Some(hybrid_uri) = self.hybrid_qr_uri.clone() {
            if hybrid_uri != self.cached_hybrid_url
                && !hybrid_uri.is_empty()
                && let Some((rgba, w, h)) =
                    render_tdesktop_qr_rgba(&hybrid_uri, INTRO_QR_MAX_SIZE, QR_DPR, None)
            {
                let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.hybrid_texture = Some(ui.ctx().load_texture(
                    "intro_passkey_hybrid_qr",
                    img,
                    TextureOptions::LINEAR,
                ));
                self.cached_hybrid_url = hybrid_uri;
            }

            let (status, status_color) = match &self.hybrid_qr_status {
                PasskeyHybridQrStatus::Scanning | PasskeyHybridQrStatus::Idle => (
                    tr::lng_passkey_cable_bluetooth(),
                    palette.window_active_text_fg,
                ),
                PasskeyHybridQrStatus::NoBluetooth => {
                    (tr::lng_passkey_cable_no_bluetooth(), palette.attention_fg)
                }
                PasskeyHybridQrStatus::Connecting { tunnel_domain } => (
                    format!("{} ({tunnel_domain})", tr::lng_passkey_cable_connecting()),
                    Color32::from_rgb(0x1E, 0x82, 0x42),
                ),
                PasskeyHybridQrStatus::Completed => (
                    "Passkey verified".to_owned(),
                    Color32::from_rgb(0x1E, 0x82, 0x42),
                ),
                PasskeyHybridQrStatus::Error(_) => {
                    (tr::lng_passkey_cable_error(), palette.attention_fg)
                }
            };
            paint_qr_card(ui, place, self.hybrid_texture.as_ref());
            show_title(ui, place, &tr::lng_passkey_cable_login_title(), palette);
            let width = px(st::intro_qr_labels_width);
            let about = step_label(
                ui,
                place.center(st::intro_qr_steps_top),
                LabelSide::Center,
                width,
                &tr::lng_passkey_cable_login_about(),
                &st::intro_qr_step,
                palette,
            );
            let below = Pos2::new(about.center().x.round(), about.bottom() + 8.0);
            colored_step_label(
                ui,
                below,
                LabelSide::Center,
                width,
                &status,
                &st::intro_qr_step,
                status_color,
                palette,
            );
            let cancel = place.center(st::intro_qr_skip_top);
            if step_link(ui, cancel, LabelSide::Center, &tr::lng_cancel(), palette).clicked() {
                action = Some(QrStepAction::CancelPasskeyHybridQr);
            }
            return action;
        }

        // Check expiry-based token auto-refresh (`QrWidget::_refreshTimer`).
        if let Some(deadline) = self.next_refresh_at {
            if now >= deadline {
                self.next_refresh_at = None;
                action = Some(QrStepAction::RefreshToken);
            } else {
                ui.ctx().request_repaint_after(
                    deadline
                        .saturating_duration_since(now)
                        .min(Duration::from_secs(1)),
                );
            }
        }

        // Rebuild QR texture whenever `qr_url` changes.
        if !qr_state.qr_url.is_empty() && qr_state.qr_url != self.cached_url {
            let center_size = INTRO_QR_CENTER_SIZE * 2;
            let icon_rgba = icon_cache.rgba(center_size).to_vec();
            if let Some((rgba, w, h)) = render_tdesktop_qr_rgba(
                &qr_state.qr_url,
                INTRO_QR_MAX_SIZE,
                QR_DPR,
                Some((&icon_rgba, center_size)),
            ) {
                let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.texture = Some(ui.ctx().load_texture(
                    "intro_qr_code",
                    img,
                    TextureOptions::LINEAR,
                ));
                self.cached_url = qr_state.qr_url.clone();
            }
        }

        let card = paint_qr_card(ui, place, self.texture.as_ref());
        if self.texture.is_none() {
            // The ring around our icon while `auth.exportLoginToken` is on its way.
            let icon = icon_cache.texture(ui.ctx(), INTRO_QR_CENTER_SIZE * 2);
            let size = INTRO_QR_CENTER_SIZE as f32;
            ui.painter().image(
                icon.id(),
                Rect::from_center_size(card.center(), Vec2::splat(size)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            let elapsed = now.saturating_duration_since(self.spinner_started);
            paint_loading_arc(
                ui.painter(),
                card.center(),
                size * 0.5 + px(st::radial_line),
                elapsed.as_secs_f32(),
                palette.window_bg_active,
            );
            ui.ctx().request_repaint();
        }

        show_title(ui, place, &tr::lng_intro_qr_title(), palette);

        let margins = st::intro_qr_step_margins;
        let text_left = px(margins.left);
        let steps_width = px(st::intro_qr_labels_width);
        let corner = place.center(st::intro_qr_steps_top);
        let left = (corner.x - steps_width / 2.0).round();
        let mut top = corner.y;
        let steps = [
            tr::lng_intro_qr_step1(),
            tr::lng_intro_qr_step2(),
            tr::lng_intro_qr_step3(),
        ];
        let space = ui.painter().layout_no_wrap(
            " ".to_owned(),
            FontSpec::from_tg(st::normal_font).font_id(),
            palette.window_fg,
        );
        for (index, text) in steps.iter().enumerate() {
            top += px(margins.top);
            let corner = Pos2::new(left + text_left, top);
            let width = steps_width - text_left;
            let style = &st::intro_qr_step;
            let shown = step_label(ui, corner, LabelSide::Left, width, text, style, palette);
            let number = ui.painter().layout_no_wrap(
                format!("{}.", index + 1),
                FontSpec::semibold(px(st::normal_font.size)).font_id(),
                palette.window_fg,
            );
            let number_left = (corner.x - number.size().x - space.size().x).round();
            let number_corner = Pos2::new(number_left, top);
            ui.painter()
                .galley(number_corner, number, palette.window_fg);
            top = shown.bottom() + px(margins.bottom);
        }

        let error = place.center(st::intro_qr_error_top);
        step_error(ui, error, LabelSide::Center, error_text, palette);

        let links = place.center(st::intro_qr_skip_top);
        let phone = tr::lng_intro_qr_phone();
        if step_link(ui, links, LabelSide::Center, &phone, palette).clicked() {
            action = Some(QrStepAction::SwitchToPhone);
        }
        if self.passkey_supported {
            // `1.5 * st::normalFont->height` from link to link.
            let step = (1.5 * FontSpec::from_tg(st::normal_font).line_height()).floor();
            let passkey = links + Vec2::new(0.0, step);
            let label = tr::lng_intro_qr_passkey();
            if step_link(ui, passkey, LabelSide::Center, &label, palette).clicked() {
                action = Some(QrStepAction::LoginWithPasskey);
            }
            let other_device = passkey + Vec2::new(0.0, step);
            let label = tr::lng_passkey_cable_login_title();
            if step_link(ui, other_device, LabelSide::Center, &label, palette).clicked() {
                action = Some(QrStepAction::LoginWithPasskeyHybridQr);
            }
        }

        action
    }
}

/// The code on its white card (`PrepareQrWidget`), a card of the usual size while there is none.
fn paint_qr_card(ui: &Ui, place: &StepPlace, texture: Option<&TextureHandle>) -> Rect {
    const USUAL_MODULES: u32 = 41;
    let skip = px(st::intro_qr_background_skip);
    let widget = INTRO_QR_MAX_SIZE as f32 + 2.0 * skip;
    let center = place.center(st::intro_qr_top) + Vec2::new(0.0, widget / 2.0);
    let size = texture.map_or(
        (INTRO_QR_MAX_SIZE / USUAL_MODULES * USUAL_MODULES) as f32,
        |texture| texture.size()[0] as f32 / QR_DPR as f32,
    );
    let corner = center - Vec2::splat(size / 2.0);
    let corner = Pos2::new(corner.x.floor(), corner.y.floor());
    let code = Rect::from_min_size(corner, Vec2::splat(size));
    let radius = CornerRadius::same(px(st::intro_qr_background_radius) as u8);
    ui.painter()
        .rect_filled(code.expand(skip), radius, Color32::WHITE);
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            code,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    code
}

/// The title below the code; a second line of it grows upwards (`QrWidget::setupControls`).
fn show_title(ui: &mut Ui, place: &StepPlace, title: &str, palette: &Palette) {
    let style = &st::intro_qr_title;
    let font = FontSpec::from_tg(style.style.font);
    let width = px(st::intro_qr_title_width);
    let height = ui
        .painter()
        .layout(
            title.to_owned(),
            font.font_id(),
            palette.window_bold_fg,
            width,
        )
        .size()
        .y;
    let one_line = ui
        .painter()
        .layout_no_wrap("A".to_owned(), font.font_id(), palette.window_bold_fg)
        .size()
        .y;
    let corner = place.center(st::intro_qr_title_top) - Vec2::new(0.0, height - one_line);
    step_label(ui, corner, LabelSide::Center, width, title, style, palette);
}

fn paint_loading_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    elapsed_secs: f32,
    color: Color32,
) {
    let start_angle = elapsed_secs * 4.2;
    let sweep = std::f32::consts::PI * 1.15;
    let segments = 24;
    let mut points = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let a = start_angle + sweep * (i as f32 / segments as f32);
        points.push(Pos2::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    painter.add(egui::Shape::line(
        points,
        Stroke::new(px(st::radial_line), color),
    ));
}
