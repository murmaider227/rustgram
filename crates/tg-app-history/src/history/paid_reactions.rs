//! Stars under a post: the click on the star, the note with "Undo" and the box with the slider.
//!
//! Port of `payments/payments_reaction_process.cpp`, `payments/ui/payments_reaction_box.cpp` and
//! `history/view/history_view_paid_reaction_toast.cpp`. The payment itself is the work of the
//! [`tg_app_core::history::paid_reactions::PaidReactionsBackend`].

use egui::{
    Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Order, Painter, Pos2,
    Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
};
use std::sync::Arc;
use tg_lang::tag::format_count_decimal;
use tg_lang::tr;
use tg_ui::fonts::family_semibold;
use tg_ui::style::{CheckStyle, CheckboxStyle, MediaSliderStyle, Size};
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::buttons::{IconKind, paint_icon};
use tg_ui::widgets::checkbox::Checkbox;
use tg_ui::widgets::sliders::MediaSlider;

use super::reaction_buttons::{CREDITS_BG3, PAID_REACTION_KEY, paint_special_reaction};
use super::{HistoryAction, HistoryWidget};
use crate::history::backend::HistoryBackend;
use crate::history::theme::HistoryColors;
use tg_app_core::chat_helpers::backend::PaidReactionPrivacy;
use tg_app_core::history::paid_reactions::{PaidBoxInfo, PaidClick, PaidNote, PaidSender, Post};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;

/// `kDefaultPerReaction`.
const DEFAULT_STARS: i32 = 50;
/// `st::boxWideWidth`, `st::boxRowPadding`.
const BOX_WIDTH: f32 = 364.0;
const ROW_PADDING: f32 = 22.0;
/// `st::paidReactSlider`: its height and the size of its knob.
const KNOB: f32 = 16.0;
/// `st::paidReactTopUserpic`, `paidReactTopNameSkip`, `paidReactTopBadgeSkip`.
const TOP_USERPIC: f32 = 42.0;
const TOP_NAME_SKIP: f32 = 47.0;
const TOP_BADGE_SKIP: f32 = 32.0;
/// `st::toastUndoDiameter`, `toastUndoSpace`, `toastUndoSkip`, `toastUndoStroke`.
const UNDO_DIAMETER: f32 = 20.0;
const UNDO_SPACE: f32 = 8.0;
const UNDO_SKIP: f32 = 20.0;
const UNDO_STROKE: f32 = 2.0;
/// `st::historyPremiumToast`: padding, the place above it and the widest one.
const NOTE_PADDING: Vec2 = Vec2::new(19.0, 13.0);
const NOTE_MARGIN: f32 = 13.0;
const NOTE_WIDTH: f32 = 380.0;
/// `toastBg`, `mediaviewTextLinkFg`.
const NOTE_BG: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 0xb2);
const UNDO_FG: Color32 = Color32::from_rgb(0x91, 0xd9, 0xff);

/// `Ui::StarSelectDiscreterForMax`: where the slider stands for a number of Stars. Small numbers
/// have more room than big ones.
#[derive(Debug, Clone)]
struct Scale(Vec<(f64, i32)>);

impl Scale {
    fn for_max(max: i32) -> Self {
        let max = max.max(2);
        let steps: &[(f64, i32)] = match max {
            ..=40 => &[],
            41..=300 => &[(1. / 4., 10)],
            301..=600 => &[(1. / 8., 10), (1. / 2., 100)],
            601..=1_900 => &[(1. / 8., 10), (1. / 3., 100)],
            1_901..=10_000 => &[(1. / 8., 10), (1. / 3., 100), (2. / 3., 1_000)],
            _ => &[(1. / 10., 10), (1. / 6., 100), (1. / 3., 1_000)],
        };
        let mut all = vec![(0., 1)];
        all.extend_from_slice(steps);
        all.push((1., max));
        Self(all)
    }

    fn stars(&self, place: f64) -> i32 {
        let place = place.clamp(0., 1.);
        let found = self.0.windows(2).find(|pair| place <= pair[1].0);
        let Some(&[(from, low), (till, high)]) = found else {
            return self.0.last().map_or(1, |(_, max)| *max);
        };
        let part = (place - from) / (till - from);
        (f64::from(low) + f64::from(high - low) * part).round() as i32
    }

    fn place(&self, stars: i32) -> f64 {
        let found = self.0.windows(2).find(|pair| stars <= pair[1].1);
        let Some(&[(from, low), (till, high)]) = found else {
            return 1.;
        };
        let part = f64::from(stars.max(low) - low) / f64::from(high - low);
        from + (till - from) * part
    }
}

/// So long a click waits for the balance, in seconds: later nobody expects Stars to be sent.
const ASK_FOR: f64 = 5.0;
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// A click whose balance is not known yet.
#[derive(Debug)]
struct Asking {
    /// When it was made.
    since: f64,
    /// The balance of another account does not count for it.
    account: PeerId,
    post: Post,
    stars: i32,
    shown: Option<PaidReactionPrivacy>,
}

const BOX_ID: &str = "tg_star_box";

