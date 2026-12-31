//! The note with "Undo" after chats were deleted, cleared or archived.
//!
//! Port of `Window::UndoToast` (`window/window_undo_toast.cpp`) and `Ui::AddUndoButton`
//! (`ui/controls/undo_button.cpp`). The chats are gone when it appears; the server hears of it after
//! [`HOLD`], which the backend counts itself.

use std::time::{Duration, Instant};

use egui::{
    Align2, Area, Context, CornerRadius, CursorIcon, Id, Key, Modifiers, Order, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Vec2, WidgetInfo,
};
use tg_app_core::dialogs::backend::{DialogPeerKind, DialogsBackend};
use tg_app_core::dialogs::removal::{ArchivedChats, ChatsRemoval};
use tg_app_core::session_api::AppSession;
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_lottie::{FrameBuffer, Instance, Size as LottieSize};
use tg_ui::anim::Transition;
use tg_ui::fonts::font_id_from_style;
use tg_ui::style::ToastStyle;
use tg_ui::text::{RichText, build_layout_job};
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;

/// `kUndoDuration`.
const HOLD: Duration = Duration::from_secs(5);
/// `toast/chats_archived`.
const ARCHIVED: &[u8] = include_bytes!("../../assets/animations/chats_archived.tgs");

/// What "Undo" brings back.
#[derive(Debug)]
enum Undone {
    /// The backend holds them.
    Removal(ChatsRemoval),
    /// They are in the archive already.
    Archive(ArchivedChats),
}

/// The animation in front of the text, played once.
struct PlayedIcon {
    instance: Instance,
    shown: Option<(u32, TextureHandle)>,
}

struct Active {
    text: String,
    undone: Undone,
    icon: Option<PlayedIcon>,
    since: Instant,
    /// The chat whose messages went, when it was open: the note is over that chat.
    over_chat: Option<PeerId>,
    /// The open chat when it appeared.
    initial: PeerId,
    /// It slides out since then, and nothing can be clicked.
    leaves: Option<Instant>,
}

/// Where the parts of the window are.
#[derive(Debug, Clone, Copy)]
pub(super) struct Places {
    /// The whole window under its title.
    pub body: Rect,
    /// The chat list, when it is there and wide enough for a note.
    pub list: Option<Rect>,
    /// The open chat.
    pub chat: Option<Rect>,
    /// Settings or a profile lie over them.
    pub layer: bool,
    /// The open chat.
    pub active: PeerId,
}

/// The note of one window.
#[derive(Default)]
pub(super) struct UndoToast {
    active: Option<Active>,
}

impl std::fmt::Debug for UndoToast {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UndoToast")
            .field("text", &self.text())
            .finish()
    }
}

/// `DeleteText`, and the words of `ClearWithUndo`.
fn removal_text(backend: &dyn AppSession, removal: &ChatsRemoval) -> String {
    let count = i64::try_from(removal.chats.len()).unwrap_or(i64::MAX);
    let [chat] = removal.chats.as_slice() else {
        return if removal.just_clear {
            tr::lng_undo_histories_cleared(count)
        } else {
            tr::lng_undo_chats_deleted(count)
        };
    };
    if removal.just_clear {
        return tr::lng_undo_history_cleared();
    }
    let kind = DialogsBackend::dialog_by_peer(backend, chat.peer_id).map(|row| row.kind);
    match kind {
        None | Some(DialogPeerKind::User | DialogPeerKind::Bot) => tr::lng_undo_chat_deleted(),
        Some(DialogPeerKind::Channel) if chat.revoke => tr::lng_undo_channel_deleted(),
        Some(DialogPeerKind::Channel) => tr::lng_undo_channel_left(),
        Some(_) if chat.revoke => tr::lng_undo_group_deleted(),
        Some(_) => tr::lng_undo_group_left(),
    }
}

impl UndoToast {
    /// The text on screen.
    pub(super) fn text(&self) -> Option<&str> {
        let active = self.active.as_ref().filter(|note| note.leaves.is_none())?;
        Some(&active.text)
    }

    /// Takes the chats off the screen; the first refusal (`DeleteChatsWithUndo`, `ClearWithUndo`).
    pub(super) fn remove(
        &mut self,
        removal: ChatsRemoval,
        active: PeerId,
        backend: &mut dyn AppSession,
    ) -> Result<(), String> {
        let text = removal_text(&*backend, &removal);
        // The backend does what still waits first.
        self.active = None;
        DialogsBackend::remove_chats_with_undo(backend, &removal, HOLD)?;
        let over_chat = match removal.chats.as_slice() {
            [chat] if removal.just_clear && chat.peer_id == active => Some(active),
            _ => None,
        };
        self.active = Some(Active {
            text,
            undone: Undone::Removal(removal),
            icon: None,
            since: tg_app_core::clock::now(),
            over_chat,
            initial: active,
            leaves: None,
        });
        Ok(())
    }

