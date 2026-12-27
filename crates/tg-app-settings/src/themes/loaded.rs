//! A theme with everything needed to apply it and to save it.
//!
//! Port of `Window::Theme::Preview` / `Saved` and the loading half of
//! `window/themes/window_theme.cpp` (`InitializeFromSaved`, `PreviewFromFile`,
//! `ApplyDefaultWithPath`).

use tg_theme::{
    CloudTheme, Color, Colorizer, EmbeddedType, Palette, SavedTheme, ThemeError, ThemeInstance,
    ThemeObject, colorize_image, colorizer_from, embedded_scheme, embedded_theme_bytes,
    embedded_themes, load_from_cache, load_theme_from_bytes, parse_theme, prepare_embedded_palette,
    theme_from_chat_theme,
};

use super::chat_background::BackgroundConfig;

/// A theme that can be applied to the window and written to `tdata`.
#[derive(Debug, Clone)]
pub struct LoadedTheme {
    /// What `tdata` keeps: the file, where it came from, and the prepared colors.
    pub saved: SavedTheme,
    /// The colors.
    pub palette: Palette,
    /// The chat background of the theme file, if it has one.
    pub background: Option<BackgroundConfig>,
    /// The wallpaper to choose together with the theme: a cloud theme without a file names one.
    pub wallpaper: Option<BackgroundConfig>,
}

impl LoadedTheme {
    fn from_instance(mut object: ThemeObject, instance: ThemeInstance) -> Self {
        let ThemeInstance {
            palette,
            background,
            cached,
            tiled,
        } = instance;
        if object.path_absolute.is_empty() {
            object.path_absolute.clone_from(&object.path_relative);
        }
        Self {
            saved: SavedTheme {
                object,
                cache: cached,
            },
            palette,
            background: background.map(|image| BackgroundConfig::from_theme_image(image, tiled)),
            wallpaper: None,
        }
    }

    /// One of the built-in themes. Classic is not a file, so its `saved` part is empty.
    #[must_use]
    pub fn embedded(kind: EmbeddedType, accent: Option<Color>) -> Self {
        let scheme = embedded_scheme(kind);
        let colorizer = accent
            .map(|accent| colorizer_from(&scheme, accent))
            .unwrap_or_default();
        if let Some(content) = embedded_theme_bytes(kind)
            && let Ok(instance) = load_theme_from_bytes(content, &colorizer, None, true)
        {
            let object = ThemeObject {
                path_relative: scheme.path.to_owned(),
                path_absolute: scheme.path.to_owned(),
                content: content.to_vec(),
                cloud: CloudTheme::default(),
            };
            return Self::from_instance(object, instance);
        }
        Self {
            saved: SavedTheme::default(),
            palette: prepare_embedded_palette(kind, accent).unwrap_or_default(),
            background: None,
            wallpaper: None,
        }
    }

    /// A theme file, from the disk (`path`) or of a cloud theme.
    pub fn from_file(content: &[u8], path: &str, cloud: CloudTheme) -> Result<Self, ThemeError> {
        let instance = load_theme_from_bytes(content, &Colorizer::default(), None, true)?;
        let object = ThemeObject {
            path_relative: path.to_owned(),
            path_absolute: path.to_owned(),
            content: content.to_vec(),
            cloud,
        };
        Ok(Self::from_instance(object, instance))
    }

    /// A cloud theme without a file: colors made of its settings (`PreviewFromChatTheme`).
    #[must_use]
    pub fn from_chat_theme(cloud: &CloudTheme, dark: bool) -> Option<Self> {
        let (saved, palette) = theme_from_chat_theme(cloud, dark)?;
        Some(Self {
            saved,
            palette,
            background: None,
            wallpaper: None,
        })
    }

    /// A theme read from `tdata` (`InitializeFromSaved`).
    #[must_use]
    pub fn from_saved(saved: SavedTheme, night: bool) -> Option<Self> {
        let SavedTheme { object, cache } = saved;
        if let Some(instance) = load_from_cache(&object.content, &cache) {
            return Some(Self::from_instance(object, instance));
        }
        if !object.cloud.emoticon.is_empty()
            && let Some(theme) = Self::from_chat_theme(&object.cloud, night)
        {
            return Some(theme);
        }
        match load_theme_from_bytes(&object.content, &Colorizer::default(), None, true) {
            Ok(instance) => Some(Self::from_instance(object, instance)),
            Err(err) => {
                tracing::warn!(%err, path = object.path_absolute, "could not load the saved theme");
                None
            }
        }
    }

    /// Which built-in theme this is (`CurrentEmbeddedType`); `None` for a file or cloud theme.
    #[must_use]
    pub fn embedded_type(&self) -> Option<EmbeddedType> {
        embedded_type_of(&self.saved)
    }
}

/// The chat background of a built-in theme; `None` for Classic, which has the default wallpaper.
#[must_use]
pub fn embedded_background(kind: EmbeddedType, accent: Option<Color>) -> Option<BackgroundConfig> {
    let parsed = parse_theme(embedded_theme_bytes(kind)?, false, None).ok()?;
    let mut image = image::load_from_memory(&parsed.background).ok()?.to_rgba8();
    if let Some(accent) = accent {
        colorize_image(&mut image, &colorizer_from(&embedded_scheme(kind), accent));
    }
    Some(BackgroundConfig::from_theme_image(image, parsed.tiled))
}

/// Which built-in theme `saved` stands for; an empty one is Classic.
#[must_use]
pub fn embedded_type_of(saved: &SavedTheme) -> Option<EmbeddedType> {
    let object = &saved.object;
    if object.cloud.id != 0 {
        return None;
    }
    if object.content.is_empty() {
        return Some(EmbeddedType::Default);
    }
    embedded_themes()
        .iter()
        .find(|scheme| scheme.path == object.path_absolute)
        .map(|scheme| scheme.kind)
}
