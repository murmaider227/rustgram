//! Palettes made from a chat theme (an accent, bubble colors and a wallpaper) instead of a file.
//!
//! Port of `ui/chat/chat_theme.cpp` (`ChatTheme::adjustPalette`) and
//! `window/themes/window_themes_chat.cpp` (`ChatThemeVariant`, `PreviewFromChatTheme`).

use std::sync::OnceLock;

use crate::color::{Color, count_contrast, theme_adjusted_color};
use crate::colorizer::{Colorizer, ColorizerColor, colorize_color};
use crate::crc32::crc32;
use crate::embedded::{EmbeddedType, colorizer_from, embedded_scheme, prepare_base_palette};
use crate::gradient::count_average_color_slice;
use crate::palette::{
    BubblesReadabilityArgs, Palette, darken_under_white_text, ensure_bubbles_readable,
};
use crate::theme_file::{
    CloudTheme, CloudThemeSettings, CloudThemeType, SavedTheme, ThemeCache, ThemeObject,
    cached_theme_path,
};

/// `kMinAcceptableContrast`.
const MIN_ACCEPTABLE_CONTRAST: f64 = 1.14;

/// Colors adjusted to the average color of the wallpaper.
const WALLPAPER_KEYS: [&str; 6] = [
    "msgServiceBg",
    "msgServiceBgSelected",
    "historyScrollBg",
    "historyScrollBgOver",
    "historyScrollBarBg",
    "historyScrollBarBgOver",
];

/// Colors of an outgoing bubble that take hue and saturation of the accent.
const OUT_KEYS: [&str; 16] = [
    "msgOutShadow",
    "msgOutServiceFg",
    "msgOutDateFg",
    "msgFileThumbLinkOutFg",
    "msgFileOutBg",
    "msgOutReplyBarColor",
    "msgWaveformOutActive",
    "msgWaveformOutInactive",
    "historyFileOutRadialFg",
    "mediaOutFg",
    "historyLinkOutFg",
    "msgOutMonoFg",
    "historyOutIconFg",
    "historySendingOutIconFg",
    "historyCallArrowOutFg",
    "historyFileOutIconFg",
];

/// Colors of an outgoing bubble that are then shifted as the accent itself was.
const OUT_ACCENT_KEYS: [&str; 12] = [
    "msgOutServiceFg",
    "msgOutDateFg",
    "msgFileThumbLinkOutFg",
    "msgFileOutBg",
    "msgOutReplyBarColor",
    "msgWaveformOutActive",
    "msgWaveformOutInactive",
    "mediaOutFg",
    "historyLinkOutFg",
    "historyOutIconFg",
    "historySendingOutIconFg",
    "historyCallArrowOutFg",
];

const OUT_SELECTED_KEYS: [&str; 16] = [
    "msgOutBgSelected",
    "msgOutShadowSelected",
    "msgOutServiceFgSelected",
    "msgOutDateFgSelected",
    "msgFileThumbLinkOutFgSelected",
    "msgFileOutBgSelected",
    "msgOutReplyBarSelColor",
    "msgWaveformOutActiveSelected",
    "msgWaveformOutInactiveSelected",
    "historyFileOutRadialFgSelected",
    "mediaOutFgSelected",
    "historyLinkOutFgSelected",
    "msgOutMonoFgSelected",
    "historyOutIconFgSelected",
    "historyCallArrowOutFgSelected",
    "historyFileOutIconFgSelected",
];

const OUT_SELECTED_ACCENT_KEYS: [&str; 11] = [
    "msgOutServiceFgSelected",
    "msgOutDateFgSelected",
    "msgFileThumbLinkOutFgSelected",
    "msgFileOutBgSelected",
    "msgOutReplyBarSelColor",
    "msgWaveformOutActiveSelected",
    "msgWaveformOutInactiveSelected",
    "mediaOutFgSelected",
    "historyLinkOutFgSelected",
    "historyOutIconFgSelected",
    "historyCallArrowOutFgSelected",
];

