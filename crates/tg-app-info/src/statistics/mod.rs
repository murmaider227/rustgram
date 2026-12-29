//! Telegram Desktop statistics, boosts, and monetization screens rendered with `egui` on top of `tg-stats`.
//!
//! Port origin:
//! - `Telegram/SourceFiles/statistics/chart_widget.{h,cpp}` ([`chart_widget`])
//! - `Telegram/SourceFiles/statistics/widgets/*` ([`chart_widget`])
//! - `Telegram/SourceFiles/info/statistics/*` ([`sections`])
//! - `Telegram/SourceFiles/info/channel_statistics/boosts/*` ([`boosts`])
//! - `Telegram/SourceFiles/info/channel_statistics/earn/*` & `info/bot/earn/*` ([`earn`])
//! - Decoupled [`backend::StatsBackend`] trait & [`mock::MockStatsBackend`] fake

pub use tg_app_core::statistics::backend;
pub mod boosts;
pub mod chart_widget;
pub mod earn;
pub mod mock;
pub mod sections;
pub mod strings;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Modifiers,
    Order, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2,
};
use tg_lang::tr;
use tg_stats::{AnyStatistics, ChartPalette, serialize_xlsx, sheets_from_statistics};
use tg_ui::fonts::{ensure_tdesktop_fonts, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::tg_style::{Icon as StyleIcon, st};
use tg_ui::tg_theme::{EmbeddedType, Palette as ThemePalette};
use tg_ui::theme::ThemeManager;

use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};

use crate::payments::asking::paint_turning;
use crate::statistics::backend::{
    BoostStatusBundle, BotEarnBundle, ChannelEarnBundle, ChannelStatsBundle, MessageStatsBundle,
    STATS_NOT_AVAILABLE, StatsBackend, StatsPeerKind, SupergroupStatsBundle, ask_stats,
};
use crate::statistics::boosts::BoostsView;
use crate::statistics::chart_widget::{to_color32, to_color32_alpha};
use crate::statistics::earn::{BotEarnView, ChannelEarnView};
use crate::statistics::mock::MockStatsBackend;
use crate::statistics::sections::{
    ChannelStatsView, MessageStatsView, SectionNavAction, SupergroupStatsView,
};
use tg_app_core::stand_in::theme::{Palette, ThemeMode};

fn cached_theme_palette(night: bool) -> &'static ThemePalette {
    static DAY: OnceLock<ThemePalette> = OnceLock::new();
    static NIGHT: OnceLock<ThemePalette> = OnceLock::new();
    if night {
        NIGHT.get_or_init(|| {
            ThemeManager::with_embedded(EmbeddedType::Night)
                .palette()
                .clone()
        })
    } else {
        DAY.get_or_init(|| {
            ThemeManager::with_embedded(EmbeddedType::Default)
                .palette()
                .clone()
        })
    }
}

/// Returns the cached `ThemeManager` palette corresponding to `palette`'s light/dark polarity.
#[must_use]
pub(crate) fn theme_palette_for_chart(palette: &ChartPalette) -> &'static ThemePalette {
    let bg = palette.box_bg;
    let luma = 0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
    cached_theme_palette(luma < 128.0)
}

/// Paints a `tg-style` icon centered inside `rect`, resolving colors from `ThemeManager`'s palette.
pub(crate) fn paint_stats_icon(
    painter: &egui::Painter,
    rect: Rect,
    icon: StyleIcon,
    palette: &ChartPalette,
    tint: Option<Color32>,
) -> bool {
    paint_style_icon(painter, rect, icon, theme_palette_for_chart(palette), tint)
}

fn theme_color_to_stats(c: tg_ui::tg_theme::Color) -> tg_stats::Color {
    tg_stats::Color::rgba(c.r, c.g, c.b, c.a)
}

/// Active top-level or nested statistics screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatisticsScreen {
    /// Broadcast channel statistics (overview, 12 charts, recent posts & stories).
    #[default]
    Channel,
    /// Supergroup statistics (overview, 8 charts, top members/admins/inviters).
    Supergroup,
    /// Individual channel post statistics.
    Message(i32),
    /// Individual channel story statistics.
    Story(i32),
    /// Channel/supergroup boosts overview, prepaid giveaways, boosts/gifts list, boost link.
    Boosts,
    /// Channel TON + Stars monetization overview, revenue charts, history, withdrawal placeholder.
    ChannelEarn,
    /// Bot Stars monetization overview, revenue chart, history tabs, withdrawal placeholder.
    BotEarn,
}

impl StatisticsScreen {
    /// Whether a chat of `kind` has this screen (`Filler::addViewStatistics`,
    /// `window/window_peer_menu.cpp`); without a kind every screen is offered.
    #[must_use]
    pub const fn fits(self, kind: Option<StatsPeerKind>) -> bool {
        let Some(kind) = kind else { return true };
        match self {
            Self::Channel => matches!(kind, StatsPeerKind::Channel),
            Self::Supergroup => matches!(kind, StatsPeerKind::Supergroup),
            Self::Boosts | Self::ChannelEarn | Self::Message(_) | Self::Story(_) => {
                matches!(kind, StatsPeerKind::Channel | StatsPeerKind::Supergroup)
            }
            Self::BotEarn => matches!(kind, StatsPeerKind::Bot),
        }
    }

    /// Human-readable title displayed in the top navigation bar.
    #[must_use]
    pub fn title(self) -> String {
        match self {
            Self::Channel | Self::Supergroup => tr::lng_stats_title(),
            Self::Message(id) => format!("{} #{id}", tr::lng_stats_message_title()),
            Self::Story(id) => format!("{} #{id}", tr::lng_stats_story_title()),
            Self::Boosts => tr::lng_boosts_title(),
            Self::ChannelEarn => tr::lng_channel_earn_title(),
            Self::BotEarn => tr::lng_bot_earn_title(),
        }
    }
}

/// Multi-screen statistics controller with lazy screen loading, back stack, and toast feedback.
pub struct StatisticsScreenHost {
    backend: Arc<dyn StatsBackend>,
    started_at: Instant,
    palette: ChartPalette,
    theme_mode: ThemeMode,
    active_screen: StatisticsScreen,
    back_stack: Vec<StatisticsScreen>,
    channel_view: Option<ChannelStatsView>,
    supergroup_view: Option<SupergroupStatsView>,
    message_view: Option<MessageStatsView>,
    boosts_view: Option<BoostsView>,
    channel_earn_view: Option<ChannelEarnView>,
    bot_earn_view: Option<BotEarnView>,
    pending_open_affiliate_peer: Option<u64>,
    load_error: Option<String>,
    toast_message: Option<(String, i64)>,
    work: ViewWork<Self>,
}

/// What the server sends for one screen.
enum Page {
    Channel(Box<ChannelStatsBundle>),
    Supergroup(Box<SupergroupStatsBundle>),
    Post(MessageStatsBundle),
    Boosts(BoostStatusBundle),
    ChannelEarn(Box<ChannelEarnBundle>),
    BotEarn(BotEarnBundle),
}

