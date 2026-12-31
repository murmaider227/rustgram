//! The installed fonts and what one of them needs to stand in for Open Sans.
//!
//! Port of `ComputeMetrics` and `ResolveFont` in `Telegram/lib_ui/ui/style/style_core_font.cpp`
//! and of `Selector::FullList` in `Telegram/SourceFiles/ui/boxes/choose_font_box.cpp`.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, OnceLock};

use egui::epaint::text::{
    FontData, FontInsert, FontPriority, FontProvider, FontTweak, InsertFontFamily, VariationCoords,
};
use egui::{Context, FontFamily};
use resvg::usvg::fontdb::{Database, Family, ID, Query, Stretch, Style, Weight};
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::metrics::{BoundingBox, GlyphMetrics};
use skrifa::{FontRef, MetadataProvider, Tag};
use tg_ui::fonts::{InterfaceFont, OPEN_SANS_REGULAR_BYTES};

/// `style::SystemFontTag`: the font the desktop uses, as `customFontFamily` stores it.
pub const SYSTEM_FONT_TAG: &str = "(system)\0";

/// `st::fsize`: at this size the letters are as high as those of Telegram Desktop.
const TEXT_SIZE: f32 = 13.0;
/// `kMaxSizeShift`.
const MAX_SIZE_SHIFT: f32 = 8.0;
/// What the names of the font families for the box begin with (`tg_ui::script_fonts::FONT_SAMPLE`).
const SAMPLE_PREFIX: &str = "tg_font_sample:";
const SAMPLE_BOLD_PREFIX: &str = "tg_font_sample_bold:";

/// The axis of the weight of a variable font.
const WEIGHT: Tag = Tag::new(b"wght");

/// The fonts of this computer.
pub struct SystemFonts {
    installed: Database,
    system: OnceLock<String>,
}

impl fmt::Debug for SystemFonts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SystemFonts({})", self.installed.len())
    }
}

impl SystemFonts {
    /// Looks through all of them: some hundred milliseconds, so not on the thread that draws.
    #[must_use]
    pub fn load() -> Self {
        let mut installed = Database::new();
        installed.load_system_fonts();
        Self::from_database(installed)
    }

    /// Exactly these fonts.
    #[must_use]
    pub fn from_database(installed: Database) -> Self {
        Self {
            installed,
            system: OnceLock::new(),
        }
    }

    /// The names of all families, without order.
    #[must_use]
    pub fn families(&self) -> BTreeSet<String> {
        let names = self
            .installed
            .faces()
            .filter_map(|face| face.families.first());
        names
            .map(|(name, _)| name.clone())
            // A leading dot hides a font of the system from the lists of programs.
            .filter(|name| !name.is_empty() && !name.starts_with('.'))
            .collect()
    }

    /// The family of the texts of the desktop (`QFont().family()`).
    fn system_family(&self) -> &str {
        self.system.get_or_init(|| {
            let known = |name: &String| self.regular(name).is_some();
            desktop_font_family().filter(known).unwrap_or_else(|| {
                let family = self.installed.family_name(&Family::SansSerif);
                family.to_owned()
            })
        })
    }

    fn find(&self, family: &str, weight: u16, style: Style) -> Option<ID> {
        self.installed.query(&Query {
            families: &[Family::Name(family)],
            weight: Weight(weight),
            stretch: Stretch::Normal,
            style,
        })
    }

    fn regular(&self, family: &str) -> Option<ID> {
        self.find(family, 400, Style::Normal)
    }

    /// The font `family` (or [`SYSTEM_FONT_TAG`]) for all texts of the program. `None`: it is not
    /// installed, and Open Sans stays.
    #[must_use]
    pub fn interface_font(&self, family: &str) -> Option<InterfaceFont> {
        let family = self.real_name(family);
        let regular = self.regular(family)?;
        // `ResolveFont`: a semibold one, else a bold one, else the regular one.
        let bold = |style| {
            let semibold = self.find(family, 600, style)?;
            let found = self.installed.face(semibold)?;
            if found.weight.0 == 600 || self.weight_axis(semibold).is_some() {
                return Some(semibold);
            }
            self.find(family, 700, style)
        };
        let italic = self.find(family, 400, Style::Italic);
        let semibold = bold(Style::Normal).unwrap_or(regular);
        let semibold_italic = bold(Style::Italic).unwrap_or(semibold);
        Some(InterfaceFont {
            regular: self.font_data(regular, 400.0, true)?,
            semibold: self.font_data(semibold, 600.0, true)?,
            italic: self.font_data(italic.unwrap_or(regular), 400.0, true)?,
            semibold_italic: self.font_data(semibold_italic, 600.0, true)?,
        })
    }

