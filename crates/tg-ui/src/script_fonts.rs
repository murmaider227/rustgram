//! Which installed fonts draw Arabic and Hebrew, which the bundled fonts lack.
//!
//! Qt asks fontconfig for a font of the family's kind, so tdesktop never draws a message with a
//! monospace font while another one has the letter. The provider of `eframe` takes the first
//! answer of fontconfig for the script, which can be a monospace font when no sans serif font for
//! it is installed (TGB-3504). [`ScriptFonts`] puts the proportional ones before that answer.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use egui::epaint::text::{FontInsert, FontPriority, FontProvider, InsertFontFamily};
use egui::{FontData, FontFamily};

/// Hebrew and Arabic with the letters of Persian, Urdu and Kurdish.
const LETTERS: [RangeInclusive<char>; 3] = [
    '\u{5D0}'..='\u{5EA}',
    '\u{620}'..='\u{64A}',
    '\u{671}'..='\u{6D3}',
];

/// Families that are preferred among those with as many letters.
const PREFERRED: [&str; 4] = [
    "Noto Sans Arabic",
    "Noto Sans Hebrew",
    "DejaVu Sans",
    "Noto Naskh Arabic",
];

/// The names of the font families that show a font before it is chosen begin with this.
pub const FONT_SAMPLE: &str = "tg_font_sample";

/// No more fonts than this are taken for all the letters.
const MAX_FONTS: usize = 4;

/// An installed font face.
#[derive(Debug, Clone)]
pub struct InstalledFace {
    /// Family name.
    pub family: String,
    /// All its letters have the same width.
    pub monospace: bool,
    /// Neither italic nor oblique.
    pub upright: bool,
    /// 400 is regular.
    pub weight: u16,
    /// [`known_letters`] of its file.
    pub letters: BTreeSet<char>,
}

/// The indices of the faces that draw the letters of [`LETTERS`], best first. Letters that only
/// a monospace font has are left to the font search of the system.
#[must_use]
pub fn choose_faces(faces: &[InstalledFace]) -> Vec<usize> {
    let mut missing: BTreeSet<char> = LETTERS.into_iter().flatten().collect();
    let mut chosen = Vec::new();
    while chosen.len() < MAX_FONTS {
        let best = faces
            .iter()
            .enumerate()
            .filter(|(_, face)| !face.monospace)
            .map(|(index, face)| (face.letters.intersection(&missing).count(), index, face))
            .filter(|(count, ..)| *count > 0)
            .min_by_key(|(count, index, face)| {
                let preferred = PREFERRED.iter().position(|name| *name == face.family);
                (
                    std::cmp::Reverse(*count),
                    preferred.unwrap_or(PREFERRED.len()),
                    !face.upright,
                    face.weight.abs_diff(400),
                    face.family.clone(),
                    *index,
                )
            });
        let Some((_, index, face)) = best else {
            break;
        };
        missing.retain(|letter| !face.letters.contains(letter));
        chosen.push(index);
    }
    chosen
}

/// Gives the proportional families the chosen fonts after the bundled ones. Add it with
/// `egui::Context::add_font_provider`.
pub struct ScriptFonts(Vec<(String, FontData)>);

impl ScriptFonts {
    /// `fonts`: family name, font file and the index of the face in it.
    #[must_use]
    pub fn new(fonts: Vec<(String, Vec<u8>, u32)>) -> Self {
        let font = |(name, bytes, index): (String, Vec<u8>, u32)| {
            let data = FontData {
                index,
                ..FontData::from_owned(bytes)
            };
            (format!("script:{name}:{index}"), data)
        };
        Self(fonts.into_iter().map(font).collect())
    }
}

impl FontProvider for ScriptFonts {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        // The font of a sample has to be its first one, and those of a later provider come after these.
        let is_sample = matches!(family, FontFamily::Name(name) if name.starts_with(FONT_SAMPLE));
        if is_sample || *family == FontFamily::Monospace {
            return Vec::new();
        }
        let insert = |(name, data): &(String, FontData)| FontInsert {
            name: name.clone(),
            data: data.clone(),
            families: vec![InsertFontFamily {
                family: family.clone(),
                priority: FontPriority::Lowest,
            }],
        };
        self.0.iter().map(insert).collect()
    }
}