/// Colors that have to be readable on the outgoing bubble.
const OUT_TEXT_KEYS: [&str; 12] = [
    "msgOutServiceFg",
    "msgOutDateFg",
    "msgFileThumbLinkOutFg",
    "msgFileOutBg",
    "msgOutReplyBarColor",
    "msgWaveformOutActive",
    "historyTextOutFg",
    "mediaOutFg",
    "historyLinkOutFg",
    "msgOutMonoFg",
    "historyOutIconFg",
    "historyCallArrowOutFg",
];

fn get(palette: &Palette, key: &str) -> Color {
    palette.color_by_name(key).unwrap_or(Color::TRANSPARENT)
}

fn adjust(palette: &mut Palette, key: &str, by: Color) {
    let adjusted = theme_adjusted_color(get(palette, key), by);
    palette.set_color(key, adjusted);
}

/// The settings of `theme` for the mode, or those of the other mode if it has only these
/// (`ChatThemeVariant`).
#[must_use]
pub fn chat_theme_variant(
    theme: &CloudTheme,
    dark: bool,
) -> Option<(CloudThemeType, &CloudThemeSettings)> {
    let order = if dark {
        [CloudThemeType::Dark, CloudThemeType::Light]
    } else {
        [CloudThemeType::Light, CloudThemeType::Dark]
    };
    order
        .into_iter()
        .find_map(|kind| theme.settings.get(&kind).map(|settings| (kind, settings)))
}

/// Colors of an outgoing bubble from top to bottom (`BubblesGradientColors`).
#[must_use]
pub fn bubble_gradient(colors: &[Color], dark: bool) -> Vec<Color> {
    if dark && colors.len() > 1 {
        darken_under_white_text(colors.to_vec())
    } else {
        colors.to_vec()
    }
}

/// The palette of a chat with `theme`, with the service colors adjusted to its wallpaper
/// (`ChatTheme`). `None`: the theme has no settings.
#[must_use]
pub fn chat_theme_palette(theme: &CloudTheme, dark: bool) -> Option<Palette> {
    let (kind, settings) = chat_theme_variant(theme, dark)?;
    let average = settings
        .paper
        .as_ref()
        .filter(|paper| !paper.background_colors.is_empty())
        .map(|paper| count_average_color_slice(&paper.background_colors));
    build_palette(settings, kind, dark, average)
}

fn build_palette(
    settings: &CloudThemeSettings,
    kind: CloudThemeType,
    dark: bool,
    wallpaper_average: Option<Color>,
) -> Option<Palette> {
    let mut p = prepare_base_palette(dark, Some(settings.accent_color)).ok()?;
    let bubbles = &settings.outgoing_messages_colors;
    if let [only] = bubbles[..] {
        p.set_color("msgOutBg", only);
    }
    if let Some(average) = wallpaper_average {
        for key in WALLPAPER_KEYS {
            adjust(&mut p, key, average);
        }
    }
    let accent = settings.outgoing_accent_color.or_else(|| {
        (!bubbles.is_empty()).then(|| {
            theme_adjusted_color(
                get(&p, "msgOutReplyBarColor"),
                count_average_color_slice(bubbles),
            )
        })
    });
    if let Some(by) = accent {
        if bubbles.len() != 1 {
            adjust(&mut p, "msgOutBg", by);
        }
        for key in OUT_KEYS {
            adjust(&mut p, key, by);
        }
        let colorizer = Colorizer {
            hue_threshold: 255,
            was: ColorizerColor::from_color(get(&p, "msgFileOutBg")),
            now: ColorizerColor::from_color(by),
            ..Colorizer::default()
        };
        let shift = |p: &mut Palette, key: &str| {
            if let Some(shifted) = colorize_color(get(p, key), &colorizer) {
                p.set_color(key, shifted);
            }
        };
        for key in OUT_ACCENT_KEYS {
            shift(&mut p, key);
        }
        if !dark {
            for key in OUT_SELECTED_KEYS {
                adjust(&mut p, key, by);
            }
            for key in OUT_SELECTED_ACCENT_KEYS {
                shift(&mut p, key);
            }
        }
    }
    let grounds = if bubbles.is_empty() {
        vec![get(&p, "msgOutBg")]
    } else {
        bubbles.clone()
    };
    let unreadable = grounds.iter().any(|ground| {
        OUT_TEXT_KEYS
            .iter()
            .any(|key| count_contrast(get(&p, key), *ground) < MIN_ACCEPTABLE_CONTRAST)
    });
    if unreadable {
        let now = if dark {
            Color::rgb(255, 255, 255)
        } else {
            Color::rgb(0, 0, 0)
        };
        for key in OUT_TEXT_KEYS {
            p.set_color(key, now);
        }
    }
    if !bubbles.is_empty() || settings.outgoing_accent_color.is_some() {
        ensure_bubbles_readable(
            &mut p,
            &BubblesReadabilityArgs {
                dark,
                outgoing_gradient: bubble_gradient(bubbles, kind == CloudThemeType::Dark),
                reference: None,
                derive_outgoing_selection: dark && !bubbles.is_empty(),
            },
        );
    }
    Some(p)
}

