//! What the send files box looks like: the title, the large preview, the album as it will be in the chat,
//! the rows of files, the caption and the menus.
//!
//! All sizes come from the generated styles (`boxes/boxes.style`, `ui/chat/chat.style`,
//! `chat_helpers/chat_helpers.style`, `ui/layers/layers.style`).
//!
//! Port origin: `SendFilesBox` (`boxes/send_files_box.cpp`), `AbstractSingleMediaPreview`,
//! `AbstractSingleFilePreview`, `AlbumPreview`, `AlbumThumbnail`, `AttachControls`, `PaintMediaTtlBadge`
//! (`ui/chat/attach/*`), `SendMenu::FillSendMenu` (`menu/menu_send.cpp`).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use egui::{
    Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Id, LayerId, Order, Painter,
    Pos2, Rect, Response, Role, Sense, Shape, TextureHandle, TextureOptions, Ui, Vec2, WidgetInfo,
    pos2, vec2,
};
use image::RgbaImage;
use tg_app_core::core_types::platform_call::{PlatformCall, PlatformCallState};
use tg_app_info::boxes::self_destruct::MediaTtlPreset;
use tg_app_info::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use tg_chat::media_prepare::{PreparedFile, PreparedFileType, validate_thumb_dimensions};
use tg_history::RectParts;
use tg_history::grouped::layout_media_group;
use tg_lang::tr;
use tg_theme::Palette as ThemePalette;
use tg_ui::effects::text_spoiler::paint_image_spoiler;
use tg_ui::icons::paint_style_icon;
use tg_ui::painter::{BoxShadow, RoundRect};
use tg_ui::stand_in::{Colors, PopupMenuStyle};
use tg_ui::style::{BoxStyle, FontSpec, InputFieldStyle, RoundButtonStyle, ScrollAreaStyle, px};
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::{ColorsResolver, ThemeManager, resolve_color_ref};
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::input_field::InputField;
use tg_ui::widgets::scroll_area::TgScrollArea;

use crate::history::attach_files::{first_edits, name_of, picture_to_edit, preview_of};
use crate::history::compose_boxes::{
    AttachFilesAction, AttachFilesBoxState, PhotoEditorModalState,
};
use crate::history::theme::HistoryColors;
use crate::history::video_cover::VideoCoverPickerState;
use crate::history::video_editor::VideoEditorModalState;

/// `AlbumThumbnail::kShrinkDuration`, in seconds.
const SHRINK_TIME: f64 = 0.15;
/// `kDragDuration`, in seconds.
const DRAG_TIME: f64 = 0.2;
/// `kMaxAlbumCount`.
const ALBUM_MAX: usize = 10;
/// `kMinPreviewWidth`.
const PREVIEW_MIN: f32 = 20.0;
/// The box waits this long for the first look at its files: it opens in its final size
/// (tdesktop prepares the files before it shows the box).
const FIRST_LOOK: f64 = 0.25;
/// Side of the picture that is blurred for a spoiler (`BlurredPreviewFromPixmap`).
const BLUR_SIDE: u32 = 40;
/// More textures than this: those that are not on screen go.
const TILES_KEPT: usize = 60;

/// The colours of the box in the theme of the window.
struct BoxColors(HistoryColors);

impl Colors for BoxColors {
    fn get(&self, name: &str) -> Option<Color32> {
        static DAY: LazyLock<ThemePalette> =
            LazyLock::new(|| palette(tg_theme::EmbeddedType::Default));
        static NIGHT: LazyLock<ThemePalette> =
            LazyLock::new(|| palette(tg_theme::EmbeddedType::Night));
        fn palette(kind: tg_theme::EmbeddedType) -> ThemePalette {
            ThemeManager::with_embedded(kind).palette().clone()
        }
        let own = &self.0;
        // The colours a person changes with a theme or an accent.
        Some(match name {
            "windowBg" | "boxBg" | "menuBg" => own.bar_bg,
            // The box itself is behind the buttons: painting it again leaves an edge.
            "lightButtonBg" => Color32::TRANSPARENT,
            "windowBgOver" | "menuBgOver" => own.bar_bg_over,
            "windowFg" | "historyTextInFg" | "historyFileNameInFg" => own.text_fg,
            "windowBoldFg" => own.bold_fg,
            "windowActiveTextFg" | "lightButtonFg" | "lightButtonFgOver" => own.active_text_fg,
            "windowBgActive" | "activeLineFg" | "msgFileInBg" => own.accent,
            "attentionButtonFg" => own.attention_fg,
            _ => return if own.is_night { &*NIGHT } else { &*DAY }.get(name),
        })
    }
}

/// A picture made for one place: exact pixels, so nothing is scaled when it is painted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TileKey {
    path: String,
    size: (u32, u32),
    blurred: bool,
}

/// Which menu is open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MenuOf {
    /// The three dots (`SendFilesBox::addMenuButton`).
    Box,
    /// The right click on "Send".
    Send,
    /// One file, by its path.
    File(String),
}

/// A tile of an album in the hand.
#[derive(Debug, Clone)]
struct Drag {
    block: Range<usize>,
    index: usize,
    offset: Vec2,
    suggested: usize,
    since: f64,
}

/// Tiles on the way to their new places after a drag.
#[derive(Debug, Clone)]
struct Settling {
    /// Where the tile of each file was, by the place it has now.
    from: HashMap<usize, Rect>,
    since: f64,
}

/// A cover that was chosen for a video.
struct Cover {
    /// Tells one cover from the next.
    len: usize,
    call: PlatformCall<Option<Arc<RgbaImage>>>,
    picture: Option<Arc<RgbaImage>>,
}

/// The look of the box between two frames.
#[derive(Default)]
pub struct BoxLook {
    tiles: HashMap<TileKey, TextureHandle>,
    covers: HashMap<String, Cover>,
    samples: HashMap<String, Arc<RgbaImage>>,
    menu: Option<(MenuOf, EntryMenu)>,
    drag: Option<Drag>,
    settling: Option<Settling>,
    /// When the box was asked for first.
    since: Option<f64>,
    /// Where the emoji button is, while there is one.
    emoji_button: Option<Rect>,
    emoji_pressed: bool,
    /// The emoji panel is over the box: Escape is for it.
    pub(crate) panel_open: bool,
    /// The cursor in the caption, in characters, and where it has to go.
    cursor: Option<usize>,
    move_cursor: Option<usize>,
}

impl std::fmt::Debug for BoxLook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoxLook")
            .field("tiles", &self.tiles.len())
            .field("menu", &self.menu.as_ref().map(|(of, _)| of))
            .field("drag", &self.drag)
            .finish_non_exhaustive()
    }
}

impl BoxLook {
    /// The file changed: its pictures are made again.
    pub(crate) fn forget(&mut self, path: &str) {
        self.tiles.retain(|key, _| key.path != path);
        self.covers.remove(path);
    }

    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Where the emoji panel belongs, while the box has an emoji button.
    #[must_use]
    pub const fn emoji_button(&self) -> Option<Rect> {
        self.emoji_button
    }

    /// Whether the emoji button was pressed since the last call.
    pub fn take_emoji_pressed(&mut self) -> bool {
        std::mem::take(&mut self.emoji_pressed)
    }
}

/// Files that are shown together (`SendFilesBox::generatePreviewFrom`).
fn blocks(files: &[PreparedFile]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut album = false;
    for (at, file) in files.iter().enumerate() {
        let media = matches!(
            file.file_type,
            PreparedFileType::Photo | PreparedFileType::Video
        );
        // A video turned into a GIF leaves the album when it is sent.
        let fits = media && !file.sends_video_as_gif();
        match out.last_mut() {
            Some(last) if album && fits && last.len() < ALBUM_MAX => last.end = at + 1,
            _ => out.push(at..at + 1),
        }
        album = fits;
    }
    out
}

/// `AbstractSingleMediaPreview::preparePreview`: the size of a single picture of `size` pixels in a box
/// with room for `room`.
fn single_size(size: Vec2, room: f32, animated: bool) -> Vec2 {
    let limit = px(st::confirm_max_height);
    let (mut w, mut h) = (size.x.max(1.0), size.y.max(1.0));
    if animated {
        let scale = if w * limit > h * room {
            room / w
        } else {
            limit / h
        };
        if scale > 1.0 {
            (w, h) = (w * scale, h * scale);
        }
    }
    let mut width = room.min(w).max(PREVIEW_MIN);
    let max_height = (1.5 * width).round().min(limit);
    let mut height = (h * width / w).round();
    if height > max_height {
        width = (width * max_height / height).round().max(PREVIEW_MIN);
        height = max_height;
    }
    vec2(width.round(), height.max(1.0))
}

