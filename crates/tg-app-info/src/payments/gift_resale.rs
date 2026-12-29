//! Unique gifts of others: the list of those on sale with its sorting and filters, one gift with
//! what it is made of, the question before it is bought, and an offer for one that is not on sale.
//!
//! Ports `GiftResaleBox` (`boxes/star_gift_resale_box.cpp`), `ShowBuyResaleGiftBox`
//! (`boxes/transfer_gift_box.cpp`), `ShowOfferBuyBox` and `ConfirmOfferBuyGift`
//! (`boxes/star_gift_box.cpp`).

use egui::{CornerRadius, CursorIcon, FontId, Id, Rect, Sense, Ui, Vec2, WidgetInfo};
use tg_app_core::payments::backend::{CatalogGiftItem, PaymentsBackend, ask_payments};
use tg_app_core::payments::marketplace_backend::{
    GiftOffer, UniqueGiftDetailBundle, UniqueGiftOrder,
};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::view_work::{Asks, may_come_later};
use tg_lang::tr;
use tg_payments::credits::CreditsAmount;
use tg_payments::star_gifts::{
    GiftAttributeId, GiftAttributeIdType, ResaleGiftsDescriptor, ResaleGiftsFilter,
    ResaleGiftsSort, StarGift, UniqueGift,
};
use tg_ui::fonts::family_semibold;
use tg_ui::widgets::rich_input::RichEditState;

use crate::payments::gift_card::{
    BOX_WIDE_WIDTH, GiftBackdrop, GiftBadge, GiftCardSpec, GiftPrice, format_gift_price, gift_card,
    gift_grid_height, gift_grid_rects,
};
use crate::payments::gift_flow::{
    Button, FlowEnd, Frame, GiftFlow, GiftFor, GiftText, Page, Preview, ROW_PADDING, anonymous_row,
    big_sticker, centered, divider, show_loading, stars_text, table_row, text_field, toast_error,
};
use crate::payments::ui_helpers::rgb_to_color32;

/// The next page is asked for when so much is left below.
const PRELOAD: f32 = 400.0;
/// `ChooseSuggestPriceBox`: how long an offer can stand, in hours.
const OFFER_HOURS: [i32; 6] = [6, 12, 24, 36, 48, 72];
const HOUR: i32 = 3600;

/// What a gift costs, in what its button asks for (`UniqueGiftResaleBuyTon`).
fn price_of(unique: &UniqueGift) -> Option<CreditsAmount> {
    if unique.only_accept_ton || unique.stars_for_resale <= 0 {
        (unique.nano_ton_for_resale > 0)
            .then(|| CreditsAmount::from_nanoton(unique.nano_ton_for_resale))
    } else {
        Some(CreditsAmount::stars(unique.stars_for_resale))
    }
}

/// The price for a button or a card: `+` stands for a cheaper way that is not shown.
fn price_text(price: CreditsAmount) -> String {
    if price.is_ton() {
        format!("{} GRAM", price.value())
    } else {
        stars_text(price.whole())
    }
}

/// `GiftResaleBox`.
pub(super) struct ResalePage {
    gift_id: u64,
    title: String,
    filter: ResaleGiftsFilter,
    page: Option<ResaleGiftsDescriptor>,
    /// The menu that is open: 0 is the order, then models, backdrops and symbols.
    menu: Option<usize>,
    /// Its list was not asked for yet.
    is_new: bool,
}

impl ResalePage {
    pub(super) fn new(item: &CatalogGiftItem) -> Self {
        Self {
            gift_id: item.gift.id,
            title: if item.gift.resell_title.is_empty() {
                item.title.clone()
            } else {
                item.gift.resell_title.clone()
            },
            // Everything is shown at first; what costs Grams says so on its card.
            filter: ResaleGiftsFilter::default(),
            page: None,
            is_new: true,
            menu: None,
        }
    }

    fn count_of(&self, kind: GiftAttributeIdType) -> i64 {
        let chosen = self.filter.attributes.iter().filter(|id| id.kind == kind);
        i64::try_from(chosen.count()).unwrap_or(0)
    }

