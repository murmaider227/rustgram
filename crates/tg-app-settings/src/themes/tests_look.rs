//! Theme links, and the theme and wallpaper of one chat, against a server that is a table.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::{Context, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use image::{Rgba, RgbaImage};
use tg_app_core::themes::backend::{
    ChatLook, ChatThemeChoice, CloudDocumentRef, CloudThemeCreateRequest, CloudThemeInstallRequest,
    CloudThemeRecord, CloudThemeUpdateRequest, CloudThemesResult, CloudWallPaperRecord,
    CloudWallPapersResult, ThemesBackend, WallPaperLookup,
};
use tg_lang::tr;
use tg_theme::{
    CloudTheme, CloudThemeSettings, CloudThemeType, Color, ParsedTheme, WallPaper, WallPaperFlags,
    pack_theme,
};

use super::chat_look::chat_palette;
use super::{
    AppThemesHost, BackgroundApplyScope, BackgroundConfig, ChatBackground, StudioThemeChange,
    active_chat_background,
};

const PINK: Color = Color::rgb(0xff, 0x40, 0xa0);
const PATTERN: &[u8] = include_bytes!("assets/background.tgv");

/// A theme server.
#[derive(Default)]
struct Server {
    by_slug: Vec<CloudThemeRecord>,
    chat_themes: Vec<CloudThemeRecord>,
    files: Vec<(i64, Vec<u8>)>,
    look: Mutex<ChatLook>,
    wallpapers: Vec<CloudWallPaperRecord>,
    /// No connection: files do not come.
    offline: AtomicBool,
    installed: Mutex<Vec<(u64, u64)>>,
}

impl Server {
    fn file(&self, doc: &CloudDocumentRef) -> Result<Vec<u8>, String> {
        if self.offline.load(Ordering::Acquire) {
            return Err("connection lost".to_owned());
        }
        self.files
            .iter()
            .find(|(id, _)| *id == doc.id)
            .map(|(_, bytes)| bytes.clone())
            .ok_or_else(|| "FILE_ID_INVALID".to_owned())
    }
}