    fn real_name<'a>(&'a self, family: &'a str) -> &'a str {
        if family == SYSTEM_FONT_TAG {
            self.system_family()
        } else {
            family
        }
    }

    /// The range of the weights of a variable font.
    fn weight_axis(&self, id: ID) -> Option<(f32, f32)> {
        self.installed.with_face_data(id, |bytes, index| {
            let font = FontRef::from_index(bytes, index).ok()?;
            let axis = font.axes().get_by_tag(WEIGHT)?;
            Some((axis.min_value(), axis.max_value()))
        })?
    }

    /// The file of a font, as large as Open Sans; with `as_open_sans` also its lines are.
    fn font_data(&self, id: ID, weight: f32, as_open_sans: bool) -> Option<FontData> {
        let weight = self
            .weight_axis(id)
            .map(|(min, max)| weight.clamp(min, max));
        self.installed.with_face_data(id, |bytes, index| {
            let font = FontRef::from_index(bytes, index).ok()?;
            let place = font.axes().location(weight.map(|weight| (WEIGHT, weight)));
            let fit = fit_to_open_sans(&Letters::new(&font, &place));
            let mut bytes = bytes.to_vec();
            if as_open_sans && let Some(fit) = &fit {
                set_line(&mut bytes, index, fit);
            }
            let coords = weight.map(|weight| (b"wght", weight));
            let tweak = FontTweak {
                scale: fit.map_or(1.0, |fit| fit.scale),
                coords: VariationCoords::new(coords),
                ..FontTweak::default()
            };
            Some(FontData {
                index,
                ..FontData::from_owned(bytes).tweak(tweak)
            })
        })?
    }
}

/// How a font is drawn in the place of Open Sans.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    scale: f32,
    /// In units of the font.
    ascent: i16,
    /// Negative: under the line.
    descent: i16,
}

/// The sizes of the letters of a font, in its units.
struct Letters<'a> {
    font: &'a FontRef<'a>,
    glyphs: GlyphMetrics<'a>,
    em: f32,
}

impl<'a> Letters<'a> {
    fn new(font: &'a FontRef<'a>, place: &'a Location) -> Self {
        Self {
            font,
            glyphs: font.glyph_metrics(Size::unscaled(), place),
            em: f32::from(font.metrics(Size::unscaled(), place).units_per_em),
        }
    }

    fn ink(&self, letter: char) -> Option<BoundingBox> {
        self.glyphs.bounds(self.font.charmap().map(letter)?)
    }

    /// The middle third of the heights of the small letters (`Height` in `ComputeMetrics`), in ems.
    fn small_height(&self) -> Option<f32> {
        let height = |letter| Some(self.ink(letter)?.y_max);
        let mut heights: Vec<f32> = "acemnorsuvwxz".chars().map(height).collect::<Option<_>>()?;
        heights.sort_by(f32::total_cmp);
        let from = heights.len() / 3;
        let middle = heights.get(from..heights.len() - from)?;
        let average = middle.iter().sum::<f32>() / middle.len() as f32;
        let height = average / self.em;
        (height * TEXT_SIZE >= 1.0).then_some(height)
    }

    /// The height of the ink of all high and low letters (`Full`), in ems.
    fn full_height(&self) -> Option<f32> {
        let boxes = "bdfghijklpqtyBDFGHIJKLPQTY1234567890[]{}()"
            .chars()
            .filter_map(|letter| self.ink(letter));
        let (low, high) = boxes.fold((f32::MAX, f32::MIN), |(low, high), ink| {
            (low.min(ink.y_min), high.max(ink.y_max))
        });
        (high > low).then_some((high - low) / self.em)
    }
}

