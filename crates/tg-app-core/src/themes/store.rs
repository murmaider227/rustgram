//! The chosen theme and chat wallpaper in `tdata`, where Telegram Desktop keeps them.
//!
//! Port of `storage/localstorage.cpp` (`readThemeUsingKey`, `writeTheme`, `readBackground`,
//! `writeBackground`): one theme and one wallpaper for day mode and one of each for night mode,
//! the night-mode flag and the "tile" flags of the wallpapers. The file formats themselves are
//! `tg_storage::LocalStorage`; this module translates between them and `tg-theme`.

use std::sync::{Arc, Mutex};

use image::{Rgba, RgbaImage};
use tg_core::settings::EmbeddedThemeType;
use tg_storage::LocalStorage;
use tg_storage::local::{StoredBackground, StoredCloudThemeSettings, StoredTheme};
use tg_storage::qdatastream::QtColor;
use tg_theme::{
    CloudTheme, CloudThemeSettings, CloudThemeType, Color, EmbeddedType, SavedTheme, ThemeCache,
    ThemeObject, WallPaper,
};

/// `kWallPaperSidesLimit`: a stored picture whose sides add up to more is not read.
const WALLPAPER_SIDES_LIMIT: i64 = 10_000;

/// Gives access to the one [`LocalStorage`] of the process. Everything that writes
/// `tdata/settingss` has to go through the same object, or one writer drops what another wrote.
pub trait TdataAccess: Send + Sync {
    /// Runs `f` with the storage; does nothing while there is none (locked, shutting down).
    fn with_storage(&self, f: &mut dyn FnMut(&mut LocalStorage));
}

impl TdataAccess for Mutex<LocalStorage> {
    fn with_storage(&self, f: &mut dyn FnMut(&mut LocalStorage)) {
        if let Ok(mut storage) = self.lock() {
            f(&mut storage);
        }
    }
}

/// A chat wallpaper as it is stored: the description and, for pictures and patterns, the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedBackground {
    /// `Data::WallPaper`.
    pub paper: WallPaper,
    /// The picture, or the mask of a pattern.
    pub image: Option<RgbaImage>,
}

/// Reads and writes the saved theme and wallpaper.
#[derive(Clone)]
pub struct ThemeStore {
    access: Arc<dyn TdataAccess>,
}

impl ThemeStore {
    /// A store over the process's `tdata`.
    #[must_use]
    pub fn new(access: Arc<dyn TdataAccess>) -> Self {
        Self { access }
    }

    fn run<R>(&self, f: impl FnOnce(&mut LocalStorage) -> R) -> Option<R> {
        let mut f = Some(f);
        let mut out = None;
        self.access.with_storage(&mut |storage| {
            if let Some(f) = f.take() {
                out = Some(f(storage));
            }
        });
        out
    }

    /// Whether `tdata` says anything about the look (a new profile does not).
    #[must_use]
    pub fn has_saved_look(&self) -> bool {
        self.run(|storage| {
            let s = storage.settings();
            s.night_mode
                || s.theme_key_day != 0
                || s.theme_key_night != 0
                || s.use_global_background_keys
        })
        .unwrap_or(false)
    }

    /// `Window::Theme::IsNightMode` as saved. Night mode without a night theme is day mode
    /// (`InitialLoadTheme`).
    #[must_use]
    pub fn night_mode(&self) -> bool {
        self.run(|storage| storage.settings().night_mode && storage.settings().theme_key_night != 0)
            .unwrap_or(false)
    }

    /// Saves the night-mode flag.
    pub fn set_night_mode(&self, night: bool) {
        self.update_settings("night mode", |s| {
            std::mem::replace(&mut s.night_mode, night) != night
        });
    }

    /// Whether the wallpaper of the mode is tiled.
    #[must_use]
    pub fn tile(&self, night: bool) -> bool {
        self.run(|storage| {
            let s = storage.settings();
            if night { s.tile_night } else { s.tile_day }
        })
        .unwrap_or(false)
    }