/// The box of one post (`Ui::PaidReactionsBox`).
#[derive(Debug)]
struct StarBox {
    account: PeerId,
    post: Post,
    stars: i32,
    place: f64,
    /// The slider was moved: the own Stars count with the chosen ones from then on.
    moved: bool,
    shown: PaidReactionPrivacy,
    /// Who is seen when a name is wanted.
    named: PaidReactionPrivacy,
    /// The person chose who is seen; before that it follows what the server tells.
    chose_name: bool,
    /// "Send" was clicked then for so many Stars, and the balance is not known yet.
    sending: Option<(f64, i32)>,
    /// There were too few Stars: the box is back when the place that sells them is closed.
    sent_to_shop: bool,
    /// Where the list of names is open.
    names_at: Option<Pos2>,
    /// As drawn in the last frame.
    height: f32,
    checkbox: f32,
}

/// What this view knows of Stars that are to be sent.
#[derive(Debug, Default)]
pub(super) struct PaidStars {
    asking: Vec<Asking>,
    open: Option<StarBox>,
}

impl PaidStars {
    /// The box, and clicks that wait, are about messages of the list that is on screen.
    pub(super) fn close_box(&mut self) {
        self.open = None;
        self.asking.clear();
    }
}

/// What became of a click, with its notes shown.
enum Clicked {
    Added,
    Asking,
    /// Nothing was sent.
    Failed(Option<HistoryAction>),
}

enum BoxEvent {
    Close,
    Send,
    Open(PeerId),
}

/// Who is seen first, and who when a name is wanted (`initialShownPeer`, `savedShownPeer`).
fn first_names(info: &PaidBoxInfo) -> (PaidReactionPrivacy, PaidReactionPrivacy) {
    let mut mine = info.senders.iter().filter_map(|sender| sender.mine);
    let first = info.shown.or_else(|| mine.clone().next());
    let first = first.unwrap_or_default();
    let named = mine.find(|way| *way != PaidReactionPrivacy::Anonymous);
    (first, named.unwrap_or_default())
}

impl HistoryWidget {
    /// A click on the star under a post, or more Stars from the box.
    pub(super) fn send_stars(
        &mut self,
        ctx: &egui::Context,
        post: Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        match self.add_stars(ctx, post, stars, shown, backend, now_secs) {
            Clicked::Added => None,
            Clicked::Failed(action) => action,
            Clicked::Asking => {
                let account = backend.self_peer().0;
                self.wait_for_balance(Asking {
                    since: now_secs,
                    account,
                    post,
                    stars,
                    shown,
                });
                None
            }
        }
    }

    fn wait_for_balance(&mut self, new: Asking) {
        let asking = &mut self.paid_stars.asking;
        let same = |a: &&mut Asking| a.post == new.post && a.account == new.account;
        if let Some(asked) = asking.iter_mut().find(same) {
            asked.stars = asked.stars.saturating_add(new.stars);
            asked.shown = new.shown.or(asked.shown);
        } else {
            asking.push(new);
        }
    }