impl HasWork for StatisticsScreenHost {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }

    fn settle(&mut self) -> Vec<String> {
        let ends = self.work.take_ends();
        let mut notes: Vec<String> = ends.into_iter().filter_map(|end| end(self)).collect();
        notes.extend(self.message_view.iter_mut().flat_map(HasWork::settle));
        notes.extend(self.boosts_view.iter_mut().flat_map(HasWork::settle));
        notes.extend(self.channel_earn_view.iter_mut().flat_map(HasWork::settle));
        notes.extend(self.bot_earn_view.iter_mut().flat_map(HasWork::settle));
        notes
    }
}

impl StatisticsScreenHost {
    /// Creates a new statistics controller backed by `backend` and starting on `StatisticsScreen::Channel`.
    #[must_use]
    pub fn new(backend: Box<dyn StatsBackend>, theme_mode: ThemeMode) -> Self {
        let palette = chart_palette_for_mode(theme_mode);
        Self {
            backend: Arc::from(backend),
            started_at: Instant::now(),
            palette,
            theme_mode,
            active_screen: StatisticsScreen::Channel,
            back_stack: Vec::new(),
            channel_view: None,
            supergroup_view: None,
            message_view: None,
            boosts_view: None,
            channel_earn_view: None,
            bot_earn_view: None,
            pending_open_affiliate_peer: None,
            load_error: None,
            toast_message: None,
            work: ViewWork::default(),
        }
    }

    /// Creates a host pre-wired to [`MockStatsBackend`].
    #[must_use]
    pub fn with_mock(theme_mode: ThemeMode) -> Self {
        let mut host = Self::new(Box::new(MockStatsBackend::new()), theme_mode);
        host.ensure_screen_loaded(StatisticsScreen::Channel);
        host
    }

    /// Returns the currently displayed [`StatisticsScreen`].
    #[must_use]
    pub const fn active_screen(&self) -> StatisticsScreen {
        self.active_screen
    }

    /// Returns `true` when there is a previous screen on the back stack.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    /// Returns the active [`ChartPalette`].
    #[must_use]
    pub const fn palette(&self) -> &ChartPalette {
        &self.palette
    }

    /// Returns a reference to the loaded [`ChannelStatsView`], if any.
    #[must_use]
    pub fn channel_view(&self) -> Option<&ChannelStatsView> {
        self.channel_view.as_ref()
    }

    /// Returns a mutable reference to the loaded [`ChannelStatsView`], if any.
    #[must_use]
    pub fn channel_view_mut(&mut self) -> Option<&mut ChannelStatsView> {
        self.channel_view.as_mut()
    }

    /// Returns a reference to the loaded [`BoostsView`], if any.
    #[must_use]
    pub fn boosts_view(&self) -> Option<&BoostsView> {
        self.boosts_view.as_ref()
    }

    /// Returns a reference to the loaded [`ChannelEarnView`], if any.
    #[must_use]
    pub fn channel_earn_view(&self) -> Option<&ChannelEarnView> {
        self.channel_earn_view.as_ref()
    }

    /// Returns a reference to the loaded [`BotEarnView`], if any.
    #[must_use]
    pub fn bot_earn_view(&self) -> Option<&BotEarnView> {
        self.bot_earn_view.as_ref()
    }

    /// Drains a pending click on the direct Affiliate Program button inside [`BotEarnView`],
    /// returning the target bot peer ID.
    pub fn take_open_affiliate_peer(&mut self) -> Option<u64> {
        self.pending_open_affiliate_peer.take()
    }

    /// Nobody looks at the statistics: what was typed there goes, a cloud password above all.
    pub fn forget(&mut self) {
        self.work = ViewWork::default();
        self.channel_earn_view = None;
        self.bot_earn_view = None;
    }

    /// Clears cached per-peer views and opens `screen` fresh from the backend.
    pub fn open_screen_fresh(&mut self, screen: StatisticsScreen) {
        // The chat may be another one: what was asked about the last one is not shown.
        self.work = ViewWork::default();
        self.channel_view = None;
        self.supergroup_view = None;
        self.message_view = None;
        self.boosts_view = None;
        self.channel_earn_view = None;
        self.bot_earn_view = None;
        self.select_top_screen(screen);
    }

    /// Switches to a top-level screen (clears the back stack).
    pub fn select_top_screen(&mut self, screen: StatisticsScreen) {
        self.back_stack.clear();
        self.active_screen = screen;
        self.ensure_screen_loaded(screen);
    }

    /// Pushes `screen` onto the navigation stack so the user can return via [`Self::go_back`].
    pub fn push_screen(&mut self, screen: StatisticsScreen) {
        if self.active_screen != screen {
            self.back_stack.push(self.active_screen);
            self.active_screen = screen;
            self.ensure_screen_loaded(screen);
        }
    }

    /// Pops the previous screen from the back stack, returning `true` if navigation occurred.
    pub fn go_back(&mut self) -> bool {
        if let Some(prev) = self.back_stack.pop() {
            self.active_screen = prev;
            self.ensure_screen_loaded(prev);
            true
        } else {
            false
        }
    }

    /// Updates Day/Night palette across all cached screens when `theme_mode` changes.
    pub fn sync_theme(&mut self, theme_mode: ThemeMode) {
        if self.theme_mode == theme_mode {
            return;
        }
        self.theme_mode = theme_mode;
        self.palette = chart_palette_for_mode(theme_mode);
        if let Some(ref mut v) = self.channel_view {
            v.apply_palette(&self.palette);
        }
        if let Some(ref mut v) = self.supergroup_view {
            v.apply_palette(&self.palette);
        }
        if let Some(ref mut v) = self.message_view {
            v.apply_palette(&self.palette);
        }
        if let Some(ref mut v) = self.channel_earn_view {
            v.apply_palette(&self.palette);
        }
        if let Some(ref mut v) = self.bot_earn_view {
            v.apply_palette(&self.palette);
        }
    }

    /// Whether `screen` shows its numbers.
    fn is_loaded(&self, screen: StatisticsScreen) -> bool {
        match screen {
            StatisticsScreen::Channel => self.channel_view.is_some(),
            StatisticsScreen::Supergroup => self.supergroup_view.is_some(),
            StatisticsScreen::Message(id) => self.message_view.as_ref().is_some_and(|view| {
                let post = &view.bundle.post;
                !post.is_story && post.interaction.message_id == id
            }),
            StatisticsScreen::Story(id) => self.message_view.as_ref().is_some_and(|view| {
                let post = &view.bundle.post;
                post.is_story && post.interaction.story_id == id
            }),
            StatisticsScreen::Boosts => self.boosts_view.is_some(),
            StatisticsScreen::ChannelEarn => self.channel_earn_view.is_some(),
            StatisticsScreen::BotEarn => self.bot_earn_view.is_some(),
        }
    }

    /// A screen that was opened: it is asked for at once, also after a failure.
    fn ensure_screen_loaded(&mut self, screen: StatisticsScreen) {
        self.load_error = None;
        let is_post = matches!(
            screen,
            StatisticsScreen::Message(_) | StatisticsScreen::Story(_)
        );
        if is_post {
            self.message_view = None;
        }
        let key = format!("{screen:?}");
        if self.is_loaded(screen) || self.work.is_running(&key) {
            return;
        }
        self.work.retry_now(&key);
        self.load_screen(screen);
    }