    /// Saves whether the wallpaper of the mode is tiled.
    pub fn set_tile(&self, night: bool, tile: bool) {
        self.update_settings("wallpaper tiling", |s| {
            let slot = if night {
                &mut s.tile_night
            } else {
                &mut s.tile_day
            };
            std::mem::replace(slot, tile) != tile
        });
    }

    fn update_settings(
        &self,
        what: &str,
        change: impl FnOnce(&mut tg_storage::GlobalSettings) -> bool,
    ) {
        let written = self.run(|storage| {
            if change(storage.settings_mut()) {
                storage.write_settings()
            } else {
                Ok(())
            }
        });
        if let Some(Err(err)) = written {
            tracing::warn!(%err, "could not save the {what}");
        }
    }

    /// The theme saved for the mode; `None` is the default theme.
    #[must_use]
    pub fn read_theme(&self, night: bool) -> Option<SavedTheme> {
        match self.run(|storage| storage.read_theme(night))? {
            Ok(stored) => stored.map(saved_theme),
            Err(err) => {
                tracing::warn!(%err, night, "could not read the saved theme");
                None
            }
        }
    }

    /// Saves the theme of the mode; an empty `content` is the default theme.
    pub fn write_theme(&self, night: bool, theme: &SavedTheme) {
        let stored = stored_theme(theme);
        if let Some(Err(err)) = self.run(|storage| storage.write_theme(night, &stored)) {
            tracing::warn!(%err, night, "could not save the theme");
        }
    }

    /// The accent chosen for a built-in theme (`Core::Settings::themesAccentColors`).
    #[must_use]
    pub fn accent(&self, kind: EmbeddedType) -> Option<Color> {
        let settings = self.run(|storage| {
            tg_core::CoreSettings::load_from_local_storage(storage)
                .map_err(|err| tracing::warn!(%err, "could not read the saved accent colors"))
                .ok()
        })??;
        let kind = match kind {
            EmbeddedType::DayBlue => EmbeddedThemeType::DayBlue,
            EmbeddedType::Default => EmbeddedThemeType::Default,
            EmbeddedType::Night => EmbeddedThemeType::Night,
            EmbeddedType::NightGreen => EmbeddedThemeType::NightGreen,
        };
        settings.themes_accent_colors.get(kind).map(color_from_qt)
    }

    /// The wallpaper saved for the mode. `None`: the theme's own.
    #[must_use]
    pub fn read_background(&self, night: bool) -> Option<SavedBackground> {
        let stored = match self.run(|storage| storage.read_background(night))? {
            Ok(stored) => stored?,
            Err(err) => {
                tracing::warn!(%err, night, "could not read the saved wallpaper");
                return None;
            }
        };
        let paper = WallPaper::from_serialized(&stored.paper_serialized)?;
        let image = image_from_qt(&stored.image_data);
        let usable = image.is_some()
            || !paper.background_colors.is_empty()
            || paper.is_theme()
            || paper.is_default_wallpaper()
            || paper.is_legacy1_default();
        usable.then_some(SavedBackground { paper, image })
    }

    /// Saves the wallpaper of the mode.
    pub fn write_background(&self, night: bool, paper: &WallPaper, image: Option<&RgbaImage>) {
        let stored = StoredBackground {
            paper_serialized: paper.serialize(),
            image_data: image.map(image_to_qt).unwrap_or_default(),
        };
        if let Some(Err(err)) = self.run(|storage| storage.write_background(night, &stored)) {
            tracing::warn!(%err, night, "could not save the wallpaper");
        }
    }
}

/// Width, height and pixels as `QImage::Format_ARGB32_Premultiplied` has them in memory on a
/// little-endian machine: B, G, R, A.
fn image_to_qt(image: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + image.as_raw().len());
    out.extend_from_slice(&(image.width() as i32).to_le_bytes());
    out.extend_from_slice(&(image.height() as i32).to_le_bytes());
    for Rgba([r, g, b, a]) in image.pixels() {
        let premultiplied = |c: u8| ((u32::from(c) * u32::from(*a) + 127) / 255) as u8;
        out.extend_from_slice(&[premultiplied(*b), premultiplied(*g), premultiplied(*r), *a]);
    }
    out
}