    /// Tells of chats that went into the archive (`Dialogs::ArchiveChats`).
    pub(super) fn archived(
        &mut self,
        chats: ArchivedChats,
        active: PeerId,
        backend: &mut dyn AppSession,
    ) {
        DialogsBackend::finish_removal(backend, false);
        let text = if chats.chats.len() == 1 {
            tr::lng_undo_archived()
        } else {
            tr::lng_undo_archived_many(i64::try_from(chats.chats.len()).unwrap_or(i64::MAX))
        };
        let icon = Instance::from_bytes(ARCHIVED, None).ok();
        self.active = Some(Active {
            text,
            undone: Undone::Archive(chats),
            icon: icon.map(|instance| PlayedIcon {
                instance,
                shown: None,
            }),
            since: tg_app_core::clock::now(),
            over_chat: None,
            initial: active,
            leaves: None,
        });
    }

    /// Draws the note; the chats that came back when "Undo" was clicked.
    pub(super) fn show(
        &mut self,
        ctx: &Context,
        places: Places,
        backend: &mut dyn AppSession,
        colors: &dyn Colors,
    ) -> Vec<PeerId> {
        let Some(note) = self.active.as_mut() else {
            return Vec::new();
        };
        let now = tg_app_core::clock::now();
        let style = ToastStyle::from_tg(&st::history_premium_toast, colors);
        let slide = Duration::from_millis(u64::from(style.duration_slide_ms));
        if note.leaves.is_none() {
            let is_over = now.saturating_duration_since(note.since) >= HOLD;
            let left_chat = places.active != note.initial
                && (note.over_chat.is_some() || places.list.is_none());
            if left_chat && !is_over && matches!(note.undone, Undone::Removal(_)) {
                DialogsBackend::finish_removal(backend, false);
            }
            if is_over || left_chat {
                note.leaves = Some(now);
            }
        }
        let share = |since: Instant| {
            let gone = now.saturating_duration_since(since).as_secs_f64();
            (gone / slide.as_secs_f64().max(0.001)).min(1.0)
        };
        let level = match note.leaves {
            Some(since) if share(since) >= 1.0 => {
                self.active = None;
                return Vec::new();
            }
            Some(since) => 1.0 - share(since),
            None => Transition::EaseOutCirc.eval(1.0, share(note.since)),
        };
        let area = match (note.over_chat, places.list, places.chat) {
            _ if places.layer => places.body,
            (Some(_), _, Some(chat)) | (None, None, Some(chat)) => chat,
            (_, Some(list), _) => list,
            _ => places.body,
        };
        let clicked = note.draw(ctx, area, &style, colors, now, level as f32);
        if !clicked {
            return Vec::new();
        }
        note.leaves = Some(now);
        ctx.request_repaint();
        match &note.undone {
            Undone::Removal(removal) => {
                DialogsBackend::finish_removal(backend, true);
                removal.chats.iter().map(|chat| chat.peer_id).collect()
            }
            Undone::Archive(chats) => {
                chats.restore(backend);
                chats.chats.clone()
            }
        }
    }
}

impl PlayedIcon {
    fn texture(&mut self, ctx: &Context, side: f32, played: Duration) -> Option<egui::TextureId> {
        let last = self.instance.frames_count().max(1) - 1;
        let frame = (played.as_secs_f64() * self.instance.frame_rate().max(1.0)) as u32;
        let frame = if tg_ui::anim::disabled() {
            last
        } else {
            frame.min(last)
        };
        if self.shown.as_ref().is_none_or(|(shown, _)| *shown != frame) {
            let px = (side * ctx.pixels_per_point()).round().max(1.0) as u32;
            let mut to = FrameBuffer::new(LottieSize::new(px, px));
            self.instance.render_to_prepared(&mut to, frame);
            let size = [to.width as usize, to.height as usize];
            let image = egui::ColorImage::from_rgba_premultiplied(size, &to.data);
            let texture = ctx.load_texture("undo_toast_icon", image, TextureOptions::LINEAR);
            self.shown = Some((frame, texture));
        }
        self.shown.as_ref().map(|(_, texture)| texture.id())
    }
}