/// `ComputeMetrics`: the size at which the small letters are as high as those of Open Sans, the
/// line of Open Sans above the letters, and its room around them. `None` for a font without Latin
/// letters: it stays as it is.
fn fit_to_open_sans(font: &Letters<'_>) -> Option<Fit> {
    let open_sans = FontRef::new(OPEN_SANS_REGULAR_BYTES).ok()?;
    let place = Location::default();
    let basic = Letters::new(&open_sans, &place);
    let (desired, own) = (basic.small_height()?, font.small_height()?);
    let size = if ((own - desired) * TEXT_SIZE).abs() < 0.2 {
        TEXT_SIZE
    } else {
        let wanted = (TEXT_SIZE * desired / own).round();
        wanted.clamp(TEXT_SIZE - MAX_SIZE_SHIFT, TEXT_SIZE + MAX_SIZE_SHIFT)
    };
    let scale = size / TEXT_SIZE;
    let line = open_sans.metrics(Size::unscaled(), LocationRef::default());
    let ascent = line.ascent / basic.em;
    let basic_line = (line.ascent - line.descent) / basic.em;
    let line = font.full_height()? * scale + basic_line - basic.full_height()?;
    let units = font.em / scale;
    Some(Fit {
        scale,
        ascent: (ascent * units).round() as i16,
        descent: ((ascent - line) * units).round() as i16,
    })
}

/// Writes the line of `fit` into the tables a program reads it from (`hhea` and `OS/2`).
fn set_line(font: &mut [u8], index: u32, fit: &Fit) {
    let ascent = fit.ascent.to_be_bytes();
    let descent = fit.descent.to_be_bytes();
    let below = fit.descent.unsigned_abs().to_be_bytes();
    let none = [0, 0];
    let hhea: &[(usize, [u8; 2])] = &[(4, ascent), (6, descent), (8, none)];
    let os2: &[(usize, [u8; 2])] = &[
        (68, ascent),
        (70, descent),
        (72, none),
        (74, ascent),
        (76, below),
    ];
    for (name, values) in [(b"hhea", hhea), (b"OS/2", os2)] {
        let Some(table) = table_start(font, index, name) else {
            continue;
        };
        for (offset, value) in values {
            let at = table.saturating_add(*offset);
            if let Some(place) = font.get_mut(at..at.saturating_add(2)) {
                place.copy_from_slice(value);
            }
        }
    }
}

fn table_start(font: &[u8], index: u32, name: &[u8; 4]) -> Option<usize> {
    let number = |at: usize| {
        let bytes = font.get(at..at.checked_add(4)?)?;
        usize::try_from(u32::from_be_bytes(bytes.try_into().ok()?)).ok()
    };
    let start = if font.starts_with(b"ttcf") {
        number(12 + 4 * usize::try_from(index).ok()?)?
    } else {
        0
    };
    let count = number(start.checked_add(2)?)? & 0xffff;
    let record = (0..count)
        .map(|table| start + 12 + 16 * table)
        .find(|&at| font.get(at..at + 4) == Some(name.as_slice()))?;
    number(record + 8)
}