/// `Ui::ScaleGroupMediaGeometry` over `LayoutMediaGroup`: the tiles for `room`, with the outer sides each
/// one touches, and the height of all.
fn album_tiles(sizes: &[tg_history::Size], room: f32) -> (Vec<(Rect, RectParts)>, f32) {
    let skip = st::history_group_skip.raw();
    let layout = layout_media_group(
        sizes,
        st::history_group_width_max.raw(),
        st::history_group_width_min.raw(),
        skip,
    );
    let right = |g: &tg_history::Rect| g.x + g.width;
    let width = layout.iter().map(|part| right(&part.geometry)).max();
    let factor = room / width.unwrap_or(1).max(1) as f32;
    let scale = |value: i32| (value as f32 * factor).round();
    let tiles: Vec<(Rect, RectParts)> = layout
        .iter()
        .map(|part| {
            let g = &part.geometry;
            let end = |value: i32, last: bool| {
                if last {
                    scale(value)
                } else {
                    scale(value + skip) - skip as f32
                }
            };
            let rect = Rect::from_min_max(
                pos2(scale(g.x), scale(g.y)),
                pos2(
                    end(right(g), part.sides.contains(RectParts::RIGHT)),
                    end(g.y + g.height, part.sides.contains(RectParts::BOTTOM)),
                ),
            );
            (rect, part.sides)
        })
        .collect();
    let height = tiles.iter().fold(0.0_f32, |h, (rect, _)| h.max(rect.max.y));
    (tiles, height)
}

/// Only the outer corners of an album are round (`GetCornersFromSides`).
fn corners(sides: RectParts, radius: u8) -> CornerRadius {
    let round = |a: RectParts, b: RectParts| {
        if sides.contains(a) && sides.contains(b) {
            radius
        } else {
            0
        }
    };
    CornerRadius {
        nw: round(RectParts::TOP, RectParts::LEFT),
        ne: round(RectParts::TOP, RectParts::RIGHT),
        sw: round(RectParts::BOTTOM, RectParts::LEFT),
        se: round(RectParts::BOTTOM, RectParts::RIGHT),
    }
}

/// `source` over all of `size` pixels, cut where it is too long.
fn cover(source: &RgbaImage, size: (u32, u32)) -> RgbaImage {
    let (sw, sh) = (source.width().max(1), source.height().max(1));
    let (w, h) = (size.0.max(1), size.1.max(1));
    let wide = u64::from(sw) * u64::from(h) > u64::from(sh) * u64::from(w);
    let (cut_w, cut_h) = if wide {
        let cut = u64::from(sh) * u64::from(w) / u64::from(h);
        ((cut as u32).clamp(1, sw), sh)
    } else {
        let cut = u64::from(sw) * u64::from(h) / u64::from(w);
        (sw, (cut as u32).clamp(1, sh))
    };
    let (x, y) = ((sw - cut_w) / 2, (sh - cut_h) / 2);
    let part = image::imageops::crop_imm(source, x, y, cut_w, cut_h);
    image::imageops::resize(&*part, w, h, image::imageops::FilterType::Triangle)
}

fn to_color_image(image: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// A picture for sample data, which has no files (demo mode).
fn sample_picture(size: Vec2, seed: usize) -> RgbaImage {
    const COLORS: [[[f32; 3]; 2]; 4] = [
        [[74.0, 143.0, 196.0], [42.0, 80.0, 122.0]],
        [[122.0, 170.0, 110.0], [52.0, 96.0, 84.0]],
        [[214.0, 160.0, 104.0], [140.0, 82.0, 92.0]],
        [[150.0, 128.0, 196.0], [76.0, 70.0, 136.0]],
    ];
    let [top, bottom] = COLORS[seed % COLORS.len()];
    let width = 320.0_f32;
    let height = (width * size.y.max(1.0) / size.x.max(1.0)).clamp(80.0, 640.0);
    RgbaImage::from_fn(width as u32, height as u32, |x, y| {
        let t = (y as f32 / height * 0.8 + x as f32 / width * 0.2).min(1.0);
        let mix = |i: usize| (top[i] + (bottom[i] - top[i]) * t) as u8;
        image::Rgba([mix(0), mix(1), mix(2), 255])
    })
}

fn font(font: tg_ui::tg_style::Font) -> FontId {
    FontSpec::from_tg(font).font_id()
}

fn icon_size(icon: Icon) -> Vec2 {
    icon.scaled_size().map_or(Vec2::splat(24.0), |size| {
        vec2(size.width as f32, size.height as f32)
    })
}

/// `icon.paintInCenter`.
fn icon_in(painter: &Painter, rect: Rect, icon: Icon, colors: &dyn Colors) {
    let place = Rect::from_center_size(rect.center(), icon_size(icon));
    paint_style_icon(painter, place, icon, &ColorsResolver(colors), None);
}

fn paint_texture(painter: &Painter, rect: Rect, round: CornerRadius, texture: &TextureHandle) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.add(Shape::Rect(
        egui::epaint::RectShape::filled(rect, round, Color32::WHITE).with_texture(texture.id(), uv),
    ));
}

/// The dark pill of `PaintMediaTtlBadge` with `text`, or a circle with an icon, at the top left.
fn paint_timer(painter: &Painter, rect: Rect, timer: MediaTtlPreset, colors: &dyn Colors) {
    let delta = px(st::msg_date_img_delta);
    let pad = vec2(
        px(st::msg_date_img_padding.x),
        px(st::msg_date_img_padding.y),
    );
    let bg = colors.color("msgDateImgBg");
    let at = rect.min + Vec2::splat(delta);
    let small = |size: Vec2| rect.width() < 2.0 * size.x || rect.height() < 2.0 * size.y;
    match timer {
        MediaTtlPreset::Off => {}
        MediaTtlPreset::ViewOnce => {
            let icon = st::history_video_message_ttl_icon;
            let size = icon_size(icon) + Vec2::splat(2.0 * pad.y);
            if !small(size) {
                let circle = Rect::from_min_size(at, size);
                painter.circle_filled(circle.center(), size.x / 2.0, bg);
                icon_in(painter, circle, icon, colors);
            }
        }
        MediaTtlPreset::Seconds(seconds) => {
            let text = tr::lng_seconds_tiny(i64::from(seconds));
            let fg = colors.color("msgDateImgFg");
            let text = painter.layout_no_wrap(text, font(st::normal_font), fg);
            let line = FontSpec::from_tg(st::normal_font).line_height();
            let size = vec2(text.size().x, line) + 2.0 * pad;
            if !small(size) {
                let pill = Rect::from_min_size(at, size);
                painter.rect_filled(pill, size.y / 2.0, bg);
                painter.galley(pill.center() - text.size() / 2.0, text, fg);
            }
        }
    }
}

/// `PaintMediaBadge`: "HD" at the bottom left, "GIF" at the bottom right.
fn paint_badge(painter: &Painter, rect: Rect, text: &str, left: bool, colors: &dyn Colors) {
    let skip = px(st::default_compose_controls.photo_quality_badge_outer_skip);
    let fg = colors.color("radialFg");
    let badge_font = FontSpec::from_tg(st::media_player_speed_button.font);
    let text = painter.layout_no_wrap(text.to_owned(), badge_font.font_id(), fg);
    let size = vec2(text.size().x + 5.0, badge_font.line_height() + 1.0);
    let x = if left {
        rect.min.x + skip
    } else {
        rect.max.x - skip - size.x
    };
    let badge = Rect::from_min_size(pos2(x, rect.max.y - skip - size.y), size);
    painter.rect_filled(badge.shrink(0.5), size.y / 3.0, colors.color("radialBg"));
    painter.galley(badge.center() - text.size() / 2.0, text, fg);
}

/// `AlbumThumbnail::paintPlayVideo`.
fn paint_play(painter: &Painter, rect: Rect, colors: &dyn Colors) {
    let side = px(st::msg_file_layout.thumb_size);
    let circle = Rect::from_center_size(rect.center(), Vec2::splat(side));
    painter.circle_filled(circle.center(), side / 2.0, colors.color("msgDateImgBg"));
    icon_in(painter, circle, st::history_file_thumb_play, colors);
}

/// What was pressed on a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    /// The picture itself: the editor.
    Open,
    /// The menu, here.
    Menu(Pos2, bool),
    Remove,
}

