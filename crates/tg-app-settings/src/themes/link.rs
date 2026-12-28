//! `t.me/addtheme/...`: the theme behind the link is loaded, shown and applied.
//!
//! Port of `Data::CloudThemes::resolve` / `showPreview` (`data/data_cloud_themes.cpp`) and of the
//! theme preview of `media/view/media_view_overlay_widget.cpp` (`initThemePreview`).

use std::sync::{Arc, mpsc};

use egui::{Color32, Context, Pos2, Rect, RichText, TextureHandle, TextureOptions, Vec2};
use image::RgbaImage;
use tg_app_core::themes::backend::{
    CloudThemeInstallRequest, CloudThemeRecord, CloudWallPaperRecord, ThemesBackend,
};
use tg_lang::tr;
use tg_theme::{ThemeInstance, chat_theme_variant};

use super::chat_background::{BackgroundConfig, ChatBackground, rgba_to_color_image};
use super::loaded::LoadedTheme;
use super::preview::{PreviewType, generate_theme_preview};

/// Why a theme link opens nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LinkError {
    /// The theme has no version for the desktop.
    NoDesktop,
    /// The file is not a theme.
    Invalid,
    /// The server or the network.
    Request(String),
}

/// A theme that was loaded from a link.
pub(super) struct LinkTheme {
    pub record: CloudThemeRecord,
    pub loaded: Box<LoadedTheme>,
    /// The drawn window with the theme. Only themes with a file are shown like this.
    preview: Option<RgbaImage>,
}

/// What the person did with the box.
pub(super) enum LinkAction {
    Apply(Box<LinkTheme>),
    Close,
}

enum State {
    Loading(mpsc::Receiver<Result<LinkTheme, LinkError>>),
    Ready(Box<LinkTheme>, Option<TextureHandle>),
    Failed(String),
}

/// The box of a theme link.
pub(super) struct ThemeLinkBox {
    title: String,
    state: State,
}

/// Downloads a wallpaper with its picture or pattern.
pub(super) fn load_wallpaper(
    backend: &dyn ThemesBackend,
    record: &CloudWallPaperRecord,
) -> Result<BackgroundConfig, String> {
    let paper = record.wallpaper.clone();
    let Some(document) = &record.document else {
        return Ok(BackgroundConfig::from_saved(paper, None, false));
    };
    let bytes = backend.download_wallpaper_bytes(document)?;
    if paper.is_pattern() && ChatBackground::is_svg_or_tgv_pattern_bytes(&bytes) {
        return ChatBackground::load_pattern_from_bytes(&bytes, paper).map_err(|e| e.to_string());
    }
    if paper.is_pattern() {
        let mask = ChatBackground::decode_picture(&bytes).map_err(|e| e.to_string())?;
        return Ok(BackgroundConfig::from_saved(paper, Some(mask), false));
    }
    let picture = ChatBackground::load_config_from_bytes(&bytes).map_err(|e| e.to_string())?;
    Ok(BackgroundConfig {
        wallpaper: paper,
        ..picture
    })
}

/// A cloud theme as something that can be applied: its file, or the colors of its settings and
/// the wallpaper they name. Asks the server, so not for the interface thread.
pub(super) fn load_cloud_theme(
    backend: &dyn ThemesBackend,
    record: &CloudThemeRecord,
    dark: bool,
) -> Result<LoadedTheme, LinkError> {
    if let Some(document) = &record.document {
        let bytes = backend
            .download_theme_bytes(document)
            .map_err(LinkError::Request)?;
        let path = tg_theme::cached_theme_path(record.theme.document_id);
        return LoadedTheme::from_file(&bytes, &path, record.theme.clone())
            .map_err(|_| LinkError::Invalid);
    }
    let mut loaded =
        LoadedTheme::from_chat_theme(&record.theme, dark).ok_or(LinkError::NoDesktop)?;
    if let Some((kind, _)) = chat_theme_variant(&record.theme, dark)
        && let Some(paper) = record.papers.get(&kind)
    {
        match load_wallpaper(backend, paper) {
            Ok(wallpaper) => loaded.wallpaper = Some(wallpaper),
            Err(err) => tracing::warn!(%err, "the wallpaper of the theme did not load"),
        }
    }
    Ok(loaded)
}