/// A chat theme as a theme of the whole program, ready to be saved (`PreviewFromChatTheme`).
#[must_use]
pub fn theme_from_chat_theme(theme: &CloudTheme, dark: bool) -> Option<(SavedTheme, Palette)> {
    let (kind, settings) = chat_theme_variant(theme, dark)?;
    let mut palette = build_palette(settings, kind, dark, None)?;
    if dark {
        adjust_dark_chrome_depth(&mut palette, settings.accent_color);
    }
    let content = palette_content(&palette);
    let path = cached_theme_path(theme.id);
    let cache = ThemeCache {
        colors: palette.save(),
        background: Vec::new(),
        tiled: false,
        palette_checksum: Palette::CHECKSUM,
        content_checksum: crc32(&content),
    };
    let object = ThemeObject {
        path_relative: path.clone(),
        path_absolute: path,
        content,
        cloud: theme.clone(),
    };
    Some((SavedTheme { object, cache }, palette))
}

/// `GeneratePaletteContent`.
fn palette_content(palette: &Palette) -> Vec<u8> {
    let mut out = String::with_capacity(Palette::ROWS.len() * 32);
    for row in Palette::ROWS {
        out.push_str(row.name);
        out.push_str(": ");
        out.push_str(&get(palette, row.name).to_hex_string());
        out.push_str(";\n");
    }
    out.into_bytes()
}

/// Hue, saturation and value from 0 to 1; hue is below 0 for grey.
fn to_hsv_f(c: Color) -> (f64, f64, f64) {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| f64::from(v) / 255.0);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if delta <= 0.0 {
        return (-1.0, 0.0, max);
    }
    let sector = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    (sector / 6.0, delta / max, max)
}

fn from_hsv_f(hue: f64, saturation: f64, value: f64, alpha: u8) -> Color {
    let sector = hue * 6.0;
    let f = sector - sector.floor();
    let p = value * (1.0 - saturation);
    let q = value * (1.0 - f * saturation);
    let t = value * (1.0 - (1.0 - f) * saturation);
    let (r, g, b) = match (sector.floor() as i64).rem_euclid(6) {
        0 => (value, t, p),
        1 => (q, value, p),
        2 => (p, value, t),
        3 => (p, q, value),
        4 => (t, p, value),
        _ => (value, p, q),
    };
    let channel = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::rgba(channel(r), channel(g), channel(b), alpha)
}

fn perceived_brightness(c: Color) -> f64 {
    (0.299 * f64::from(c.r) + 0.587 * f64::from(c.g) + 0.114 * f64::from(c.b)) / 255.0
}

/// `DarkChromeShift`.
fn dark_chrome_shift(color: Color, accent: Color) -> Color {
    const HUE_GATE: f64 = 30.0 / 360.0;
    let base = to_hsv_f(Color::rgb(0x3E, 0x88, 0xF7));
    let now = to_hsv_f(accent);
    let own = to_hsv_f(color);
    if own.1 <= 0.001 || own.0 < 0.0 || now.0 < 0.0 {
        return color;
    }
    let difference = (own.0 - base.0).abs().min((own.0 - base.0 - 1.0).abs());
    if difference > HUE_GATE {
        return color;
    }
    let distance = (1.5 * own.1 / base.1).min(1.0);
    let shifted = from_hsv_f(
        (own.0 + now.0 - base.0).rem_euclid(1.0),
        (own.1 * now.1 / base.1).clamp(0.0, 1.0),
        (own.2 * (1.0 - distance + distance * now.2 / base.2)).clamp(0.0, 1.0),
        color.a,
    );
    let (was, is) = (perceived_brightness(color), perceived_brightness(shifted));
    if was > is && is > 0.0 {
        let amount = 0.4 * was / is + 0.6;
        let scale = |v: u8| (f64::from(v) * amount).round().clamp(0.0, 255.0) as u8;
        return Color::rgba(
            scale(shifted.r),
            scale(shifted.g),
            scale(shifted.b),
            color.a,
        );
    }
    shifted
}