impl ThemesBackend for Server {
    fn get_themes(&self, _hash: i64) -> Result<CloudThemesResult, String> {
        Ok(CloudThemesResult::NotModified)
    }
    fn get_theme_by_slug(&self, slug: &str) -> Result<CloudThemeRecord, String> {
        self.by_slug
            .iter()
            .find(|r| r.theme.slug == slug)
            .cloned()
            .ok_or_else(|| "rpc error 400: THEME_FORMAT_INVALID".to_owned())
    }
    fn chat_look(&self, _peer_id: i64) -> ChatLook {
        self.look.lock().expect("look").clone()
    }
    fn get_chat_themes(&self, _hash: i64) -> Result<CloudThemesResult, String> {
        Ok(CloudThemesResult::Themes {
            hash: 1,
            themes: self.chat_themes.clone(),
        })
    }
    fn upload_theme(
        &self,
        _: &str,
        _: &[u8],
        _: Option<&[u8]>,
    ) -> Result<CloudDocumentRef, String> {
        Err(String::new())
    }
    fn create_theme(&self, _: &CloudThemeCreateRequest) -> Result<CloudThemeRecord, String> {
        Err(String::new())
    }
    fn update_theme(&self, _: &CloudThemeUpdateRequest) -> Result<CloudThemeRecord, String> {
        Err(String::new())
    }
    fn install_theme(&self, req: &CloudThemeInstallRequest) -> Result<(), String> {
        let mut installed = self.installed.lock().expect("installed");
        installed.extend(req.theme_id);
        Ok(())
    }
    fn download_theme_bytes(&self, doc: &CloudDocumentRef) -> Result<Vec<u8>, String> {
        self.file(doc)
    }
    fn set_chat_theme(&self, _: i64, _: &ChatThemeChoice) -> Result<(), String> {
        Ok(())
    }
    fn get_wallpapers(&self, _: i64) -> Result<CloudWallPapersResult, String> {
        Ok(CloudWallPapersResult::NotModified)
    }
    fn get_multi_wallpapers(
        &self,
        _: &[WallPaperLookup],
    ) -> Result<Vec<CloudWallPaperRecord>, String> {
        Ok(self.wallpapers.clone())
    }
    fn save_wallpaper(&self, _: &CloudWallPaperRecord, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn install_wallpaper(&self, _: &CloudWallPaperRecord) -> Result<(), String> {
        Ok(())
    }
    fn upload_wallpaper(
        &self,
        _: &[u8],
        _: &str,
        _: bool,
        _: &CloudWallPaperRecord,
    ) -> Result<CloudWallPaperRecord, String> {
        Err(String::new())
    }
    fn set_chat_wallpaper(
        &self,
        _: i64,
        _: Option<&CloudWallPaperRecord>,
        _: bool,
        _: bool,
        _: Option<i32>,
    ) -> Result<(), String> {
        Ok(())
    }
    fn download_wallpaper_bytes(&self, doc: &CloudDocumentRef) -> Result<Vec<u8>, String> {
        self.file(doc)
    }
}

fn document(id: i64) -> Option<CloudDocumentRef> {
    Some(CloudDocumentRef {
        id,
        ..CloudDocumentRef::default()
    })
}

fn pattern_paper(document_id: i64) -> CloudWallPaperRecord {
    let mut wallpaper = WallPaper::new(500)
        .with_background_colors(vec![PINK, Color::rgb(1, 2, 3)])
        .with_pattern_intensity(40);
    wallpaper.flags = WallPaperFlags::PATTERN;
    wallpaper.slug = "stars".to_owned();
    CloudWallPaperRecord {
        wallpaper,
        motion: false,
        is_no_file: false,
        document: document(document_id),
    }
}

/// A theme without a file, as the chat themes are.
fn chat_theme(slug: &str) -> CloudThemeRecord {
    let paper = pattern_paper(7);
    let settings = CloudThemeSettings {
        paper: Some(paper.wallpaper.clone()),
        accent_color: Color::rgb(0xe0, 0x5a, 0x2b),
        outgoing_accent_color: None,
        outgoing_messages_colors: vec![Color::rgb(0xff, 0xe5, 0xd0)],
    };
    CloudThemeRecord {
        theme: CloudTheme {
            id: 21,
            access_hash: 22,
            slug: slug.to_owned(),
            title: "Home".to_owned(),
            emoticon: "🏠".to_owned(),
            settings: [(CloudThemeType::Light, settings)].into(),
            ..CloudTheme::default()
        },
        papers: [(CloudThemeType::Light, paper)].into(),
        ..CloudThemeRecord::default()
    }
}

fn window(server: &Arc<Server>) -> Harness<'static> {
    let mut harness = Harness::builder()
        .with_size(Vec2::new(900.0, 700.0))
        .build_ui(|ui| {
            AppThemesHost::update_and_render(
                ui.ctx(),
                egui::Color32::from_black_alpha(80),
                egui::Color32::GRAY,
            );
        });
    AppThemesHost::set_backend(&harness.ctx, Arc::clone(server) as Arc<dyn ThemesBackend>);
    harness.step();
    harness
}