fn image_from_qt(data: &[u8]) -> Option<RgbaImage> {
    let (width, rest) = data.split_first_chunk::<4>()?;
    let (height, pixels) = rest.split_first_chunk::<4>()?;
    let (width, height) = (i32::from_le_bytes(*width), i32::from_le_bytes(*height));
    if width <= 0
        || height <= 0
        || i64::from(width) + i64::from(height) > WALLPAPER_SIDES_LIMIT
        || pixels.len() as i64 != i64::from(width) * i64::from(height) * 4
    {
        return None;
    }
    let mut out = Vec::with_capacity(pixels.len());
    for &[b, g, r, a] in pixels.as_chunks::<4>().0 {
        let straight = |c: u8| match a {
            0 => 0,
            a => ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8,
        };
        out.extend_from_slice(&[straight(r), straight(g), straight(b), a]);
    }
    RgbaImage::from_raw(width as u32, height as u32, out)
}

const fn color_to_qt(c: Color) -> QtColor {
    QtColor::new(c.r, c.g, c.b, c.a)
}

const fn color_from_qt(c: QtColor) -> Color {
    Color::rgba(c.r, c.g, c.b, c.a)
}

/// `Data::CloudThemeType` as a number.
const fn variant_number(kind: CloudThemeType) -> i32 {
    match kind {
        CloudThemeType::Dark => 0,
        CloudThemeType::Light => 1,
    }
}

fn stored_theme(theme: &SavedTheme) -> StoredTheme {
    let SavedTheme { object, cache } = theme;
    StoredTheme {
        content: object.content.clone(),
        path_relative: object.path_relative.clone(),
        path_absolute: object.path_absolute.clone(),
        cloud_id: object.cloud.id,
        cloud_access_hash: object.cloud.access_hash,
        cloud_slug: object.cloud.slug.clone(),
        cloud_title: object.cloud.title.clone(),
        cloud_document_id: object.cloud.document_id,
        cloud_created_by: object.cloud.created_by,
        cloud_emoticon: object.cloud.emoticon.clone(),
        cloud_settings: object
            .cloud
            .settings
            .iter()
            .map(|(kind, s)| {
                let settings = StoredCloudThemeSettings {
                    accent_color: color_to_qt(s.accent_color),
                    outgoing_accent_color: s.outgoing_accent_color.map(color_to_qt),
                    outgoing_messages_colors: s
                        .outgoing_messages_colors
                        .iter()
                        .copied()
                        .map(color_to_qt)
                        .collect(),
                    paper_serialized: s
                        .paper
                        .as_ref()
                        .map(WallPaper::serialize)
                        .unwrap_or_default(),
                };
                (variant_number(*kind), settings)
            })
            .collect(),
        cache_palette_checksum: cache.palette_checksum,
        cache_content_checksum: cache.content_checksum,
        cache_colors: cache.colors.clone(),
        cache_background: cache.background.clone(),
        cache_tiled: cache.tiled,
    }
}