fn resolve(backend: &dyn ThemesBackend, slug: &str, dark: bool) -> Result<LinkTheme, LinkError> {
    let record = backend.get_theme_by_slug(slug).map_err(|err| {
        if err.contains("THEME_FORMAT_INVALID") {
            LinkError::NoDesktop
        } else {
            LinkError::Request(err)
        }
    })?;
    let loaded = Box::new(load_cloud_theme(backend, &record, dark)?);
    let preview = record.document.is_some().then(|| {
        let background = loaded
            .background
            .clone()
            .unwrap_or_else(BackgroundConfig::classic_meadow);
        let instance = ThemeInstance {
            palette: loaded.palette.clone(),
            background: Some(ChatBackground::new().render_image(&background, 400, 400, 0)),
            cached: Default::default(),
            tiled: false,
        };
        generate_theme_preview(&instance, PreviewType::Extended, None)
    });
    Ok(LinkTheme {
        record,
        loaded,
        preview,
    })
}

/// Tells the account which theme is used (`account.installTheme`), without waiting.
pub(super) fn report_installed(
    backend: Arc<dyn ThemesBackend>,
    record: &CloudThemeRecord,
    dark: bool,
) {
    let request = CloudThemeInstallRequest {
        dark,
        theme_id: Some((record.theme.id, record.theme.access_hash)),
        slug: None,
        base_theme: None,
    };
    let spawned = std::thread::Builder::new()
        .name("tg-theme-install".to_owned())
        .spawn(move || {
            if let Err(err) = backend.install_theme(&request) {
                tracing::warn!(%err, "account.installTheme failed");
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "account.installTheme was not sent");
    }
}

impl ThemeLinkBox {
    /// Starts loading the theme behind `slug`.
    pub fn open(
        ctx: &Context,
        backend: Option<Arc<dyn ThemesBackend>>,
        slug: &str,
        title: Option<&str>,
        dark: bool,
    ) -> Self {
        let title = title.filter(|t| !t.trim().is_empty()).unwrap_or(slug);
        let state = match backend {
            None => State::Failed(tr::lng_theme_no_desktop()),
            Some(backend) => {
                let (tx, rx) = mpsc::channel();
                let (ctx, slug) = (ctx.clone(), slug.to_owned());
                let spawned = std::thread::Builder::new()
                    .name("tg-theme-link".to_owned())
                    .spawn(move || {
                        let _ = tx.send(resolve(backend.as_ref(), &slug, dark));
                        ctx.request_repaint();
                    });
                match spawned {
                    Ok(_) => State::Loading(rx),
                    Err(err) => State::Failed(err.to_string()),
                }
            }
        };
        Self {
            title: title.to_owned(),
            state,
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let State::Loading(rx) = &self.state else {
            return;
        };
        self.state = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => State::Failed(tr::lng_theme_preview_invalid()),
            Ok(Ok(theme)) => {
                let texture = theme.preview.as_ref().map(|image| {
                    ctx.load_texture(
                        "tg_theme_link_preview",
                        rgba_to_color_image(image),
                        TextureOptions::LINEAR,
                    )
                });
                State::Ready(Box::new(theme), texture)
            }
            Ok(Err(LinkError::NoDesktop)) => State::Failed(tr::lng_theme_no_desktop()),
            Ok(Err(LinkError::Invalid)) => State::Failed(tr::lng_theme_preview_invalid()),
            Ok(Err(LinkError::Request(err))) => State::Failed(
                tg_app_core::user_error::resolve_cloud_theme(&err)
                    .into_text()
                    .unwrap_or_else(tr::lng_theme_preview_invalid),
            ),
        };
    }

    /// Draws the box over the window.
    pub fn show(
        &mut self,
        ctx: &Context,
        colors: &dyn tg_ui::stand_in::Colors,
    ) -> Option<LinkAction> {
        self.poll(ctx);
        let over = tg_ui::over::Over::page(ctx, "tg_theme_link_box");
        let mut action = None;
        let screen = ctx.content_rect();
        let area = egui::Area::new(egui::Id::unique("tg_theme_link_box"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min);
        area.show(ctx, |ui| {
            let backdrop = ui.allocate_rect(screen, egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(0x7f));
            let with_picture = matches!(&self.state, State::Ready(_, Some(_)));
            let width = (if with_picture { 640.0 } else { 364.0_f32 }).min(screen.width() - 16.0);
            let picture = Vec2::new(width - 40.0, (width - 40.0) * 446.0 / 600.0);
            let height = if with_picture {
                picture.y + 130.0
            } else {
                150.0
            };
            let rect = Rect::from_center_size(screen.center(), Vec2::new(width, height));
            let body = ui.interact(rect, ui.scope_id().with("body"), egui::Sense::click());
            ui.painter().rect_filled(rect, 8.0, colors.color("boxBg"));
            let inner = rect.shrink2(Vec2::new(20.0, 16.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                ui.label(
                    RichText::new(&self.title)
                        .size(17.0)
                        .strong()
                        .color(colors.color("boxTitleFg")),
                );
                ui.add_space(8.0);
                let text = match &self.state {
                    State::Loading(_) => tr::lng_theme_preview_generating(),
                    State::Failed(text) => text.clone(),
                    State::Ready(theme, _) if theme.record.theme.users_count > 0 => {
                        tr::lng_theme_preview_users(theme.record.theme.users_count)
                    }
                    State::Ready(..) => String::new(),
                };
                if !text.is_empty() {
                    ui.label(
                        RichText::new(text)
                            .size(13.5)
                            .color(colors.color("boxTextFg")),
                    );
                    ui.add_space(8.0);
                }
                if let State::Ready(_, Some(texture)) = &self.state {
                    let (r, _) = ui.allocate_exact_size(picture, egui::Sense::hover());
                    ui.painter().image(
                        texture.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            });
            let ready = matches!(self.state, State::Ready(..));
            let failed = matches!(self.state, State::Failed(_));
            let mut right = rect.right() - 20.0;
            let mut button = |ui: &mut egui::Ui, id: &str, text: String| {
                let galley = ui.painter().layout_no_wrap(
                    text.clone(),
                    egui::FontId::proportional(14.0),
                    colors.color("lightButtonFg"),
                );
                let size = Vec2::new(galley.size().x + 24.0, 36.0);
                let r = Rect::from_min_size(
                    Pos2::new(right - size.x, rect.bottom() - 12.0 - size.y),
                    size,
                );
                right -= size.x + 8.0;
                let resp = ui.interact(r, ui.scope_id().with(id), egui::Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, text.clone())
                });
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    ui.painter()
                        .rect_filled(r, 4.0, colors.color("lightButtonBgOver"));
                }
                ui.painter().galley(
                    r.center() - galley.size() * 0.5,
                    galley,
                    colors.color("lightButtonFg"),
                );
                resp.clicked()
            };
            let apply = ready && {
                let label = if with_picture {
                    tr::lng_theme_preview_apply()
                } else {
                    tr::lng_chat_theme_apply()
                };
                button(ui, "apply", label)
            };
            let label = if failed {
                tr::lng_box_ok()
            } else {
                tr::lng_cancel()
            };
            let close = button(ui, "close", label);
            let outside = over.beside(backdrop.clicked() && !body.clicked());
            if close || outside || over.back() {
                action = Some(LinkAction::Close);
            } else if apply
                && let State::Ready(theme, _) =
                    std::mem::replace(&mut self.state, State::Failed(String::new()))
            {
                action = Some(LinkAction::Apply(theme));
            }
        });
        action
    }
}