fn button(ui: &Ui, rect: Rect, id: Id, label: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

/// The accessible names of the two controls of a file.
fn control_names(name: &str) -> (String, String) {
    (format!("Options of {name}"), format!("Remove {name}"))
}

/// The dark pill with "more" and the cross on a picture (`AttachControls`, `AlbumThumbnail::paintButtons`).
fn picture_controls(
    ui: &Ui,
    painter: &Painter,
    rect: Rect,
    id: Id,
    name: &str,
    opacity: f32,
    colors: &dyn Colors,
) -> Option<Press> {
    let (wide, high) = (
        st::send_box_album_group_size,
        st::send_box_album_group_size_vertical,
    );
    let wide = vec2(px(wide.width), px(wide.height));
    let vertical = rect.width() < wide.x;
    if vertical && rect.height() < wide.y {
        // Too small for buttons.
        return None;
    }
    let size = if vertical {
        vec2(px(high.width), px(high.height))
    } else {
        wide
    };
    let skip = vec2(
        px(st::send_box_album_group_skip_right),
        px(st::send_box_album_group_skip_top),
    );
    let x = if size.x + 2.0 * skip.x > rect.width() {
        rect.center().x - size.x / 2.0
    } else {
        rect.max.x - skip.x - size.x
    };
    let y = if size.y + 2.0 * skip.y > rect.height() {
        rect.center().y - size.y / 2.0
    } else {
        rect.min.y + skip.y
    };
    let pill = Rect::from_min_size(pos2(x, y), size);
    let (more, cross) = if vertical {
        pill.split_top_bottom_at_fraction(0.5)
    } else {
        pill.split_left_right_at_fraction(0.5)
    };
    let mut painter = painter.clone();
    painter.multiply_opacity(opacity);
    let radius = size.min_elem() / 2.0;
    painter.rect_filled(pill, radius, colors.color("radialBg"));
    icon_in(
        &painter,
        more,
        st::send_box_album_group_button_media_more,
        colors,
    );
    icon_in(
        &painter,
        cross,
        st::send_box_album_group_button_media_delete,
        colors,
    );
    let (options, remove) = control_names(name);
    if button(ui, more, id.with("more"), &options).clicked() {
        return Some(Press::Menu(more.right_bottom(), true));
    }
    button(ui, cross, id.with("remove"), &remove)
        .clicked()
        .then_some(Press::Remove)
}

/// The two buttons of a row (`sendBoxAlbumGroupButtonFile`).
fn row_controls(ui: &Ui, row: Rect, id: Id, name: &str, colors: &dyn Colors) -> Option<Press> {
    let side = px(st::send_box_album_group_button_file.width);
    let top = row.min.y + px(st::send_box_file_group_skip_top);
    let right = row.max.x - px(st::send_box_file_group_skip_right);
    let cross = Rect::from_min_size(pos2(right - side, top), Vec2::splat(side));
    let step = side + px(st::send_box_file_group_edit_internal_skip);
    let more = cross.translate(vec2(-step, 0.0));
    let (options, remove) = control_names(name);
    let mut press = None;
    for (rect, what, label, icon) in [
        (
            more,
            "more",
            &options,
            st::send_box_album_group_edit_button_icon_file,
        ),
        (
            cross,
            "remove",
            &remove,
            st::send_box_album_group_delete_button_icon_file,
        ),
    ] {
        let response = button(ui, rect, id.with(what), label);
        if response.hovered() || response.has_focus() {
            let over = colors.color("windowBgOver");
            ui.painter().circle_filled(rect.center(), side / 2.0, over);
        }
        icon_in(ui.painter(), rect, icon, colors);
        if response.clicked() {
            press = Some(if what == "more" {
                Press::Menu(rect.right_bottom(), true)
            } else {
                Press::Remove
            });
        }
    }
    press
}

/// What one frame needs everywhere.
struct Frame<'a> {
    colors: &'a dyn Colors,
    /// The left end and the width of the content.
    left: f32,
    room: f32,
    now: f64,
    ppp: f32,
}

impl AttachFilesBoxState {
    fn has_spoiler(&self, path: &str) -> bool {
        self.way.send_images_as_photos() && (self.spoiler || self.spoilers.contains(path))
    }

    /// Everything that can have a spoiler has one (`allWithSpoilers`).
    fn all_spoilers(&self) -> bool {
        self.spoiler || {
            let mut files = self.prepared.files.iter();
            files.all(|file| self.spoilers.contains(&file.path))
        }
    }

    fn toggle_all_spoilers(&mut self) {
        self.spoiler = !self.all_spoilers();
        self.spoilers.clear();
    }

    fn toggle_spoiler(&mut self, path: &str) {
        if std::mem::take(&mut self.spoiler) {
            let all = self.prepared.files.iter().map(|file| file.path.clone());
            self.spoilers = all.collect();
        }
        if !self.spoilers.remove(path) {
            self.spoilers.insert(path.to_owned());
        }
    }

    /// The timer, where the files can have one.
    fn shown_timer(&self) -> MediaTtlPreset {
        if self.way.send_images_as_photos() {
            self.ttl_preset
        } else {
            MediaTtlPreset::Off
        }
    }

    /// The picture of `file`: the chosen cover, the file itself, or a made up one for sample data.
    fn picture_of(&mut self, at: usize, ctx: &egui::Context) -> Option<Arc<RgbaImage>> {
        let file = self.prepared.files.get(at)?;
        let path = file.path.clone();
        if let Some(jpeg) = self.video_covers.get(&path) {
            let len = jpeg.len();
            if self.look.covers.get(&path).is_none_or(|c| c.len != len) {
                let jpeg = jpeg.clone();
                let width =
                    (px(st::send_media_preview_size) * ctx.pixels_per_point()).ceil() as u32;
                let call = PlatformCall::spawn("video-cover", Some(ctx.clone()), move || {
                    let picture = image::load_from_memory(&jpeg).ok()?;
                    Some(preview_of(&picture.to_rgba8(), width))
                });
                let cover = Cover {
                    len,
                    call,
                    picture: None,
                };
                self.look.covers.insert(path.clone(), cover);
            }
            if let Some(cover) = self.look.covers.get_mut(&path) {
                if let PlatformCallState::Done(picture) = cover.call.poll() {
                    cover.picture = picture;
                    self.look.tiles.retain(|key, _| key.path != path);
                }
                if cover.picture.is_some() {
                    return cover.picture.clone();
                }
            }
        }
        if let Some(picture) = self.checks.preview(&path) {
            return Some(Arc::clone(picture));
        }
        let media = matches!(
            file.file_type,
            PreparedFileType::Photo | PreparedFileType::Video
        );
        (self.samples && media && !self.checks.is_real(&path)).then(|| {
            let size = vec2(
                file.original_dimensions.width as f32,
                file.original_dimensions.height as f32,
            );
            let make = || Arc::new(sample_picture(size, at));
            Arc::clone(self.look.samples.entry(path).or_insert_with(make))
        })
    }

    /// The picture of a file for a place of `size` points.
    fn tile(
        &mut self,
        ctx: &egui::Context,
        at: usize,
        size: Vec2,
        ppp: f32,
        blurred: bool,
        used: &mut HashSet<TileKey>,
    ) -> Option<TextureHandle> {
        let pixels = |points: f32| ((points * ppp).round() as u32).max(1);
        let key = TileKey {
            path: self.prepared.files.get(at)?.path.clone(),
            size: (pixels(size.x), pixels(size.y)),
            blurred,
        };
        used.insert(key.clone());
        if let Some(texture) = self.look.tiles.get(&key) {
            return Some(texture.clone());
        }
        let picture = self.picture_of(at, ctx)?;
        let image = if blurred {
            let (w, h) = key.size;
            let scale = f64::from(BLUR_SIDE) / f64::from(w.min(h));
            let side =
                |s: u32| ((f64::from(s) * scale).round() as u32).clamp(BLUR_SIDE, 8 * BLUR_SIDE);
            let small = cover(&picture, (side(w), side(h)));
            tg_media::image::prepare::blur(small, true)
        } else {
            cover(&picture, key.size)
        };
        let options = TextureOptions::LINEAR;
        let texture = ctx.load_texture("tg_send_files", to_color_image(&image), options);
        self.look.tiles.insert(key, texture.clone());
        Some(texture)
    }

    /// Paints the picture of a file, or what is under a spoiler. `revealed` is 1 without a spoiler and while
    /// a tile is dragged.
    #[allow(clippy::too_many_arguments)]
    fn paint_picture(
        &mut self,
        painter: &Painter,
        at: usize,
        rect: Rect,
        full: Vec2,
        round: CornerRadius,
        revealed: f32,
        frame: &Frame<'_>,
        used: &mut HashSet<TileKey>,
    ) {
        let ctx = painter.ctx().clone();
        let spoiler = self.has_spoiler(&self.prepared.files[at].path.clone());
        let revealed = if spoiler { revealed } else { 1.0 };
        if revealed > 0.0 {
            match self.tile(&ctx, at, full, frame.ppp, false, used) {
                Some(texture) => paint_texture(painter, rect, round, &texture),
                None => {
                    painter.rect_filled(rect, round, frame.colors.color("windowBgOver"));
                }
            }
        }
        if revealed < 1.0 {
            let mut veil = painter.clone();
            veil.multiply_opacity(1.0 - revealed);
            if let Some(texture) = self.tile(&ctx, at, full, frame.ppp, true, used) {
                paint_texture(&veil, rect, round, &texture);
            }
            paint_image_spoiler(&ctx, &veil, rect, round, 1.0 - revealed, true);
        }
    }

    fn paint_badges(&self, painter: &Painter, at: usize, rect: Rect, colors: &dyn Colors) {
        let file = &self.prepared.files[at];
        if self.way.send_large_photos() && file.can_use_high_quality_photo() {
            paint_badge(painter, rect, "HD", true, colors);
        }
        if self.edited_videos.get(&file.path).is_some_and(|m| m.gif) {
            paint_badge(painter, rect, "GIF", false, colors);
        }
    }