    fn load_screen(&mut self, screen: StatisticsScreen) {
        let backend = Arc::clone(&self.backend);
        let key = format!("{screen:?}");
        let asked = key.clone();
        ask_stats(
            self,
            backend.as_ref(),
            Asks::List,
            &key,
            move |backend| match screen {
                StatisticsScreen::Channel => backend
                    .channel_statistics()
                    .map(|page| Page::Channel(Box::new(page))),
                StatisticsScreen::Supergroup => backend
                    .supergroup_statistics()
                    .map(|page| Page::Supergroup(Box::new(page))),
                StatisticsScreen::Message(id) => backend.message_statistics(id).map(Page::Post),
                StatisticsScreen::Story(id) => backend.story_statistics(id).map(Page::Post),
                StatisticsScreen::Boosts => backend.boost_status().map(Page::Boosts),
                StatisticsScreen::ChannelEarn => backend
                    .channel_earn()
                    .map(|page| Page::ChannelEarn(Box::new(page))),
                StatisticsScreen::BotEarn => backend.bot_earn().map(Page::BotEarn),
            },
            move |host, page| {
                host.work
                    .loaded(&asked, page.as_ref().err().map(String::as_str));
                let is_shown = host.active_screen == screen;
                match page {
                    Ok(page) => {
                        if is_shown {
                            host.load_error = None;
                        }
                        host.show_page(page, is_shown);
                    }
                    Err(raw) if is_shown => {
                        host.load_error = Some(user_error::box_error("statistics", &raw));
                    }
                    Err(_) => {}
                }
                None
            },
        );
    }

    fn show_page(&mut self, page: Page, is_shown: bool) {
        let palette = &self.palette;
        match page {
            Page::Channel(page) => self.channel_view = Some(ChannelStatsView::new(*page, palette)),
            Page::Supergroup(page) => {
                self.supergroup_view = Some(SupergroupStatsView::new(*page, palette));
            }
            // One view shows all posts: a late answer must not take the place of another post.
            Page::Post(page) if is_shown => {
                self.message_view = Some(MessageStatsView::new(page, palette));
            }
            Page::Post(_) => {}
            Page::Boosts(page) => self.boosts_view = Some(BoostsView::new(page)),
            Page::ChannelEarn(page) => {
                self.channel_earn_view = Some(ChannelEarnView::new(*page, palette));
            }
            Page::BotEarn(page) => self.bot_earn_view = Some(BotEarnView::new(page, palette)),
        }
    }

    /// Asks again for a screen that did not come, more and more seldom.
    fn retry_screen(&mut self, ctx: &Context) {
        let screen = self.active_screen;
        if self.is_loaded(screen) || self.load_error.as_deref() == Some(STATS_NOT_AVAILABLE) {
            return;
        }
        let key = format!("{screen:?}");
        if self.work.may_load(&key) {
            self.load_screen(screen);
        } else if let Some(due) = self.work.due_in(&key) {
            ctx.request_repaint_after(due);
        }
    }

    /// Shows a transient toast notification for 3 seconds.
    pub fn show_toast(&mut self, msg: String, now_ms: i64) {
        let Some(msg) = tg_app_core::user_error::visible_toast_text(msg) else {
            return;
        };
        self.toast_message = Some((msg, now_ms + 3_000));
    }

    /// What the page on screen shows, with the charts that came after it (`_state.stats`).
    fn current_statistics(&self) -> Option<AnyStatistics> {
        let (mut stats, charts) = match self.active_screen {
            StatisticsScreen::Channel => self.channel_view.as_ref().map(|v| {
                let stats = AnyStatistics::Channel(Box::new(v.bundle.stats.clone()));
                (stats, &v.charts)
            }),
            StatisticsScreen::Supergroup => self.supergroup_view.as_ref().map(|v| {
                let stats = AnyStatistics::Supergroup(Box::new(v.bundle.stats.clone()));
                (stats, &v.charts)
            }),
            StatisticsScreen::Message(_) => self.message_view.as_ref().map(|v| {
                let stats = AnyStatistics::Message(Box::new(v.bundle.stats.clone()));
                (stats, &v.charts)
            }),
            StatisticsScreen::Story(_) => self.message_view.as_ref().map(|v| {
                let stats = AnyStatistics::Story(Box::new(v.bundle.stats.clone()));
                (stats, &v.charts)
            }),
            _ => None,
        }?;
        for graph in stats.graphs_mut() {
            let late = charts.iter().filter_map(|chart| chart.came_late.as_ref());
            let mut late = late.filter(|(token, _)| *token == graph.zoom_token);
            if graph.chart.is_empty()
                && !graph.zoom_token.is_empty()
                && let Some((_, points)) = late.next()
            {
                *graph = (**points).clone();
            }
        }
        Some(stats)
    }

    /// Exports the currently loaded statistics screen into `.xlsx` bytes (`statistics_xlsx`).
    pub fn export_current_xlsx_bytes(&self) -> Result<Vec<u8>, String> {
        let stats = self.current_statistics().ok_or_else(|| {
            "XLSX export is available on Channel, Supergroup, Message, and Story stats.".to_owned()
        })?;
        let sheets = sheets_from_statistics(&stats, None);
        serialize_xlsx(&sheets).map_err(|e| format!("XLSX export failed: {e}"))
    }

    /// Returns elapsed milliseconds since host construction.
    #[must_use]
    pub fn elapsed_ms(&self) -> i64 {
        self.started_at.elapsed().as_millis().min(i64::MAX as u128) as i64
    }

    /// Renders the complete statistics panel (top header, screen tabs, scrollable content, toast).
    ///
    /// Returns `true` if the user clicked the optional close button.
    pub fn show(&mut self, ui: &mut Ui, show_close: bool) -> bool {
        let now_ms = self.elapsed_ms();
        self.show_at(ui, show_close, now_ms)
    }

    /// Renders the statistics panel at an explicit timestamp `now_ms` (deterministic for tests/screenshots).
    pub fn show_at(&mut self, ui: &mut Ui, show_close: bool, now_ms: i64) -> bool {
        ensure_tdesktop_fonts(ui.ctx());
        let mut closed = false;
        let palette = self.palette;
        let notes = self.settle();
        self.retry_screen(ui.ctx());
        let rect = ui.max_rect();
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, to_color32(palette.box_bg));