/// The font the desktop writes its texts with.
fn desktop_font_family() -> Option<String> {
    if cfg!(windows) {
        return Some("Segoe UI".to_owned());
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let asked = std::process::Command::new("fc-match")
        .args(["--format=%{family[0]}", "system-ui"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let name = String::from_utf8(asked.stdout).ok()?;
    (asked.status.success() && !name.trim().is_empty()).then(|| name.trim().to_owned())
}

/// Gives the rows and the preview of the box their fonts. A font is read when its row is seen.
pub struct SampleFonts(Arc<SystemFonts>);

impl SampleFonts {
    /// Lets `ctx` draw with [`sample_family`]; once for a context.
    pub fn install(ctx: &Context, fonts: &Arc<SystemFonts>) {
        let key = egui::Id::unique("tg_font_samples_installed");
        if !ctx.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<bool>(key), true)) {
            ctx.add_font_provider(Arc::new(Self(Arc::clone(fonts))));
        }
    }
}

/// The font `family` (or [`SYSTEM_FONT_TAG`]) before it is chosen; the empty name is Open Sans.
#[must_use]
pub fn sample_family(family: &str, is_bold: bool) -> FontFamily {
    if family.is_empty() {
        return tg_ui::fonts::family_open_sans(is_bold);
    }
    let prefix = if is_bold {
        SAMPLE_BOLD_PREFIX
    } else {
        SAMPLE_PREFIX
    };
    FontFamily::Name(format!("{prefix}{family}").into())
}

impl FontProvider for SampleFonts {
    fn fonts_for_family(&self, wanted: &FontFamily) -> Vec<FontInsert> {
        let FontFamily::Name(name) = wanted else {
            return Vec::new();
        };
        let bold = name.strip_prefix(SAMPLE_BOLD_PREFIX);
        let Some(family) = bold.or_else(|| name.strip_prefix(SAMPLE_PREFIX)) else {
            return Vec::new();
        };
        let font = self.0.interface_font(family);
        let own = font.map(|font| match bold {
            Some(_) => (name.to_string(), font.semibold),
            None => (name.to_string(), font.regular),
        });
        let basic = tg_ui::fonts::open_sans_data(bold.is_some());
        own.into_iter()
            .chain([basic])
            .map(|(name, data)| FontInsert {
                name,
                data,
                families: vec![InsertFontFamily {
                    family: wanted.clone(),
                    priority: FontPriority::Lowest,
                }],
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use egui::FontId;
    use egui::epaint::text::{Fonts, TextOptions};

    use super::*;

    fn hack() -> SystemFonts {
        let mut installed = Database::new();
        installed.load_font_data(tg_ui::fonts::HACK_REGULAR_BYTES.to_vec());
        SystemFonts::from_database(installed)
    }

    #[test]
    fn another_font_has_the_height_and_the_line_of_open_sans() {
        let fonts = hack();
        assert_eq!(fonts.families().into_iter().collect::<Vec<_>>(), ["Hack"]);
        assert!(fonts.interface_font("Nothing").is_none());
        let font = fonts.interface_font("Hack").expect("font");
        let line = |data: Option<InterfaceFont>| {
            let defs = tg_ui::fonts::build_font_definitions_of(None, data.as_ref());
            let mut fonts = Fonts::new(TextOptions::default(), defs);
            let mut view = fonts.with_pixels_per_point(1.0);
            let id = FontId::new(13.0, FontFamily::Proportional);
            (view.row_height(&id), view.glyph_width(&id, 'i'))
        };
        let (own, basic) = (line(Some(font)), line(None));
        assert!((own.0 - basic.0).abs() <= 1.5, "{own:?} {basic:?}");
        assert!(own.1 > basic.1 * 1.5, "it is the monospace font");
    }

    #[test]
    fn a_broken_file_is_left_as_it_is() {
        let fit = Fit {
            scale: 1.0,
            ascent: 1,
            descent: -1,
        };
        for bytes in [&b""[..], b"ttcf", b"\0\x01\0\0\xff\xff", &[0xff; 40]] {
            let mut font = bytes.to_vec();
            set_line(&mut font, 3, &fit);
            assert_eq!(font, bytes);
        }
    }

    #[test]
    fn the_box_draws_with_a_font_that_is_not_chosen_yet() {
        // A font for Arabic is there first, and its lines are high.
        let mut arabic = tg_ui::fonts::HACK_REGULAR_BYTES.to_vec();
        let (scale, ascent, descent) = (1.0, 9000, -9000);
        let high = Fit {
            scale,
            ascent,
            descent,
        };
        set_line(&mut arabic, 0, &high);
        let arabic = vec![("Arabic".to_owned(), arabic, 0)];
        let providers: Vec<Arc<dyn FontProvider>> = vec![
            Arc::new(tg_ui::script_fonts::ScriptFonts::new(arabic)),
            Arc::new(SampleFonts(Arc::new(hack()))),
        ];
        let defs = tg_ui::fonts::build_font_definitions_with(None);
        let mut fonts = Fonts::new(TextOptions::default(), defs).with_font_providers(providers);
        let mut view = fonts.with_pixels_per_point(1.0);
        let line = view.row_height(&FontId::new(13.0, sample_family("Hack", false)));
        assert!((15.0..21.0).contains(&line), "{line}");
        let mut width = |family: &str, letter| {
            view.glyph_width(&FontId::new(13.0, sample_family(family, false)), letter)
        };
        assert_eq!(width("Hack", 'i'), width("Hack", 'W'));
        assert!(width("", 'i') < width("", 'W'));
        assert!(width("Nothing", 'i') < width("Nothing", 'W'), "Open Sans");
    }
}