/// `NeutralizeNightSurface`.
fn neutralize_night_surface(color: Color) -> Color {
    let own = to_hsv_f(color);
    if own.1 > 0.55 || own.2 > 0.35 {
        return color;
    }
    from_hsv_f(240.0 / 360.0, own.1 * 0.086, own.2 * (25.0 / 43.0), color.a)
}

/// `AdjustDarkChromeDepth`: everything around the messages gets a neutral dark tone with a touch
/// of the accent.
fn adjust_dark_chrome_depth(palette: &mut Palette, accent: Color) {
    static NIGHT: OnceLock<Option<Palette>> = OnceLock::new();
    let Some(night) = NIGHT.get_or_init(|| prepare_base_palette(true, None).ok()) else {
        return;
    };
    let ignored = colorizer_from(&embedded_scheme(EmbeddedType::Night), accent).ignore_keys;
    for row in Palette::ROWS {
        if row.name.starts_with("msg")
            || row.name.starts_with("history")
            || ignored.contains(row.name)
        {
            continue;
        }
        let original = get(night, row.name);
        let shifted = dark_chrome_shift(neutralize_night_surface(original), accent);
        if shifted != original {
            palette.set_color(row.name, shifted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_file::{load_from_cache, load_theme_from_bytes};
    use crate::wallpaper::WallPaper;

    fn theme() -> CloudTheme {
        let settings = CloudThemeSettings {
            paper: Some(WallPaper::construct_default()),
            accent_color: Color::rgb(0xe0, 0x5a, 0x2b),
            outgoing_accent_color: Some(Color::rgb(0xd0, 0x3f, 0x5a)),
            outgoing_messages_colors: vec![Color::rgb(0xff, 0xe5, 0xd0)],
        };
        CloudTheme {
            id: 77,
            emoticon: "🎄".to_owned(),
            settings: [(CloudThemeType::Light, settings)].into(),
            ..CloudTheme::default()
        }
    }

    #[test]
    fn the_bubble_and_accent_colors_of_the_theme_are_used() {
        let palette = chat_theme_palette(&theme(), false).expect("a light theme");
        assert_eq!(palette.msg_out_bg, Color::rgb(0xff, 0xe5, 0xd0));
        let plain = prepare_base_palette(false, None).expect("base");
        assert_ne!(palette.window_bg_active, plain.window_bg_active);
        assert_ne!(palette.msg_service_bg, plain.msg_service_bg);
        // It only has light settings: the dark mode takes those.
        assert!(chat_theme_palette(&theme(), true).is_some());
        assert!(chat_theme_palette(&CloudTheme::default(), false).is_none());
    }

    #[test]
    fn the_saved_form_loads_again_with_and_without_its_cache() {
        for dark in [false, true] {
            let (saved, palette) = theme_from_chat_theme(&theme(), dark).expect("theme");
            assert_eq!(palette.is_dark_palette(), dark);
            let cached = load_from_cache(&saved.object.content, &saved.cache).expect("cache");
            assert_eq!(cached.palette.save(), palette.save());
            let parsed =
                load_theme_from_bytes(&saved.object.content, &Colorizer::default(), None, true)
                    .expect("content");
            assert_eq!(parsed.palette.save(), palette.save());
        }
    }

    #[test]
    fn hsv_round_trip() {
        for c in [
            Color::rgb(0x17, 0x21, 0x2b),
            Color::rgb(200, 10, 90),
            Color::rgb(9, 9, 9),
        ] {
            let (h, s, v) = to_hsv_f(c);
            assert_eq!(from_hsv_f(h.max(0.0), s, v, 255), c);
        }
    }
}