fn saved_theme(stored: StoredTheme) -> SavedTheme {
    let settings = stored
        .cloud_settings
        .into_iter()
        .filter_map(|(number, s)| {
            let kind = [CloudThemeType::Dark, CloudThemeType::Light]
                .into_iter()
                .find(|kind| variant_number(*kind) == number)?;
            let settings = CloudThemeSettings {
                paper: WallPaper::from_serialized(&s.paper_serialized),
                accent_color: color_from_qt(s.accent_color),
                outgoing_accent_color: s.outgoing_accent_color.map(color_from_qt),
                outgoing_messages_colors: s
                    .outgoing_messages_colors
                    .into_iter()
                    .map(color_from_qt)
                    .collect(),
            };
            Some((kind, settings))
        })
        .collect();
    SavedTheme {
        object: ThemeObject {
            path_relative: stored.path_relative,
            path_absolute: stored.path_absolute,
            content: stored.content,
            cloud: CloudTheme {
                id: stored.cloud_id,
                access_hash: stored.cloud_access_hash,
                slug: stored.cloud_slug,
                title: stored.cloud_title,
                document_id: stored.cloud_document_id,
                created_by: stored.cloud_created_by,
                users_count: 0,
                emoticon: stored.cloud_emoticon,
                settings,
            },
        },
        cache: ThemeCache {
            colors: stored.cache_colors,
            background: stored.cache_background,
            tiled: stored.cache_tiled,
            palette_checksum: stored.cache_palette_checksum,
            content_checksum: stored.cache_content_checksum,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(dir: &std::path::Path) -> ThemeStore {
        let storage = LocalStorage::open_or_init(dir).expect("tdata");
        ThemeStore::new(Arc::new(Mutex::new(storage)))
    }

    #[test]
    fn a_cloud_theme_and_its_mode_survive_a_restart() {
        let dir = tempfile::tempdir().expect("dir");
        let store = open(dir.path());
        assert!(!store.has_saved_look());
        let mut theme = SavedTheme::default();
        theme.object.content = b"windowBg: #112233;".to_vec();
        theme.object.path_absolute = "special://cloud/7.tdesktop-theme".to_owned();
        theme.object.cloud = CloudTheme {
            id: 9,
            access_hash: 8,
            slug: "NordDark".to_owned(),
            title: "Nord".to_owned(),
            document_id: 7,
            created_by: (5_u64 << 32) | 6,
            settings: [(
                CloudThemeType::Light,
                CloudThemeSettings {
                    paper: Some(WallPaper::construct_default()),
                    accent_color: Color::rgb(1, 2, 3),
                    outgoing_accent_color: Some(Color::rgb(4, 5, 6)),
                    outgoing_messages_colors: vec![Color::rgb(7, 8, 9)],
                },
            )]
            .into(),
            emoticon: "🐥".to_owned(),
            ..CloudTheme::default()
        };
        theme.cache.tiled = true;
        theme.cache.colors = vec![1, 2, 3, 4];
        store.write_theme(true, &theme);
        store.set_night_mode(true);

        let store = open(dir.path());
        assert!(store.has_saved_look());
        assert!(store.night_mode());
        assert_eq!(store.read_theme(true), Some(theme));
        assert_eq!(store.read_theme(false), None);
        // The default theme is no theme file at all.
        store.write_theme(true, &SavedTheme::default());
        assert!(!open(dir.path()).night_mode());
    }

    #[test]
    fn a_wallpaper_picture_survives_a_restart_in_its_own_mode() {
        let dir = tempfile::tempdir().expect("dir");
        let store = open(dir.path());
        let mut image = RgbaImage::from_pixel(3, 2, Rgba([10, 20, 30, 255]));
        image.put_pixel(2, 1, Rgba([0, 0, 0, 77]));
        let paper = WallPaper::custom().with_blurred(true);
        store.write_background(false, &paper, Some(&image));
        store.set_tile(false, true);
        store.set_tile(true, false);

        let store = open(dir.path());
        let saved = store.read_background(false).expect("the wallpaper");
        assert_eq!(saved.image.as_ref(), Some(&image));
        assert!(saved.paper.blurred && saved.paper.is_custom());
        assert!(store.tile(false) && !store.tile(true));
        assert_eq!(store.read_background(true), None);
    }

    #[test]
    fn pixels_are_stored_as_qt_has_them() {
        let image = RgbaImage::from_pixel(1, 1, Rgba([255, 128, 0, 128]));
        assert_eq!(
            image_to_qt(&image),
            [1, 0, 0, 0, 1, 0, 0, 0, 0, 64, 128, 128],
            "width, height, then premultiplied B G R A"
        );
        assert_eq!(image_from_qt(&[1, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