    /// The four buttons above the list (`MakeResaleTabs`).
    fn labels(&self) -> [String; 4] {
        let sort = match self.filter.sort {
            ResaleGiftsSort::Number => tr::lng_gift_resale_number(),
            ResaleGiftsSort::Price => tr::lng_gift_resale_price(),
            ResaleGiftsSort::Date => tr::lng_gift_resale_date(),
        };
        let of = |kind, many: fn(i64) -> String, one: fn() -> String| match self.count_of(kind) {
            0 => one(),
            count => many(count),
        };
        [
            sort,
            of(
                GiftAttributeIdType::Model,
                tr::lng_gift_resale_models,
                tr::lng_gift_resale_model,
            ),
            of(
                GiftAttributeIdType::Backdrop,
                tr::lng_gift_resale_backdrops,
                tr::lng_gift_resale_backdrop,
            ),
            of(
                GiftAttributeIdType::Pattern,
                tr::lng_gift_resale_symbols,
                tr::lng_gift_resale_symbol,
            ),
        ]
    }

    /// The rows of a menu: their text, whether they are checked, and the filter after a click.
    fn rows(&self, menu: usize) -> Vec<(String, bool, ResaleGiftsFilter)> {
        let changed = |change: &dyn Fn(&mut ResaleGiftsFilter)| {
            let mut filter = self.filter.clone();
            change(&mut filter);
            filter
        };
        if menu == 0 {
            let sorts = [
                (tr::lng_gift_resale_sort_price(), ResaleGiftsSort::Price),
                (tr::lng_gift_resale_sort_date(), ResaleGiftsSort::Date),
                (tr::lng_gift_resale_sort_number(), ResaleGiftsSort::Number),
            ];
            let mut rows: Vec<_> = sorts
                .into_iter()
                .map(|(text, sort)| {
                    let filter = changed(&|filter| filter.sort = sort);
                    (text, self.filter.sort == sort, filter)
                })
                .collect();
            rows.push((
                tr::lng_gift_resale_for_stars(),
                self.filter.stars_only,
                changed(&|filter| filter.stars_only = !filter.stars_only),
            ));
            return rows;
        }
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let (kind, mut list): (_, Vec<(String, i32, GiftAttributeId)>) = match menu {
            1 => (
                GiftAttributeIdType::Model,
                page.models
                    .iter()
                    .map(|(m, n)| (m.attribute.name.clone(), *n, GiftAttributeId::for_model(m)))
                    .collect(),
            ),
            2 => (
                GiftAttributeIdType::Backdrop,
                page.backdrops
                    .iter()
                    .map(|(b, n)| {
                        (
                            b.attribute.name.clone(),
                            *n,
                            GiftAttributeId::for_backdrop(b),
                        )
                    })
                    .collect(),
            ),
            _ => (
                GiftAttributeIdType::Pattern,
                page.patterns
                    .iter()
                    .map(|(p, n)| {
                        (
                            p.attribute.name.clone(),
                            *n,
                            GiftAttributeId::for_pattern(p),
                        )
                    })
                    .collect(),
            ),
        };
        // `PrepareResaleAttributes`: the most common ones first.
        list.sort_by_key(|(_, count, _)| std::cmp::Reverse(*count));
        let has = self.count_of(kind) > 0;
        let mut rows = Vec::new();
        if has {
            let all = changed(&|filter| filter.attributes.retain(|id| id.kind != kind));
            rows.push((tr::lng_gift_resale_filter_all(), false, all));
        }
        for (name, count, id) in list {
            let is_chosen = !has || self.filter.attributes.contains(&id);
            let filter = changed(&|filter| {
                if !filter.attributes.remove(&id) {
                    filter.attributes.insert(id);
                }
            });
            let count = format_gift_price(i64::from(count));
            rows.push((format!("{name}  {count}"), is_chosen, filter));
        }
        rows
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame<'_>,
        flow: &mut GiftFlow,
        backend: &mut dyn PaymentsBackend,
    ) {
        let palette = frame.palette;
        let key = "resale";
        if std::mem::take(&mut self.is_new) {
            // What another list was refused or still asks says nothing about this one.
            flow.work.forget_list(key);
            flow.work.retry_now(key);
        }
        if self.page.is_none() && flow.work.may_load(key) {
            // The page is not in the flow while it is drawn: it asks after that.
            let (gift, filter, number) = (self.gift_id, self.filter.clone(), frame.number);
            frame.click = Some(Box::new(move |flow, backend| {
                load_page(flow, backend, number, gift, filter, String::new())
            }));
        }
        let mut near_end = false;
        let mut opened = None;
        frame.show(ui, &self.title.clone(), None, |ui, _| {
            if let Some(page) = &self.page {
                let count = if page.count > 0 {
                    tr::lng_gift_resale_count(i64::from(page.count))
                } else {
                    tr::lng_gift_resale_count_none()
                };
                ui.horizontal(|ui| {
                    ui.add_space(ROW_PADDING);
                    let color = palette.window_sub_text_fg;
                    ui.label(egui::RichText::new(count).size(13.0).color(color));
                });
            }
            self.show_filters(ui, palette);
            let Some(page) = &self.page else {
                show_loading(ui, &flow.work, key, palette);
                return;
            };
            if page.list.is_empty() {
                let none = tr::lng_gift_resale_search_none();
                centered(ui, &none, palette.window_sub_text_fg, 13.0);
            }
            opened = show_grid(ui, page, palette);
            let left = ui.min_rect().bottom() - ui.clip_rect().bottom();
            near_end = left < PRELOAD;
            if flow.work.is_running(key) {
                show_loading(ui, &flow.work, key, palette);
            }
        });
        if let Some(gift) = opened {
            let slug = gift.unique.as_ref().map(|u| u.slug.clone());
            if let Some(slug) = slug {
                frame.click = Some(Box::new(move |flow, _| {
                    let to = flow.to.clone();
                    flow.open_unique(UniquePage::of_list(gift, slug, to));
                    None
                }));
            }
            return;
        }
        let next = self.page.as_ref().map(|page| page.offset.clone());
        if let Some(offset) = next.filter(|offset| !offset.is_empty())
            && near_end
            && frame.click.is_none()
            && flow.work.may_load(key)
        {
            let (gift, filter, number) = (self.gift_id, self.filter.clone(), frame.number);
            frame.click = Some(Box::new(move |flow, backend| {
                load_page(flow, backend, number, gift, filter, offset)
            }));
        }
        let _ = backend;
    }