        // Top navigation bar (50px).
        let top_h = 50.0;
        let top_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), top_h));
        ui.scope_builder(egui::UiBuilder::new().max_rect(top_rect), |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(16, 8))
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        if self.can_go_back() || show_close {
                            let (btn_r, resp) =
                                ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().circle_filled(
                                    btn_r.center(),
                                    14.0,
                                    to_color32_alpha(palette.box_text_fg, 0.06),
                                );
                            }
                            let tint = if resp.hovered() {
                                to_color32(palette.box_text_fg)
                            } else {
                                to_color32(palette.window_sub_text_fg)
                            };
                            paint_stats_icon(
                                ui.painter(),
                                btn_r,
                                st::back_button_icon,
                                &palette,
                                Some(tint),
                            );
                            if resp.clicked() && !self.go_back() {
                                closed = true;
                            }
                        }

                        ui.label(
                            egui::RichText::new(self.active_screen.title())
                                .font(font_id_from_style(
                                    st::statistics_header_title_text_style.font,
                                ))
                                .strong()
                                .color(to_color32(palette.box_text_fg)),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if show_close {
                                let (btn_r, resp) =
                                    ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    ui.painter().circle_filled(
                                        btn_r.center(),
                                        14.0,
                                        to_color32_alpha(palette.box_text_fg, 0.06),
                                    );
                                }
                                let tint = if resp.hovered() {
                                    to_color32(palette.box_text_fg)
                                } else {
                                    to_color32(palette.window_sub_text_fg)
                                };
                                paint_stats_icon(
                                    ui.painter(),
                                    btn_r,
                                    st::box_title_close_icon,
                                    &palette,
                                    Some(tint),
                                );
                                if resp.on_hover_text(tr::lng_close()).clicked() {
                                    closed = true;
                                }
                            }

                            if matches!(
                                self.active_screen,
                                StatisticsScreen::Channel
                                    | StatisticsScreen::Supergroup
                                    | StatisticsScreen::Message(_)
                                    | StatisticsScreen::Story(_)
                            ) && ui.small_button("Export XLSX").clicked()
                            {
                                match self.export_current_xlsx_bytes() {
                                    Ok(bytes) => {
                                        if let Some(path) = rfd::FileDialog::new()
                                            .set_file_name("statistics.xlsx")
                                            .add_filter("Excel Workbook", &["xlsx"])
                                            .save_file()
                                        {
                                            match std::fs::write(&path, &bytes) {
                                                Ok(()) => self.show_toast(
                                                    format!(
                                                        "Exported XLSX ({} bytes).",
                                                        bytes.len()
                                                    ),
                                                    now_ms,
                                                ),
                                                Err(err) => self.show_toast(
                                                    tg_app_core::user_error::in_plain_words(
                                                        &format!(
                                                            "The file could not be saved: {err}"
                                                        ),
                                                    ),
                                                    now_ms,
                                                ),
                                            }
                                        }
                                    }
                                    Err(err) => self.show_toast(
                                        tg_app_core::user_error::toast_error("statistics", &err),
                                        now_ms,
                                    ),
                                }
                            }
                        });
                    });
                });
            ui.painter().line_segment(
                [
                    Pos2::new(top_rect.left(), top_rect.bottom()),
                    Pos2::new(top_rect.right(), top_rect.bottom()),
                ],
                Stroke::new(1.0, to_color32_alpha(palette.box_text_fg, 0.08)),
            );
        });

        // Section switcher bar (Channel / Supergroup / Boosts / Channel Earn / Bot Earn).
        let tab_h = 36.0;
        let tab_rect = Rect::from_min_size(
            Pos2::new(rect.left(), top_rect.bottom()),
            Vec2::new(rect.width(), tab_h),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(tab_rect), |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(14, 0))
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        let tabs = [
                            (StatisticsScreen::Channel, strings::TAB_CHANNEL.to_owned()),
                            (
                                StatisticsScreen::Supergroup,
                                strings::TAB_SUPERGROUP.to_owned(),
                            ),
                            (StatisticsScreen::Boosts, tr::lng_boosts_title()),
                            (StatisticsScreen::ChannelEarn, tr::lng_channel_earn_title()),
                            (StatisticsScreen::BotEarn, tr::lng_bot_earn_title()),
                        ];
                        for (screen, label) in tabs {
                            if !screen.fits(self.backend.stats_peer_kind()) {
                                continue;
                            }
                            let is_selected = self.active_screen == screen
                                || (screen == StatisticsScreen::Channel
                                    && matches!(
                                        self.active_screen,
                                        StatisticsScreen::Message(_) | StatisticsScreen::Story(_)
                                    ));
                            let col = if is_selected {
                                to_color32(palette.window_active_text_fg)
                            } else {
                                to_color32(palette.window_sub_text_fg)
                            };
                            let galley = ui.fonts_mut(|f| {
                                f.layout_no_wrap(label, FontId::proportional(12.5), col)
                            });
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(galley.size().x + 6.0, tab_h),
                                Sense::click(),
                            );
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                self.select_top_screen(screen);
                            }
                            ui.painter().galley(
                                Pos2::new(r.left() + 3.0, r.center().y - galley.size().y / 2.0),
                                galley,
                                col,
                            );
                            if is_selected {
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(r.left(), r.bottom() - 2.0),
                                        Pos2::new(r.right(), r.bottom() - 2.0),
                                    ],
                                    Stroke::new(2.5, to_color32(palette.window_active_text_fg)),
                                );
                            }
                        }
                    });
                });
            ui.painter().line_segment(
                [
                    Pos2::new(tab_rect.left(), tab_rect.bottom()),
                    Pos2::new(tab_rect.right(), tab_rect.bottom()),
                ],
                Stroke::new(1.0, to_color32_alpha(palette.box_text_fg, 0.08)),
            );
        });

        // Scrollable screen body.
        let body_rect = Rect::from_min_max(Pos2::new(rect.left(), tab_rect.bottom()), rect.max);
        let mut pending_nav: Option<SectionNavAction> = None;
        let mut pending_toast: Option<String> = None;

        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
            // A person who opened a screen that this chat does not have, or whose request was
            // refused, is told so instead of waiting for ever.
            if let Some(err) = self.load_error.as_deref() {
                ui.add_space(48.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(err)
                            .size(13.0)
                            .color(to_color32(palette.window_sub_text_fg)),
                    );
                });
                return;
            }
            if !self.is_loaded(self.active_screen) {
                let center = Pos2::new(body_rect.center().x, body_rect.top() + 80.0);
                paint_turning(ui, center, to_color32(palette.window_active_text_fg));
                return;
            }

            let backend = Arc::clone(&self.backend);
            let backend = backend.as_ref();
            ScrollArea::vertical()
                .id_salt(("tg_statistics_scroll", format!("{:?}", self.active_screen)))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match self.active_screen {
                        StatisticsScreen::Channel => {
                            if let Some(ref mut view) = self.channel_view {
                                pending_nav = view.show(ui, backend, &palette, now_ms);
                            }
                        }
                        StatisticsScreen::Supergroup => {
                            if let Some(ref mut view) = self.supergroup_view {
                                view.show(ui, backend, &palette, now_ms);
                            }
                        }
                        StatisticsScreen::Message(_) | StatisticsScreen::Story(_) => {
                            if let Some(ref mut view) = self.message_view {
                                pending_toast = view.show(ui, backend, &palette, now_ms);
                            }
                        }
                        StatisticsScreen::Boosts => {
                            if let Some(ref mut view) = self.boosts_view {
                                pending_toast = view.show(ui, backend, &palette);
                            }
                        }
                        StatisticsScreen::ChannelEarn => {
                            if let Some(ref mut view) = self.channel_earn_view {
                                pending_toast = view.show(ui, backend, &palette, now_ms);
                            }
                        }
                        StatisticsScreen::BotEarn => {
                            if let Some(ref mut view) = self.bot_earn_view {
                                pending_toast = view.show(ui, backend, &palette, now_ms);
                                if let Some(pid) = view.take_open_affiliate() {
                                    self.pending_open_affiliate_peer = Some(pid);
                                }
                            }
                        }
                    }
                    ui.add_space(16.0);
                });
        });

        if let Some(nav) = pending_nav {
            match nav {
                SectionNavAction::OpenMessageStats(id) => {
                    self.push_screen(StatisticsScreen::Message(id));
                }
                SectionNavAction::OpenStoryStats(id) => {
                    self.push_screen(StatisticsScreen::Story(id));
                }
            }
        }
        for note in notes.into_iter().chain(pending_toast) {
            self.show_toast(note, now_ms);
        }

        // Transient bottom toast banner.
        if let Some((ref text, expires_at)) = self.toast_message {
            if now_ms >= expires_at {
                self.toast_message = None;
            } else {
                let toast_w = (rect.width() - 40.0).min(420.0);
                let toast_rect = Rect::from_min_size(
                    Pos2::new(rect.center().x - toast_w / 2.0, rect.bottom() - 48.0),
                    Vec2::new(toast_w, 34.0),
                );
                ui.painter().rect_filled(
                    toast_rect,
                    CornerRadius::same(8),
                    Color32::from_rgba_unmultiplied(0x1E, 0x24, 0x2B, 232),
                );
                ui.painter().text(
                    toast_rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(12.0),
                    Color32::WHITE,
                );
                ui.ctx().request_repaint();
            }
        }

        closed
    }
}