/// The letters of [`LETTERS`] that face `index` of the font file `font` has (its `cmap`).
#[must_use]
pub fn known_letters(font: &[u8], index: u32) -> BTreeSet<char> {
    let Some(maps) = character_maps(font, index) else {
        return BTreeSet::new();
    };
    let has = |letter: &char| maps.iter().any(|map| has_glyph(map, u32::from(*letter)));
    LETTERS.into_iter().flatten().filter(has).collect()
}

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes(bytes.try_into().ok()?)))
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_be_bytes(bytes.try_into().ok()?)).ok()
}

/// The Unicode subtables of the `cmap` table.
fn character_maps(font: &[u8], index: u32) -> Option<Vec<&[u8]>> {
    let start = if font.starts_with(b"ttcf") {
        u32_at(font, 12 + 4 * usize::try_from(index).ok()?)?
    } else {
        0
    };
    let tables = u16_at(font, start.checked_add(4)?)?;
    let record = (0..tables)
        .map(|table| start + 12 + 16 * table)
        .find(|&at| font.get(at..at + 4) == Some(b"cmap"))?;
    let (offset, len) = (u32_at(font, record + 8)?, u32_at(font, record + 12)?);
    let cmap = font.get(offset..offset.checked_add(len)?)?;
    let maps = (0..u16_at(cmap, 2)?).filter_map(|map| {
        let at = 4 + 8 * map;
        let (platform, encoding) = (u16_at(cmap, at)?, u16_at(cmap, at + 2)?);
        let unicode = platform == 0 || (platform == 3 && matches!(encoding, 1 | 10));
        cmap.get(u32_at(cmap, at + 4)?..).filter(|_| unicode)
    });
    Some(maps.collect())
}

fn has_glyph(map: &[u8], letter: u32) -> bool {
    let letter = letter as usize;
    let glyph = match u16_at(map, 0) {
        Some(4) => glyph_of_segments(map, letter),
        Some(12) => glyph_of_groups(map, letter),
        _ => None,
    };
    glyph.is_some_and(|glyph| glyph != 0)
}

/// Format 4: segments of the first plane.
fn glyph_of_segments(map: &[u8], letter: usize) -> Option<usize> {
    let doubled = u16_at(map, 6)?;
    let (ends, starts) = (14, 16 + doubled);
    let segment = (0..doubled / 2).find(|s| u16_at(map, ends + 2 * s).is_some_and(|e| e >= letter));
    let segment = 2 * segment?;
    let first = u16_at(map, starts + segment)?;
    if first > letter {
        return None;
    }
    let delta = u16_at(map, starts + doubled + segment)?;
    let place = starts + 2 * doubled + segment;
    let range = u16_at(map, place)?;
    let glyph = if range == 0 {
        letter
    } else {
        match u16_at(map, place + range + 2 * (letter - first))? {
            0 => return None,
            glyph => glyph,
        }
    };
    Some((glyph + delta) % 0x1_0000)
}