    fn show_filters(&mut self, ui: &mut Ui, palette: &Palette) {
        let labels = self.labels();
        let mut places = Vec::new();
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(ROW_PADDING - 8.0);
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (at, label) in labels.iter().enumerate() {
                let font = FontId::new(13.0, family_semibold());
                let galley =
                    ui.painter()
                        .layout_no_wrap(label.clone(), font, palette.window_bold_fg);
                let size = galley.size() + Vec2::new(32.0, 8.0);
                let (rect, tab) = ui.allocate_exact_size(size, Sense::click());
                let tab = tab.on_hover_cursor(CursorIcon::PointingHand);
                tab.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, label));
                let round = CornerRadius::same((rect.height() / 2.0) as u8);
                ui.painter()
                    .rect_filled(rect, round, palette.window_bg_over);
                ui.painter().galley(
                    rect.min + Vec2::new(9.0, 4.0),
                    galley,
                    palette.window_bold_fg,
                );
                let stroke = egui::Stroke::new(1.5, palette.window_bold_fg);
                let tip = egui::Pos2::new(rect.right() - 12.0, rect.center().y + 2.0);
                for side in [-3.5, 3.5] {
                    ui.painter()
                        .line_segment([tip + Vec2::new(side, -3.5), tip], stroke);
                }
                if tab.clicked() {
                    self.menu = if self.menu == Some(at) {
                        None
                    } else {
                        Some(at)
                    };
                }
                places.push(rect);
            }
        });
        ui.add_space(8.0);
        let Some(menu) = self.menu else {
            return;
        };
        let Some(place) = places.get(menu) else {
            return;
        };
        if let Some(filter) = self.show_menu(ui, menu, *place, palette)
            && filter != self.filter
        {
            self.filter = filter;
            // The list of the old filter goes at once: its prices are not the ones asked for.
            if let Some(page) = &mut self.page {
                page.list.clear();
                page.offset.clear();
            }
            self.page = None;
            self.is_new = true;
        }
    }

    fn show_menu(
        &mut self,
        ui: &Ui,
        menu: usize,
        place: Rect,
        palette: &Palette,
    ) -> Option<ResaleGiftsFilter> {
        let ctx = ui.ctx().clone();
        let over = tg_ui::over::Over::menu(&ctx, "tg_gift_resale_menu");
        let rows = self.rows(menu);
        let mut chosen = None;
        let area = egui::Area::new(Id::unique("tg_gift_resale_menu"))
            .order(egui::Order::Foreground)
            .constrain(true)
            .fixed_pos(place.left_bottom() + Vec2::new(0.0, 4.0))
            .show(&ctx, |ui| {
                egui::Frame::NONE
                    .fill(palette.window_bg)
                    .stroke(egui::Stroke::new(1.0, palette.divider))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(0, 6))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(280.0)
                            .show(ui, |ui| {
                                ui.set_width(210.0);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for (text, checked, filter) in rows {
                                    if menu_row(ui, &text, checked, palette) {
                                        chosen = Some(filter);
                                    }
                                }
                            });
                    });
            });
        // One order is chosen; of the models and so on several can be.
        let is_done = menu == 0 && chosen.is_some();
        let clicked = area.response.rect.union(place);
        if is_done || over.back() || over.clicked_elsewhere(clicked) {
            self.menu = None;
        }
        chosen
    }
}

