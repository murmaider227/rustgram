//! Finds installed fonts for Arabic and Hebrew that are not monospace
//! ([`tg_ui::script_fonts`]).

use std::sync::Arc;

use resvg::usvg::fontdb::{Database, Style};
use tg_ui::script_fonts::{InstalledFace, ScriptFonts, choose_faces, known_letters};

/// Looks through the installed fonts on another thread and gives `ctx` the ones it needs. Only
/// fontconfig answers with a monospace font, so other systems keep their own order.
pub fn install(ctx: &egui::Context) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("tg-script-fonts".to_owned())
        .spawn(move || {
            let mut installed = Database::new();
            installed.load_system_fonts();
            let fonts = proportional_fonts(&installed);
            if !fonts.is_empty() {
                ctx.add_font_provider(Arc::new(ScriptFonts::new(fonts)));
            }
        });
    if let Err(err) = spawned {
        tracing::debug!("the fonts for Arabic and Hebrew stay as they are: {err}");
    }
}

/// Family name, file and index of the chosen fonts.
fn proportional_fonts(installed: &Database) -> Vec<(String, Vec<u8>, u32)> {
    let (ids, faces): (Vec<_>, Vec<_>) = installed
        .faces()
        .filter_map(|face| {
            let family = face.families.first()?.0.clone();
            let letters = installed.with_face_data(face.id, known_letters)?;
            let found = InstalledFace {
                // Not every monospace font says so.
                monospace: face.monospaced || family.contains("Mono"),
                upright: face.style == Style::Normal,
                weight: face.weight.0,
                letters,
                family,
            };
            Some((face.id, found))
        })
        .unzip();
    choose_faces(&faces)
        .into_iter()
        .filter_map(|chosen| {
            let (bytes, index) =
                installed.with_face_data(ids[chosen], |font, index| (font.to_vec(), index))?;
            Some((faces[chosen].family.clone(), bytes, index))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_without_these_letters_are_not_taken() {
        let mut installed = Database::new();
        installed.load_font_data(tg_ui::fonts::OPEN_SANS_REGULAR_BYTES.to_vec());
        installed.load_font_data(tg_ui::fonts::HACK_REGULAR_BYTES.to_vec());
        assert_eq!(installed.len(), 2);
        assert!(proportional_fonts(&installed).is_empty());
    }
}