    /// `SingleMediaPreview::Create`: a single file is shown large if it has a picture of a usual shape.
    fn is_large(&self, at: usize) -> bool {
        let file = &self.prepared.files[at];
        let size = file.original_dimensions;
        let pictured = matches!(
            file.file_type,
            PreparedFileType::Photo | PreparedFileType::Video | PreparedFileType::None
        ) || self.checks.preview(&file.path).is_some();
        self.way.send_images_as_photos()
            && pictured
            && (file.file_type == PreparedFileType::Video
                || self.edited_jpegs.contains_key(&file.path)
                || validate_thumb_dimensions(size.width, size.height))
    }

    fn picture_size(&self, at: usize) -> Vec2 {
        let file = &self.prepared.files[at];
        let size = file.original_dimensions;
        if let Some(picture) = self.checks.preview(&file.path)
            && (size.width <= 0 || size.height <= 0)
        {
            return vec2(picture.width() as f32, picture.height() as f32);
        }
        vec2(size.width.max(1) as f32, size.height.max(1) as f32)
    }

    fn single_place(&self, at: usize, room: f32) -> (Vec2, f32) {
        let animated = self.prepared.files[at].file_type != PreparedFileType::Photo;
        let size = single_size(self.picture_size(at), room, animated);
        let least =
            px(st::send_box_album_group_size.height) + 2.0 * px(st::send_box_album_group_skip_top);
        (size, size.y.max(least))
    }

    /// The height of a picture that is shown alone in an album that is not grouped
    /// (`AlbumThumbnail::photoHeight`).
    fn photo_place(&self, at: usize, room: f32) -> Vec2 {
        let size = self.picture_size(at);
        let width = room.min(size.x).max(px(st::min_photo_size));
        let height = (size.y * width / size.x).round();
        vec2(width, height.clamp(px(st::min_photo_size), 1.5 * room))
    }

    fn row_height(&self, block: &Range<usize>, at: usize) -> f32 {
        if block.len() > 1 || self.checks.preview(&self.prepared.files[at].path).is_some() {
            px(st::attach_preview_thumb_layout.thumb_size)
        } else {
            px(st::attach_preview_layout.thumb_size)
        }
    }

    fn album_sizes(&self, block: &Range<usize>) -> Vec<tg_history::Size> {
        let size = |at| {
            let size = self.picture_size(at);
            tg_history::Size::new(size.x as i32, size.y as i32)
        };
        block.clone().map(size).collect()
    }

    fn block_height(&self, block: &Range<usize>, room: f32) -> f32 {
        let skip = px(st::send_media_row_skip);
        let stacked = |height: &dyn Fn(usize) -> f32| {
            block.clone().map(height).sum::<f32>() + skip * (block.len() - 1) as f32
        };
        if !self.way.send_images_as_photos() {
            stacked(&|at| self.row_height(block, at))
        } else if block.len() == 1 {
            if self.is_large(block.start) {
                self.single_place(block.start, room).1
            } else {
                self.row_height(block, block.start)
            }
        } else if self.way.group_files() || self.slowmode {
            album_tiles(&self.album_sizes(block), room).1
        } else {
            stacked(&|at| self.photo_place(at, room).y)
        }
    }

    /// The sense of a picture: a click opens the editor, a right click the menu.
    fn picture_press(&self, response: &Response, at: usize) -> Option<Press> {
        let file = &self.prepared.files[at];
        let can_edit = matches!(
            file.file_type,
            PreparedFileType::Photo | PreparedFileType::Video
        );
        if response.hovered() && can_edit {
            response.ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.secondary_clicked() {
            let at = response.interact_pointer_pos()?;
            return Some(Press::Menu(at, false));
        }
        (can_edit && response.clicked()).then_some(Press::Open)
    }

    /// `AbstractSingleMediaPreview::paintEvent`.
    fn show_single(
        &mut self,
        ui: &Ui,
        at: usize,
        top: f32,
        frame: &Frame<'_>,
        used: &mut HashSet<TileKey>,
    ) -> Option<Press> {
        let (size, height) = self.single_place(at, frame.room);
        let place = Rect::from_min_size(pos2(frame.left, top), vec2(frame.room, height));
        if !ui.is_rect_visible(place) {
            return None;
        }
        let picture = Rect::from_center_size(place.center(), size);
        let picture = Rect::from_min_size(pos2(picture.min.x.round(), picture.min.y.round()), size);
        let radius = px(st::bubble_radius_small) as u8;
        let round = CornerRadius::same(radius);
        let painter = ui.painter();
        if picture != place {
            painter.rect_filled(place, round, frame.colors.color("windowBgOver"));
        }
        // Where the picture ends inside the place, the place has the round corners.
        let full_width = size.x >= frame.room;
        let own = if full_width && size.y >= height {
            round
        } else {
            CornerRadius::ZERO
        };
        self.paint_picture(painter, at, picture, size, own, 0.0, frame, used);
        let file = &self.prepared.files[at];
        let (path, kind) = (file.path.clone(), file.file_type);
        let moves = matches!(kind, PreparedFileType::Video | PreparedFileType::None);
        if moves && !self.has_spoiler(&path) {
            paint_play(painter, picture, frame.colors);
        }
        self.paint_badges(painter, at, picture, frame.colors);
        paint_timer(painter, picture, self.shown_timer(), frame.colors);
        let id = Id::unique(("tg_send_files_item", at, &path));
        let response = ui.interact(picture, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name_of(&path)));
        let press = self.picture_press(&response, at);
        picture_controls(ui, painter, place, id, name_of(&path), 1.0, frame.colors).or(press)
    }