fn menu_row(ui: &mut Ui, text: &str, checked: bool, palette: &Palette) -> bool {
    let size = Vec2::new(ui.available_width(), 32.0);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    row.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, checked, text));
    if row.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, palette.window_bg_over);
    }
    let painter = ui.painter_at(rect);
    let middle = rect.center().y;
    if checked {
        let at = egui::Pos2::new(rect.left() + 18.0, middle);
        let stroke = egui::Stroke::new(1.8, palette.window_active_text_fg);
        let points = [(-5.0, 0.0), (-1.5, 3.5), (5.0, -4.0)];
        let points = points.map(|(x, y)| at + Vec2::new(x, y));
        painter.line_segment([points[0], points[1]], stroke);
        painter.line_segment([points[1], points[2]], stroke);
    }
    painter.text(
        egui::Pos2::new(rect.left() + 36.0, middle),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::new(13.0, tg_ui::fonts::family_regular()),
        palette.window_fg,
    );
    row.clicked()
}

fn load_page(
    flow: &mut GiftFlow,
    backend: &mut dyn PaymentsBackend,
    number: u64,
    gift: u64,
    filter: ResaleGiftsFilter,
    offset: String,
) -> Option<String> {
    let asked = filter.clone();
    let from = offset.clone();
    ask_payments(
        flow,
        backend,
        Asks::List,
        "resale",
        move |backend| {
            let shop = backend.as_marketplace_backend();
            shop.map_or_else(
                || Err("Gifts are not sold here.".to_owned()),
                |shop| shop.load_resale_star_gifts(gift, &filter, &offset),
            )
        },
        move |flow, answer| {
            let error = answer.as_ref().err().cloned();
            flow.work.loaded("resale", error.as_deref());
            let Some(Page::Resale(page)) = flow.page_mut(number) else {
                return None;
            };
            // The filter was changed since.
            if page.filter != asked {
                return None;
            }
            match answer {
                Ok(slice) => page.take(slice, &from),
                Err(raw) if may_come_later(&raw) => return toast_error(&raw),
                Err(raw) => {
                    match &mut page.page {
                        // It is not asked again: what is here stays, an empty box closes.
                        Some(list) => list.offset.clear(),
                        None => flow.close(number),
                    }
                    return toast_error(&raw);
                }
            }
            None
        },
    )
}

impl ResalePage {
    fn take(&mut self, mut slice: ResaleGiftsDescriptor, from: &str) {
        if slice.list.is_empty() {
            slice.offset.clear();
        }
        match &mut self.page {
            Some(page) if !from.is_empty() => {
                if page.offset != from {
                    return;
                }
                page.offset = slice.offset;
                // A gift that was sold meanwhile moves the others: none stands there twice.
                let known: Vec<u64> = page.list.iter().map(|gift| gift.id).collect();
                let new = slice.list.into_iter();
                page.list
                    .extend(new.filter(|gift| !known.contains(&gift.id)));
            }
            None if !from.is_empty() => {}
            _ => self.page = Some(slice),
        }
    }