fn open_link(harness: &mut Harness<'_>, slug: &str, until: &str) {
    AppThemesHost::open_theme_deep_link(&harness.ctx, slug, None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while harness.query_by_label(until).is_none() {
        assert!(std::time::Instant::now() < deadline, "no {until:?}");
        std::thread::sleep(std::time::Duration::from_millis(5));
        harness.step();
    }
}

#[test]
fn a_link_to_a_theme_file_shows_it_and_applies_it() {
    let file = pack_theme(&ParsedTheme {
        palette: b"windowBg: #ff40a0;\n".to_vec(),
        ..ParsedTheme::default()
    })
    .expect("theme file");
    let theme = CloudTheme {
        id: 11,
        access_hash: 12,
        slug: "PinkNight".to_owned(),
        title: "Pink Night".to_owned(),
        document_id: 13,
        ..CloudTheme::default()
    };
    let server = Arc::new(Server {
        by_slug: vec![CloudThemeRecord {
            theme: theme.clone(),
            document: document(13),
            ..CloudThemeRecord::default()
        }],
        files: vec![(13, file.clone())],
        ..Server::default()
    });
    let mut harness = window(&server);
    open_link(&mut harness, "PinkNight", &tr::lng_theme_preview_apply());
    assert!(AppThemesHost::take_app_theme_change(&harness.ctx).is_none());
    #[cfg(target_os = "linux")]
    if let Some(dir) = std::env::var_os("RUSTGRAM_LOOK_SHOTS") {
        harness
            .render()
            .expect("picture")
            .save(std::path::Path::new(&dir).join("theme_link.png"))
            .expect("save");
    }
    harness.get_by_label(&tr::lng_theme_preview_apply()).click();
    harness.step();
    harness.step();
    assert!(!AppThemesHost::is_theme_link_open(&harness.ctx));
    let change = AppThemesHost::take_app_theme_change(&harness.ctx);
    let Some(StudioThemeChange::Test(applied)) = change else {
        panic!("the theme goes on trial, not {change:?}");
    };
    assert_eq!(applied.palette.window_bg, PINK);
    assert_eq!(applied.saved.object.content, file);
    assert_eq!(applied.saved.object.cloud, theme);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while server.installed.lock().expect("installed").is_empty() {
        assert!(std::time::Instant::now() < deadline, "account.installTheme");
        std::thread::yield_now();
    }
    assert_eq!(*server.installed.lock().expect("installed"), [(11, 12)]);
}

#[test]
fn a_link_to_colors_only_applies_them_with_their_wallpaper() {
    let server = Arc::new(Server {
        by_slug: vec![chat_theme("HomeTheme")],
        files: vec![(7, PATTERN.to_vec())],
        ..Server::default()
    });
    let mut harness = window(&server);
    open_link(&mut harness, "HomeTheme", &tr::lng_chat_theme_apply());
    harness.get_by_label(&tr::lng_chat_theme_apply()).click();
    harness.step();
    harness.step();
    let change = AppThemesHost::take_app_theme_change(&harness.ctx);
    let Some(StudioThemeChange::Keep(applied)) = change else {
        panic!("applied at once, not {change:?}");
    };
    assert_eq!(applied.palette.msg_out_bg, Color::rgb(0xff, 0xe5, 0xd0));
    let wallpaper = applied.wallpaper.expect("the wallpaper of the theme");
    assert!(wallpaper.has_svg_pattern());
    assert_eq!(wallpaper.wallpaper.slug, "stars");
}

#[test]
fn a_theme_for_phones_only_says_so() {
    let mut harness = window(&Arc::new(Server::default()));
    open_link(&mut harness, "PhoneOnly", &tr::lng_theme_no_desktop());
    harness.get_by_label(&tr::lng_box_ok()).click();
    harness.step();
    harness.step();
    assert!(!AppThemesHost::is_theme_link_open(&harness.ctx));
}

fn wait_for_background(ctx: &Context, peer: i64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let _ = chat_palette(ctx, peer, false);
        let shared = active_chat_background(ctx);
        if shared.lock().expect("background").has_peer_override(peer) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the chat's wallpaper");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_chat_shows_its_theme_and_a_wallpaper_of_its_own_wins() {
    let mut photo = std::io::Cursor::new(Vec::new());
    RgbaImage::from_fn(5, 3, |x, _| Rgba([x as u8 * 50, 7, 7, 255]))
        .write_to(&mut photo, image::ImageFormat::Png)
        .expect("png");
    let server = Arc::new(Server {
        chat_themes: vec![chat_theme("")],
        files: vec![(7, PATTERN.to_vec()), (8, photo.into_inner())],
        ..Server::default()
    });
    let ctx = Context::default();
    AppThemesHost::set_backend(&ctx, Arc::clone(&server) as Arc<dyn ThemesBackend>);
    let config = || {
        let shared = active_chat_background(&ctx);
        let shared = shared.lock().expect("background");
        shared.resolve_for_peer(Some(42)).clone()
    };
    assert!(chat_palette(&ctx, 42, false).is_none());
    assert!(!config().wallpaper.is_theme() && config().wallpaper.slug.is_empty());

    server.look.lock().expect("look").theme_token = "🏠".to_owned();
    wait_for_background(&ctx, 42);
    let palette = chat_palette(&ctx, 42, false).expect("the colors of the theme");
    assert_eq!(
        palette.msg_out_bg,
        egui::Color32::from_rgb(0xff, 0xe5, 0xd0)
    );
    assert_eq!(config().wallpaper.slug, "stars");
    assert!(config().has_svg_pattern());

    let mut own = pattern_paper(8);
    own.wallpaper = WallPaper::new(600);
    server.look.lock().expect("look").wallpaper = Some(own);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while config().custom_image.is_none() {
        assert!(chat_palette(&ctx, 42, false).is_some(), "the theme stays");
        assert!(std::time::Instant::now() < deadline, "the photo");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(config().wallpaper.id, 600);

    *server.look.lock().expect("look") = ChatLook::default();
    assert!(chat_palette(&ctx, 42, false).is_none());
    assert!(config().custom_image.is_none(), "back to the common one");
}

/// The memory of a picture that is gone can be given to the next one: the texture of the old one
/// must not be shown for it.
#[test]
fn a_new_picture_never_gets_the_texture_of_an_old_one() {
    let ctx = Context::default();
    let mut background = ChatBackground::new();
    let mut seen = std::collections::HashSet::new();
    for shade in 0..200_u8 {
        let picture = RgbaImage::from_pixel(2, 2, Rgba([shade, 0, 0, 255]));
        let config = BackgroundConfig::from_image(picture, false, false);
        let texture = background.texture_for_config(&ctx, &config, 384);
        assert!(seen.insert(texture.id()), "picture {shade}");
    }
}

/// Photos are up to 2960 pixels wide: only a few stay on the graphics card.
#[test]
fn few_textures_of_photos_are_kept() {
    let ctx = Context::default();
    let mut background = ChatBackground::new();
    for shade in 0..20_u8 {
        let picture = RgbaImage::from_pixel(64, 64, Rgba([shade, 0, 0, 255]));
        let config = BackgroundConfig::from_image(picture, false, false);
        let _ = background.texture_for_config(&ctx, &config, 384);
    }
    let textures = ctx.tex_manager();
    let kept = textures
        .read()
        .allocated()
        .filter(|(_, meta)| meta.size == [64, 64])
        .count();
    assert!(kept <= 6, "{kept} photos");
}

fn png(picture: &RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

/// A pattern can be a PNG: what is transparent in it is not drawn.
#[test]
fn a_png_pattern_keeps_its_transparency() {
    let mut mask = RgbaImage::new(8, 8);
    mask.put_pixel(3, 3, Rgba([0, 0, 0, 255]));
    let server = Server {
        files: vec![(7, png(&mask))],
        ..Server::default()
    };
    let loaded = super::link::load_wallpaper(&server, &pattern_paper(7)).expect("the pattern");
    let drawn = loaded.pattern_image.expect("a drawn pattern");
    assert_eq!(drawn.get_pixel(3, 3).0[3], 255);
    assert_eq!(drawn.get_pixel(0, 0).0[3], 0, "nothing is drawn here");
}

/// A very wide mask (a broken file) must not be blown up to the height of the window.
#[test]
fn a_very_wide_pattern_does_not_take_all_memory() {
    let paper = pattern_paper(7).wallpaper;
    let mask = RgbaImage::from_pixel(9_000, 1, Rgba([0, 0, 0, 255]));
    let config = BackgroundConfig::from_saved(paper, Some(mask), false);
    let widest = config.pattern_image.as_ref().map(|mask| mask.width());
    assert!(widest <= Some(40), "{widest:?} to 1");
    let drawn = ChatBackground::new().render_image(&config, 64, 64, 0);
    assert_eq!(drawn.dimensions(), (64, 64));
}

/// The chat was opened without a connection: its wallpaper comes when there is one.
#[test]
fn the_wallpaper_of_a_chat_is_asked_for_again_after_a_failure() {
    tg_app_core::clock::init_test_clock();
    let server = Arc::new(Server {
        files: vec![(7, PATTERN.to_vec())],
        ..Server::default()
    });
    server.offline.store(true, Ordering::Release);
    server.look.lock().expect("look").wallpaper = Some(pattern_paper(7));
    let ctx = Context::default();
    AppThemesHost::set_backend(&ctx, Arc::clone(&server) as Arc<dyn ThemesBackend>);
    let has_wallpaper = || {
        let _ = chat_palette(&ctx, 42, false);
        let shared = active_chat_background(&ctx);
        shared.lock().expect("background").has_peer_override(42)
    };
    for _ in 0..40 {
        assert!(!has_wallpaper());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    server.offline.store(false, Ordering::Release);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !has_wallpaper() {
        assert!(std::time::Instant::now() < deadline, "the wallpaper");
        tg_app_core::clock::advance_test_now(std::time::Duration::from_secs(1));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn shown_in_picker(ctx: &Context) -> BackgroundConfig {
    AppThemesHost::with_studio(ctx, |studio| studio.bg_picker.preview.config.clone())
        .expect("studio")
}

fn open_wallpaper_link(harness: &Harness<'_>, slug: &str, colors: bool) {
    AppThemesHost::open_background_deep_link(&harness.ctx, slug, colors, false, false, None, None);
}

/// `t.me/bg/<name>`: the pattern and the photo behind the link, not the ones of the default
/// wallpaper.
#[test]
fn a_wallpaper_link_shows_and_applies_its_own_picture() {
    let own_pattern = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><circle cx="4" cy="4" r="3"/></svg>"#;
    let photo = RgbaImage::from_fn(5, 3, |x, _| Rgba([x as u8 * 50, 7, 7, 255]));
    for (paper, file) in [
        (pattern_paper(7), own_pattern.to_vec()),
        (
            CloudWallPaperRecord {
                wallpaper: WallPaper::new(600),
                ..pattern_paper(7)
            },
            png(&photo),
        ),
    ] {
        let is_photo = !paper.wallpaper.is_pattern();
        let server = Arc::new(Server {
            files: vec![(7, file.clone())],
            wallpapers: vec![paper],
            ..Server::default()
        });
        let mut harness = window(&server);
        open_wallpaper_link(&harness, "mine", false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let config = loop {
            harness.step();
            let config = shown_in_picker(&harness.ctx);
            let there = if is_photo {
                config.custom_image.as_deref() == Some(&photo)
            } else {
                config.pattern_bytes.as_deref() == Some(&file)
            };
            if there {
                break config;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "photo: {is_photo}; the picture of the link is not shown"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(config.wallpaper.is_pattern(), !is_photo);
        assert!(config.image_to_save().is_some(), "it can be saved");
        AppThemesHost::with_studio(&harness.ctx, |studio| {
            let scope = BackgroundApplyScope::AllChats;
            let picker = &studio.bg_picker;
            picker.preview.apply_to(&mut studio.chat_background, scope);
            assert!(studio.chat_background.chosen().image_to_save().is_some());
        });
    }
}

/// `t.me/bg/11223300`: a link has colors only, no transparency, or the chats have no background.
#[test]
fn a_color_link_cannot_make_the_chats_transparent() {
    let harness = window(&Arc::new(Server::default()));
    let before = shown_in_picker(&harness.ctx).wallpaper.background_colors;
    open_wallpaper_link(&harness, "11223300", true);
    let colors = shown_in_picker(&harness.ctx).wallpaper.background_colors;
    assert!(colors.iter().all(|color| color.a == 255), "{colors:?}");
    assert_eq!(colors, before, "not a link to a color");
    open_wallpaper_link(&harness, "112233", true);
    let colors = shown_in_picker(&harness.ctx).wallpaper.background_colors;
    assert_eq!(colors, [Color::rgb(0x11, 0x22, 0x33)]);
}

/// The dimming of a photo goes to the other person and comes from there as its intensity
/// (`SessionController::backgroundData`).
#[test]
fn the_dimming_of_a_chat_photo_is_shared() {
    let photo = RgbaImage::from_fn(5, 3, |x, _| Rgba([x as u8 * 50, 7, 7, 255]));
    let server = Arc::new(Server {
        files: vec![(7, png(&photo))],
        ..Server::default()
    });
    let mut paper = pattern_paper(7);
    paper.wallpaper = WallPaper::new(600).with_pattern_intensity(70);
    server.look.lock().expect("look").wallpaper = Some(paper);
    let ctx = Context::default();
    AppThemesHost::set_backend(&ctx, server as Arc<dyn ThemesBackend>);
    wait_for_background(&ctx, 42);
    let shared = active_chat_background(&ctx);
    let mut config = {
        let shared = shared.lock().expect("background");
        shared.resolve_for_peer(Some(42)).clone()
    };
    assert_eq!(config.dark_dimming, 70, "as the server says");
    config.dark_dimming = 35;
    let preview = super::BackgroundPreviewState::new(config, true, None);
    assert_eq!(preview.to_cloud_record().wallpaper.intensity, 35);
}