    fn add_stars(
        &mut self,
        ctx: &egui::Context,
        post: Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Clicked {
        let Some(paid) = backend.as_paid_reactions() else {
            return Clicked::Failed(None);
        };
        match paid.add_paid_reaction(post, stars, shown) {
            PaidClick::Added => {
                self.reread(post.0, post.1, &*backend);
                if stars > 0 {
                    self.fly_reaction(post.1, PAID_REACTION_KEY.to_owned(), None, now_secs);
                }
                Clicked::Added
            }
            PaidClick::Asking => Clicked::Asking,
            PaidClick::TooFew { .. } if !tg_ui::premium_sold::premium_sold(ctx).possible => {
                self.show_payment_toast(tr::lng_credits_purchase_blocked(), now_secs);
                Clicked::Failed(None)
            }
            PaidClick::TooFew { missing, channel } => {
                let title = tr::lng_credits_small_balance_title(missing);
                let about = tr::lng_credits_small_balance_reaction(&channel);
                let note = format!("{title}\n{}", about.replace("**", ""));
                self.show_payment_toast(note, now_secs);
                Clicked::Failed(Some(HistoryAction::BuyStars))
            }
            PaidClick::Refused(error) => {
                let error = user_error::toast_error("paid reaction", &error);
                self.show_payment_toast(error, now_secs);
                Clicked::Failed(None)
            }
        }
    }

    /// `Payments::ShowPaidReactionDetails`.
    pub(super) fn open_star_box(&mut self, post: Post, backend: &mut dyn HistoryBackend) {
        let account = backend.self_peer().0;
        let info = backend.as_paid_reactions().and_then(|b| b.paid_box(post));
        let Some(info) = info else {
            return;
        };
        let stars = DEFAULT_STARS.clamp(1, info.max);
        let (shown, named) = first_names(&info);
        self.paid_stars.open = Some(StarBox {
            account,
            post,
            stars,
            place: Scale::for_max(info.max).place(stars),
            moved: false,
            shown,
            named,
            chose_name: false,
            sending: None,
            sent_to_shop: false,
            names_at: None,
            height: 460.0,
            checkbox: 0.0,
        });
    }

    /// Whether the box of a post is open.
    #[must_use]
    pub const fn is_star_box_open(&self) -> bool {
        self.paid_stars.open.is_some()
    }

    /// Clicks that wait for the balance, the note and the box.
    pub(super) fn show_paid_stars(
        &mut self,
        ui: &Ui,
        backend: &mut dyn HistoryBackend,
        colors: &HistoryColors,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let mut action = None;
        if !self.paid_stars.asking.is_empty() || self.paid_stars.open.is_some() {
            // The Stars of one account are never paid by another one.
            let account = backend.self_peer().0;
            self.paid_stars.asking.retain(|a| a.account == account);
            self.paid_stars.open.take_if(|open| open.account != account);
        }
        for asked in std::mem::take(&mut self.paid_stars.asking) {
            let (post, stars, shown) = (asked.post, asked.stars, asked.shown);
            match self.add_stars(ui.ctx(), post, stars, shown, backend, now_secs) {
                Clicked::Added => {}
                Clicked::Failed(next) => action = next.or(action),
                Clicked::Asking if now_secs - asked.since >= ASK_FOR => {
                    self.show_payment_toast(user_error::stars_not_sent_text(), now_secs);
                }
                Clicked::Asking => self.wait_for_balance(asked),
            }
        }
        if !self.paid_stars.asking.is_empty() {
            ui.ctx().request_repaint_after(ASK_AGAIN);
        }
        let note = backend.as_paid_reactions().and_then(|b| b.paid_note());
        if let Some(note) = note
            && show_note(ui, &note)
        {
            if let Some(paid) = backend.as_paid_reactions() {
                paid.undo_paid_reaction(note.post);
            }
            self.reread(note.post.0, note.post.1, &*backend);
        }
        self.show_star_box(ui, backend, colors, now_secs).or(action)
    }

    fn show_star_box(
        &mut self,
        ui: &Ui,
        backend: &mut dyn HistoryBackend,
        colors: &HistoryColors,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let mut open = self.paid_stars.open.take()?;
        // `itemRemoved` closes it.
        let paid = backend.as_paid_reactions()?;
        let info = paid.paid_box(open.post)?;
        if !open.chose_name {
            (open.shown, open.named) = first_names(&info);
        }
        if open.sent_to_shop && tg_ui::over::is_covered_besides(ui.ctx(), BOX_ID) {
            self.paid_stars.open = Some(open);
            return None;
        }
        let event = open.show(ui, &info, colors);
        // Only a choice of the person is one: the backend knows the rest, or the server decides.
        let shown = open.chose_name.then_some(open.shown);
        match event {
            None if open.sending.is_none() => self.paid_stars.open = Some(open),
            None | Some(BoxEvent::Send) => {
                // The choice stays in the box until the Stars are on the post.
                let (since, stars) = *open.sending.get_or_insert((now_secs, open.stars));
                let post = open.post;
                match self.add_stars(ui.ctx(), post, stars, shown, backend, now_secs) {
                    Clicked::Added => return None,
                    Clicked::Asking if now_secs - since < ASK_FOR => {
                        ui.ctx().request_repaint_after(ASK_AGAIN);
                        self.paid_stars.open = Some(open);
                    }
                    Clicked::Asking => {
                        self.show_payment_toast(user_error::stars_not_sent_text(), now_secs);
                        open.sending = None;
                        self.paid_stars.open = Some(open);
                    }
                    Clicked::Failed(action) => {
                        open.sending = None;
                        open.sent_to_shop = action.is_some();
                        self.paid_stars.open = Some(open);
                        return action;
                    }
                }
            }
            Some(end) => {
                if open.chose_name && info.shown != shown {
                    let _ = self.send_stars(ui.ctx(), open.post, 0, shown, backend, now_secs);
                }
                if let BoxEvent::Open(peer) = end {
                    return Some(HistoryAction::OpenPeerProfile(peer));
                }
            }
        }
        None
    }
}

fn paint_star(painter: &Painter, center: Pos2, side: f32) {
    let rect = Rect::from_center_size(center, Vec2::splat(side));
    let ctx = painter.ctx().clone();
    paint_special_reaction(&ctx, painter, PAID_REACTION_KEY, rect, rect, Color32::WHITE);
}

/// A white star on gold (`settings/premium/star`).
fn paint_white_star(painter: &Painter, center: Pos2, radius: f32) {
    let corner = |at: usize| {
        let angle = std::f32::consts::PI * (at as f32 / 5.0 - 0.5);
        let radius = if at.is_multiple_of(2) {
            radius
        } else {
            radius * 0.5
        };
        center + radius * Vec2::angled(angle)
    };
    // From the middle: egui fills only shapes without corners that go in.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, Color32::WHITE);
    for at in 0..10 {
        mesh.colored_vertex(corner(at), Color32::WHITE);
        mesh.add_triangle(0, at as u32 + 1, (at as u32 + 1) % 10 + 1);
    }
    painter.add(mesh);
    let outline: Vec<Pos2> = (0..10).map(corner).collect();
    painter.add(egui::Shape::closed_line(
        outline,
        Stroke::new(1.0, Color32::WHITE),
    ));
}

/// Lays out a text with `**bold**` parts.
fn rich(painter: &Painter, text: &str, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::default();
    for (at, part) in text.split("**").enumerate() {
        let font = if at % 2 == 1 {
            FontId::new(size, family_semibold())
        } else {
            FontId::proportional(size)
        };
        job.append(part, 0.0, egui::TextFormat::simple(font, color));
    }
    job.wrap.max_width = width;
    painter.ctx().fonts_mut(|fonts| fonts.layout_job(job))
}

/// The note at the top of the chat; `true` when "Undo" was clicked.
fn show_note(ui: &Ui, note: &PaidNote) -> bool {
    let ctx = ui.ctx();
    let area = ui.max_rect();
    let count = i64::from(note.stars);
    let title = if note.anonymous {
        tr::lng_paid_react_toast_anonymous(count)
    } else {
        tr::lng_paid_react_toast(count)
    };
    let text = format!("**{title}**\n{}", tr::lng_paid_react_toast_text(count));
    let undo = tr::lng_paid_react_undo();
    let undo_font = FontId::new(13.0, family_semibold());
    let painter = ui.painter();
    let undo = painter.layout_no_wrap(undo, undo_font, UNDO_FG);
    let undo_width = undo.size().x + UNDO_SPACE + UNDO_DIAMETER + UNDO_SKIP;
    let line = 18.0;
    let left = NOTE_PADDING.y * 2.0 + line * 2.0;
    let widest = (area.width() - 2.0 * NOTE_MARGIN).min(NOTE_WIDTH);
    let room = (widest - left - undo_width - NOTE_PADDING.x).max(60.0);
    let text = rich(painter, &text, 13.0, Color32::WHITE, room);
    let size = Vec2::new(
        left + text.size().x + NOTE_PADDING.x + undo_width,
        text.size().y.max(line * 2.0) + 2.0 * NOTE_PADDING.y,
    );
    let place = Rect::from_min_size(
        Pos2::new(area.center().x - size.x / 2.0, area.top() + NOTE_MARGIN),
        size,
    );
    let mut undone = false;
    Area::new(Id::unique("tg_paid_note"))
        .order(Order::Foreground)
        .fixed_pos(place.min)
        .show(ctx, |ui| {
            let (place, _) = ui.allocate_exact_size(size, Sense::click());
            let painter = ui.painter().clone();
            painter.rect_filled(place, CornerRadius::same(8), NOTE_BG);
            let star = Pos2::new(place.left() + left / 2.0, place.center().y);
            paint_star(&painter, star, line * 2.0);
            let at = Pos2::new(place.left() + left, place.center().y - text.size().y / 2.0);
            painter.galley(at, text, Color32::WHITE);

            let button = Rect::from_min_max(
                Pos2::new(place.right() - undo_width - UNDO_SPACE, place.top()),
                place.max,
            );
            let clicked = ui.interact(button, Id::unique("tg_paid_note_undo"), Sense::click());
            let label = tr::lng_paid_react_undo();
            clicked.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &label));
            if clicked.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let at = Pos2::new(
                place.right() - undo_width,
                place.center().y - undo.size().y / 2.0,
            );
            painter.galley(at, undo, UNDO_FG);
            let ring = Pos2::new(
                place.right() - UNDO_SKIP - UNDO_DIAMETER / 2.0,
                place.center().y,
            );
            painter.text(
                ring,
                Align2::CENTER_CENTER,
                note.left.as_millis().div_ceil(1000),
                FontId::new(12.0, family_semibold()),
                UNDO_FG,
            );
            // What is left of the time, from the top against the clock.
            let part = note.left.as_secs_f32() / note.total.as_secs_f32().max(0.001);
            let steps = (part.clamp(0.0, 1.0) * 64.0).ceil() as usize;
            let arc = (0..=steps).map(|step| {
                let turned = part * std::f32::consts::TAU * step as f32 / steps.max(1) as f32;
                let angle = -std::f32::consts::FRAC_PI_2 - turned;
                ring + UNDO_DIAMETER / 2.0 * Vec2::angled(angle)
            });
            painter.add(egui::Shape::line(
                arc.collect(),
                Stroke::new(UNDO_STROKE, UNDO_FG),
            ));
            undone = clicked.clicked();
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
    undone
}

impl StarBox {
    fn show(&mut self, ui: &Ui, info: &PaidBoxInfo, colors: &HistoryColors) -> Option<BoxEvent> {
        let over = tg_ui::over::Over::page(ui.ctx(), BOX_ID);
        let screen = ui.ctx().content_rect();
        let mut event = None;
        Area::new(Id::unique("tg_star_box"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ui.ctx(), |ui| {
                let around = ui.interact(screen, Id::unique("tg_star_box_around"), Sense::click());
                let painter = ui.painter().clone();
                painter.rect_filled(screen, 0, Color32::from_black_alpha(0x7f));
                if over.beside(around.clicked()) {
                    event = Some(BoxEvent::Close);
                }
                let width = (screen.width() - 2.0 * NOTE_MARGIN).min(BOX_WIDTH);
                let room = screen.height() - 2.0 * NOTE_MARGIN;
                let size = Vec2::new(width, self.height.min(room));
                let card = Rect::from_center_size(screen.center(), size);
                // Clicks on the card are not beside it.
                ui.interact(card, Id::unique("tg_star_box_card"), Sense::click());
                painter.rect_filled(card, CornerRadius::same(8), colors.bar_bg);
                let mut inside = ui.new_child(UiBuilder::new().max_rect(card));
                inside.spacing_mut().item_spacing = Vec2::ZERO;
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("tg_star_box_scroll")
                    .auto_shrink([false, false]);
                let shown = scroll.show(&mut inside, |ui| self.contents(ui, info, colors));
                event = shown.inner.or(event.take());
                if (shown.content_size.y - self.height).abs() > 0.5 {
                    self.height = shown.content_size.y;
                    ui.ctx().request_repaint();
                }
            });
        self.show_names(ui, info, colors);
        if over.back() {
            event = Some(BoxEvent::Close);
        }
        event
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        info: &PaidBoxInfo,
        colors: &HistoryColors,
    ) -> Option<BoxEvent> {
        let mut event = None;
        let ui_colors = colors.ui_colors();
        let width = ui.available_width();
        let inner = width - 2.0 * ROW_PADDING;

        // The balance and the cross.
        let (head, _) = ui.allocate_exact_size(Vec2::new(width, 48.0), Sense::hover());
        let painter = ui.painter().clone();
        let left = head.left() + 16.0;
        let small = FontId::proportional(12.0);
        let label = tr::lng_credits_summary_balance();
        painter.text(
            Pos2::new(left, head.top() + 10.0),
            Align2::LEFT_TOP,
            label,
            small.clone(),
            colors.sub_text_fg,
        );
        paint_star(&painter, Pos2::new(left + 7.0, head.top() + 34.0), 16.0);
        painter.text(
            Pos2::new(left + 18.0, head.top() + 34.0),
            Align2::LEFT_CENTER,
            info.balance
                .map_or("\u{2026}".to_owned(), format_count_decimal),
            FontId::new(13.0, family_semibold()),
            colors.text_fg,
        );
        let cross = Rect::from_center_size(
            Pos2::new(head.right() - 24.0, head.center().y),
            Vec2::splat(30.0),
        );
        let close = ui.interact(cross, Id::unique("tg_star_box_close"), Sense::click());
        close.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, tr::lng_close()));
        if close.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_icon(
            &painter,
            cross.shrink(8.0),
            IconKind::Close,
            colors.sub_text_fg,
        );
        if close.clicked() {
            event = Some(BoxEvent::Close);
        }