    /// A gift was bought: it is not on sale any more.
    fn forget(&mut self, slug: &str) {
        if let Some(page) = &mut self.page {
            let before = page.list.len();
            let is_it = |gift: &StarGift| gift.unique.as_ref().is_some_and(|u| u.slug == slug);
            page.list.retain(|gift| !is_it(gift));
            page.count -= i32::try_from(before - page.list.len()).unwrap_or(0);
        }
    }
}

fn show_grid(ui: &mut Ui, page: &ResaleGiftsDescriptor, palette: &Palette) -> Option<StarGift> {
    let gifts: Vec<_> = page
        .list
        .iter()
        .filter_map(|gift| Some((gift, gift.unique.as_ref()?)))
        .collect();
    let width = ui.available_width();
    let height = gift_grid_height(gifts.len(), false) + 16.0;
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter()
        .rect_filled(area, CornerRadius::ZERO, palette.window_bg_over);
    let inner = width.min(BOX_WIDE_WIDTH);
    let left = area.left() + (width - inner) / 2.0;
    let rects = gift_grid_rects(left, area.top() + 8.0, inner, gifts.len(), false);
    let mut opened = None;
    for ((gift, unique), rect) in gifts.into_iter().zip(rects) {
        let id = Id::unique(("tg_gift_resale", gift.id, unique.slug.clone()));
        let spec = unique_card(gift, unique);
        if gift_card(ui, rect, id, &spec, palette.window_bg).clicked() {
            opened = Some(gift.clone());
        }
    }
    opened
}

/// The card of a unique gift with its number and price.
pub(super) fn unique_card(gift: &StarGift, unique: &UniqueGift) -> GiftCardSpec {
    let color = rgb_to_color32;
    let price = price_of(unique);
    GiftCardSpec {
        sticker_document_id: gift.sticker_document_id.0,
        price: match price {
            Some(price) if price.is_ton() => GiftPrice::Text(price_text(price)),
            Some(price) => GiftPrice::Stars(format_gift_price(price.whole())),
            None => GiftPrice::Text(tr::lng_gift_transfer_button()),
        },
        badge: Some(GiftBadge {
            text: format!("#{}", format_gift_price(i64::from(unique.number))),
            bg: color(unique.backdrop.edge_color),
            fg: egui::Color32::WHITE,
        }),
        backdrop: Some(GiftBackdrop {
            center: color(unique.backdrop.center_color),
            edge: color(unique.backdrop.edge_color),
        }),
        premium_border: false,
        small: false,
        lifted: false,
        userpic: None,
        hidden: false,
        label: unique.display_name(),
    }
}

/// One unique gift (`GlobalStarGiftBox`), from the list or from a link.
pub(super) struct UniquePage {
    gift: StarGift,
    slug: String,
    owner: String,
    owner_fee: i64,
    /// Whom it is bought for: who the box was open for when it was clicked, never a later one.
    to: GiftFor,
    step: Step,
    /// The text that goes with it.
    text: RichEditState,
    hide_name: bool,
}

/// How far a purchase is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The gift is shown.
    Gift,
    /// Its text is written (`ShowResaleGiftComposer`).
    Text,
    /// The person is asked whether they mean it (`ShowBuyResaleGiftConfirm`).
    Question,
}

impl UniquePage {
    fn of_list(gift: StarGift, slug: String, to: GiftFor) -> Self {
        Self {
            gift,
            slug,
            owner: String::new(),
            owner_fee: 0,
            hide_name: to.is_self,
            to,
            step: Step::Gift,
            text: RichEditState::new(),
        }
    }

    pub(super) fn slug(&self) -> &str {
        &self.slug
    }