impl Active {
    /// `UndoToast::present`; `true` when "Undo" was clicked.
    fn draw(
        &mut self,
        ctx: &Context,
        area: Rect,
        style: &ToastStyle,
        colors: &dyn Colors,
        now: Instant,
        level: f32,
    ) -> bool {
        let px = |length: tg_ui::tg_style::Pixels| length.scaled() as f32;
        let countdown = matches!(self.undone, Undone::Removal(_));
        let link = colors.color("mediaviewTextLinkFg");
        let font = font_id_from_style(st::history_premium_view_set.style.font);
        let label = tr::lng_undo_action();
        let label_galley = ctx.fonts_mut(|f| f.layout_no_wrap(label.clone(), font, link));
        let (space, skip) = (px(st::toast_undo_space), px(st::toast_undo_skip));
        let diameter = px(st::toast_undo_diameter);
        // `Ui::UndoButtonWidth`.
        let ring = if countdown { space + diameter } else { 0.0 };
        let button_width = label_galley.size().x.ceil() + space + ring + skip;

        let icon_size = px(st::toast_lottie_icon_size.width);
        let icon_pad = st::default_toast_icon_padding;
        let icon_left = px(icon_pad.left);
        let left = if self.icon.is_some() {
            icon_left + icon_size + px(icon_pad.right)
        } else {
            style.padding.left
        };
        let widest = style
            .max_width
            .min(area.width() - style.margin.horizontal())
            .max(0.0);
        let layout = |width: f32| {
            let text = RichText::plain(&self.text);
            let (font, palette) = (&style.style, &style.palette);
            let job = build_layout_job(&text, font, palette, style.fg, width, None, true);
            ctx.fonts_mut(|f| f.layout_job(job))
        };
        let natural = layout(f32::INFINITY).size().x.ceil();
        // `BottomRowHeight`: in a narrow place the button is under the text.
        let row = if widest < left + button_width + natural / 2.0 {
            px(st::history_premium_view_set.height)
        } else {
            0.0
        };
        let right = if row > 0.0 {
            style.padding.right
        } else {
            button_width
        };
        let extra = if row > 0.0 {
            (button_width - left - natural).max(right)
        } else {
            right
        };
        let width = (left + natural + extra).min(widest);
        let text = layout((width - left - right).max(1.0));
        let above = style.padding.top + text.size().y;
        let height = if row > 0.0 {
            above + row
        } else {
            above + style.padding.bottom
        };
        let height = height
            .max(px(icon_pad.top) + icon_size + px(icon_pad.bottom))
            .ceil();

        let bottom = (height + style.margin.bottom) * level;
        let place = Rect::from_min_size(
            Pos2::new(
                area.left() + ((area.width() - width) / 2.0).trunc(),
                area.bottom() - bottom.round(),
            ),
            Vec2::new(width, height),
        );
        let left_time = HOLD.saturating_sub(now.saturating_duration_since(self.since));
        let played = now.saturating_duration_since(self.since);
        let icon = self.icon.as_mut();
        let icon = icon.and_then(|icon| icon.texture(ctx, icon_size, played));
        let is_there = self.leaves.is_none();
        let mut clicked = false;
        Area::new(Id::unique("tg_undo_toast"))
            .order(Order::Middle)
            .fade_in(false)
            .constrain(false)
            .fixed_pos(place.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(area);
                let (place, _) = ui.allocate_exact_size(place.size(), Sense::click());
                let painter = ui.painter().clone();
                let radius = CornerRadius::same(style.radius.round() as u8);
                painter.rect_filled(place, radius, style.bg);
                let button_height = if row > 0.0 { row } else { place.height() };
                let button = Rect::from_min_max(
                    Pos2::new(
                        place.right() - button_width.min(place.width()),
                        place.bottom() - button_height,
                    ),
                    place.max,
                );
                if let Some(texture) = icon {
                    let top = place.top() + ((height - row - icon_size) / 2.0).trunc();
                    let at = Pos2::new(place.left() + icon_left, top);
                    let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let at = Rect::from_min_size(at, Vec2::splat(icon_size));
                    painter.image(texture, at, whole, egui::Color32::WHITE);
                }
                let text_top = if row > 0.0 {
                    place.top() + style.padding.top
                } else {
                    let free = height - style.padding.vertical() - text.size().y;
                    place.top() + style.padding.top + (free / 2.0).trunc()
                };
                painter.galley(Pos2::new(place.left() + left, text_top), text, style.fg);

                let response =
                    ui.interact(button, Id::unique("tg_undo_toast_button"), Sense::click());
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, is_there, &label));
                if response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let at = Pos2::new(
                    button.left() + space,
                    button.center().y - (label_galley.size().y / 2.0).round(),
                );
                let line = Rect::from_min_size(at, label_galley.size());
                painter.galley(at, label_galley, link);
                if response.hovered() || response.has_focus() {
                    let y = line.bottom() - 2.0;
                    painter.hline(line.x_range(), y, Stroke::new(1.0, link));
                }
                if countdown {
                    let center =
                        Pos2::new(button.right() - skip - diameter / 2.0, button.center().y);
                    painter.text(
                        center,
                        Align2::CENTER_CENTER,
                        left_time.as_millis().div_ceil(1000),
                        font_id_from_style(st::toast_undo_font),
                        link,
                    );
                    // What is left of the time, from the top against the clock.
                    let part = left_time.as_secs_f32() / HOLD.as_secs_f32();
                    let steps = (part * 64.0).ceil() as usize;
                    let arc = (0..=steps).map(|step| {
                        let turned =
                            part * std::f32::consts::TAU * step as f32 / steps.max(1) as f32;
                        let angle = -std::f32::consts::FRAC_PI_2 - turned;
                        center + diameter / 2.0 * Vec2::angled(angle)
                    });
                    let stroke = Stroke::new(px(st::toast_undo_stroke), link);
                    painter.add(egui::Shape::line(arc.collect(), stroke));
                }
                clicked = response.clicked();
            });
        // `SetupUndoShortcut`: Ctrl+Z when nobody is writing.
        let writes = ctx.memory(|m| m.focused().is_some());
        if is_there && !writes {
            clicked |= ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
        }
        let moves = level < 1.0 || countdown || self.icon.is_some();
        ctx.request_repaint_after(if moves {
            Duration::from_millis(16)
        } else {
            left_time
        });
        clicked && is_there
    }
}