        self.slider(ui, info, colors);

        ui.add_space(23.0);
        let title = painter.layout_no_wrap(
            tr::lng_paid_react_title(),
            FontId::new(17.0, family_semibold()),
            colors.bold_fg,
        );
        centered(ui, title, width);
        ui.add_space(6.0);
        let already = info
            .senders
            .iter()
            .find(|sender| sender.mine.is_some())
            .map_or(0, |sender| sender.stars);
        let about = if already > 0 {
            tr::lng_paid_react_already(i64::from(already))
        } else {
            tr::lng_paid_react_about(&format!("**{}**", info.channel))
        };
        centered(
            ui,
            rich(&painter, &about, 13.0, colors.text_fg, inner - 24.0),
            width,
        );
        event = self.top_senders(ui, info, colors).or(event);

        ui.add_space(14.0);
        let label = tr::lng_paid_react_show_in_top();
        let mut named = self.shown != PaidReactionPrivacy::Anonymous;
        ui.horizontal(|ui| {
            ui.add_space(((width - self.checkbox) / 2.0).max(0.0));
            let style = CheckboxStyle::box_checkbox(&ui_colors);
            let check = CheckStyle::default_check(&ui_colors);
            let shown = Checkbox::new(&mut named, &label, style, check).show(ui);
            if (shown.rect.width() - self.checkbox).abs() > 0.5 {
                self.checkbox = shown.rect.width();
                ui.ctx().request_repaint();
            }
            if shown.changed() {
                self.chose_name = true;
                self.shown = if named {
                    self.named
                } else {
                    PaidReactionPrivacy::Anonymous
                };
            }
        });