    pub(super) fn of_link(detail: UniqueGiftDetailBundle) -> Self {
        let slug = detail.gift.unique.as_ref().map(|u| u.slug.clone());
        Self {
            slug: slug.unwrap_or_default(),
            gift: detail.gift,
            owner: detail.owner_name,
            owner_fee: detail.owner_fee,
            // It is for oneself.
            to: GiftFor {
                is_self: true,
                ..GiftFor::default()
            },
            step: Step::Gift,
            text: RichEditState::new(),
            hide_name: true,
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, flow: &mut GiftFlow) {
        let palette = frame.palette;
        let Some(unique) = self.gift.unique.clone() else {
            frame.closes = true;
            return;
        };
        let name = unique.display_name();
        let price = price_of(&unique);
        let owner = PeerId(unique.owner_id.0);
        if let Some(price) = price.filter(|_| self.step == Step::Text) {
            self.show_text(ui, frame, flow, &name, price);
            return;
        }
        let asks = self.step == Step::Question;
        let to = &self.to.clone();
        let button = if let Some(price) = price {
            let label = if asks {
                tr::lng_payments_pay_amount(&price_text(price))
            } else {
                tr::lng_gift_buy_resale_button(&price_text(price))
            };
            Some(("buy", label))
        } else if unique.stars_min_offer > 0 && !owner.is_zero() && !unique.burned {
            Some(("offer", tr::lng_gift_offer_button()))
        } else {
            None
        };
        let button = button.map(|(key, label)| {
            let button = Button {
                key,
                label,
                enabled: true,
            };
            (&flow.work, button)
        });
        let backdrop = &unique.backdrop;
        let clicked = frame.show(ui, &name, button, |ui, _| {
            let size = Vec2::new(ui.available_width(), 0.0);
            let _ = size;
            egui::Frame::NONE
                .fill(rgb_to_color32(backdrop.edge_color))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    big_sticker(ui, self.gift.sticker_document_id.0);
                });
            if let Some(price) = price.filter(|_| asks) {
                let cost = price_text(price);
                let text = if to.is_self || !to.is_known() {
                    tr::lng_gift_buy_resale_confirm_self(&name, &cost)
                } else {
                    tr::lng_gift_buy_resale_confirm(&name, &cost, &to.name)
                };
                ui.add_space(8.0);
                centered(ui, &text, palette.window_fg, 14.0);
                return;
            }
            if price.is_some_and(CreditsAmount::is_ton) {
                let only = tr::lng_gift_buy_resale_only_ton();
                centered(ui, &only, palette.window_sub_text_fg, 13.0);
            }
            if !self.owner.is_empty() {
                table_row(ui, &tr::lng_gift_unique_owner(), &self.owner, palette);
            }
            for (label, attribute) in [
                (tr::lng_gift_unique_model(), &unique.model.attribute),
                (tr::lng_gift_unique_backdrop(), &backdrop.attribute),
                (tr::lng_gift_unique_symbol(), &unique.pattern.attribute),
            ] {
                let value = format!("{}  {}", attribute.name, attribute.rarity_text());
                table_row(ui, &label, &value, palette);
            }
            let issued = i64::from(self.gift.limited_count - self.gift.limited_left);
            if issued > 0 {
                let total = format_gift_price(i64::from(self.gift.limited_count));
                let value = tr::lng_gift_unique_availability(issued, &total);
                let label = tr::lng_gift_unique_availability_label();
                table_row(ui, &label, &value, palette);
            }
        });
        if frame.closes {
            frame.closes = !self.go_back();
            return;
        }
        if !clicked {
            return;
        }
        let Some(price) = price else {
            let page = OfferPage {
                slug: self.slug.clone(),
                name,
                owner,
                owner_name: self.owner.clone(),
                fee: self.owner_fee,
                min: i64::from(unique.stars_min_offer),
                input: unique.stars_min_offer.to_string(),
                hours: 24,
                asks: false,
            };
            frame.click = Some(Box::new(move |flow, _| {
                flow.open(Page::Offer(Box::new(page)));
                None
            }));
            return;
        };
        if !asks {
            self.step = Step::Text;
            return;
        }
        let GiftText { text, entities } = GiftText::of(&self.text, &self.to.facts);
        let order = UniqueGiftOrder {
            slug: self.slug.clone(),
            recipient: self.to.peer,
            price,
            message: text,
            entities,
            hide_name: self.hide_name,
        };
        let (number, to) = (frame.number, self.to.clone());
        frame.click = Some(Box::new(move |flow, backend| {
            flow.buy(number, order, (name, to), backend)
        }));
    }

    /// `ShowResaleGiftComposer`: the text, and whose name is shown.
    fn show_text(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame<'_>,
        flow: &mut GiftFlow,
        name: &str,
        price: CreditsAmount,
    ) {
        let palette = frame.palette;
        let to = self.to.clone();
        let button = Button {
            key: "buy",
            label: tr::lng_gift_buy_resale_button(&price_text(price)),
            enabled: true,
        };
        let title = tr::lng_gift_send_title();
        let mut emoji = (None, false);
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            let cost = price_text(price);
            // `ResaleGiftServiceText`.
            let head = if to.is_self {
                tr::lng_action_gift_self_bought(&cost)
            } else if to.facts.is_channel {
                tr::lng_action_gift_sent_self_channel(&to.name, &cost)
            } else {
                tr::lng_action_gift_sent(&cost)
            };
            let preview = Preview {
                head,
                sticker: self.gift.sticker_document_id.0,
                title: name.to_owned(),
                about: String::new(),
                view: tr::lng_sticker_premium_view(),
            };
            let text = to.facts.takes_text.then_some(&self.text);
            preview.show(ui, text, palette);
            if to.facts.takes_text {
                emoji = text_field(ui, &mut self.text, to.facts.text_limit, palette);
            }
            divider(ui, palette);
            anonymous_row(ui, &to, &mut self.hide_name, palette);
        });
        flow.has_emoji_button(emoji);
        if frame.closes {
            frame.closes = !self.go_back();
        } else if clicked {
            self.step = Step::Question;
        }
    }

    /// The field with the text, while it is on screen, and how long it can be.
    pub(super) fn text_mut(&mut self) -> Option<(&mut RichEditState, usize)> {
        let is_shown = self.step == Step::Text && self.to.facts.takes_text;
        is_shown.then_some((&mut self.text, self.to.facts.text_limit))
    }

    /// Escape and the cross lead from the question to the text and from there to the gift.
    pub(super) fn go_back(&mut self) -> bool {
        self.step = match self.step {
            Step::Gift => return false,
            Step::Text => Step::Gift,
            Step::Question => Step::Text,
        };
        true
    }

    pub(super) fn is_asked(&self) -> bool {
        self.step != Step::Gift
    }
}