    /// `AlbumPreview::paintPhotos`: pictures that go one by one.
    fn show_photo(
        &mut self,
        ui: &Ui,
        at: usize,
        top: f32,
        frame: &Frame<'_>,
        used: &mut HashSet<TileKey>,
    ) -> Option<Press> {
        let size = self.photo_place(at, frame.room);
        let left = frame.left + ((frame.room - size.x) / 2.0).round();
        let picture = Rect::from_min_size(pos2(left, top), size);
        if !ui.is_rect_visible(picture) {
            return None;
        }
        let path = self.prepared.files[at].path.clone();
        let round = CornerRadius::same(px(st::round_radius_large) as u8);
        self.paint_picture(ui.painter(), at, picture, size, round, 0.0, frame, used);
        let is_video = self.prepared.files[at].file_type == PreparedFileType::Video;
        if is_video && !self.has_spoiler(&path) {
            paint_play(ui.painter(), picture, frame.colors);
        }
        self.paint_badges(ui.painter(), at, picture, frame.colors);
        paint_timer(ui.painter(), picture, self.shown_timer(), frame.colors);
        let id = Id::unique(("tg_send_files_item", at, &path));
        let response = ui.interact(picture, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name_of(&path)));
        let press = self.picture_press(&response, at);
        let place = Rect::from_min_size(pos2(frame.left, top), vec2(frame.room, size.y));
        picture_controls(
            ui,
            ui.painter(),
            place,
            id,
            name_of(&path),
            1.0,
            frame.colors,
        )
        .or(press)
    }

    /// `AlbumPreview::paintAlbum` and its mouse events.
    fn show_album(
        &mut self,
        ui: &Ui,
        block: &Range<usize>,
        top: f32,
        frame: &Frame<'_>,
        used: &mut HashSet<TileKey>,
    ) -> Option<(usize, Press)> {
        let (tiles, _) = album_tiles(&self.album_sizes(block), frame.room);
        let origin = vec2(frame.left, top);
        let place = |at: usize| tiles[at - block.start].0.translate(origin);
        let mut press = None;
        let mut dropped = false;

        // The mouse first: what is painted belongs to this frame.
        let mut responses = Vec::with_capacity(block.len());
        for at in block.clone() {
            let path = &self.prepared.files[at].path;
            let id = Id::unique(("tg_send_files_item", at, path));
            let response = ui.interact(place(at), id, Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name_of(path)));
            if response.drag_started_by(egui::PointerButton::Primary) {
                self.look.settling = None;
                self.look.drag = Some(Drag {
                    block: block.clone(),
                    index: at,
                    offset: Vec2::ZERO,
                    suggested: at,
                    since: frame.now,
                });
            }
            if let Some(drag) = &mut self.look.drag
                && drag.index == at
                && drag.block == *block
            {
                drag.offset += response.drag_delta();
                dropped |= response.drag_stopped();
            }
            press = press.or(self.picture_press(&response, at).map(|press| (at, press)));
            responses.push(id);
        }
        let mut drag = self.look.drag.clone().filter(|drag| drag.block == *block);
        if let Some(drag) = &mut drag {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            let center = place(drag.index).center() + drag.offset;
            drag.suggested = suggested(block, drag.index, center, &place);
            self.look.drag = Some(drag.clone());
            ui.ctx().request_repaint();
        }
        let grown = |since: f64, time: f64| (((frame.now - since) / time) as f32).clamp(0.0, 1.0);
        let shrink = drag.as_ref().map_or(0.0, |d| grown(d.since, SHRINK_TIME));
        let settled = self
            .look
            .settling
            .as_ref()
            .map_or(1.0, |s| grown(s.since, DRAG_TIME));
        if settled < 1.0 {
            ui.ctx().request_repaint();
        } else {
            self.look.settling = None;
        }
        let radius = px(st::round_radius_large);
        let shrunk = (radius / 1.4).ceil() * shrink;
        let shown = |look: &BoxLook, at: usize| {
            let mut rect = place(at);
            if let Some(drag) = &drag {
                rect = rect.translate(vec2(nudge(block, drag, at) * shrunk, 0.0));
                if drag.index == at {
                    rect = rect.translate(drag.offset);
                }
            }
            match look.settling.as_ref().and_then(|s| s.from.get(&at)) {
                Some(from) if settled < 1.0 => {
                    let mix = |a: Pos2, b: Pos2| a + (b - a) * settled;
                    Rect::from_min_max(mix(from.min, rect.min), mix(from.max, rect.max))
                }
                _ => rect,
            }
        };

        // The tile in the hand is over the others.
        let held = drag.as_ref().map(|drag| drag.index);
        let order = block.clone().filter(|at| Some(*at) != held).chain(held);
        for at in order {
            let rect = shown(&self.look, at);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let full = place(at).size();
            let painted = rect.shrink(shrunk);
            let round = corners(tiles[at - block.start].1, radius as u8);
            self.paint_picture(ui.painter(), at, painted, full, round, shrink, frame, used);
            let path = self.prepared.files[at].path.clone();
            let is_video = self.prepared.files[at].file_type == PreparedFileType::Video;
            if is_video && (shrink > 0.0 || !self.has_spoiler(&path)) {
                paint_play(ui.painter(), rect, frame.colors);
            }
            self.paint_badges(ui.painter(), at, painted, frame.colors);
            if shrink <= 0.0 {
                paint_timer(ui.painter(), painted, self.shown_timer(), frame.colors);
            }
            let id = responses[at - block.start];
            let name = name_of(&path);
            let pressed =
                picture_controls(ui, ui.painter(), rect, id, name, 1.0 - shrink, frame.colors);
            press = pressed
                .filter(|_| drag.is_none())
                .map(|p| (at, p))
                .or(press);
        }

        if let Some(drag) = drag.clone().filter(|_| dropped) {
            // Where every tile is now is where it starts from.
            let mut moved: Vec<Rect> = block.clone().map(|at| shown(&self.look, at)).collect();
            let (from, to) = (drag.index - block.start, drag.suggested - block.start);
            let held = moved.remove(from);
            moved.insert(to, held);
            self.look.settling = Some(Settling {
                from: block.clone().zip(moved).collect(),
                since: frame.now,
            });
            self.look.drag = None;
            self.move_item(drag.index, drag.suggested);
            ui.ctx().request_repaint();
        }
        press
    }

    /// `AbstractSingleFilePreview::paintEvent`, `AlbumThumbnail::paintFile`.
    fn show_row(
        &mut self,
        ui: &Ui,
        block: &Range<usize>,
        at: usize,
        top: f32,
        frame: &Frame<'_>,
        used: &mut HashSet<TileKey>,
    ) -> Option<Press> {
        let height = self.row_height(block, at);
        let row = Rect::from_min_size(pos2(frame.left, top), vec2(frame.room, height));
        if !ui.is_rect_visible(row) {
            return None;
        }
        let file = &self.prepared.files[at];
        let (path, size, kind) = (file.path.clone(), file.size, file.file_type);
        let name = name_of(&path).to_owned();
        let pictured = height >= px(st::attach_preview_thumb_layout.thumb_size);
        let layout = if pictured {
            &st::attach_preview_thumb_layout
        } else {
            &st::attach_preview_layout
        };
        let side = px(layout.thumb_size);
        let thumb = Rect::from_min_size(row.min, Vec2::splat(side));
        let id = Id::unique(("tg_send_files_item", at, &path));
        let response = ui.interact(row, id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, &name));
        let mut press = None;
        if response.secondary_clicked() {
            let pointer = response.interact_pointer_pos().unwrap_or(row.center());
            press = Some(Press::Menu(pointer, false));
        }
        let painter = ui.painter();
        if pictured {
            // A spoiler is not for files.
            let round = CornerRadius::same(px(st::round_radius_small) as u8);
            self.paint_picture(painter, at, thumb, thumb.size(), round, 1.0, frame, used);
            if kind == PreparedFileType::Photo {
                let picture = ui.interact(thumb, id.with("picture"), Sense::click());
                press = press.or(self.picture_press(&picture, at));
            }
        } else {
            let files = &st::default_compose_files;
            let bg = resolve_color_ref(files.icon_bg, frame.colors);
            painter.circle_filled(thumb.center(), side / 2.0, bg);
            let mime = &self.prepared.files[at].mime;
            let icon = if kind == PreparedFileType::Music || self.checks.is_song(&path) {
                files.icon_play
            } else if mime.starts_with("image/") {
                files.icon_image
            } else {
                files.icon_document
            };
            icon_in(painter, thumb, icon, frame.colors);
        }
        let pressed = row_controls(ui, row, id, &name, frame.colors);

        // `updateTextWidthFor`.
        let controls = 2.0
            * (px(st::send_box_album_group_button_file.width)
                + px(st::send_box_album_group_edit_internal_skip))
            + px(st::send_box_album_group_skip_right);
        let left = thumb.max.x + px(layout.thumb_skip);
        let width = (row.max.x - left - controls).max(20.0);
        let files = &st::default_compose_files;
        let name_font = font(st::semibold_font);
        let shown = tg_ui::elide::elide_middle(painter, &name, &name_font, width);
        let cut = shown != name;
        painter.text(
            pos2(left, top + px(layout.name_top)),
            Align2::LEFT_TOP,
            shown,
            name_font,
            resolve_color_ref(files.name_fg, frame.colors),
        );
        let status = if self.checks.reads(&path) {
            "Reading...".to_owned()
        } else if self.contents.contains_key(&path) {
            let size = self.picture_size(at);
            format!("{}x{}", size.x, size.y)
        } else {
            crate::history::media::format_file_size(size.max(0) as u64)
        };
        painter.text(
            pos2(left, top + px(layout.status_top)),
            Align2::LEFT_TOP,
            status,
            font(st::normal_font),
            resolve_color_ref(files.status_fg, frame.colors),
        );
        if cut {
            response.on_hover_text(name);
        }
        pressed.or(press)
    }

    /// The files, one block under the other.
    fn show_blocks(
        &mut self,
        ui: &Ui,
        blocks: &[Range<usize>],
        mut top: f32,
        frame: &Frame<'_>,
    ) -> Option<(usize, Press)> {
        let skip = px(st::send_media_row_skip);
        let mut used = HashSet::new();
        let mut press = None;
        for block in blocks {
            // A tile that was moved can have made other blocks.
            if block.end > self.prepared.files.len() {
                break;
            }
            let height = self.block_height(block, frame.room);
            let compress = self.way.send_images_as_photos();
            let grouped = self.way.group_files() || self.slowmode;
            if compress && grouped && block.len() > 1 {
                press = press.or(self.show_album(ui, block, top, frame, &mut used));
            } else {
                let mut y = top;
                for at in block.clone() {
                    let used = &mut used;
                    let (pressed, height) = if compress && block.len() > 1 {
                        let height = self.photo_place(at, frame.room).y;
                        (self.show_photo(ui, at, y, frame, used), height)
                    } else if compress && self.is_large(at) {
                        let height = self.single_place(at, frame.room).1;
                        (self.show_single(ui, at, y, frame, used), height)
                    } else {
                        let height = self.row_height(block, at);
                        (self.show_row(ui, block, at, y, frame, used), height)
                    };
                    press = press.or(pressed.map(|press| (at, press)));
                    y += height + skip;
                }
            }
            top += height + skip;
        }
        if self.look.tiles.len() > TILES_KEPT {
            self.look.tiles.retain(|key, _| used.contains(key));
        }
        press
    }

    /// `SendFilesBox::refreshTitleText`.
    fn title(&self) -> String {
        let files = &self.prepared.files;
        let count = files.len();
        if count > 1 {
            let photos = |f: &PreparedFile| f.file_type == PreparedFileType::Photo;
            return if files.iter().all(photos) {
                tr::lng_send_images_selected(count as i64)
            } else {
                tr::lng_send_files_selected(count as i64)
            };
        }
        match files.first().map(|file| file.file_type) {
            Some(PreparedFileType::Photo) => tr::lng_send_image(),
            Some(PreparedFileType::Video) => tr::lng_send_video(),
            _ => tr::lng_send_file(),
        }
    }

    /// Spoiler, caption and quality, as in both menus (`FillSendMenu`).
    fn media_rows(&self) -> Vec<EntryMenuRow> {
        let icons = &st::default_compose_icons;
        let compress = self.way.send_images_as_photos();
        let mut rows = Vec::new();
        if self.prepared.has_send_large_photos_option(compress) {
            rows.push(EntryMenuRow::checked(
                "quality",
                tr::lng_send_high_quality(),
                Some(icons.menu_quality_high),
                self.way.send_large_photos(),
            ));
        }
        if compress && self.prepared.has_spoiler_menu(compress) {
            rows.push(EntryMenuRow::checked(
                "spoiler",
                tr::lng_context_spoiler_effect(),
                Some(icons.menu_spoiler),
                self.all_spoilers(),
            ));
        }
        if self.can_move_caption() && !self.caption.trim().is_empty() {
            let (label, icon) = if self.caption_above {
                (tr::lng_caption_move_down(), icons.menu_below)
            } else {
                (tr::lng_caption_move_up(), icons.menu_above)
            };
            rows.push(EntryMenuRow::action("caption", label, Some(icon)));
        }
        rows
    }

    fn timer_rows(&self) -> Vec<EntryMenuRow> {
        let mut rows: Vec<EntryMenuRow> = [
            MediaTtlPreset::ViewOnce,
            MediaTtlPreset::Seconds(3),
            MediaTtlPreset::Seconds(5),
            MediaTtlPreset::Seconds(10),
            MediaTtlPreset::Seconds(30),
            MediaTtlPreset::Seconds(60),
        ]
        .into_iter()
        .map(|timer| {
            let label = match timer {
                MediaTtlPreset::Seconds(seconds) => tr::lng_seconds(i64::from(seconds)),
                _ => tr::lng_ttl_period_once(),
            };
            let id = format!("timer:{}", timer.to_ttl_seconds().unwrap_or(0));
            EntryMenuRow::checked(id, label, None, self.ttl_preset == timer)
        })
        .collect();
        let off = self.ttl_preset == MediaTtlPreset::Off;
        let label = tr::lng_ttl_period_keep();
        rows.push(EntryMenuRow::checked("timer:0", label, None, off));
        rows
    }

    /// The menu of the three dots.
    fn box_rows(&self) -> Vec<EntryMenuRow> {
        let mut rows = Vec::new();
        let compress = self.way.send_images_as_photos();
        if self
            .prepared
            .has_send_images_as_photos_option(self.slowmode)
        {
            let label = if self.prepared.files.len() > 1 {
                tr::lng_send_as_documents()
            } else {
                tr::lng_send_as_documents_one()
            };
            let icon = Some(st::menu_icon_file);
            rows.push(EntryMenuRow::checked("as_files", label, icon, !compress));
        }
        if self.prepared.has_group_option(self.slowmode) {
            let on = self.way.group_files();
            let icon = Some(st::menu_icon_show_all);
            rows.push(EntryMenuRow::checked(
                "group",
                tr::lng_send_grouped(),
                icon,
                on,
            ));
        }
        rows.extend(self.media_rows());
        let media = self.prepared.has_spoiler_menu(compress) && compress;
        if media && (self.timer_allowed || self.ttl_preset != MediaTtlPreset::Off) {
            let icon = Some(st::menu_icon_ttl);
            rows.push(EntryMenuRow::submenu(
                tr::lng_ttl_period_menu(),
                icon,
                self.timer_rows(),
            ));
        }
        if !rows.is_empty() {
            rows.push(EntryMenuRow::Separator);
        }
        let icon = Some(st::menu_icon_archive);
        rows.push(EntryMenuRow::action("stash", "Stash files\tCtrl+S", icon));
        rows
    }

    #[cfg(test)]
    pub(super) fn box_menu_labels(&self) -> Vec<String> {
        let rows = self.box_rows();
        rows.iter()
            .filter_map(|row| row.label().map(str::to_owned))
            .collect()
    }

    /// The right click on "Send" (`SetupMenuAndShortcuts`).
    fn send_rows(&self) -> Vec<EntryMenuRow> {
        let icons = &st::default_compose_icons;
        let mut rows = vec![EntryMenuRow::action(
            "silent",
            tr::lng_send_silent_message(),
            Some(icons.menu_mute),
        )];
        if !self.never_later {
            rows.push(EntryMenuRow::action(
                "schedule",
                tr::lng_schedule_message(),
                Some(icons.menu_schedule),
            ));
        }
        let media = self.media_rows();
        if !media.is_empty() {
            rows.push(EntryMenuRow::ExpandedSeparator);
            rows.extend(media);
        }
        rows
    }

    /// The menu of one file (`showContextMenu` in `SendFilesBox::pushBlock`).
    fn file_rows(&self, path: &str) -> Vec<EntryMenuRow> {
        let Some(file) = self.prepared.files.iter().find(|file| file.path == path) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        if !self.samples {
            rows.push(EntryMenuRow::action(
                "replace",
                tr::lng_attach_replace(),
                Some(st::menu_icon_replace),
            ));
        }
        let compress = self.way.send_images_as_photos();
        let is_photo = file.file_type == PreparedFileType::Photo;
        let is_video = file.file_type == PreparedFileType::Video;
        let draw = Some(st::menu_icon_draw);
        if is_photo {
            rows.push(EntryMenuRow::action("edit", tr::lng_context_draw(), draw));
        } else if is_video {
            let label = tr::lng_context_edit_video();
            rows.push(EntryMenuRow::action("edit", label, draw));
        }
        if compress && (is_photo || is_video) {
            rows.push(EntryMenuRow::checked(
                "spoiler",
                tr::lng_context_spoiler_effect(),
                Some(st::default_compose_icons.menu_spoiler),
                self.has_spoiler(path),
            ));
        }
        if is_video {
            let icons = &st::default_compose_icons;
            let label = tr::lng_context_edit_cover();
            rows.push(EntryMenuRow::action("cover", label, Some(icons.menu_cover)));
            if self.video_covers.contains_key(path) {
                rows.push(EntryMenuRow::action(
                    "clear_cover",
                    tr::lng_context_clear_cover(),
                    Some(icons.menu_cover_remove),
                ));
            }
        }
        rows
    }

    fn open_menu(&mut self, ctx: &egui::Context, of: MenuOf, at: Pos2, below: bool) {
        let mut menu = EntryMenu::default();
        if below {
            menu.open_below(ctx, at);
        } else {
            menu.open_at(ctx, at);
        }
        self.look.menu = Some((of, menu));
    }

    fn show_menu(&mut self, ctx: &egui::Context, colors: &dyn Colors) -> Option<AttachFilesAction> {
        let (of, mut menu) = self.look.menu.take()?;
        let rows = match &of {
            MenuOf::Box => self.box_rows(),
            MenuOf::Send => self.send_rows(),
            MenuOf::File(path) => self.file_rows(path),
        };
        if rows.is_empty() {
            return None;
        }
        let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, colors);
        let id = Id::unique("tg_send_files_menu");
        let chosen = menu.show(ctx, id, &rows, &style, &ColorsResolver(colors));
        // The box was clicked last, so it would be over the menu.
        ctx.move_to_top(LayerId::new(Order::Foreground, id.with("area")));
        for at in 0..rows.len() {
            let sub = LayerId::new(Order::Foreground, id.with(("sub", at)).with("area"));
            if ctx.memory(|m| m.areas().is_visible(&sub)) {
                ctx.move_to_top(sub);
            }
        }
        let Some(chosen) = chosen else {
            if menu.is_open() {
                self.look.menu = Some((of, menu));
            }
            return None;
        };
        if let MenuOf::File(path) = of {
            return self.file_chosen(ctx, path, &chosen);
        }
        match chosen.as_str() {
            "as_files" => {
                let photos = !self.way.send_images_as_photos();
                self.way.set_send_images_as_photos(photos);
                self.reprepare();
            }
            "group" => self.way.set_group_files(!self.way.group_files()),
            "quality" => {
                self.way
                    .set_send_large_photos(!self.way.send_large_photos());
                self.reprepare();
            }
            "spoiler" => self.toggle_all_spoilers(),
            "caption" => self.caption_above = !self.caption_above,
            "stash" => return Some(AttachFilesAction::StashFiles),
            "silent" | "schedule" => {
                self.send_silent = chosen == "silent";
                self.send_later = chosen == "schedule";
                return self.press_send(ctx);
            }
            timer => {
                let seconds = timer.strip_prefix("timer:").and_then(|s| s.parse().ok());
                self.ttl_preset = MediaTtlPreset::from_ttl_seconds(seconds);
            }
        }
        None
    }

    fn file_chosen(
        &mut self,
        ctx: &egui::Context,
        path: String,
        chosen: &str,
    ) -> Option<AttachFilesAction> {
        let at = self.prepared.files.iter().position(|f| f.path == path)?;
        match chosen {
            "replace" => return Some(AttachFilesAction::Replace(path)),
            "edit" => self.edit(at, ctx),
            "spoiler" => self.toggle_spoiler(&path),
            "cover" => self.choose_cover(at),
            "clear_cover" => {
                self.look.forget(&path);
                self.video_covers.remove(&path);
            }
            _ => {}
        }
        None
    }

    /// Opens the editor of a photo or a video.
    fn edit(&mut self, at: usize, ctx: &egui::Context) {
        let Some(file) = self.prepared.files.get(at) else {
            return;
        };
        let (name, kind, size) = (file.path.clone(), file.file_type, file.shown_dimensions);
        let bytes = file.size.max(0) as u64;
        match kind {
            // The editor needs to know the file (`_preparing` in `SendFilesBox`).
            _ if self.checks.is_reading() => {}
            PreparedFileType::Photo if self.checks.is_real(&name) => {
                let bytes = self.contents.get(&name).cloned();
                let path = name.clone();
                let call = PlatformCall::spawn("photo-editor", Some(ctx.clone()), move || {
                    picture_to_edit(&path, bytes)
                });
                self.opening_photo = Some((at, name, call));
            }
            PreparedFileType::Photo => {
                let seed = (at as u8).wrapping_mul(37);
                let mut editor = PhotoEditorModalState::open_for_file(at, name.clone(), seed);
                if let Some(draft) = self.scene_drafts.get(&name) {
                    let _ = editor.apply_scene_draft(draft);
                }
                self.active_editor = Some(editor);
            }
            PreparedFileType::Video => {
                let existing = self
                    .edited_videos
                    .get(&name)
                    .cloned()
                    .or_else(|| first_edits(self.checks.video(&name)));
                let mut editor = VideoEditorModalState::open_for_file(
                    at,
                    name.clone(),
                    size.width.max(1280),
                    size.height.max(720),
                    12_000,
                    bytes,
                    existing,
                    (at as u8).wrapping_mul(53),
                );
                if let Some(ref drafts_dir) = self.video_drafts_dir {
                    let draft_path = VideoEditorModalState::default_draft_path(drafts_dir, &name);
                    editor.draft_path = Some(draft_path.clone());
                    if !self.scene_drafts.contains_key(&name) && draft_path.is_file() {
                        let _ = editor.load_draft_from_path(&draft_path);
                    }
                }
                if let Some(draft) = self.scene_drafts.get(&name) {
                    let _ = editor.apply_scene_draft(draft);
                }
                self.active_video_editor = Some(editor);
            }
            _ => {}
        }
    }

    fn choose_cover(&mut self, at: usize) {
        let Some(file) = self.prepared.files.get(at) else {
            return;
        };
        if self.checks.is_reading() {
            return;
        }
        let name = file.path.clone();
        let size = file.shown_dimensions;
        let video = self.checks.video(&name);
        let duration_ms = video.map_or(12_000, |video| video.duration_ms);
        let existing = self.video_covers.get(&name).cloned();
        self.active_cover_picker = Some(VideoCoverPickerState::open_for_video(
            at,
            name,
            size.width.max(1280),
            size.height.max(720),
            duration_ms,
            existing,
            (at as u8).wrapping_mul(71),
        ));
    }

    /// Puts `text` where the cursor of the caption is (`InsertEmojiAtCursor`).
    pub fn insert_into_caption(&mut self, text: &str) {
        let len = self.caption.chars().count();
        let at = self.look.cursor.unwrap_or(len).min(len);
        let byte = self
            .caption
            .char_indices()
            .nth(at)
            .map_or(self.caption.len(), |(byte, _)| byte);
        self.caption.insert_str(byte, text);
        self.look.move_cursor = Some(at + text.chars().count());
        self.look.cursor = self.look.move_cursor;
    }

    fn has_caption(&self) -> bool {
        self.prepared
            .can_add_caption(self.way.send_images_as_photos())
    }

    fn caption_height(&self, ui: &Ui, style: &InputFieldStyle, room: f32) -> (f32, usize) {
        let width = room - style.text_margins.horizontal();
        let spec = style.style.font;
        let text = ui
            .painter()
            .layout(self.caption.clone(), spec.font_id(), Color32::WHITE, width);
        let lines = text.rows.len().max(1);
        let height = style.text_margins.vertical() + lines as f32 * spec.line_height();
        (height.clamp(style.height_min, style.height_max), lines)
    }

    /// The field, the emoji button and the number of characters too many
    /// (`SendFilesBox::setupCaption`, `checkCharsLimitation`).
    fn show_caption(
        &mut self,
        ui: &mut Ui,
        place: Rect,
        style: InputFieldStyle,
        lines: usize,
        first: bool,
        colors: &dyn Colors,
    ) {
        let mut field = ui.new_child(egui::UiBuilder::new().max_rect(place));
        let label = tr::lng_photo_caption();
        let caption =
            InputField::multi_line("tg_send_files_caption", &mut self.caption, &label, style)
                .width(place.width())
                .lines(lines)
                .show(&mut field);
        if first {
            caption.request_focus();
            self.look.move_cursor = Some(self.caption.chars().count());
        }
        self.caption_focused = caption.has_focus();
        let mut state = egui::TextEdit::load_state(ui.ctx(), caption.id).unwrap_or_default();
        if let Some(at) = self.look.move_cursor.take() {
            let at = egui::text::CCursor::new(at);
            let range = Some(egui::text::CCursorRange::one(at));
            state.cursor.set_char_range(range);
            state.store(ui.ctx(), caption.id);
            caption.request_focus();
        } else if let Some(range) = state.cursor.char_range() {
            self.look.cursor = Some(usize::from(range.primary.index));
        }

        let inner = &st::box_attach_emoji.inner;
        let size = vec2(px(inner.width), px(inner.height));
        let at = pos2(
            place.max.x - size.x,
            place.min.y + px(st::box_attach_emoji_top),
        );
        let emoji = Rect::from_min_size(at, size);
        self.look.emoji_button = self.has_emoji_panel.then_some(emoji);
        if self.has_emoji_panel {
            let response = button(ui, emoji, Id::unique("tg_send_files_emoji"), "Emoji");
            let (icon, fg) = if response.hovered() || response.has_focus() {
                (inner.icon_over, st::history_attach_emoji.line_fg_over)
            } else {
                (inner.icon, st::history_attach_emoji.line_fg)
            };
            // The face and the ring around it (`EmojiButton::paintEvent`).
            let painter = ui.painter();
            icon_in(painter, emoji, icon, colors);
            let line = egui::Stroke::new(
                st::history_emoji_circle_line as f32,
                resolve_color_ref(fg, colors),
            );
            painter.circle_stroke(emoji.center(), icon_size(icon).x / 4.0, line);
            self.look.emoji_pressed |= response.clicked();
        }
        let limit = self.caption_limit();
        let over = self.caption.trim().chars().count().saturating_sub(limit);
        if over > 0 {
            let label = &st::history_chars_limitation_label;
            let text = ui.painter().text(
                pos2(emoji.center().x, emoji.min.y),
                Align2::CENTER_BOTTOM,
                format!("-{over}"),
                font(label.style.font),
                resolve_color_ref(label.text_fg, colors),
            );
            let id = Id::unique("tg_send_files_limit");
            let note = ui.interact(text, id, Sense::hover());
            note.on_hover_text(tr::lng_caption_limit_reached(over as i64));
        }
    }

    /// Paints the box and takes what is done with it.
    pub(super) fn show_files(
        &mut self,
        ui: &Ui,
        colors: &HistoryColors,
        entered: bool,
    ) -> Option<AttachFilesAction> {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let since = *self.look.since.get_or_insert(now);
        if !self.shown && self.checks.is_reading() && now - since < FIRST_LOOK {
            ctx.request_repaint();
            return self.send_if(entered, &ctx);
        }
        let first = !std::mem::replace(&mut self.shown, true);
        if first {
            // Typed text is not for the field under the box.
            ctx.memory_mut(|m| m.focused().map(|id| m.surrender_focus(id)));
        }
        let colors = BoxColors(*colors);
        let style = BoxStyle::default_box(&colors);
        let caption = InputFieldStyle::from_tg(&st::default_compose_files.caption, &colors);
        let screen = ctx.content_rect();

        // The sizes, from the top to the bottom (`updateBoxSize`, `BoxLayerWidget`).
        let width = px(st::box_wide_width).min(screen.width() - 16.0);
        let side = px(st::box_photo_padding.left);
        let room = (width - 2.0 * side).max(100.0);
        let blocks = blocks(&self.prepared.files);
        let skip = px(st::send_media_row_skip);
        let content: f32 = blocks
            .iter()
            .map(|block| self.block_height(block, room))
            .sum::<f32>()
            + skip * blocks.len().saturating_sub(1) as f32;
        let (caption_height, lines) = self.caption_height(ui, &caption, room);
        let footer = if self.has_caption() {
            px(st::box_photo_caption_skip) + caption_height
        } else {
            0.0
        };
        let head = px(st::box_top_margin) + px(st::box_title_height);
        let buttons = style.button_padding.vertical() + style.button_height;
        let most = (screen.height() - style.margin.vertical())
            .min(st::send_media_preview_height_max as f32 + buttons);
        let scrolled = content.min((most - head - footer - buttons).max(40.0));
        let height = head + scrolled + footer + buttons;
        let place = Rect::from_center_size(screen.center(), vec2(width, height));
        let place = Rect::from_min_size(
            pos2(place.min.x.round(), place.min.y.round().max(screen.min.y)),
            place.size(),
        );

        egui::Area::new(Id::unique("tg_send_files_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(rect, 0.0, style.layer_bg);
            });
        let mut action = None;
        let mut press = None;
        let mut menu: Option<(MenuOf, Pos2, bool)> = None;
        egui::Area::new(Id::unique("tg_attach_files_modal"))
            .order(Order::Foreground)
            .movable(false)
            .constrain(false)
            .fixed_pos(place.min)
            .show(&ctx, |ui| {
                ui.allocate_exact_size(place.size(), Sense::click());
                let painter = ui.painter().clone();
                let shadow = BoxShadow::new(style.shadow);
                shadow.paint_with_opacity(&ctx, &painter, place, style.radius, 1.0);
                RoundRect::new(style.radius, style.bg).paint(&painter, place);

                let title = self.title();
                let at = pos2(
                    place.min.x + px(st::box_photo_title_position.x),
                    place.min.y + px(st::box_title_position.y),
                );
                let title_fg = colors.color("boxTitleFg");
                let drawn = painter.text(
                    at,
                    Align2::LEFT_TOP,
                    &title,
                    font(st::box_title_font),
                    title_fg,
                );
                ui.interact(drawn, Id::unique("tg_send_files_title"), Sense::hover())
                    .widget_info(|| WidgetInfo::labeled(Role::Label, true, &title));

                let dots = &st::default_compose_files_menu;
                let size = vec2(px(dots.width), px(dots.height));
                let dots_place = Rect::from_min_size(pos2(place.max.x - size.x, place.min.y), size);
                if !self.prepared.files.is_empty() {
                    let id = Id::unique("tg_send_files_dots");
                    let response = button(ui, dots_place, id, "Send options");
                    let open = matches!(&self.look.menu, Some((MenuOf::Box, _)));
                    let over = response.hovered() || response.has_focus() || open;
                    let area = Rect::from_min_size(
                        dots_place.min
                            + vec2(
                                px(dots.ripple_area_position.x),
                                px(dots.ripple_area_position.y),
                            ),
                        Vec2::splat(px(dots.ripple_area_size)),
                    );
                    if over {
                        let bg = colors.color("windowBgOver");
                        painter.circle_filled(area.center(), area.width() / 2.0, bg);
                    }
                    let icon = if over { dots.icon_over } else { dots.icon };
                    let size = icon_size(icon);
                    let at = dots_place.min
                        + vec2(
                            px(dots.icon_position.x),
                            ((dots_place.height() - size.y) / 2.0).round(),
                        );
                    let icon_place = Rect::from_min_size(at, size);
                    paint_style_icon(&painter, icon_place, icon, &ColorsResolver(&colors), None);
                    if response.clicked() && !open {
                        menu = Some((MenuOf::Box, area.right_bottom(), true));
                    }
                }

                let frame = Frame {
                    colors: &colors,
                    left: place.min.x + side,
                    room,
                    now,
                    ppp: ctx.pixels_per_point(),
                };
                let files = Rect::from_min_size(
                    pos2(place.min.x, place.min.y + head),
                    vec2(width, scrolled),
                );
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(files));
                inner.set_clip_rect(files);
                inner.spacing_mut().item_spacing = Vec2::ZERO;
                TgScrollArea::new("tg_attach_files_scroll", ScrollAreaStyle::solid(&colors))
                    .max_height(scrolled)
                    .show_shadows(true)
                    .show(&mut inner, |ui| {
                        let (all, _) = ui.allocate_exact_size(vec2(width, content), Sense::hover());
                        press = self.show_blocks(ui, &blocks, all.min.y, &frame);
                    });

                let mut top = files.max.y;
                if self.has_caption() {
                    top += px(st::box_photo_caption_skip);
                    let field =
                        Rect::from_min_size(pos2(frame.left, top), vec2(room, caption_height));
                    self.show_caption(ui, field, caption, lines, first, &colors);
                    top = field.max.y;
                } else {
                    self.caption_focused = false;
                    self.look.emoji_button = None;
                }

                let row = Rect::from_min_size(
                    pos2(
                        place.min.x + style.button_padding.right,
                        top + style.button_padding.top,
                    ),
                    vec2(
                        width - 2.0 * style.button_padding.right,
                        style.button_height,
                    ),
                );
                let look = RoundButtonStyle::default_box(&colors);
                let mut left = ui.new_child(egui::UiBuilder::new().max_rect(row));
                let add = RoundButton::new(&tr::lng_stickers_featured_add(), look).show(&mut left);
                if add.clicked() {
                    if self.samples {
                        self.add_sample();
                    } else {
                        action = Some(AttachFilesAction::AddFiles);
                    }
                }
                let from_right = egui::Layout::right_to_left(egui::Align::Center);
                let builder = egui::UiBuilder::new().max_rect(row).layout(from_right);
                let mut right = ui.new_child(builder);
                right.spacing_mut().item_spacing.x = style.button_padding.left;
                if !self.prepared.files.is_empty() {
                    let label = if self.asks_time {
                        tr::lng_create_group_next()
                    } else {
                        tr::lng_send_button()
                    };
                    let send = RoundButton::new(&label, look).show(&mut right);
                    if send.clicked() {
                        self.send_silent = false;
                        self.send_later = false;
                        action = self.press_send(&ctx);
                    } else if send.secondary_clicked() && !self.asks_time {
                        let at = send.interact_pointer_pos().unwrap_or(send.rect.min);
                        menu = Some((MenuOf::Send, at, false));
                    }
                }
                if RoundButton::new(&tr::lng_cancel(), look)
                    .show(&mut right)
                    .clicked()
                {
                    action = Some(AttachFilesAction::Cancelled);
                }
            });

        if let Some((at, press)) = press {
            match press {
                Press::Open => self.edit(at, &ctx),
                Press::Remove if self.prepared.files.len() == 1 => {
                    // The only one: the box goes with it.
                    action = Some(AttachFilesAction::Cancelled);
                }
                Press::Remove => self.remove_item(at),
                Press::Menu(place, below) => {
                    if let Some(file) = self.prepared.files.get(at) {
                        menu = Some((MenuOf::File(file.path.clone()), place, below));
                    }
                }
            }
        }
        let menu_was_open = self.look.menu_open();
        if let Some((of, at, below)) = menu {
            self.open_menu(&ctx, of, at, below);
        }
        action = action.or_else(|| self.show_menu(&ctx, &colors));

        if !self.prepared.files.is_empty()
            && action.is_none()
            && ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            })
        {
            action = Some(AttachFilesAction::StashFiles);
        }
        if action.is_none() {
            action = self.send_if(entered, &ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !menu_was_open
            && !self.look.panel_open
        {
            action = Some(AttachFilesAction::Cancelled);
        }
        action
    }

    /// Enter sends, wherever the focus is.
    fn send_if(&mut self, entered: bool, ctx: &egui::Context) -> Option<AttachFilesAction> {
        if !entered || self.prepared.files.is_empty() {
            return None;
        }
        self.send_silent = false;
        self.send_later = false;
        self.press_send(ctx)
    }

    /// "Add" without files on the disk (demo mode).
    fn add_sample(&mut self) {
        let n = self.candidates.len() + 1;
        match n % 3 {
            0 => self.add_sample_photo(&format!("photo_{n}.jpg"), 1920, 1280, 1_150_000),
            1 => self.add_sample_video(&format!("clip_{n}.mp4"), 1280, 720, 2_450_000),
            _ => self.add_sample_document(&format!("notes_{n}.pdf"), "application/pdf", 340_000),
        }
    }
}

/// Which place in `block` a tile with its center at `center` goes to (`updateSuggestedDrag`).
fn suggested(
    block: &Range<usize>,
    dragged: usize,
    center: Pos2,
    place: &dyn Fn(usize) -> Rect,
) -> usize {
    let near = |at: &usize| place(*at).center().distance_sq(center);
    let closest = block
        .clone()
        .find(|at| place(*at).contains(center))
        .or_else(|| block.clone().min_by(|a, b| near(a).total_cmp(&near(b))))
        .unwrap_or(dragged);
    let after = center.x > place(closest).center().x;
    if closest < dragged && after {
        closest + 1
    } else if closest > dragged && !after {
        closest - 1
    } else {
        closest
    }
}

/// How far the neighbours of the gap move, in parts of the shrink size (`AlbumThumbnail::suggestMove`).
fn nudge(block: &Range<usize>, drag: &Drag, at: usize) -> f32 {
    let (to, from) = (drag.suggested, drag.index);
    if to == from || at == from {
        return 0.0;
    }
    let delta = if to < from { 1.0 } else { -1.0 };
    if at == to {
        delta
    } else if (to < from && at + 1 == to) || (to > from && at == to + 1 && at < block.end) {
        -delta
    } else {
        0.0
    }
}