        ui.add_space(16.0);
        let link = tr::lng_paid_react_agree_link();
        let agree = painter.layout(
            tr::lng_paid_react_agree(&link),
            small,
            colors.sub_text_fg,
            inner,
        );
        let height = agree.size().y + 20.0;
        let (bar, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        painter.rect_filled(bar, 0, colors.bar_bg_over);
        painter.galley(
            bar.min + Vec2::new(ROW_PADDING, 10.0),
            agree,
            colors.sub_text_fg,
        );

        ui.add_space(ROW_PADDING);
        if self.send_button(ui, colors) {
            event = Some(BoxEvent::Send);
        }
        ui.add_space(ROW_PADDING);
        event
    }

    /// `PaidReactionSlider` with the number over its knob (`AddStarSelectBubble`).
    fn slider(&mut self, ui: &mut Ui, info: &PaidBoxInfo, colors: &HistoryColors) {
        let width = ui.available_width();
        let inner = width - 2.0 * ROW_PADDING;
        let scale = Scale::for_max(info.max);
        let (bubble_row, _) = ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::hover());
        let painter = ui.painter().clone();
        ui.horizontal(|ui| {
            ui.add_space(ROW_PADDING);
            let style = MediaSliderStyle {
                width: KNOB,
                active_fg: CREDITS_BG3,
                inactive_fg: colors.bar_bg_over,
                active_fg_over: CREDITS_BG3,
                inactive_fg_over: colors.bar_bg_over,
                active_fg_disabled: CREDITS_BG3,
                inactive_fg_disabled: colors.bar_bg_over,
                received_till_fg: colors.bar_bg_over,
                seek_size: Size::new(KNOB, KNOB),
                duration_ms: 150,
                border_fg: CREDITS_BG3,
                border_width: 2.0,
            };
            let moved = MediaSlider::new(&mut self.place, style)
                .always_display_marker(true)
                .width(inner)
                .show(ui);
            moved.widget_info(|| {
                WidgetInfo::slider(true, f64::from(self.stars), tr::lng_paid_react_title())
            });
            let stars = scale.stars(self.place);
            if moved.changed() && stars != self.stars {
                self.stars = stars;
                self.moved = true;
            }
            let track = moved.rect;
            let knob_x =
                track.left() + KNOB / 2.0 + (track.width() - KNOB) * scale.place(self.stars) as f32;
            painter.circle(
                Pos2::new(knob_x, track.center().y),
                KNOB / 2.0,
                Color32::WHITE,
                Stroke::new(2.0, CREDITS_BG3),
            );
            let count = painter.layout_no_wrap(
                format_count_decimal(i64::from(self.stars)),
                FontId::new(18.0, family_semibold()),
                Color32::WHITE,
            );
            let size = Vec2::new(count.size().x + 52.0, 38.0);
            let from = (knob_x - size.x / 2.0)
                .min(track.right() - size.x)
                .max(track.left());
            let bubble = Rect::from_min_size(Pos2::new(from, bubble_row.top()), size);
            painter.rect_filled(bubble, CornerRadius::same(19), CREDITS_BG3);
            let tip = knob_x.clamp(bubble.left() + 20.0, bubble.right() - 20.0);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(tip - 9.0, bubble.bottom() - 1.0),
                    Pos2::new(tip + 9.0, bubble.bottom() - 1.0),
                    Pos2::new(tip, bubble.bottom() + 8.0),
                ],
                CREDITS_BG3,
                Stroke::NONE,
            ));
            paint_white_star(
                &painter,
                Pos2::new(bubble.left() + 23.0, bubble.center().y),
                9.0,
            );
            painter.galley(
                Pos2::new(
                    bubble.left() + 36.0,
                    bubble.center().y - count.size().y / 2.0,
                ),
                count,
                Color32::WHITE,
            );
        });
    }

    /// `FillTopReactors`.
    fn top_senders(
        &mut self,
        ui: &mut Ui,
        info: &PaidBoxInfo,
        colors: &HistoryColors,
    ) -> Option<BoxEvent> {
        let top = info.top(self.shown, if self.moved { self.stars } else { 0 });
        if top.is_empty() {
            return None;
        }
        let mut event = None;
        let width = ui.available_width();
        let painter = ui.painter().clone();
        ui.add_space(20.0);
        let title = painter.layout_no_wrap(
            tr::lng_paid_react_top_title(),
            FontId::new(12.0, family_semibold()),
            Color32::WHITE,
        );
        let (row, _) = ui.allocate_exact_size(Vec2::new(width, 23.0), Sense::hover());
        let badge = Rect::from_center_size(row.center(), title.size() + Vec2::new(20.0, 6.0));
        let line = Stroke::new(1.0, colors.divider);
        painter.hline(
            row.left() + ROW_PADDING..=badge.left() - 12.0,
            row.center().y,
            line,
        );
        painter.hline(
            badge.right() + 12.0..=row.right() - ROW_PADDING,
            row.center().y,
            line,
        );
        painter.rect_filled(badge, CornerRadius::same(11), CREDITS_BG3);
        painter.galley(badge.min + Vec2::new(10.0, 3.0), title, Color32::WHITE);
        ui.add_space(12.0);

        let single = width / 4.0;
        let height = TOP_NAME_SKIP + 18.0;
        let (row, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let mut from = row.center().x - single * top.len() as f32 / 2.0;
        let names = named_ways(info).count();
        for (index, sender) in top.iter().enumerate() {
            let place = Rect::from_min_size(Pos2::new(from, row.top()), Vec2::new(single, height));
            from += single;
            let can_choose = sender.mine.is_some() && sender.peer.is_some() && names > 1;
            let can_open = sender.mine.is_none() && sender.peer.is_some();
            let pic = Rect::from_min_size(
                Pos2::new(place.center().x - TOP_USERPIC / 2.0, place.top()),
                Vec2::splat(TOP_USERPIC),
            );
            paint_sender(&painter, pic, sender, colors);
            if can_choose {
                paint_arrow(
                    &painter,
                    Pos2::new(pic.right() - 4.0, pic.top() + 7.0),
                    colors,
                );
            }
            paint_badge(&painter, pic, sender.stars, colors);
            let name = sender_name(sender);
            let font = FontId::proportional(13.0);
            let name_galley = one_line(&painter, &name, &font, colors.text_fg, single - 8.0);
            painter.galley(
                Pos2::new(
                    place.center().x - name_galley.size().x / 2.0,
                    place.top() + TOP_NAME_SKIP,
                ),
                name_galley,
                colors.text_fg,
            );
            if !can_choose && !can_open {
                continue;
            }
            let id = Id::unique(("tg_star_box_sender", index));
            let clicked = ui.interact(place, id, Sense::click());
            clicked.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &name));
            if clicked.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if clicked.clicked() {
                if can_choose {
                    self.names_at = Some(pic.center_bottom());
                } else {
                    event = sender.peer.map(BoxEvent::Open);
                }
            }
        }
        event
    }

    /// `SelectShownPeer`: the account and its channels.
    fn show_names(&mut self, ui: &Ui, info: &PaidBoxInfo, colors: &HistoryColors) {
        let Some(at) = self.names_at else {
            return;
        };
        let over = tg_ui::over::Over::menu(ui.ctx(), "tg_star_box_names");
        let mut chosen = None;
        let row = Vec2::new(220.0, 40.0);
        let shown = Area::new(Id::unique("tg_star_box_names"))
            .order(Order::Tooltip)
            .fixed_pos(at - Vec2::new(row.x / 2.0, 0.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .fill(colors.bar_bg)
                    .inner_margin(egui::Margin::symmetric(0, 6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for (way, sender) in named_ways(info) {
                            let (rect, clicked) = ui.allocate_exact_size(row, Sense::click());
                            let name = sender_name(sender);
                            clicked.widget_info(|| {
                                WidgetInfo::labeled(egui::Role::Button, true, &name)
                            });
                            let painter = ui.painter();
                            if clicked.hovered() {
                                painter.rect_filled(rect, 0, colors.bar_bg_over);
                            }
                            let pic = Rect::from_center_size(
                                Pos2::new(rect.left() + 28.0, rect.center().y),
                                Vec2::splat(28.0),
                            );
                            paint_sender(painter, pic, sender, colors);
                            let is_now = way == self.shown;
                            if is_now {
                                let line = Stroke::new(1.5, colors.accent);
                                painter.circle_stroke(pic.center(), 16.0, line);
                            }
                            let color = if is_now {
                                colors.active_text_fg
                            } else {
                                colors.text_fg
                            };
                            let font = FontId::proportional(13.0);
                            let name = one_line(painter, &name, &font, color, 156.0);
                            let at = Pos2::new(
                                rect.left() + 54.0,
                                rect.center().y - name.size().y / 2.0,
                            );
                            painter.galley(at, name, color);
                            if clicked.clicked() {
                                chosen = Some(way);
                            }
                        }
                    });
            });
        if let Some(way) = chosen {
            (self.shown, self.named, self.chose_name) = (way, way, true);
            self.names_at = None;
        }
        let beside = ui.input(|i| i.pointer.any_pressed())
            && !ui.rect_contains_pointer(shown.response.rect)
            && ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|pos| !shown.response.rect.contains(pos));
        if over.back() || over.beside(beside) {
            self.names_at = None;
        }
    }

    fn send_button(&self, ui: &mut Ui, colors: &HistoryColors) -> bool {
        let width = ui.available_width();
        let (row, _) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::hover());
        let button = row.shrink2(Vec2::new(ROW_PADDING, 0.0));
        let clicked = ui.interact(button, Id::unique("tg_star_box_send"), Sense::click());
        let count = format_count_decimal(i64::from(self.stars));
        // The star stands before the number, wherever the language puts it.
        const PRICE: &str = "\u{1}";
        let text = tr::lng_paid_react_send(PRICE);
        let (before, after) = text.split_once(PRICE).unwrap_or((&text, ""));
        let label = tr::lng_paid_react_send(&count);
        clicked.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &label));
        let bg = if clicked.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            colors.accent.gamma_multiply(0.92)
        } else {
            colors.accent
        };
        let painter = ui.painter();
        painter.rect_filled(button, CornerRadius::same(6), bg);
        if clicked.has_focus() {
            painter.rect_stroke(
                button.expand(2.0),
                CornerRadius::same(8),
                Stroke::new(1.5, colors.accent),
                StrokeKind::Outside,
            );
        }
        let font = FontId::new(14.0, family_semibold());
        let lay = |text: String| painter.layout_no_wrap(text, font.clone(), Color32::WHITE);
        let before = lay(before.to_owned());
        let after = lay(format!("{count}{after}"));
        let star = 20.0;
        let mut x = button.center().x - (before.size().x + star + after.size().x) / 2.0;
        let y = button.center().y - before.size().y / 2.0;
        let before_width = before.size().x;
        painter.galley(Pos2::new(x, y), before, Color32::WHITE);
        x += before_width;
        paint_star(
            painter,
            Pos2::new(x + star / 2.0 - 1.0, button.center().y),
            17.0,
        );
        painter.galley(Pos2::new(x + star, y), after, Color32::WHITE);
        clicked.clicked()
    }
}