impl GiftFlow {
    fn buy(
        &mut self,
        number: u64,
        mut order: UniqueGiftOrder,
        (name, buyer): (String, GiftFor),
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        // A gift that was opened by its link is for oneself.
        let is_self = buyer.is_self || !buyer.is_known();
        let own = backend.own_peer();
        let to = if is_self { own } else { buyer.peer };
        // `ShowResaleGiftBoughtToast`.
        let told = if is_self {
            tr::lng_gift_sent_resale_done_self(&name)
        } else {
            let done = tr::lng_gift_sent_resale_done(&buyer.facts.short_name);
            format!("{} {done}", tr::lng_gift_sent_title())
        };
        order.recipient = to;
        let bought = order.slug.clone();
        ask_payments(
            self,
            backend,
            Asks::Payment,
            "buy",
            move |backend| {
                let shop = backend.as_marketplace_backend();
                shop.map_or_else(
                    || Err("Gifts are not sold here.".to_owned()),
                    |shop| shop.buy_unique_gift(&order),
                )
            },
            move |flow, answer| match answer {
                Ok(()) => {
                    for (_, page) in flow.pages_mut() {
                        if let Page::Resale(page) = page {
                            page.forget(&bought);
                        }
                    }
                    if flow.page_mut(number).is_none() {
                        return Some(told);
                    }
                    flow.close(number);
                    flow.ends(FlowEnd::Sent(to, told));
                    None
                }
                Err(raw) => {
                    // What was written stays.
                    if let Some(Page::Unique(page)) = flow.page_mut(number) {
                        page.step = Step::Text;
                    }
                    toast_error(&raw)
                }
            },
        )
    }

    fn offer(
        &mut self,
        number: u64,
        offer: GiftOffer,
        name: &str,
        backend: &mut dyn PaymentsBackend,
    ) -> Option<String> {
        let owner = offer.owner;
        let told = tr::lng_action_gift_offer_you(&stars_text(offer.price), name);
        let told = told.replace("**", "");
        ask_payments(
            self,
            backend,
            Asks::Payment,
            "send offer",
            move |backend| {
                let shop = backend.as_marketplace_backend();
                shop.map_or_else(
                    || Err("Offers are not possible here.".to_owned()),
                    |shop| shop.offer_for_gift(&offer),
                )
            },
            move |flow, answer| match answer {
                Ok(()) => {
                    if flow.page_mut(number).is_none() {
                        return Some(told);
                    }
                    flow.close(number);
                    // The offer is a message in the chat of the owner.
                    flow.ends(FlowEnd::Sent(owner, String::new()));
                    None
                }
                Err(raw) => {
                    if let Some(Page::Offer(page)) = flow.page_mut(number) {
                        page.asks = false;
                    }
                    toast_error(&raw)
                }
            },
        )
    }
}