/// Format 12: groups of 32-bit code points.
fn glyph_of_groups(map: &[u8], letter: usize) -> Option<usize> {
    let groups = u32_at(map, 12)?.min(map.len() / 12);
    let at = |group: usize| 16 + 12 * group;
    let group = (0..groups).find(|&g| u32_at(map, at(g) + 4).is_some_and(|end| end >= letter))?;
    let first = u32_at(map, at(group))?;
    Some(u32_at(map, at(group) + 8)? + letter.checked_sub(first)?)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use egui::epaint::text::{FallbackRequest, Fonts, TextOptions};

    use super::*;
    use crate::fonts::{HACK_REGULAR_BYTES, OPEN_SANS_REGULAR_BYTES, build_font_definitions_with};

    const ALEF: char = '\u{5D0}';
    const AIN: char = '\u{639}';

    /// The font with another `cmap`: it has the letters `first..=last` only.
    fn with_letters(font: &[u8], first: char, last: char) -> Vec<u8> {
        let mut font = font.to_vec();
        let mut cmap = Vec::new();
        for number in [0_u16, 1, 3, 10] {
            cmap.extend(number.to_be_bytes());
        }
        cmap.extend(12_u32.to_be_bytes());
        cmap.extend([0, 12, 0, 0]);
        // Glyph 36 is an "A" or a letter near it in both fonts.
        for number in [28, 0, 1, u32::from(first), u32::from(last), 36] {
            cmap.extend(number.to_be_bytes());
        }
        let record = (0..)
            .map(|table| 12 + 16 * table)
            .find(|&at| &font[at..at + 4] == b"cmap")
            .expect("cmap");
        font.resize(font.len().next_multiple_of(4), 0);
        let place = font.len() as u32;
        font[record + 8..record + 12].copy_from_slice(&place.to_be_bytes());
        font[record + 12..record + 16].copy_from_slice(&(cmap.len() as u32).to_be_bytes());
        font.extend(cmap);
        font
    }

    fn face(family: &str, monospace: bool, font: &[u8]) -> InstalledFace {
        InstalledFace {
            family: family.to_owned(),
            monospace,
            upright: true,
            weight: 400,
            letters: known_letters(font, 0),
        }
    }

    #[test]
    fn the_letters_of_a_font_are_read_from_its_file() {
        assert!(known_letters(HACK_REGULAR_BYTES, 0).is_empty());
        let font = with_letters(HACK_REGULAR_BYTES, ALEF, '\u{5D2}');
        let letters: Vec<char> = known_letters(&font, 0).into_iter().collect();
        assert_eq!(letters, [ALEF, '\u{5D1}', '\u{5D2}']);
        // Bundled fonts have the common format of the first plane.
        let maps = character_maps(OPEN_SANS_REGULAR_BYTES, 0).expect("maps");
        let has = |letter: char| maps.iter().any(|map| has_glyph(map, u32::from(letter)));
        assert!(has('A') && has('Я') && has('ґ') && !has(ALEF) && !has(AIN));
        // A broken file has no letters.
        for len in [0, 3, 11, 40, 200] {
            assert!(known_letters(&font[..len], 0).is_empty());
        }
        assert!(known_letters(b"ttcf\0\0\0\0\0\0\0\x01", 7).is_empty());
    }

    #[test]
    fn a_monospace_font_is_not_taken_and_the_fonts_together_have_all_letters() {
        let arabic = with_letters(OPEN_SANS_REGULAR_BYTES, '\u{620}', '\u{6D3}');
        let hebrew = with_letters(OPEN_SANS_REGULAR_BYTES, ALEF, '\u{5EA}');
        let both = with_letters(HACK_REGULAR_BYTES, ALEF, '\u{6D3}');
        let faces = [
            face("Some Mono", true, &both),
            face("Some Hebrew", false, &hebrew),
            InstalledFace {
                weight: 700,
                ..face("Some Arabic", false, &arabic)
            },
            face("Some Arabic", false, &arabic),
            face("Open Sans", false, OPEN_SANS_REGULAR_BYTES),
        ];
        assert_eq!(choose_faces(&faces), [3, 1]);
        assert!(choose_faces(&faces[..1]).is_empty(), "the system finds it");
    }

    /// What `eframe` finds for a letter comes last.
    #[test]
    fn a_message_is_drawn_with_the_proportional_font() {
        let sans = with_letters(OPEN_SANS_REGULAR_BYTES, '\u{620}', '\u{6D3}');
        let mono = with_letters(HACK_REGULAR_BYTES, ALEF, '\u{6D3}');
        let system = move |request: &FallbackRequest<'_>| {
            Some(FontInsert {
                name: "system".to_owned(),
                data: FontData::from_owned(mono.clone()),
                families: vec![InsertFontFamily {
                    family: request.family.clone(),
                    priority: FontPriority::Lowest,
                }],
            })
        };
        let ours = ScriptFonts::new(vec![("Some Arabic".to_owned(), sans, 0)]);
        let providers: Vec<Arc<dyn FontProvider>> = vec![Arc::new(system), Arc::new(ours)];
        let bundled = build_font_definitions_with(None);
        let mut fonts = Fonts::new(TextOptions::default(), bundled).with_font_providers(providers);
        let mut faces = |family: &FontFamily| {
            let font = egui::FontId::new(13.0, family.clone());
            let mut view = fonts.with_pixels_per_point(1.0);
            assert!(view.has_glyph(&font, AIN) && view.has_glyph(&font, ALEF));
            let known = view.characters(family);
            [AIN, ALEF].map(|letter| known.get(&letter).and_then(|names| names.first().cloned()))
        };
        for family in [
            FontFamily::Proportional,
            crate::fonts::family_semibold(),
            crate::fonts::family_italic(),
        ] {
            let [arabic, hebrew] = faces(&family);
            assert_eq!(arabic.as_deref(), Some("script:Some Arabic:0"));
            assert_eq!(hebrew.as_deref(), Some("system"), "nothing else has it");
        }
        let [arabic, _] = faces(&FontFamily::Monospace);
        assert_eq!(arabic.as_deref(), Some("system"), "code keeps its font");
    }
}