/// The ways this account is seen that have a name.
fn named_ways(info: &PaidBoxInfo) -> impl Iterator<Item = (PaidReactionPrivacy, &PaidSender)> {
    let mine = info.senders.iter().filter(|sender| sender.peer.is_some());
    mine.filter_map(|sender| Some((sender.mine?, sender)))
}

fn sender_name(sender: &PaidSender) -> String {
    match sender.peer {
        Some(_) => sender.name.clone(),
        None => tr::lng_paid_react_anonymous(),
    }
}

fn one_line(
    painter: &Painter,
    text: &str,
    font: &FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let text = tg_ui::elide::elide_end(painter, text, font, width);
    painter.layout_no_wrap(text, font.clone(), color)
}

fn centered(ui: &mut Ui, text: Arc<Galley>, width: f32) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, text.size().y), Sense::hover());
    let job = egui::text::LayoutJob {
        halign: egui::Align::Center,
        ..(*text.job).clone()
    };
    // Every line stands in the middle.
    let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let color = ui.visuals().text_color();
    ui.painter().galley(row.center_top(), text, color);
}

fn paint_sender(painter: &Painter, pic: Rect, sender: &PaidSender, colors: &HistoryColors) {
    let ui_colors = colors.ui_colors();
    if let Some(peer) = sender.peer {
        if !tg_ui::userpic_images::paint_userpic_image_in_shape(painter, pic, peer.0) {
            EmptyUserpic::for_peer(peer.bare(), &sender.name, &ui_colors)
                .paint_for_peer(painter, pic, peer.0);
        }
        return;
    }
    // `MakeHiddenAuthorThumbnail`: nobody in particular.
    EmptyUserpic::for_color_index(5, "", &ui_colors).paint_circle(painter, pic);
    let (center, side) = (pic.center(), pic.width());
    painter.circle_filled(
        center - Vec2::new(0.0, side * 0.12),
        side * 0.15,
        Color32::WHITE,
    );
    let body = Rect::from_center_size(
        center + Vec2::new(0.0, side * 0.2),
        Vec2::new(side * 0.48, side * 0.22),
    );
    let round = (side * 0.11) as u8;
    let corners = CornerRadius {
        nw: round,
        ne: round,
        sw: 2,
        se: 2,
    };
    painter.rect_filled(body, corners, Color32::WHITE);
}