/// `ShowOfferBuyBox`, and its question.
pub(super) struct OfferPage {
    slug: String,
    name: String,
    owner: PeerId,
    owner_name: String,
    fee: i64,
    min: i64,
    input: String,
    hours: i32,
    asks: bool,
}

impl OfferPage {
    fn price(&self) -> Option<i64> {
        let price: i64 = self.input.trim().parse().ok()?;
        (price >= self.min.max(1)).then_some(price)
    }

    pub(super) fn go_back(&mut self) -> bool {
        std::mem::take(&mut self.asks)
    }

    pub(super) const fn is_asked(&self) -> bool {
        self.asks
    }

    pub(super) fn show(&mut self, ui: &mut Ui, frame: &mut Frame<'_>, flow: &mut GiftFlow) {
        let palette = frame.palette;
        let price = self.price();
        let (title, label) = match price.filter(|_| self.asks) {
            // The button names everything that is taken.
            Some(price) => (
                tr::lng_gift_offer_confirm_title(),
                tr::lng_payments_pay_amount(&stars_text(price.saturating_add(self.fee))),
            ),
            None => (
                tr::lng_gift_offer_title(),
                tr::lng_suggest_options_offer(&stars_text(price.unwrap_or(self.min))),
            ),
        };
        let button = Button {
            key: "send offer",
            label,
            enabled: price.is_some(),
        };
        let is_paying = flow.work.is_running("send offer");
        let clicked = frame.show(ui, &title, Some((&flow.work, button)), |ui, _| {
            let duration = tr::lng_hours(i64::from(self.hours));
            if let Some(price) = price.filter(|_| self.asks) {
                let cost = stars_text(price);
                let text = tr::lng_gift_offer_confirm_text(&cost, &self.owner_name, &self.name);
                centered(ui, &text, palette.window_fg, 14.0);
                table_row(ui, &tr::lng_gift_offer_table_offer(), &cost, palette);
                if self.fee > 0 {
                    let fee = stars_text(self.fee);
                    table_row(ui, &tr::lng_gift_offer_table_fee(), &fee, palette);
                }
                table_row(ui, &tr::lng_gift_offer_table_duration(), &duration, palette);
                return;
            }
            let about = tr::lng_gift_offer_stars_about(&self.name);
            centered(ui, &about, palette.window_sub_text_fg, 13.0);
            ui.vertical_centered(|ui| {
                let field = egui::TextEdit::singleline(&mut self.input)
                    .desired_width(140.0)
                    .align(egui::Align2::CENTER_CENTER);
                let field = ui.add_enabled(!is_paying, field);
                tg_ui::widgets::input_field::focus_on_open(ui, &field);
                self.input.retain(|c| c.is_ascii_digit());
            });
            ui.add_space(16.0);
            table_row(ui, &tr::lng_gift_offer_duration(), &duration, palette);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(ROW_PADDING);
                for hours in OFFER_HOURS {
                    let label = tr::lng_hours_tiny(i64::from(hours));
                    if ui.selectable_label(self.hours == hours, label).clicked() {
                        self.hours = hours;
                    }
                }
            });
            let about = tr::lng_gift_offer_duration_about(&self.owner_name);
            centered(ui, &about, palette.window_sub_text_fg, 12.0);
        });
        let Some(price) = price.filter(|_| clicked) else {
            return;
        };
        if !self.asks {
            self.asks = true;
            return;
        }
        let offer = GiftOffer {
            slug: self.slug.clone(),
            owner: self.owner,
            price,
            fee: self.fee,
            duration: self.hours * HOUR,
        };
        let (number, name) = (frame.number, self.name.clone());
        frame.click = Some(Box::new(move |flow, backend| {
            flow.offer(number, offer, &name, backend)
        }));
    }
}