/// Maps `tg-app`'s [`ThemeMode`] to `tg-stats`'s [`ChartPalette`] using `tg-ui`'s `ThemeManager`.
#[must_use]
pub fn chart_palette_for_mode(mode: ThemeMode) -> ChartPalette {
    let night = matches!(mode, ThemeMode::Night);
    let theme = cached_theme_palette(night);
    let mut p = if night {
        ChartPalette::dark()
    } else {
        ChartPalette::light()
    };
    if let Some(c) = theme.color_by_name("boxBg") {
        p.box_bg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("boxTextFg") {
        p.box_text_fg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("boxDividerBg") {
        p.box_divider_bg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("windowActiveTextFg") {
        p.window_active_text_fg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("windowSubTextFg") {
        p.window_sub_text_fg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("premiumButtonFg") {
        p.premium_button_fg = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("statisticsChartActive") {
        p.chart_active = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("statisticsChartInactive") {
        p.chart_inactive = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("boxTextFgGood") {
        p.delta_positive = theme_color_to_stats(c);
    }
    if let Some(c) = theme.color_by_name("boxTextFgError") {
        p.delta_negative = theme_color_to_stats(c);
    }
    p
}

/// Self-contained overlay host for `app.rs` (single-line hook in `TgforkApp::ui`).
///
/// Press `Ctrl+Shift+T` in the running desktop app to open or close the Statistics &
/// Monetization panel over the workspace.
pub struct AppStatisticsHost {
    open: bool,
    screen_host: StatisticsScreenHost,
}

impl AppStatisticsHost {
    fn existing_state(ctx: &Context) -> Option<Arc<Mutex<Self>>> {
        ctx.data_mut(|d| d.get_temp::<Arc<Mutex<Self>>>(Id::unique("tg_app_statistics_host")))
    }

    /// Returns `true` while the floating demo Statistics drawer is open.
    #[must_use]
    pub fn is_open(ctx: &Context) -> bool {
        Self::existing_state(ctx).is_some_and(|s| s.lock().is_ok_and(|g| g.open))
    }

    /// Closes the floating demo Statistics drawer (passcode lock:
    /// `Application::closeAdditionalWindows`).
    pub fn close(ctx: &Context) {
        if let Some(state) = Self::existing_state(ctx)
            && let Ok(mut guard) = state.lock()
        {
            guard.open = false;
        }
    }

    /// Drives keyboard toggle (`Ctrl+Shift+T`) and renders the floating Statistics drawer when open.
    pub fn update_and_render(ctx: &Context, palette: &Palette, theme_mode: ThemeMode) {
        // The keys that open it close it too; an open one sees them only while it draws itself.
        let toggled = || {
            ctx.input(|i| {
                i.modifiers
                    .matches_logically(Modifiers::COMMAND | Modifiers::SHIFT)
                    && i.key_pressed(Key::T)
            })
        };
        let toggle_pressed = toggled();

        let state_arc: Arc<Mutex<Self>> = ctx.data_mut(|d| {
            d.get_temp_mut_or_insert_with(Id::unique("tg_app_statistics_host"), || {
                Arc::new(Mutex::new(Self {
                    open: false,
                    screen_host: StatisticsScreenHost::with_mock(theme_mode),
                }))
            })
            .clone()
        });

        let Ok(mut guard) = state_arc.lock() else {
            return;
        };
        if toggle_pressed {
            guard.open = !guard.open;
        }
        if !guard.open {
            return;
        }
        guard.screen_host.sync_theme(theme_mode);

        let screen_rect = ctx.content_rect();
        let over = tg_ui::over::Over::page(ctx, "tg_statistics_overlay");
        let panel_w = (screen_rect.width() * 0.62).clamp(420.0, 620.0);
        let panel_h = (screen_rect.height() - 48.0).max(400.0);
        let panel_pos = Pos2::new(
            screen_rect.center().x - panel_w / 2.0,
            screen_rect.top() + 24.0,
        );

        let mut close_requested = toggled();
        egui::Area::new(Id::unique("tg_statistics_overlay_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen_rect.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen_rect, CornerRadius::ZERO, palette.layer_backdrop);
                if over.beside(resp.clicked()) {
                    close_requested = true;
                }
            });

        egui::Area::new(Id::unique("tg_statistics_overlay_panel"))
            .order(Order::Foreground)
            .fixed_pos(panel_pos)
            .show(ctx, |ui| {
                let panel_rect = Rect::from_min_size(panel_pos, Vec2::new(panel_w, panel_h));
                ui.painter().rect_filled(
                    panel_rect.expand(1.0),
                    CornerRadius::same(10),
                    palette.divider,
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(panel_rect), |ui| {
                    if guard.screen_host.show(ui, true) {
                        close_requested = true;
                    }
                    if over.back() && !guard.screen_host.go_back() {
                        close_requested = true;
                    }
                });
            });

        if close_requested {
            guard.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use tg_stats::{
        Boost, BoostPrepaidGiveaway, BoostsOverview, ChartPalette, ChartViewType, CreditsAmount,
        CreditsType, EarnHistoryEntry, Limits, StatisticalChart, StatisticalGraph,
    };

    use super::*;
    use crate::statistics::boosts::{
        BoostsListTab, compute_boost_level_progress, format_boost_status, format_boost_title,
        format_prepaid_giveaway_labels,
    };
    use crate::statistics::chart_widget::{ChartWidgetState, ShakeAnimation};
    use crate::statistics::earn::{
        BotEarnHistoryTab, ChannelEarnHistoryTab, format_earn_entry_amount, format_earn_entry_date,
    };
    use crate::statistics::sections::{
        RECENT_POSTS_FIRST_PAGE, format_public_forward_status, format_top_admin_status,
        format_top_inviter_status, format_top_sender_status,
    };

    #[test]
    fn shake_animation_follows_tdesktop_six_segment_curve() {
        assert_eq!(ShakeAnimation::evaluate_shift(0.0), 0.0);
        // End of segment 0 (p = 1/6) -> +SHAKE_SHIFT_PX (+4.0)
        assert_eq!(ShakeAnimation::evaluate_shift(1.0 / 6.0), 4.0);
        // End of segment 1 (p = 2/6) -> -4.0
        assert_eq!(ShakeAnimation::evaluate_shift(2.0 / 6.0), -4.0);
        // End of segment 2 (p = 3/6) -> +4.0
        assert_eq!(ShakeAnimation::evaluate_shift(3.0 / 6.0), 4.0);
        // End of segment 3 (p = 4/6) -> -4.0
        assert_eq!(ShakeAnimation::evaluate_shift(4.0 / 6.0), -4.0);
        // End of segment 4 (p = 5/6) -> +4.0
        assert_eq!(ShakeAnimation::evaluate_shift(5.0 / 6.0), 4.0);
        // End (p = 1.0) -> returns to 0.0
        assert_eq!(ShakeAnimation::evaluate_shift(1.0), 0.0);

        let mut shake = ShakeAnimation::default();
        shake.start(1_000);
        assert!(shake.is_animating());
        assert!(shake.tick(1_050)); // 50ms / 300ms = 1/6 -> +4.0
        assert_eq!(shake.shift_px(), 4.0);
        assert!(!shake.tick(1_300));
        assert_eq!(shake.shift_px(), 0.0);
    }

    #[test]
    fn chart_line_filter_toggles_and_shakes_on_last_line() {
        let backend = MockStatsBackend::new();
        let bundle = backend.channel_statistics().unwrap();
        let palette = ChartPalette::light();
        let mut chart = ChartWidgetState::new(
            "Followers",
            bundle.stats.join_graph,
            ChartViewType::Linear,
            &palette,
        );
        assert_eq!(chart.chips.len(), 2);

        // Disable line 1 ("Joined") -> succeeds and starts animation.
        assert!(chart.toggle_line(1, 100));
        assert!(!chart.filter.is_enabled(1));
        assert!(!chart.chips[0].checked);
        assert!(chart.anim.is_animating());

        // Attempting to disable line 2 ("Left") -> refused & triggers chip shake!
        assert!(!chart.toggle_line(2, 120));
        assert!(chart.filter.is_enabled(2));
        assert!(chart.chips[1].checked);
        assert!(chart.chips[1].shake.is_animating());

        // Tick forward to settle both filter animation and shake.
        let mut t = 120;
        while t < 2_000 {
            t += 16;
            chart.tick(t);
        }
        assert!(!chart.chips[1].shake.is_animating());
        assert_eq!(chart.filter.alpha(1), 0.0);
        assert_eq!(chart.filter.alpha(2), 1.0);
    }

    #[test]
    fn chart_remote_zoom_loads_hourly_details_through_backend_and_zooms_out() {
        let backend = MockStatsBackend::new();
        let bundle = backend.channel_statistics().unwrap();
        let palette = ChartPalette::light();
        let mut chart = ChartWidgetState::new(
            "Followers",
            bundle.stats.join_graph,
            ChartViewType::Linear,
            &palette,
        );
        assert!(chart.is_zoomable());
        assert!(!chart.is_zoomed());

        chart.trigger_zoom(5, &backend, &palette, 500).unwrap();
        assert!(chart.is_zoomed());
        let zoomed = chart.remote_zoomed().expect("remote zoomed chart present");
        assert_eq!(zoomed.meta.title, "Followers");
        assert_eq!(zoomed.meta.subtitle, "20 Nov 2023");
        assert_eq!(zoomed.widget.chart.x.len(), 24);
        assert!(zoomed.widget.chart.is_footer_hidden);

        chart.zoom_out(600);
        assert!(!chart.is_zoomed());
        assert!(chart.remote_zoomed().is_none());
    }

    #[test]
    fn stack_linear_local_zoom_transitions_to_pie_and_back() {
        let backend = MockStatsBackend::new();
        let bundle = backend.channel_statistics().unwrap();
        let palette = ChartPalette::light();
        let mut chart = ChartWidgetState::new(
            "Languages",
            bundle.stats.language_graph,
            ChartViewType::StackLinear,
            &palette,
        );
        assert!(chart.has_local_zoom());
        assert!(chart.is_zoomable());

        chart.trigger_zoom(6, &backend, &palette, 1_000).unwrap();
        assert!(chart.is_zoomed());
        // Advance 400ms local zoom animation.
        for step in 1..=30 {
            chart.tick(1_000 + step * 16);
        }
        assert!((chart.local_zoom_progress() - 1.0).abs() < 1e-6);

        // Zoom back out -> returns to 0.0 and exits local zoom.
        chart.zoom_out(2_000);
        for step in 1..=30 {
            chart.tick(2_000 + step * 16);
        }
        assert!(!chart.is_zoomed());
        assert!((chart.local_zoom_progress() - 0.0).abs() < 1e-6);
    }

    #[test]
    fn footer_limits_update_rulers_and_subtitle() {
        let backend = MockStatsBackend::new();
        let bundle = backend.channel_statistics().unwrap();
        let palette = ChartPalette::light();
        let mut chart = ChartWidgetState::new(
            "Views by source",
            bundle.stats.view_count_by_source_graph,
            ChartViewType::StackBar,
            &palette,
        );
        let initial_sub = chart.subtitle.clone();
        chart.apply_x_percentage_limits(Limits::new(0.0, 0.4), 100);
        assert_ne!(chart.subtitle, initial_sub);
        assert!(chart.anim.is_animating());
        let mut t = 100;
        while chart.tick(t) && t < 4_000 {
            t += 16;
        }
        assert!(!chart.anim.is_animating());
    }

    #[test]
    fn sections_recent_posts_pagination_and_leaderboard_formatters() {
        let backend = MockStatsBackend::new();
        let palette = ChartPalette::light();
        let mut view = ChannelStatsView::new(backend.channel_statistics().unwrap(), &palette);
        assert_eq!(view.charts.len(), 12);
        assert_eq!(view.recent_posts_visible, RECENT_POSTS_FIRST_PAGE);
        assert!(view.bundle.recent_posts.len() > RECENT_POSTS_FIRST_PAGE);
        view.show_more_recent_posts();
        assert_eq!(view.recent_posts_visible, view.bundle.recent_posts.len());

        assert_eq!(
            format_top_sender_status(412, 84),
            "412 messages, 84 symbols per message"
        );
        assert_eq!(
            format_top_admin_status(42, 1, 11),
            "42 deletions, 1 ban, 11 restrictions"
        );
        assert_eq!(format_top_inviter_status(1), "1 invitation");
        assert_eq!(format_top_inviter_status(34), "34 invitations");
        assert_eq!(
            format_public_forward_status(24_600, 6_340),
            "24600 subscribers, 6340 views"
        );
        assert_eq!(format_public_forward_status(0, 0), "No views yet");
    }

    #[test]
    fn boosts_view_model_progress_formatting_and_pagination() {
        let backend = MockStatsBackend::new();
        let mut view = BoostsView::new(backend.boost_status().unwrap());
        assert_eq!(view.active_tab, BoostsListTab::Boosts);

        let ov = BoostsOverview {
            level: 4,
            boost_count: 19,
            current_level_boost_count: 15,
            next_level_boost_count: 25,
            ..Default::default()
        };
        assert!((compute_boost_level_progress(&ov) - 0.4).abs() < 1e-6);

        let unclaimed = Boost {
            is_unclaimed: true,
            date: 1_700_524_800,
            expires_after_months: 3,
            ..Default::default()
        };
        assert_eq!(format_boost_title(&unclaimed, None), "Unclaimed");
        // `langDayOfMonth`, in the zone of the machine.
        let local = |at: i64| tg_history::datetime::LocalDateTime::from_unix_local(at);
        let day = local(1_700_524_800).date.day;
        assert_eq!(
            format_boost_status(&unclaimed, false),
            format!("3 months • Nov {day}, 2023")
        );

        let stars_boost = Boost {
            credits: 2_500,
            expires_at: 1_700_611_200,
            ..Default::default()
        };
        assert_eq!(format_boost_title(&stars_boost, None), "2500 Stars");
        assert_eq!(
            format_boost_status(&stars_boost, false),
            format!(
                "boost expires on Nov {}, 2023",
                local(1_700_611_200).date.day
            )
        );

        let prepaid = BoostPrepaidGiveaway {
            quantity: 5,
            months: 3,
            boosts: 0,
            ..Default::default()
        };
        let (title, sub, boosts) = format_prepaid_giveaway_labels(&prepaid, 4);
        assert_eq!(title, "5 Telegram Premium");
        assert_eq!(sub, "5 subscriptions 3-month subscriptions");
        assert_eq!(boosts, 20);

        let before = view.bundle.status.first_slice_boosts.list.len();
        assert!(!view.bundle.status.first_slice_boosts.all_loaded);
        view.load_more(&backend);
        assert!(view.bundle.status.first_slice_boosts.all_loaded);
        assert!(view.bundle.status.first_slice_boosts.list.len() > before);
    }

    #[test]
    fn earn_views_formatting_pagination_and_filtering() {
        let backend = MockStatsBackend::new();
        let palette = ChartPalette::light();

        let mut ch = ChannelEarnView::new(backend.channel_earn().unwrap(), &palette);
        assert_eq!(ch.history_tab, ChannelEarnHistoryTab::Ton);
        assert_eq!(ch.charts.len(), 3);
        let before = ch.bundle.ton.first_history_slice.list.len();
        ch.load_more_ton_history(&backend);
        assert!(ch.bundle.ton.first_history_slice.all_loaded);
        assert!(ch.bundle.ton.first_history_slice.list.len() > before);

        let incoming_ton = EarnHistoryEntry {
            incoming: true,
            credits: CreditsAmount::from_nanoton(6_570_000_000),
            date: 1_700_784_000,
            ads_proceeds_to_date: 1_701_129_600,
            ..Default::default()
        };
        assert_eq!(format_earn_entry_amount(&incoming_ton), "+6.57 TON");
        // `FormatDate`, in the zone of the machine.
        let day = |at: i64| {
            let at = tg_history::datetime::LocalDateTime::from_unix_local(at);
            let time = tg_history::datetime::format_time_short(at);
            format!("Nov {}, 2023, {time}", at.date.day)
        };
        assert_eq!(
            format_earn_entry_date(&incoming_ton),
            format!("{} — {}", day(1_700_784_000), day(1_701_129_600))
        );

        let failed_out = EarnHistoryEntry {
            incoming: false,
            failed: true,
            credits: CreditsAmount::from_whole(500, CreditsType::Stars),
            date: 1_700_006_400,
            ..Default::default()
        };
        assert_eq!(format_earn_entry_amount(&failed_out), "\u{2212}500 ★");
        assert!(format_earn_entry_date(&failed_out).ends_with("Failed"));

        let mut bot = BotEarnView::new(backend.bot_earn().unwrap(), &palette);
        assert_eq!(bot.history_tab, BotEarnHistoryTab::All);
        let all_len = bot.active_history_entries().len();
        bot.history_tab = BotEarnHistoryTab::Incoming;
        let in_len = bot.active_history_entries().len();
        bot.history_tab = BotEarnHistoryTab::Outgoing;
        let out_len = bot.active_history_entries().len();
        assert_eq!(in_len + out_len, all_len);
    }

    #[test]
    fn screen_host_navigation_stack_and_theme_switching() {
        let mut host = StatisticsScreenHost::with_mock(ThemeMode::Day);
        assert_eq!(host.active_screen(), StatisticsScreen::Channel);
        assert!(!host.can_go_back());

        host.push_screen(StatisticsScreen::Message(901));
        assert_eq!(host.active_screen(), StatisticsScreen::Message(901));
        assert!(host.can_go_back());

        assert!(host.go_back());
        assert_eq!(host.active_screen(), StatisticsScreen::Channel);
        assert!(!host.can_go_back());

        host.select_top_screen(StatisticsScreen::Boosts);
        assert!(host.boosts_view().is_some());
        host.select_top_screen(StatisticsScreen::ChannelEarn);
        assert!(host.channel_earn_view().is_some());
        host.select_top_screen(StatisticsScreen::BotEarn);
        assert!(host.bot_earn_view().is_some());

        host.sync_theme(ThemeMode::Night);
        assert_eq!(*host.palette(), chart_palette_for_mode(ThemeMode::Night));
        assert_ne!(
            chart_palette_for_mode(ThemeMode::Night).box_bg,
            chart_palette_for_mode(ThemeMode::Day).box_bg
        );
    }

    // Documentation screenshots through the shared software rasterizer (tg_ui::soft_raster).

    fn render_egui_to_png(
        logical_w: u32,
        logical_h: u32,
        ppp: f32,
        draw: impl FnMut(&mut egui::Ui),
    ) -> Vec<u8> {
        let ctx = egui::Context::default();
        ensure_tdesktop_fonts(&ctx);
        ctx.set_visuals(Palette::day().to_egui_visuals(ThemeMode::Day));
        tg_ui::soft_raster::render_egui_to_png(&ctx, logical_w, logical_h, ppp, draw)
    }

    #[test]
    fn renders_channel_statistics_and_zoomed_chart_screenshots_via_egui() {
        let write_files = std::env::var("RUSTGRAM_UPDATE_SCREENSHOTS").as_deref() == Ok("1")
            || std::env::var("TGFORK_UPDATE_SCREENSHOTS").as_deref() == Ok("1");
        let docs_dir = tg_app_core::core_types::paths::workspace_app_docs_dir();
        if write_files {
            let _ = std::fs::create_dir_all(&docs_dir);
        }

        // 1. Channel Statistics page screenshot (overview + Growth + Followers with hover popup + footer + chips).
        let mut host = StatisticsScreenHost::with_mock(ThemeMode::Day);
        if let Some(ch) = host.channel_view_mut() {
            // Pin hover details popup on the Followers chart (index 1) so the screenshot showcases
            // the interactive tooltip card, vertical guide, colored dots, footer handles, and filter chips!
            if let Some(followers) = ch.charts.get_mut(1) {
                let zoomable = followers.is_zoomable();
                followers
                    .popup
                    .set_pinned(&followers.chart, 9, zoomable, &followers.filter);
            }
        }

        let channel_png = render_egui_to_png(600, 1120, 1.5, |ui| {
            host.show_at(ui, false, 1_000);
        });
        assert!(channel_png.starts_with(&[137, 80, 78, 71]));
        if write_files {
            let channel_path = docs_dir.join("statistics_channel.png");
            std::fs::write(&channel_path, &channel_png).expect("write statistics_channel.png");
        }

        // 2. Zoomed Chart screenshot: top shows remote day-zoomed 24h Interactions chart (DoubleLinear
        //    loaded via StatsBackend::load_zoom_graph with Zoom Out button & hover popup),
        //    bottom shows local pie-zoomed Languages chart (StackLinear -> Pie with exploded slice + detail card).
        let backend = MockStatsBackend::new();
        let bundle = backend.channel_statistics().unwrap();
        let palette = ChartPalette::light();

        let mut interactions = ChartWidgetState::new(
            tr::lng_chart_title_message_interaction(),
            bundle.stats.message_interaction_graph,
            ChartViewType::DoubleLinear,
            &palette,
        );
        interactions
            .trigger_zoom(6, &backend, &palette, 1_000)
            .unwrap();
        if let Some(zoomed) = interactions.remote_zoomed_mut() {
            zoomed
                .widget
                .popup
                .set_pinned(&zoomed.widget.chart, 14, false, &zoomed.widget.filter);
        }

        let mut languages = ChartWidgetState::new(
            tr::lng_chart_title_language(),
            bundle.stats.language_graph,
            ChartViewType::StackLinear,
            &palette,
        );
        languages
            .trigger_zoom(6, &backend, &palette, 1_000)
            .unwrap();
        for step in 1..=30 {
            languages.tick(1_000 + step * 16);
        }
        languages.set_hovered_pie_line(Some(1), 2_000.0);

        let zoomed_png = render_egui_to_png(600, 730, 1.5, |ui| {
            let rect = ui.max_rect();
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, to_color32(palette.box_bg));
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(strings::ZOOMED_CHARTS_CAPTURE_TITLE)
                            .size(16.0)
                            .strong()
                            .color(to_color32(palette.box_text_fg)),
                    );
                    ui.add_space(10.0);
                    interactions.show(ui, &backend, &palette, 2_500);
                    crate::statistics::sections::render_section_divider(ui, &palette);
                    languages.show(ui, &backend, &palette, 2_500);
                });
        });
        assert!(zoomed_png.starts_with(&[137, 80, 78, 71]));
        if write_files {
            let zoomed_path = docs_dir.join("statistics_zoomed.png");
            std::fs::write(&zoomed_path, &zoomed_png).expect("write statistics_zoomed.png");
        }
    }

    #[test]
    fn mock_backend_serves_all_sample_charts_non_empty() {
        let backend = MockStatsBackend::new();
        let ch = backend.channel_statistics().unwrap();
        assert!(!ch.stats.join_graph.chart.is_empty());
        assert!(!ch.stats.view_count_by_source_graph.chart.is_empty());
        assert!(!ch.stats.language_graph.chart.is_empty());
        assert!(!ch.stats.message_interaction_graph.chart.is_empty());
        assert!(!ch.stats.reactions_by_emotion_graph.chart.is_empty());

        let sg = backend.supergroup_statistics().unwrap();
        assert!(!sg.lists.top_senders.is_empty());
        assert!(!sg.lists.top_administrators.is_empty());
        assert!(!sg.lists.top_inviters.is_empty());

        let msg = backend.message_statistics(901).unwrap();
        assert!(!msg.stats.is_empty());
        assert!(!msg.public_forwards.is_empty());

        let story = backend.story_statistics(401).unwrap();
        assert!(story.post.is_story);
        assert!(!story.stats.is_empty());

        let zoomed = backend
            .load_zoom_graph("zoom_ton_revenue", 1_700_611_200_000.0)
            .unwrap();
        assert_eq!(zoomed.chart.x.len(), 24);
        assert!(zoomed.chart.currency_rate > 0.0);

        let empty_zoom = backend.load_zoom_graph("", 0.0);
        assert!(empty_zoom.is_err());

        // Sanity check zero-data chart does not panic during construction.
        let empty = ChartWidgetState::new(
            "Empty",
            StatisticalGraph {
                chart: StatisticalChart::default(),
                zoom_token: String::new(),
                error: "No data".to_owned(),
            },
            ChartViewType::Linear,
            &ChartPalette::light(),
        );
        assert_eq!(empty.zoom_error.as_deref(), Some("No data"));
    }

    /// "Show more" under the Stars of a channel and of a bot (`AddCreditsHistoryList`).
    #[test]
    fn the_stars_history_goes_on_page_by_page() {
        let backend = MockStatsBackend::new();
        let palette = ChartPalette::light();
        let first = |mut slice: tg_stats::EarnHistorySlice| {
            slice.all_loaded = false;
            slice.token = "stars 2".to_owned();
            slice
        };
        let mut bundle = backend.channel_earn().unwrap();
        bundle.credits_history = first(bundle.credits_history);
        let shown = bundle.credits_history.list.len();
        let mut channel = ChannelEarnView::new(bundle, &palette);
        assert_eq!(channel.load_more_stars_history(&backend), None);
        assert_eq!(channel.bundle.credits_history.list.len(), shown + 1);
        assert!(channel.bundle.credits_history.all_loaded);

        let mut bundle = backend.bot_earn().unwrap();
        bundle.full_history = first(bundle.full_history);
        bundle.in_history = first(bundle.in_history);
        let (all, incoming) = (bundle.full_history.list.len(), bundle.in_history.list.len());
        let mut bot = BotEarnView::new(bundle, &palette);
        bot.history_tab = BotEarnHistoryTab::Incoming;
        assert_eq!(bot.load_more_history(&backend), None);
        assert_eq!(bot.active_history_entries().len(), incoming + 1);
        assert_eq!(bot.active_history_entries()[incoming].id, "stars_in");
        bot.history_tab = BotEarnHistoryTab::All;
        assert_eq!(bot.active_history_entries().len(), all, "its own list");
        bot.load_more_history(&backend);
        assert_eq!(bot.active_history_entries()[all].id, "stars_all");
    }

    /// The first page of the Stars did not come: its tab is there, and "Show more" asks again.
    #[test]
    fn a_history_that_did_not_come_can_be_asked_for() {
        let backend = MockStatsBackend::new();
        let mut bundle = backend.channel_earn().unwrap();
        assert!(!bundle.ton.first_history_slice.list.is_empty());
        bundle.credits_history = tg_stats::EarnHistorySlice::default();
        let mut view = ChannelEarnView::new(bundle, &ChartPalette::light());
        assert!(view.has_both_histories());
        view.history_tab = ChannelEarnHistoryTab::Stars;
        assert_eq!(view.load_more_stars_history(&backend), None);
        assert!(!view.bundle.credits_history.list.is_empty());
    }

    #[test]
    fn people_on_later_pages_of_the_boosts_have_names() {
        let backend = MockStatsBackend::new();
        let mut view = BoostsView::new(backend.boost_status().unwrap());
        view.active_tab = BoostsListTab::Boosts;
        // The server names only the people of the page it sends.
        view.bundle.users.retain(|id, _| *id < 1004);
        assert_eq!(view.load_more(&backend), None);
        let list = &view.bundle.status.first_slice_boosts.list;
        let last = list.last().expect("a boost").user_id;
        assert_eq!(view.bundle.users[&last].title, "Contributor Epsilon");
    }
}