/// `GenerateSmallBadgeImage`: the Stars of a sender on the lower edge of the picture.
fn paint_badge(painter: &Painter, pic: Rect, stars: i32, colors: &HistoryColors) {
    let count = painter.layout_no_wrap(
        format_count_decimal(i64::from(stars)),
        FontId::new(10.0, family_semibold()),
        Color32::WHITE,
    );
    let size = Vec2::new(count.size().x + 21.0, count.size().y + 3.0);
    let badge = Rect::from_min_size(
        Pos2::new(pic.center().x - size.x / 2.0, pic.top() + TOP_BADGE_SKIP),
        size,
    );
    let round = CornerRadius::same((size.y / 2.0) as u8 + 1);
    painter.rect_filled(badge.expand(1.0), round, colors.bar_bg);
    painter.rect_filled(badge, round, CREDITS_BG3);
    paint_white_star(
        painter,
        Pos2::new(badge.left() + 8.5, badge.center().y),
        4.0,
    );
    painter.galley(badge.min + Vec2::new(14.5, 1.5), count, Color32::WHITE);
}

/// `AddArrowDown`: there is a choice.
fn paint_arrow(painter: &Painter, center: Pos2, colors: &HistoryColors) {
    painter.circle(center, 7.5, colors.accent, Stroke::new(1.0, Color32::WHITE));
    let line = Stroke::new(1.5, Color32::WHITE);
    let tip = center + Vec2::new(0.0, 2.0);
    painter.line_segment([tip - Vec2::new(3.0, 3.0), tip], line);
    painter.line_segment([tip + Vec2::new(3.0, -3.0), tip], line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_has_the_steps_of_telegram_desktop() {
        let scale = Scale::for_max(10_000);
        let stars = [0.0, 1. / 8., 1. / 3., 2. / 3., 1.0].map(|place| scale.stars(place));
        assert_eq!(stars, [1, 10, 100, 1_000, 10_000]);
        for max in [2, 40, 41, 300, 600, 1_900, 2_500, 10_000, 100_000] {
            let scale = Scale::for_max(max);
            assert_eq!((scale.stars(0.0), scale.stars(1.0)), (1, max));
            for stars in [1, 2, 7, 10, 50, 100, 777, 1_000, 9_999] {
                if stars <= max {
                    assert_eq!(scale.stars(scale.place(stars)), stars, "of {max}");
                }
            }
        }
    }
}
