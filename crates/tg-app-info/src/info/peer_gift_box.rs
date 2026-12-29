//! The boxes over the gifts of a profile: the gift itself (`Settings::GenericCreditsEntryBox`),
//! its questions, whom it goes to and for how much (`ShowTransferGiftBox`, `ShowTransferToBox`), the
//! sale (`UniqueGiftSellBox`), the upgrade (`UpgradeBox`), wearing it (`ShowUniqueGiftWearBox`),
//! too many pins (`SelectGiftToUnpin`), and the name and the gifts of a collection.
//!
//! They lie on each other and only the top one is drawn. The button of a box that asks the server
//! turns until the answer; the box closes then, or says why not. What costs Stars has its price on
//! the button before it can be clicked, and exactly this price is paid.

use egui::{
    Area, Color32, Context, CornerRadius, CursorIcon, FontId, Id, Key, LayerId, Modifiers, Order,
    Pos2, Rect, Role, Sense, Shape, Ui, UiBuilder, Vec2, WidgetInfo,
};
use tg_app_core::info::backend::{InfoBackend, InfoPeerKind, PeerProfile};
use tg_app_core::info::peer_gifts::{GiftCost, GiftLimits, GiftRights, UpgradeTerms};
use tg_app_core::payments::backend::ReceivedGiftItem;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_lang::tr;
use tg_payments::credits::{CreditsAmount, CreditsType};
use tg_payments::star_gifts::{
    COLLECTION_NAME_LIMIT, SavedStarGift, UniqueGift, UniqueGiftAttribute, UniqueGiftRarity,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::layers::BoxButton;
use tg_ui::painter::BoxShadow;
use tg_ui::stand_in::{
    BoxStyle, CheckStyle, CheckboxStyle, Colors, InputFieldStyle, LinkButtonStyle,
    RoundButtonStyle, ScrollAreaStyle,
};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::{LinkButton, RoundButton};
use tg_ui::widgets::checkbox::Checkbox;
use tg_ui::widgets::input_field::{InputField, cover_fields};
use tg_ui::widgets::scroll_area::TgScrollArea;

use crate::boxes::peer_list::{peer_row, title_or_username_matches};
use crate::boxes::waits::{box_button, paint_waiting};
use crate::info::peer_gifts::{
    ListLoad, Pager, PeerGifts, gift_grid, is_near_end, now_unix, open_deal, unique_of,
};
use crate::info::wrap_widget::InfoWrapEvent;
use crate::payments::gift_card::{BOX_WIDE_WIDTH, format_gift_price, paint_gift_sticker};
use crate::payments::ui_helpers::{format_unix_date, format_unix_datetime, rgb_to_color32};

const NANO: i64 = 1_000_000_000;
/// `boxRowPadding`.
const ROW_PADDING: f32 = 24.0;
const WINDOW_MARGIN: f32 = 16.0;

/// A question with a button that does it (`Ui::MakeConfirmBox`).
#[derive(Debug)]
pub(super) enum Question {
    Convert(ReceivedGiftItem),
    Delete(ReceivedGiftItem),
    Unlist(ReceivedGiftItem),
    DeleteCollection(i32),
}

/// Whom a gift goes to. The person is known by the number: a name can belong to two.
#[derive(Debug)]
pub(super) struct TransferBox {
    pub(super) item: ReceivedGiftItem,
    pub(super) to: PeerProfile,
    /// The price of the payment form.
    pub(super) cost: Option<GiftCost>,
    pub(super) load: ListLoad<GiftCost>,
}

/// `UpgradeBox`.
#[derive(Debug)]
pub(super) struct UpgradeBox {
    pub(super) item: ReceivedGiftItem,
    pub(super) keep: bool,
    /// Whose gift it is, when somebody else pays: the short name, and whether it is a channel.
    pub(super) gifted: Option<(String, bool)>,
    pub(super) terms: Option<UpgradeTerms>,
    pub(super) load: ListLoad<UpgradeTerms>,
}

impl UpgradeBox {
    pub(super) fn new(item: ReceivedGiftItem, rights: &GiftRights) -> Self {
        let gift = &item.saved;
        let by_sender = gift.stars_upgraded_by_sender > 0;
        let keep =
            is_from_self(&item, rights) || (by_sender && !gift.upgrade_separate && !gift.anonymous);
        Self {
            item,
            keep,
            gifted: None,
            terms: None,
            load: ListLoad::default(),
        }
    }
}

/// `UniqueGiftSellBox`.
#[derive(Debug)]
pub(super) struct SellBox {
    pub(super) item: ReceivedGiftItem,
    pub(super) only_ton: bool,
    pub(super) stars: String,
    pub(super) grams: String,
    /// The price such gifts start with is asked for, until something is typed.
    floor: Option<ListLoad<i64>>,
    limits: GiftLimits,
    /// The price was not taken.
    bad: bool,
}

impl SellBox {
    pub(super) fn new(item: ReceivedGiftItem, limits: &GiftLimits) -> Self {
        let unique = unique_of(&item);
        let listed = unique.is_some_and(UniqueGift::is_for_resale);
        let only_ton = unique.is_some_and(|unique| unique.only_accept_ton);
        let stars = unique.map_or(0, |unique| unique.stars_for_resale);
        let nanos = unique.map_or(0, |unique| unique.nano_ton_for_resale);
        let stars = if stars > 0 { stars } else { limits.stars_min };
        let nanos = if nanos > 0 {
            nanos
        } else {
            limits.nano_ton_min
        };
        Self {
            only_ton,
            stars: stars.to_string(),
            grams: grams(nanos),
            floor: (!listed).then(ListLoad::default),
            limits: *limits,
            bad: false,
            item,
        }
    }

    /// What is typed, when it can be a price.
    fn typed(&self) -> Option<CreditsAmount> {
        if self.only_ton {
            let nanos = parse_grams(&self.grams)?;
            Some(CreditsAmount::new(
                nanos / NANO,
                nanos % NANO,
                CreditsType::Ton,
            ))
        } else {
            let digits: String = self.stars.chars().filter(|c| !c.is_whitespace()).collect();
            Some(CreditsAmount::stars(digits.parse().ok()?))
        }
    }

    /// In Stars or in billionths of a Gram.
    fn units(price: CreditsAmount) -> i64 {
        if price.is_ton() {
            price.whole().saturating_mul(NANO) + price.nano()
        } else {
            price.whole()
        }
    }

    fn range(&self) -> (i64, i64) {
        let limits = &self.limits;
        if self.only_ton {
            (limits.nano_ton_min, limits.nano_ton_max)
        } else {
            (limits.stars_min, limits.stars_max)
        }
    }

    /// The price the sale can have.
    pub(super) fn price(&self) -> Option<CreditsAmount> {
        let (min, max) = self.range();
        self.typed()
            .filter(|price| (min..=max).contains(&Self::units(*price)))
    }

    /// The line under the field and whether it is an error: what the seller gets, or which price
    /// can be asked.
    pub(super) fn note(&self) -> (String, bool) {
        let (min, max) = self.range();
        let limits = &self.limits;
        let units = self.typed().map(Self::units);
        if units.is_some_and(|units| units > max) {
            let max = if self.only_ton {
                tr::lng_gift_ton_amount(max as f64 / NANO as f64)
            } else {
                tr::lng_action_gift_for_stars(max)
            };
            return (tr::lng_gift_sell_max_price(&max), true);
        }
        let permille = if self.only_ton {
            limits.nano_ton_permille
        } else {
            limits.stars_permille
        };
        match units.filter(|units| *units >= min) {
            Some(units) if self.only_ton => {
                let gets = units as f64 / NANO as f64 * permille as f64 / 1000.0;
                (tr::lng_gift_sell_amount_ton(gets), false)
            }
            Some(units) => {
                let gets = units.saturating_mul(permille) / 1000;
                (tr::lng_gift_sell_amount(gets), false)
            }
            None if self.bad || units.is_none() => {
                let text = if self.only_ton {
                    tr::lng_gift_sell_min_price_ton(min as f64 / NANO as f64)
                } else {
                    tr::lng_gift_sell_min_price(min)
                };
                (text, true)
            }
            None => {
                let percent = format!("{}%", permille as f64 / 10.0);
                (tr::lng_gift_sell_about(&percent), false)
            }
        }
    }
}

/// The name of a collection (`EditCollectionBox`).
#[derive(Debug)]
pub(super) struct NameBox {
    /// `None`: a new one.
    pub(super) id: Option<i32>,
    pub(super) title: String,
    /// The first gift of a new one.
    pub(super) gift: Option<ReceivedGiftItem>,
    bad: bool,
}

/// The gifts of a collection (`InnerWidget::editCollectionGifts`).
#[derive(Debug, Default)]
pub(super) struct FillBox {
    pub(super) id: i32,
    pub(super) pager: Pager,
    pub(super) added: Vec<SavedStarGift>,
    pub(super) removed: Vec<SavedStarGift>,
}

impl FillBox {
    fn has(&self, gift: &SavedStarGift) -> bool {
        let is_in = |list: &[SavedStarGift]| list.iter().any(|g| g.list_key() == gift.list_key());
        if gift.collection_ids.contains(&self.id) {
            !is_in(&self.removed)
        } else {
            is_in(&self.added)
        }
    }

    /// `InnerWidget::showGift` while gifts are chosen.
    pub(super) fn toggle(&mut self, gift: &SavedStarGift) {
        let list = if gift.collection_ids.contains(&self.id) {
            &mut self.removed
        } else {
            &mut self.added
        };
        let was = list.len();
        list.retain(|known| known.list_key() != gift.list_key());
        if list.len() == was {
            list.push(gift.clone());
        }
    }
}

/// `PeerListGlobalSearchController`: the people the server finds for what was typed.
#[derive(Debug, Default)]
pub(super) struct PeopleSearch {
    /// What the field has, and since when.
    typed: String,
    since: f64,
    /// What was asked for last.
    asked: String,
    load: ListLoad<(String, Vec<PeerProfile>)>,
    found: Vec<PeerProfile>,
}

impl PeopleSearch {
    /// `AutoSearchTimeout`, in seconds.
    const PAUSE: f64 = 0.9;

    /// Who was found for `query`. The server is asked when nothing more was typed for a while.
    fn people(
        &mut self,
        ctx: &egui::Context,
        backend: &mut dyn InfoBackend,
        query: &str,
    ) -> &[PeerProfile] {
        let now = ctx.input(|i| i.time);
        if self.typed != query {
            self.typed = query.to_owned();
            self.since = now;
            self.found.clear();
        }
        if let Some((of, found)) = self.load.take(&*backend)
            && of == self.typed
        {
            self.found = found;
        }
        let wait = self.since + Self::PAUSE - now;
        if query.is_empty() || self.asked == query && !self.load.has_failed() {
            return &self.found;
        }
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        } else if self.load.refused.is_none() || self.asked != query {
            self.load.refused = None;
            self.asked = query.to_owned();
            let query = query.to_owned();
            self.load.ask(ctx, backend, move |gifts| {
                gifts.find_people(&query).map(|found| (query, found))
            });
        }
        &self.found
    }

    /// Whether an answer is on its way.
    fn is_loading(&self) -> bool {
        self.typed != self.asked || self.load.is_waiting()
    }
}

#[derive(Debug)]
pub(super) enum GiftBoxKind {
    Detail(ReceivedGiftItem),
    Ask(Question),
    Recipient {
        item: ReceivedGiftItem,
        query: String,
        search: PeopleSearch,
        /// The gift becomes the look of the chat with the person; it stays where it is.
        as_theme: bool,
    },
    Transfer(Box<TransferBox>),
    Sell(SellBox),
    Upgrade(UpgradeBox),
    Wear(ReceivedGiftItem),
    TooMany {
        item: ReceivedGiftItem,
        pinned: Vec<ReceivedGiftItem>,
        chosen: Option<u64>,
    },
    Name(NameBox),
    Fill(Box<FillBox>),
}

impl GiftBoxKind {
    pub(super) fn new_collection(gift: Option<ReceivedGiftItem>) -> Self {
        Self::Name(NameBox {
            id: None,
            title: String::new(),
            gift,
            bad: false,
        })
    }

    pub(super) fn rename(id: i32, title: String) -> Self {
        Self::Name(NameBox {
            id: Some(id),
            title,
            gift: None,
            bad: false,
        })
    }

    pub(super) fn fill(id: i32) -> Self {
        Self::Fill(Box::new(FillBox {
            id,
            ..FillBox::default()
        }))
    }

    /// The list of people for a gift.
    pub(super) fn recipient(item: &ReceivedGiftItem, as_theme: bool) -> Self {
        Self::Recipient {
            item: item.clone(),
            query: String::new(),
            search: PeopleSearch::default(),
            as_theme,
        }
    }

    pub(super) fn transfer(item: ReceivedGiftItem, to: PeerProfile) -> Self {
        Self::Transfer(Box::new(TransferBox {
            item,
            to,
            cost: None,
            load: ListLoad::default(),
        }))
    }

    /// The gift the box is about.
    pub(super) fn gift(&self) -> Option<u64> {
        let item = match self {
            Self::Detail(item) | Self::Wear(item) => item,
            Self::Ask(
                Question::Convert(item) | Question::Delete(item) | Question::Unlist(item),
            ) => item,
            Self::Recipient { item, .. } | Self::TooMany { item, .. } => item,
            Self::Transfer(b) => &b.item,
            Self::Sell(b) => &b.item,
            Self::Upgrade(b) => &b.item,
            Self::Ask(Question::DeleteCollection(_)) | Self::Name(_) | Self::Fill(_) => {
                return None;
            }
        };
        Some(item.saved.list_key())
    }
}

/// One box of the page.
#[derive(Debug)]
pub(super) struct GiftBox {
    number: u64,
    pub(super) kind: GiftBoxKind,
    /// The work it waits for.
    pub(super) busy: Option<u64>,
    pub(super) error: Option<String>,
}

impl GiftBox {
    pub(super) const fn new(number: u64, kind: GiftBoxKind) -> Self {
        Self {
            number,
            kind,
            busy: None,
            error: None,
        }
    }

    /// It was refused. The price is asked for again: it can be another one now. While nobody knows
    /// whether it was paid the button stays: the next click asks what became of it.
    pub(super) fn failed(&mut self, told: String, ask_price: bool) {
        self.busy = None;
        self.error = Some(told);
        if !ask_price {
            return;
        }
        match &mut self.kind {
            GiftBoxKind::Transfer(b) => (b.cost, b.load) = (None, ListLoad::default()),
            GiftBoxKind::Upgrade(b) => (b.terms, b.load) = (None, ListLoad::default()),
            _ => {}
        }
    }
}

/// The gift is one the person bought for themselves.
fn is_from_self(item: &ReceivedGiftItem, rights: &GiftRights) -> bool {
    let from = item.saved.from_id.0;
    rights.is_self && from != 0 && from == rights.owner.0
}

/// A name between `**`, which is drawn bold (`tr::bold`).
fn bold(name: &str) -> String {
    format!("**{}**", name.replace("**", "*"))
}

/// `UserData::shortName`.
fn short(title: &str) -> &str {
    title.split_whitespace().next().unwrap_or(title)
}

/// `⭐ 1,000`.
fn stars(amount: i64) -> String {
    format!("⭐ {}", format_gift_price(amount))
}

/// Billionths as Grams.
pub(super) fn grams(nanos: i64) -> String {
    let part = format!("{:09}", (nanos % NANO).abs());
    let part = part.trim_end_matches('0');
    let whole = nanos / NANO;
    if part.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{part}")
    }
}

/// Grams as they are typed, in billionths.
pub(super) fn parse_grams(text: &str) -> Option<i64> {
    let text = text.trim().replace(',', ".");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let is_number = |digits: &str| digits.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && part.is_empty())
        || !is_number(whole)
        || !is_number(part)
        || part.len() > 9
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let part: i64 = format!("{part:0<9}").parse().ok()?;
    whole.checked_mul(NANO)?.checked_add(part)
}

pub(super) fn check_styles(colors: &dyn Colors) -> (CheckboxStyle, CheckStyle) {
    (
        CheckboxStyle::default_checkbox(colors),
        CheckStyle::default_check(colors),
    )
}

/// A paragraph; what stands between `**` is bold.
pub(super) fn text(ui: &mut Ui, text: &str, color: &str, centered: bool, colors: &dyn Colors) {
    let color = colors.color(color);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = (ui.available_width() - 2.0 * ROW_PADDING).max(60.0);
    if centered {
        job.halign = egui::Align::Center;
    }
    for (index, part) in text.split("**").enumerate() {
        let font = if index % 2 == 1 {
            st::semibold_font
        } else {
            st::normal_font
        };
        let format = egui::TextFormat::simple(font_id_from_style(font), color);
        job.append(part, 0.0, format);
    }
    let galley = ui.painter().layout_job(job);
    let size = Vec2::new(ui.available_width(), galley.size().y + 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let said = text.replace("**", "");
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
    let left = if centered {
        // Its lines are centred around the point it is drawn at.
        rect.center().x
    } else {
        rect.left() + ROW_PADDING
    };
    let at = Pos2::new(left, rect.top() + 3.0);
    ui.painter().galley(at, galley, color);
}

/// How a box looks and what its keys do.
pub(super) struct Card {
    pub(super) number: u64,
    pub(super) title: String,
    /// The first one is the main one: it turns while the box is busy, and Enter clicks it.
    pub(super) buttons: Vec<BoxButton>,
    /// The main button takes the whole width (`giveawayGiftCodeBox`).
    pub(super) wide: bool,
    pub(super) ready: bool,
    pub(super) busy: bool,
}

/// A step back out of a box.
const BACK: &str = "back";

/// Whether Enter went down now. A key that is held answers no question after the first.
fn pressed_enter(ctx: &Context) -> bool {
    ctx.input_mut(|input| {
        let before = input.events.len();
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                    ..
                }
            )
        });
        input.events.len() < before
    })
}

impl Card {
    /// Draws the box; returns the button that was clicked, or [`BACK`].
    pub(super) fn show(
        self,
        ctx: &Context,
        colors: &dyn Colors,
        pinned: impl FnOnce(&mut Ui),
        body: impl FnOnce(&mut Ui),
    ) -> Option<String> {
        let style = BoxStyle::default_box(colors);
        let area_id = Id::unique(("tg_peer_gift_box", self.number));
        let over = tg_ui::over::Over::page(ctx, ("tg_peer_gift_box", self.number));
        if over.is_new() {
            ctx.move_to_top(LayerId::new(Order::Foreground, area_id));
        }
        let mut clicked = None;
        let main = self.buttons.first();
        // What a click does and costs was on screen before: a click or an Enter from before the
        // price came is not about it.
        let was_ready = ctx.data_mut(|d| {
            let ready = d.get_temp_mut_or_default::<bool>(area_id.with("ready"));
            std::mem::replace(ready, self.ready)
        });
        let can_click = self.ready && was_ready && !self.busy;
        if can_click && over.is_top() && !over.is_new() && pressed_enter(ctx) {
            clicked = main.map(|main| main.id.clone());
        }
        let window = ctx.content_rect();
        let width = BOX_WIDE_WIDTH.min(window.width() - 2.0 * WINDOW_MARGIN);
        let most = window.height() - 2.0 * WINDOW_MARGIN;
        let known = ctx.data(|d| d.get_temp::<f32>(area_id));
        let height = known.unwrap_or(0.0).min(most);
        let corner = Pos2::new(
            (window.center().x - width / 2.0).round(),
            (window.center().y - height / 2.0).round(),
        );
        let footer = style.button_padding.vertical() + style.button_height;
        cover_fields(ctx, !over.is_top());
        let area = Area::new(area_id)
            .order(Order::Foreground)
            .fixed_pos(window.min)
            .constrain(false);
        let beside = area.show(ctx, |ui| {
            ui.set_clip_rect(window);
            let (_, scrim) = ui.allocate_exact_size(window.size(), Sense::click());
            ui.painter()
                .rect_filled(window, CornerRadius::ZERO, colors.color("layerBg"));
            let card = Rect::from_min_size(corner, Vec2::new(width, height));
            // A click between the lines of the box is not one beside it.
            ui.interact(card, area_id.with("card"), Sense::click());
            if known.is_none() {
                // It is measured in the first frame.
                ui.multiply_opacity(0.0);
            }
            BoxShadow::new(style.shadow).paint_with_opacity(
                ctx,
                ui.painter(),
                card,
                style.radius,
                style.shadow.opacity,
            );
            let back = ui.painter().add(Shape::Noop);
            let place = Rect::from_min_max(corner, Pos2::new(corner.x + width, f32::INFINITY));
            let mut inner = ui.new_child(UiBuilder::new().max_rect(place));
            let ui = &mut inner;
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(width);
            if !self.title.is_empty() {
                paint_title(ui, &self.title, &style, colors);
            }
            if self.busy {
                // What is being done stays readable, and cannot be changed.
                ui.visuals_mut().disabled_alpha = 1.0;
            }
            ui.add_enabled_ui(!self.busy, pinned);
            let used = ui.min_rect().height();
            TgScrollArea::new(
                &format!("gift_box_{}", self.number),
                ScrollAreaStyle::solid(colors),
            )
            .max_height((most - used - footer).max(80.0))
            .fit_content(true)
            .show_shadows(true)
            .show(ui, |ui| {
                ui.set_width(width);
                ui.add_enabled_ui(!self.busy, body);
            });
            if let Some(id) = self.show_buttons(ui, &style, colors)
                && (was_ready || self.buttons.first().is_none_or(|main| main.id != id))
            {
                clicked = Some(id);
            }
            let size = ui.min_rect().size();
            let card = Rect::from_min_size(corner, Vec2::new(width, size.y));
            let radius = CornerRadius::same(style.radius.round() as u8);
            ui.painter()
                .set(back, Shape::rect_filled(card, radius, style.bg));
            if known.is_none_or(|known| (known - size.y).abs() > 0.5) {
                ctx.data_mut(|d| d.insert_temp(area_id, size.y));
                ctx.request_repaint();
            }
            let at = ctx.pointer_interact_pos();
            scrim.clicked() && at.is_none_or(|at| !card.contains(at))
        });
        cover_fields(ctx, false);
        if !over.is_new() && clicked.is_none() && (over.back() || over.beside(beside.inner)) {
            clicked = Some(BACK.to_owned());
        }
        clicked
    }

    fn show_buttons(&self, ui: &mut Ui, style: &BoxStyle, colors: &dyn Colors) -> Option<String> {
        let main = self.buttons.first()?;
        let mut clicked = None;
        ui.add_space(style.button_padding.top);
        let size = Vec2::new(ui.available_width(), style.button_height);
        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
        let row = row.shrink2(Vec2::new(style.button_padding.right, 0.0));
        if self.wide {
            let mut look = RoundButtonStyle::default_active(colors);
            let ink = look.text_fg;
            if self.busy {
                look.text_fg = Color32::TRANSPARENT;
                look.text_fg_over = Color32::TRANSPARENT;
            }
            let can_click = self.ready && !self.busy;
            ui.scope_builder(UiBuilder::new().max_rect(row), |ui| {
                let button = RoundButton::new(&main.label, look)
                    .full_width(row.width())
                    .enabled(can_click);
                let resp = button.show(ui);
                if self.busy {
                    crate::payments::asking::paint_turning(ui, resp.rect.center(), ink);
                } else if can_click && resp.clicked() {
                    clicked = Some(main.id.clone());
                }
            });
        } else {
            let right = egui::Layout::right_to_left(egui::Align::Center);
            ui.scope_builder(UiBuilder::new().max_rect(row).layout(right), |ui| {
                ui.spacing_mut().item_spacing.x = style.button_padding.left;
                for button in &self.buttons {
                    let is_main = button.id == main.id;
                    let look = match button.kind {
                        tg_ui::layers::BoxButtonKind::Default => style.button,
                        tg_ui::layers::BoxButtonKind::Attention => style.attention_button,
                    };
                    let busy = self.busy.then_some(main.id.as_str());
                    if is_main && !self.ready && !self.busy {
                        RoundButton::new(&button.label, look)
                            .enabled(false)
                            .show(ui);
                    } else if box_button(ui, button, look, busy, colors) {
                        clicked = Some(button.id.clone());
                    }
                }
            });
        }
        ui.add_space(style.button_padding.bottom);
        clicked
    }
}

fn paint_title(ui: &mut Ui, title: &str, style: &BoxStyle, colors: &dyn Colors) {
    let size = Vec2::new(ui.available_width(), style.title_height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
    let color = colors.color("boxTitleFg");
    let font = font_id_from_style(st::box_title_font);
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), font, color);
    let room = rect.width() - 2.0 * ROW_PADDING;
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y / 2.0;
    let at = Pos2::new(rect.left() + ROW_PADDING, y);
    ui.painter().galley(at, galley, color);
}

fn cancel() -> BoxButton {
    BoxButton::default_btn("cancel", tr::lng_cancel())
}

/// What was clicked inside of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inside {
    Convert,
    ToggleHidden,
    Menu(Pos2),
}

/// A row of the table in a box: what it is, the value, and a link after it.
struct Row {
    label: String,
    value: String,
    link: Option<(String, Inside)>,
}

impl Row {
    fn new(label: String, value: String) -> Self {
        Self {
            label,
            value,
            link: None,
        }
    }
}

/// `Ui::TableLayout`.
fn table(ui: &mut Ui, rows: &[Row], below: &str, colors: &dyn Colors) -> Option<Inside> {
    const PAD: Vec2 = Vec2::new(10.0, 7.0);
    let normal = font_id_from_style(st::normal_font);
    let label_font = font_id_from_style(st::semibold_font);
    let full = ui.available_width() - 2.0 * ROW_PADDING;
    let ink = colors.color("windowFg");
    let labels: Vec<_> = rows
        .iter()
        .map(|row| {
            let text = row.label.clone();
            ui.painter().layout_no_wrap(text, label_font.clone(), ink)
        })
        .collect();
    let widest = labels.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let left_width = (widest + 2.0 * PAD.x).min(full * 0.45);
    let line = egui::Stroke::new(1.0, colors.color("inputBorderFg"));
    let mut clicked = None;
    let mut top = None;
    let mut bottom = 0.0;
    for (row, label) in rows.iter().zip(labels) {
        let style = LinkButtonStyle::default_link(colors);
        let link_width = row.link.as_ref().map_or(0.0, |(text, _)| {
            let font = style.font.font_id();
            let size = ui.painter().layout_no_wrap(text.clone(), font, ink).size();
            size.x + 8.0
        });
        let room = (full - left_width - 2.0 * PAD.x - link_width).max(40.0);
        let value = row.value.clone();
        let value = ui.painter().layout(value, normal.clone(), ink, room);
        let height = value.size().y.max(label.size().y) + 2.0 * PAD.y;
        let size = Vec2::new(ui.available_width(), height);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        let said = format!("{}: {}", row.label, row.value);
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
        let left = rect.left() + ROW_PADDING;
        let cell = Rect::from_min_size(Pos2::new(left, rect.top()), Vec2::new(left_width, height));
        ui.painter()
            .rect_filled(cell, CornerRadius::ZERO, colors.color("windowBgOver"));
        let at = cell.min + PAD;
        ui.painter()
            .with_clip_rect(cell.intersect(ui.clip_rect()))
            .galley(at, label, ink);
        let at = Pos2::new(cell.right() + PAD.x, cell.top() + PAD.y);
        let value_width = value.size().x;
        ui.painter().galley(at, value, ink);
        if let Some((text, inside)) = &row.link {
            let place = Rect::from_min_size(
                at + Vec2::new(value_width + 8.0, 0.0),
                Vec2::new(link_width, height - 2.0 * PAD.y),
            );
            let mut child = ui.new_child(UiBuilder::new().max_rect(place));
            if LinkButton::new(text, style).show(&mut child).clicked() {
                clicked = Some(*inside);
            }
        }
        if top.is_some() {
            ui.painter().hline(left..=left + full, rect.top(), line);
        }
        top.get_or_insert(rect.top());
        bottom = rect.bottom();
        ui.painter().vline(cell.right(), rect.y_range(), line);
    }
    if !below.is_empty() {
        let room = full - 2.0 * PAD.x;
        let galley = ui.painter().layout(below.to_owned(), normal, ink, room);
        let size = Vec2::new(ui.available_width(), galley.size().y + 2.0 * PAD.y);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, below));
        let left = rect.left() + ROW_PADDING;
        ui.painter()
            .galley(Pos2::new(left + PAD.x, rect.top() + PAD.y), galley, ink);
        if top.is_some() {
            ui.painter().hline(left..=left + full, rect.top(), line);
        }
        top.get_or_insert(rect.top());
        bottom = rect.bottom();
    }
    if let Some(top) = top {
        let left = ui.min_rect().left() + ROW_PADDING;
        let outer = Rect::from_min_max(Pos2::new(left, top), Pos2::new(left + full, bottom));
        let radius = CornerRadius::same(6);
        ui.painter()
            .rect_stroke(outer, radius, line, egui::StrokeKind::Outside);
    }
    clicked
}

/// `UniqueGiftAttributeText`: the name and how rare it is.
fn attribute(attribute: &UniqueGiftAttribute) -> String {
    let rarity = match attribute.rarity_type() {
        UniqueGiftRarity::Default => attribute.rarity_text(),
        UniqueGiftRarity::Uncommon => tr::lng_gift_uncommon_tag(),
        UniqueGiftRarity::Rare => tr::lng_gift_rare_tag(),
        UniqueGiftRarity::Epic => tr::lng_gift_epic_tag(),
        UniqueGiftRarity::Legendary => tr::lng_gift_legendary_tag(),
    };
    format!("{}  ·  {rarity}", attribute.name)
}

/// `AddUniqueGiftPropertyRows`.
fn unique_rows(unique: &UniqueGift) -> Vec<Row> {
    vec![
        Row::new(
            tr::lng_gift_unique_model(),
            attribute(&unique.model.attribute),
        ),
        Row::new(
            tr::lng_gift_unique_backdrop(),
            attribute(&unique.backdrop.attribute),
        ),
        Row::new(
            tr::lng_gift_unique_symbol(),
            attribute(&unique.pattern.attribute),
        ),
    ]
}

/// The value of a unique gift in money (`FormatValuePrice`), when the server has told it.
fn value_row(unique: &UniqueGift) -> Option<Row> {
    let value = unique
        .value
        .as_ref()
        .filter(|value| value.value_price > 0)?;
    let amount =
        tg_payments::currency::fill_amount_and_currency(value.value_price, &value.currency, false);
    Some(Row::new(tr::lng_gift_unique_value(), format!("~{amount}")))
}

/// Names of people the texts of a gift mention.
struct Names {
    from: Option<String>,
    owner: Option<String>,
    details_from: Option<String>,
    details_to: Option<String>,
}

fn name_of(backend: &dyn InfoBackend, peer: tg_data::PeerId) -> Option<String> {
    if peer.0 == 0 {
        return None;
    }
    let profile = backend.person_profile(PeerId(peer.0))?;
    Some(profile.title).filter(|title| !title.is_empty())
}

impl Names {
    fn of(item: &ReceivedGiftItem, backend: &dyn InfoBackend) -> Self {
        let unique = unique_of(item);
        let details = unique.map(|unique| &unique.original_details);
        let name = |peer: Option<tg_data::PeerId>| peer.and_then(|peer| name_of(backend, peer));
        Self {
            from: name(Some(item.saved.from_id)),
            owner: name(unique.map(|unique| unique.owner_id)),
            details_from: name(details.map(|details| details.sender_id)),
            details_to: name(details.map(|details| details.recipient_id)),
        }
    }
}

/// How the gift came to the one who has it (`AddStarGiftTable`).
fn detail_rows(
    item: &ReceivedGiftItem,
    rights: &GiftRights,
    names: &Names,
    owner_name: &str,
    can_convert: bool,
) -> (Vec<Row>, String) {
    let gift = &item.saved;
    let info = &gift.info;
    let mut rows = Vec::new();
    let mut below = gift.message.clone();
    if let Some(unique) = &info.unique {
        let owner = names
            .owner
            .clone()
            .or_else(|| Some(unique.owner_name.clone()).filter(|name| !name.is_empty()))
            .or_else(|| Some(unique.owner_address.clone()).filter(|name| !name.is_empty()));
        rows.extend(owner.map(|owner| Row::new(tr::lng_gift_unique_owner(), owner)));
        rows.extend(unique_rows(unique));
        below = original_details(unique, names);
    } else {
        // The owner sees the name also when it is hidden from others.
        let from = names.from.clone().unwrap_or_else(tr::lng_gift_from_hidden);
        let from_label = tr::lng_credits_box_history_entry_peer_in();
        if rights.is_channel {
            rows.push(Row::new(from_label, from));
            let to = tr::lng_credits_box_history_entry_peer();
            rows.push(Row::new(to, owner_name.to_owned()));
        } else if !is_from_self(item, rights) {
            rows.push(Row::new(from_label, from));
        }
        for (label, date) in [
            (tr::lng_gift_link_label_first_sale(), info.first_sale_date),
            (tr::lng_gift_link_label_last_sale(), info.last_sale_date),
            (tr::lng_gift_link_label_date(), gift.date),
        ] {
            if date > 0 {
                rows.push(Row::new(label, format_unix_datetime(date)));
            }
        }
        let mut value = Row::new(tr::lng_gift_link_label_value(), stars(info.stars));
        value.link = can_convert.then(|| {
            let text = tr::lng_gift_sell_small(gift.stars_converted);
            (text, Inside::Convert)
        });
        rows.push(value);
    }
    if info.limited_count > 0 && !gift.refunded {
        let amount = format_gift_price(i64::from(info.limited_count));
        rows.push(if info.unique.is_some() {
            let issued = info.limited_count - info.limited_left;
            let text = tr::lng_gift_unique_availability(issued, &amount);
            Row::new(tr::lng_gift_unique_availability_label(), text)
        } else if info.limited_left <= 0 {
            let text = tr::lng_gift_availability_none(&amount);
            Row::new(tr::lng_gift_availability(), text)
        } else {
            let text = tr::lng_gift_availability_left(info.limited_left, &amount);
            Row::new(tr::lng_gift_availability(), text)
        });
    }
    if info.unique.is_none() && gift.upgradable {
        let text = tr::lng_gift_unique_status_non();
        rows.push(Row::new(tr::lng_gift_unique_status(), text));
    }
    rows.extend(info.unique.as_ref().and_then(value_row));
    (rows, below)
}

/// Who gave the gift to whom before it became unique.
fn original_details(unique: &UniqueGift, names: &Names) -> String {
    let details = &unique.original_details;
    let Some(to) = names
        .details_to
        .as_deref()
        .filter(|_| details.recipient_id.0 != 0)
    else {
        return String::new();
    };
    let date = format_unix_date(details.date);
    let message = &details.message;
    match (&names.details_from, message.is_empty()) {
        (Some(from), true) => tr::lng_gift_unique_info_sender(from, to, &date),
        (Some(from), false) => tr::lng_gift_unique_info_sender_comment(from, to, &date, message),
        (None, true) => tr::lng_gift_unique_info_reciever(to, &date),
        (None, false) => tr::lng_gift_unique_info_reciever_comment(to, &date, message),
    }
}

/// Whole days left to turn the gift into Stars; `None` when that cannot be done
/// (`canConvert` of `GenericCreditsEntryBody`).
pub(super) fn convert_days(item: &ReceivedGiftItem, rights: &GiftRights, now: i64) -> Option<i64> {
    let gift = &item.saved;
    let last = i64::from(gift.date) + i64::from(rights.limits.convert_period);
    let left = last - now;
    let can = rights.transfer
        && gift.manage_id.is_some()
        && gift.stars_converted > 0
        && gift.info.unique.is_none()
        && gift.from_id.0 != 0
        && !gift.refunded
        && left > 0;
    can.then_some((left + 86_399) / 86_400)
}

/// The paragraph under the name of a regular gift.
fn about(item: &ReceivedGiftItem, rights: &GiftRights, can_convert: bool) -> String {
    let gift = &item.saved;
    let stars = gift.stars_converted;
    if gift.refunded {
        tr::lng_action_gift_refunded()
    } else if gift.stars_upgraded_by_sender > 0 {
        tr::lng_action_gift_got_upgradable_text()
    } else if gift.info.stars_to_upgrade > 0 && is_from_self(item, rights) {
        tr::lng_action_gift_self_about_unique()
    } else if gift.info.stars_to_upgrade > 0 && rights.is_channel {
        tr::lng_action_gift_channel_about_unique()
    } else if can_convert {
        if is_from_self(item, rights) {
            tr::lng_action_gift_self_about(stars)
        } else if rights.is_channel {
            tr::lng_action_gift_channel_about(stars)
        } else {
            tr::lng_action_gift_got_stars_text(stars)
        }
    } else {
        match (gift.hidden, rights.is_channel) {
            (false, true) => tr::lng_action_gift_can_remove_channel(),
            (false, false) => tr::lng_action_gift_can_remove_text(),
            (true, true) => tr::lng_action_gift_got_gift_channel(),
            (true, false) => tr::lng_action_gift_got_gift_text(),
        }
    }
}

/// The colours of a unique gift behind the top of its box, with the round corners of the box.
fn paint_backdrop(ui: &Ui, rect: Rect, unique: &UniqueGift) {
    const STEPS: u8 = 48;
    let center = rgb_to_color32(unique.backdrop.center_color);
    let edge = rgb_to_color32(unique.backdrop.edge_color);
    let round = st::box_radius.0.clamp(0, 32) as u8;
    let corners = CornerRadius {
        nw: round,
        ne: round,
        sw: 0,
        se: 0,
    };
    ui.painter().rect_filled(rect, corners, edge);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let middle = Pos2::new(rect.center().x, rect.top() + rect.height() * 0.42);
    // It ends before the round corners.
    let radius = rect.width() * 0.47;
    for step in (0..STEPS).rev() {
        let part = f32::from(step) / f32::from(STEPS);
        let color = center.lerp_to_gamma(edge, part);
        painter.circle_filled(middle, radius * (part + 1.0 / f32::from(STEPS)), color);
    }
}

/// The picture over a box, for a unique gift on its backdrop (`AddUniqueGiftCover`). Returns where
/// the button of the menu was clicked.
fn cover(
    ui: &mut Ui,
    item: &ReceivedGiftItem,
    lines: (&str, &str),
    has_menu: bool,
    colors: &dyn Colors,
) -> Option<Pos2> {
    const STICKER: f32 = 120.0;
    let (title, about) = lines;
    let unique = unique_of(item);
    let width = ui.available_width();
    let height = if about.is_empty() { 186.0 } else { 208.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let (ink, faint) = if let Some(unique) = unique {
        paint_backdrop(ui, rect, unique);
        (Color32::WHITE, rgb_to_color32(unique.backdrop.text_color))
    } else {
        (
            colors.color("windowBoldFg"),
            colors.color("windowSubTextFg"),
        )
    };
    let at = Pos2::new(rect.center().x - STICKER / 2.0, rect.top() + 20.0);
    let place = Rect::from_min_size(at, Vec2::splat(STICKER));
    let painter = ui.painter().clone();
    paint_gift_sticker(ui, &painter, place, item.saved.info.sticker_document_id.0);
    let room = width - 2.0 * ROW_PADDING;
    let mut y = place.bottom() + 12.0;
    let big = FontId::new(18.0, tg_ui::fonts::family_semibold());
    let small = font_id_from_style(st::normal_font);
    for (line, font, color) in [(title, big, ink), (about, small, faint)] {
        if line.is_empty() {
            continue;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(line.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        let size = galley.size();
        let at = Pos2::new(rect.center().x - size.x / 2.0, y);
        painter.galley(at, galley, color);
        y += size.y + 6.0;
        let said = Rect::from_min_size(at, size);
        let resp = ui.interact(said, ui.scope_id().with(("cover", line)), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, line));
    }
    if !has_menu {
        return None;
    }
    let spot = Rect::from_center_size(rect.right_top() + Vec2::new(-26.0, 26.0), Vec2::splat(34.0));
    let resp = ui
        .interact(spot, ui.scope_id().with("gift_box_menu"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let said = tr::lng_sr_profile_menu();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &said));
    if resp.hovered() {
        painter.circle_filled(spot.center(), 17.0, Color32::from_black_alpha(24));
    }
    for step in [-5.0, 0.0, 5.0] {
        painter.circle_filled(spot.center() + Vec2::new(0.0, step), 1.6, ink);
    }
    resp.clicked().then(|| spot.left_bottom())
}

fn error_line(ui: &mut Ui, error: Option<&str>, colors: &dyn Colors) {
    if let Some(error) = error {
        ui.add_space(4.0);
        text(ui, error, "boxTextFgError", true, colors);
    }
}

/// A title and what it means (`infoRow`, `MakeFeatureListEntry`).
pub(super) fn feature(
    ui: &mut Ui,
    icon: tg_ui::tg_style::Icon,
    title: &str,
    about: &str,
    colors: &dyn Colors,
) {
    let ink = colors.color("windowBoldFg");
    let faint = colors.color("windowSubTextFg");
    let left = ROW_PADDING + 40.0;
    let room = ui.available_width() - left - ROW_PADDING;
    let bold = font_id_from_style(st::semibold_font);
    let normal = font_id_from_style(st::normal_font);
    let title_text = ui.painter().layout(title.to_owned(), bold, ink, room);
    let about_text = ui.painter().layout(about.to_owned(), normal, faint, room);
    let height = title_text.size().y + about_text.size().y + 14.0;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let said = format!("{title}. {about}");
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
    let corner = Pos2::new(rect.left() + ROW_PADDING, rect.top() + 6.0);
    let place = Rect::from_min_size(corner, Vec2::splat(24.0));
    let resolver = tg_ui::tg_style::DefaultPaletteResolver;
    let color = Some(colors.color("windowActiveTextFg"));
    tg_ui::icons::paint_style_icon(ui.painter(), place, icon, &resolver, color);
    let at = Pos2::new(rect.left() + left, rect.top() + 4.0);
    let below = at + Vec2::new(0.0, title_text.size().y + 2.0);
    ui.painter().galley(at, title_text, ink);
    ui.painter().galley(below, about_text, faint);
}

impl PeerGifts {
    /// Draws the box on top and does what was clicked in it.
    pub(super) fn show_boxes(
        &mut self,
        ctx: &Context,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let Some(mut top) = self.boxes.pop() else {
            return;
        };
        let (busy, number) = (top.busy.is_some(), top.number);
        let error = top.error.clone();
        let error = error.as_deref();
        let frame = Frame { number, busy };
        let card = |title: &str, buttons, wide, ready| frame.card(title, buttons, wide, ready);
        let click = match &mut top.kind {
            GiftBoxKind::Detail(item) => {
                // What was changed meanwhile is shown.
                if let Some(now) = self.pager.find(item.saved.list_key()) {
                    *item = now.clone();
                }
                let item = item.clone();
                self.show_detail(ctx, top, &item, backend, colors, events);
                return;
            }
            GiftBoxKind::Ask(question) => {
                let (title, asks, button) = self.question(question, backend);
                let buttons = vec![button, cancel()];
                card(&title, buttons, false, true).show(
                    ctx,
                    colors,
                    |_| {},
                    |ui| {
                        text(ui, &asks, "boxTextFg", false, colors);
                        error_line(ui, error, colors);
                    },
                )
            }
            GiftBoxKind::Recipient {
                item,
                query,
                search,
                as_theme,
            } => {
                let as_theme = *as_theme;
                let title = if as_theme {
                    tr::lng_gift_transfer_choose()
                } else {
                    tr::lng_gift_transfer_title(&item.title)
                };
                let chosen = std::cell::Cell::new(None);
                let own = self.of.map(|(_, owner)| owner);
                // `Controller::createRow`.
                let mut people = backend.contacts();
                people.retain(|p| p.kind == InfoPeerKind::User && Some(p.id) != own);
                let wanted = query.trim().to_lowercase();
                people.retain(|p| title_or_username_matches(p, &wanted));
                let found = search.people(ctx, backend, &wanted);
                // Who is no contact stands below, once.
                for other in found {
                    let is_new = !people.iter().any(|p| p.id == other.id);
                    if is_new && other.kind == InfoPeerKind::User && Some(other.id) != own {
                        people.push(other.clone());
                    }
                }
                let is_loading =
                    backend.contacts_loading() || (!wanted.is_empty() && search.is_loading());
                let query = std::cell::RefCell::new(query);
                let click = card(&title, vec![cancel()], false, true).show(
                    ctx,
                    colors,
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(ROW_PADDING);
                            let width = ui.available_width() - ROW_PADDING;
                            let hint = tr::lng_participant_filter();
                            let style = InputFieldStyle::rounded_search(colors);
                            let mut query = query.borrow_mut();
                            InputField::single_line("gift_recipient", &mut query, &hint, style)
                                .main_field()
                                .width(width)
                                .show(ui);
                        });
                        ui.add_space(8.0);
                    },
                    |ui| {
                        if people.is_empty() {
                            let note = if is_loading {
                                tr::lng_contacts_loading()
                            } else {
                                tr::lng_contacts_not_found()
                            };
                            ui.add_space(24.0);
                            text(ui, &note, "windowSubTextFg", true, colors);
                            ui.add_space(24.0);
                        }
                        let row = (st::peer_list_box_item.height.0 as f32).min(54.0);
                        for person in &people {
                            let size = Vec2::new(ui.available_width(), row);
                            let next = Rect::from_min_size(ui.cursor().min, size);
                            if !ui.is_rect_visible(next) {
                                ui.allocate_exact_size(size, Sense::hover());
                            } else if peer_row(ui, person, None, colors) {
                                chosen.set(Some(person.id));
                            }
                        }
                    },
                );
                // By the number: two people can have one name.
                let chosen = chosen.take();
                let to = people.into_iter().find(|p| Some(p.id) == chosen);
                if let Some(to) = to {
                    let item = item.clone();
                    if as_theme {
                        self.set_theme(&item, to.id, backend);
                        return;
                    }
                    self.boxes.push(top);
                    self.open(GiftBoxKind::transfer(item, to));
                    return;
                }
                click.map(|_| BACK.to_owned())
            }
            GiftBoxKind::Transfer(b) => {
                if let Some(cost) = b.load.take(&*backend) {
                    b.cost = Some(cost);
                }
                if b.cost.is_none() && b.load.refused.is_none() {
                    let (gift, to) = (b.item.saved.clone(), b.to.id);
                    let ask = move |gifts: &mut dyn tg_app_core::info::peer_gifts::ProfileGifts| {
                        gifts.transfer_cost(&gift, to)
                    };
                    b.load.ask(ctx, backend, ask);
                }
                show_transfer(ctx, b, error, frame, colors)
            }
            GiftBoxKind::Sell(b) => show_sell(ctx, b, error, backend, frame, colors),
            GiftBoxKind::Upgrade(b) => {
                if let Some(terms) = b.load.take(&*backend) {
                    b.terms = Some(terms);
                }
                let is_old = |terms: UpgradeTerms| {
                    terms
                        .cheaper_at
                        .is_some_and(|at| i64::from(at) <= now_unix())
                };
                if !busy && b.terms.is_some_and(is_old) {
                    b.terms = None;
                }
                if b.terms.is_none() && b.load.refused.is_none() {
                    let gift = b.item.saved.clone();
                    let owner = self.of.map(|(_, owner)| owner);
                    let owner = owner.filter(|_| b.gifted.is_some());
                    let ask = move |gifts: &mut dyn tg_app_core::info::peer_gifts::ProfileGifts| {
                        match owner {
                            Some(owner) => gifts.gifted_upgrade_terms(owner, &gift),
                            None => gifts.upgrade_terms(&gift),
                        }
                    };
                    b.load.ask(ctx, backend, ask);
                }
                show_upgrade(ctx, b, error, &self.rights, frame, colors)
            }
            GiftBoxKind::Wear(item) => {
                let start = BoxButton::default_btn("wear", tr::lng_gift_wear_start());
                let channel = self.rights.is_channel;
                card("", vec![start], true, true).show(
                    ctx,
                    colors,
                    |_| {},
                    |ui| {
                        let title = tr::lng_gift_wear_title(&item.title);
                        let about = tr::lng_gift_wear_about();
                        cover(ui, item, (&title, &about), false, colors);
                        ui.add_space(10.0);
                        wear_features(ui, channel, colors);
                        error_line(ui, error, colors);
                    },
                )
            }
            GiftBoxKind::TooMany { pinned, chosen, .. } => {
                let owner = self.of.map_or(PeerId::ZERO, |(_, owner)| owner);
                let title = tr::lng_gift_many_pinned_title();
                let unpin = tr::lng_context_unpin_from_top();
                let buttons = vec![BoxButton::default_btn("unpin", unpin), cancel()];
                card(&title, buttons, false, chosen.is_some()).show(
                    ctx,
                    colors,
                    |_| {},
                    |ui| {
                        let about = tr::lng_gift_many_pinned_choose();
                        text(ui, &about, "windowSubTextFg", false, colors);
                        ui.add_space(8.0);
                        let now = *chosen;
                        let is_chosen = |gift: &SavedStarGift| now == Some(gift.list_key());
                        if let Some((key, _)) =
                            gift_grid(ui, owner, pinned, Some(&is_chosen), colors)
                        {
                            *chosen = (now != Some(key)).then_some(key);
                        }
                        error_line(ui, error, colors);
                    },
                )
            }
            GiftBoxKind::Name(b) => show_name(ctx, b, error, frame, colors),
            GiftBoxKind::Fill(b) => {
                let owner = self.of.map_or(PeerId::ZERO, |(_, owner)| owner);
                b.pager.poll(&*backend);
                show_fill(ctx, b, error, owner, backend, frame, colors)
            }
        };
        self.boxes.push(top);
        match click.as_deref() {
            None => {}
            Some(BACK | "cancel") => {
                // What is on its way is told when it is there.
                self.boxes.pop();
            }
            Some(_) => self.submit(backend, events),
        }
    }

    /// The title, the text and the button of a question.
    fn question(
        &self,
        question: &Question,
        backend: &dyn InfoBackend,
    ) -> (String, String, BoxButton) {
        match question {
            Question::Convert(item) => {
                let stars = item.saved.stars_converted;
                let days = convert_days(item, &self.rights, now_unix()).unwrap_or(0);
                let sure = if self.rights.is_channel {
                    let channel = name_of(backend, tg_data::PeerId(self.owner().0));
                    let channel = bold(&channel.unwrap_or_default());
                    tr::lng_gift_convert_sure_confirm_channel(stars, &channel)
                } else {
                    let from = name_of(backend, item.saved.from_id);
                    let from = from.unwrap_or_else(tr::lng_gift_from_hidden);
                    tr::lng_gift_convert_sure_confirm(stars, &bold(short(&from)))
                };
                let text = format!(
                    "{sure}\n\n{}\n\n{}",
                    tr::lng_gift_convert_sure_limit(days),
                    tr::lng_gift_convert_sure_caution()
                );
                let button = BoxButton::default_btn("convert", tr::lng_gift_convert_sure());
                (tr::lng_gift_convert_sure_title(), text, button)
            }
            Question::Delete(_) => (
                tr::lng_gift_menu_delete(),
                tr::lng_gift_delete_sure_text(),
                BoxButton::attention("delete", tr::lng_box_delete()),
            ),
            Question::Unlist(item) => (
                tr::lng_gift_sell_unlist_title(&item.title),
                tr::lng_gift_sell_unlist_sure(),
                BoxButton::default_btn("unlist", tr::lng_gift_transfer_unlist()),
            ),
            Question::DeleteCollection(_) => (
                String::new(),
                tr::lng_gift_collection_delete_sure(),
                BoxButton::attention("delete", tr::lng_gift_collection_delete_button()),
            ),
        }
    }

    /// `GenericCreditsEntryBox` of a gift.
    fn show_detail(
        &mut self,
        ctx: &Context,
        top: GiftBox,
        item: &ReceivedGiftItem,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let rights = self.rights;
        let gift = &item.saved;
        let manages = rights.manage && gift.manage_id.is_some();
        let can_toggle = self.can_toggle(item);
        let days = convert_days(item, &rights, now_unix());
        let can_upgrade = manages && gift.upgradable && gift.info.unique.is_none();
        let can_gift_upgrade = !rights.manage
            && gift.info.unique.is_none()
            && !gift.gift_prepay_upgrade_hash.is_empty();
        let price = unique_of(item).filter(|_| self.buys(item)).map(|unique| {
            if unique.only_accept_ton || unique.stars_for_resale <= 0 {
                grams(unique.nano_ton_for_resale)
            } else {
                stars(unique.stars_for_resale)
            }
        });
        let label = if let Some(price) = &price {
            tr::lng_gift_buy_resale_button(price)
        } else if can_gift_upgrade {
            tr::lng_gift_unique_gift_upgrade()
        } else if can_upgrade && gift.stars_upgraded_by_sender > 0 {
            tr::lng_gift_upgrade_free()
        } else if can_upgrade {
            tr::lng_gift_unique_upgrade()
        } else if can_toggle && gift.hidden && rights.is_channel {
            tr::lng_gift_show_on_channel()
        } else if can_toggle && gift.hidden {
            tr::lng_gift_show_on_page()
        } else {
            tr::lng_box_ok()
        };
        let names = Names::of(item, &*backend);
        let owner = name_of(&*backend, tg_data::PeerId(self.owner().0)).unwrap_or_default();
        let (rows, below) = detail_rows(item, &rights, &names, &owner, days.is_some());
        let title = if gift.info.unique.is_some() || gift.gift_num > 0 {
            item.title.clone()
        } else if !manages {
            tr::lng_gift_link_label_gift()
        } else if is_from_self(item, &rights) {
            tr::lng_action_gift_self_subtitle()
        } else {
            tr::lng_credits_box_history_entry_gift_name()
        };
        // `AttachGiftSenderBadge`.
        let sender = match (&gift.info.unique, &names.from) {
            (Some(unique), Some(from)) if rights.is_self => {
                let date = format_unix_date(gift.date);
                let from_self = gift.from_id.0 == self.owner().0;
                match (from_self, unique.crafted) {
                    (true, true) => tr::lng_gift_unique_crafter_you(&date),
                    (true, false) => tr::lng_gift_unique_sender_you(&date),
                    (false, _) => tr::lng_gift_unique_sender(short(from), &date),
                }
            }
            _ => String::new(),
        };
        let hint = manages.then(|| visibility_hint(item, &rights));
        let toggle = (can_toggle && (!gift.hidden || can_upgrade)).then(|| {
            // The arrow is a drawn one in C++.
            if gift.hidden {
                tr::lng_gift_visible_show_arrow("›")
            } else {
                tr::lng_gift_visible_hide_arrow("›")
            }
        });
        let has_menu = !self.gift_menu(item, true).is_empty();
        let inside = std::cell::Cell::new(None);
        let error = top.error.clone();
        let card = Card {
            number: top.number,
            title: String::new(),
            buttons: vec![BoxButton::default_btn("main", label)],
            wide: true,
            ready: true,
            busy: top.busy.is_some(),
        };
        let click = card.show(
            ctx,
            colors,
            |_| {},
            |ui| {
                if let Some(at) = cover(ui, item, (&title, &sender), has_menu, colors) {
                    inside.set(Some(Inside::Menu(at)));
                }
                if gift.info.unique.is_none() && manages {
                    let color = if gift.refunded {
                        "boxTextFgError"
                    } else {
                        "boxTextFg"
                    };
                    text(
                        ui,
                        &about(item, &rights, days.is_some()),
                        color,
                        true,
                        colors,
                    );
                }
                ui.add_space(12.0);
                if let Some(clicked) = table(ui, &rows, &below, colors) {
                    inside.set(Some(clicked));
                }
                ui.add_space(12.0);
                if let Some(hint) = &hint {
                    text(ui, hint, "windowSubTextFg", true, colors);
                }
                if let Some(toggle) = &toggle {
                    let link = ui.vertical_centered(|ui| {
                        let style = LinkButtonStyle::default_link(colors);
                        LinkButton::new(toggle, style).show(ui).clicked()
                    });
                    if link.inner {
                        inside.set(Some(Inside::ToggleHidden));
                    }
                }
                error_line(ui, error.as_deref(), colors);
            },
        );
        self.boxes.push(top);
        match inside.take() {
            Some(Inside::Menu(at)) => self.open_box_menu(ctx, at, colors),
            Some(Inside::Convert) => {
                self.open(GiftBoxKind::Ask(Question::Convert(item.clone())));
            }
            Some(Inside::ToggleHidden) => self.hide(item, !gift.hidden, true, backend),
            None => match click.as_deref() {
                Some("main") if price.is_some() => {
                    self.boxes.pop();
                    events.extend(open_deal(item));
                }
                Some("main") if can_gift_upgrade => {
                    let mut upgrade = UpgradeBox::new(item.clone(), &rights);
                    upgrade.gifted = Some((short(&owner).to_owned(), rights.is_channel));
                    self.open(GiftBoxKind::Upgrade(upgrade));
                }
                Some("main") if can_upgrade => {
                    let upgrade = UpgradeBox::new(item.clone(), &rights);
                    self.open(GiftBoxKind::Upgrade(upgrade));
                }
                Some("main") if can_toggle && gift.hidden => {
                    self.hide(item, false, true, backend);
                }
                Some(_) => {
                    self.boxes.pop();
                }
                None => {}
            },
        }
    }

    /// `SendPeerThemeChangeRequest`, and the chat is shown with its new look.
    fn set_theme(&mut self, item: &ReceivedGiftItem, peer: PeerId, backend: &mut dyn InfoBackend) {
        let Some(slug) = unique_of(item).map(|unique| unique.slug.clone()) else {
            return;
        };
        self.ask(
            backend,
            (Some(item.saved.list_key()), false, false),
            move |gifts| gifts.set_gift_theme(peer, &slug),
            move |_, (), _| vec![InfoWrapEvent::OpenHistory(peer)],
        );
    }

    /// Does what the main button of the top box says.
    fn submit(&mut self, backend: &mut dyn InfoBackend, events: &mut Vec<InfoWrapEvent>) {
        let owner = self.owner();
        let Some(top) = self.boxes.last_mut() else {
            return;
        };
        match &mut top.kind {
            GiftBoxKind::Detail(_) | GiftBoxKind::Recipient { .. } => {}
            GiftBoxKind::Ask(Question::Convert(item)) => {
                let (item, in_channel) = (item.clone(), self.rights.is_channel);
                let (key, stars) = (item.saved.list_key(), item.saved.stars_converted);
                self.ask(
                    backend,
                    (Some(key), false, true),
                    move |gifts| gifts.convert_gift(&item.saved),
                    move |page, (), _| {
                        page.gone(key);
                        let text = if in_channel {
                            tr::lng_gift_channel_got(stars)
                        } else {
                            tr::lng_gift_got_stars(stars)
                        };
                        vec![told(&text)]
                    },
                );
            }
            GiftBoxKind::Ask(Question::Delete(item)) => {
                let (key, gift) = (item.saved.list_key(), item.saved.clone());
                self.ask(
                    backend,
                    (Some(key), false, true),
                    move |gifts| gifts.delete_gift(&gift),
                    move |page, (), _| {
                        page.gone(key);
                        vec![told(&tr::lng_gift_deleted())]
                    },
                );
            }
            GiftBoxKind::Ask(Question::Unlist(item)) => {
                let item = item.clone();
                self.set_price(&item, CreditsAmount::stars(0), backend);
            }
            GiftBoxKind::Ask(Question::DeleteCollection(id)) => {
                let id = *id;
                self.ask(
                    backend,
                    (None, false, true),
                    move |gifts| gifts.delete_gift_collection(owner, id),
                    move |page, (), _| {
                        page.collection_deleted(id);
                        Vec::new()
                    },
                );
            }
            GiftBoxKind::Transfer(b) => {
                let Some(cost) = b.cost else {
                    return;
                };
                let (item, to) = (b.item.clone(), b.to.id);
                let (key, name) = (item.saved.list_key(), item.title.clone());
                let recipient = short(&b.to.title).to_owned();
                let opens_chat = self.rights.is_self;
                self.ask(
                    backend,
                    (Some(key), true, true),
                    move |gifts| gifts.transfer_gift(&item.saved, to, cost),
                    move |page, (), was_open| {
                        page.gone(key);
                        let title = tr::lng_gift_transferred_title();
                        let about = tr::lng_gift_transferred_about(&name, &recipient);
                        let mut events = vec![told(&format!("{title}\n{about}"))];
                        if was_open && opens_chat {
                            events.push(InfoWrapEvent::OpenHistory(to));
                        }
                        events
                    },
                );
            }
            GiftBoxKind::Sell(b) => {
                let Some(price) = b.price() else {
                    b.bad = true;
                    return;
                };
                let item = b.item.clone();
                self.set_price(&item, price, backend);
            }
            GiftBoxKind::Upgrade(b) => {
                let Some(terms) = b.terms else {
                    return;
                };
                let (gift, keep) = (b.item.saved.clone(), b.keep);
                let key = gift.list_key();
                if let Some((name, is_channel)) = b.gifted.clone() {
                    let GiftCost::Stars(price) = terms.cost else {
                        return;
                    };
                    self.ask(
                        backend,
                        (Some(key), true, true),
                        move |gifts| gifts.gift_upgrade(owner, &gift, price),
                        move |page, (), _| {
                            page.boxes.retain(|b| b.kind.gift() != Some(key));
                            page.reload();
                            // `ShowUpgradeGiftedToast`.
                            let title = tr::lng_gift_upgrade_gifted_title();
                            let about = if is_channel {
                                tr::lng_gift_upgrade_gifted_about_channel(&name)
                            } else {
                                tr::lng_gift_upgrade_gifted_about(&name)
                            };
                            vec![told(&format!("{title}\n{about}"))]
                        },
                    );
                    return;
                }
                self.ask(
                    backend,
                    (Some(key), true, true),
                    move |gifts| gifts.upgrade_gift(&gift, keep, terms.cost),
                    move |page, name, _| {
                        page.upgraded(key);
                        let title = tr::lng_gift_upgraded_title();
                        let about = name.map(|name| tr::lng_gift_upgraded_about(&name));
                        vec![told(&match about {
                            Some(about) => format!("{title}\n{about}"),
                            None => title,
                        })]
                    },
                );
            }
            GiftBoxKind::Wear(item) => {
                let item = item.clone();
                if self.rights.is_self && !self.rights.premium {
                    let link = tr::lng_send_as_premium_required_link();
                    events.push(told(&tr::lng_gift_wear_subscribe(&link)));
                    return;
                }
                self.wear(&item, true, true, backend);
            }
            GiftBoxKind::TooMany {
                item,
                pinned,
                chosen,
            } => {
                let old = pinned.iter().find(|g| Some(g.saved.list_key()) == *chosen);
                if let Some(old) = old.cloned() {
                    let item = item.clone();
                    self.pin(&item, Some(old), backend);
                }
            }
            GiftBoxKind::Name(b) => {
                let title = b.title.trim().to_owned();
                if title.is_empty() || title.chars().count() > COLLECTION_NAME_LIMIT {
                    b.bad = true;
                    return;
                }
                let gifts: Vec<_> = b.gift.iter().map(|item| item.saved.clone()).collect();
                let id = b.id;
                self.ask(
                    backend,
                    (None, false, true),
                    move |server| match id {
                        Some(id) => {
                            server.change_gift_collection(owner, id, Some(&title), &[], &[])
                        }
                        None => server.create_gift_collection(owner, &title, &gifts),
                    },
                    move |page, collection, _| {
                        let new = collection.id;
                        page.collection_changed(collection);
                        if id.is_none() {
                            page.show_collection(Some(new));
                        }
                        Vec::new()
                    },
                );
            }
            GiftBoxKind::Fill(b) => {
                let (id, add, remove) = (b.id, b.added.clone(), b.removed.clone());
                if add.is_empty() && remove.is_empty() {
                    self.boxes.pop();
                    return;
                }
                self.ask(
                    backend,
                    (None, false, true),
                    move |gifts| gifts.change_gift_collection(owner, id, None, &add, &remove),
                    move |page, collection, _| {
                        page.collection_changed(collection);
                        page.show_collection(Some(id));
                        page.reload();
                        Vec::new()
                    },
                );
            }
        }
    }
}

fn told(text: &str) -> InfoWrapEvent {
    InfoWrapEvent::Toast(text.replace("**", ""))
}

/// Who sees the gift, and whose name.
fn visibility_hint(item: &ReceivedGiftItem, rights: &GiftRights) -> String {
    let gift = &item.saved;
    let mut hint = match (gift.hidden, rights.is_channel) {
        (true, true) => tr::lng_gift_hidden_hint_channel(),
        (true, false) if gift.info.unique.is_some() => tr::lng_gift_hidden_unique(),
        (true, false) => tr::lng_gift_hidden_hint(),
        (false, true) => tr::lng_gift_visible_hint_channel(),
        (false, false) => tr::lng_gift_visible_hint(),
    };
    if gift.anonymous && gift.from_id.0 != 0 && gift.info.unique.is_none() {
        hint.push_str("\n\n");
        hint.push_str(&if rights.is_channel {
            tr::lng_gift_anonymous_hint_channel()
        } else {
            tr::lng_gift_anonymous_hint()
        });
    }
    hint
}

fn wear_features(ui: &mut Ui, channel: bool, colors: &dyn Colors) {
    let either = |yes: fn() -> String, no: fn() -> String| if channel { yes() } else { no() };
    let about = either(
        tr::lng_gift_wear_badge_about_channel,
        tr::lng_gift_wear_badge_about,
    );
    let title = tr::lng_gift_wear_badge_title();
    feature(ui, st::menu_icon_unique, &title, &about, colors);
    let about = either(
        tr::lng_gift_wear_design_about_channel,
        tr::lng_gift_wear_design_about,
    );
    let title = tr::lng_gift_wear_design_title();
    feature(ui, st::menu_icon_unique_profile, &title, &about, colors);
    let about = either(
        tr::lng_gift_wear_proof_about_channel,
        tr::lng_gift_wear_proof_about,
    );
    let title = tr::lng_gift_wear_proof_title();
    feature(ui, st::menu_icon_factcheck, &title, &about, colors);
}

/// What all frames of one box have.
#[derive(Clone, Copy)]
struct Frame {
    number: u64,
    busy: bool,
}

impl Frame {
    /// `wide`: the main button takes the whole width; `ready`: it can be clicked.
    fn card(self, title: &str, buttons: Vec<BoxButton>, wide: bool, ready: bool) -> Card {
        Card {
            number: self.number,
            title: title.to_owned(),
            buttons,
            wide,
            ready,
            busy: self.busy,
        }
    }
}

/// A line in the place of a price that is not here.
fn price_note<T: Send + 'static>(
    ui: &mut Ui,
    load: &ListLoad<T>,
    is_here: bool,
    colors: &dyn Colors,
) {
    if is_here {
        return;
    }
    if let Some(raw) = &load.refused {
        let refused = user_error::gift_refused(raw);
        text(ui, &refused, "boxTextFgError", true, colors);
    } else {
        if load.has_failed() {
            let failed = user_error::no_answer_text();
            text(ui, &failed, "boxTextFgError", true, colors);
        }
        let size = Vec2::new(ui.available_width(), 36.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        paint_waiting(ui, rect.center(), colors);
    }
}

/// `ShowTransferToBox`. The price is the one of the payment form: without it nothing can be clicked.
fn show_transfer(
    ctx: &Context,
    b: &TransferBox,
    error: Option<&str>,
    frame: Frame,
    colors: &dyn Colors,
) -> Option<String> {
    let name = bold(&b.item.title);
    let to = bold(short(&b.to.title));
    let (asks, label) = match b.cost {
        Some(GiftCost::Stars(price)) => (
            tr::lng_gift_transfer_sure_for(
                &name,
                &to,
                &bold(&tr::lng_action_gift_for_stars(price)),
            ),
            tr::lng_gift_transfer_button_for(&stars(price)),
        ),
        _ => (
            tr::lng_gift_transfer_sure(&name, &to),
            tr::lng_gift_transfer_button(),
        ),
    };
    let buttons = vec![BoxButton::default_btn("transfer", label), cancel()];
    frame.card("", buttons, false, b.cost.is_some()).show(
        ctx,
        colors,
        |_| {},
        |ui| {
            cover(ui, &b.item, (&b.item.title, ""), false, colors);
            ui.add_space(8.0);
            // Who gets it, with the picture and the user name: the name alone can be somebody else's.
            let mut person = b.to.clone();
            if let Some(username) = b.to.primary_username() {
                person.status = format!("@{username}");
            }
            ui.horizontal(|ui| {
                ui.add_space(ROW_PADDING - 6.0);
                ui.set_width(ui.available_width() - ROW_PADDING);
                ui.visuals_mut().disabled_alpha = 1.0;
                ui.disable();
                peer_row(ui, &person, None, colors);
            });
            ui.add_space(4.0);
            text(ui, &asks, "boxTextFg", false, colors);
            price_note(ui, &b.load, b.cost.is_some(), colors);
            error_line(ui, error, colors);
            if let Some(unique) = unique_of(&b.item) {
                ui.add_space(10.0);
                let mut rows = unique_rows(unique);
                rows.extend(value_row(unique));
                table(ui, &rows, "", colors);
            }
            ui.add_space(8.0);
        },
    )
}

/// `UpgradeBox`.
fn show_upgrade(
    ctx: &Context,
    b: &mut UpgradeBox,
    error: Option<&str>,
    rights: &GiftRights,
    frame: Frame,
    colors: &dyn Colors,
) -> Option<String> {
    let label = match b.terms.map(|terms| terms.cost) {
        Some(GiftCost::Stars(price)) => tr::lng_gift_upgrade_button(&stars(price)),
        Some(GiftCost::Free) | None => tr::lng_gift_upgrade_confirm(),
    };
    let buttons = vec![BoxButton::default_btn("upgrade", label)];
    let gift = &b.item.saved;
    let from_self = is_from_self(&b.item, rights);
    let has_message = !gift.message.is_empty();
    let keep_label = if !from_self && !gift.anonymous && has_message {
        tr::lng_gift_upgrade_add_comment()
    } else if !from_self && !gift.anonymous {
        tr::lng_gift_upgrade_add_sender()
    } else if from_self && has_message {
        tr::lng_gift_upgrade_add_my_comment()
    } else {
        tr::lng_gift_upgrade_add_my()
    };
    let left = b.terms.and_then(|terms| terms.cheaper_at);
    let left = left.map(|at| i64::from(at) - now_unix()).filter(|s| *s > 0);
    if left.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
    let gifted = b.gifted.clone();
    let (item, keep) = (&b.item, &mut b.keep);
    frame.card("", buttons, true, b.terms.is_some()).show(
        ctx,
        colors,
        |_| {},
        |ui| {
            let title = tr::lng_gift_upgrade_title();
            cover(ui, item, (&title, ""), false, colors);
            // What the owner can do then.
            let [about, unique, transferable, tradable] = match &gifted {
                None => [
                    tr::lng_gift_upgrade_about(),
                    tr::lng_gift_upgrade_unique_about(),
                    tr::lng_gift_upgrade_transferable_about(),
                    tr::lng_gift_upgrade_tradable_about(),
                ],
                Some((name, false)) => [
                    tr::lng_gift_upgrade_preview_about(name),
                    tr::lng_gift_upgrade_unique_about_user(name),
                    tr::lng_gift_upgrade_transferable_about_user(name),
                    tr::lng_gift_upgrade_tradable_about_user(name),
                ],
                Some((name, true)) => [
                    tr::lng_gift_upgrade_preview_about_channel(name),
                    tr::lng_gift_upgrade_unique_about_channel(name),
                    tr::lng_gift_upgrade_transferable_about_channel(name),
                    tr::lng_gift_upgrade_tradable_about_channel(name),
                ],
            };
            text(ui, &about, "windowSubTextFg", true, colors);
            ui.add_space(8.0);
            let title = tr::lng_gift_upgrade_unique_title();
            feature(ui, st::menu_icon_unique, &title, &unique, colors);
            let title = tr::lng_gift_upgrade_transferable_title();
            feature(ui, st::menu_icon_replace, &title, &transferable, colors);
            let title = tr::lng_gift_upgrade_tradable_title();
            feature(ui, st::menu_icon_tradable, &title, &tradable, colors);
            ui.add_space(8.0);
            if gifted.is_none() {
                let (check, mark) = check_styles(colors);
                ui.vertical_centered(|ui| {
                    Checkbox::new(keep, &keep_label, check, mark).show(ui);
                });
            }
            price_note(ui, &b.load, b.terms.is_some(), colors);
            if let Some(left) = left {
                let (hours, minutes, seconds) = (left / 3600, left % 3600 / 60, left % 60);
                let time = if hours > 0 {
                    format!("{hours}:{minutes:02}:{seconds:02}")
                } else {
                    format!("{minutes:02}:{seconds:02}")
                };
                let note = tr::lng_gift_upgrade_decreases(&time);
                text(ui, &note, "windowSubTextFg", true, colors);
            }
            error_line(ui, error, colors);
        },
    )
}

fn show_sell(
    ctx: &Context,
    b: &mut SellBox,
    error: Option<&str>,
    backend: &mut dyn InfoBackend,
    frame: Frame,
    colors: &dyn Colors,
) -> Option<String> {
    if let Some(load) = &mut b.floor {
        let title = unique_of(&b.item).map(|unique| unique.title.clone());
        let title = title.unwrap_or_default();
        load.ask(ctx, backend, move |gifts| gifts.gift_floor_price(&title));
        if let Some(price) = load.take(&*backend) {
            if price > 0 {
                b.stars = price.to_string();
            }
            b.floor = None;
        }
    }
    let listed = unique_of(&b.item).is_some_and(UniqueGift::is_for_resale);
    let title = if b.only_ton {
        tr::lng_gift_sell_title_ton()
    } else {
        tr::lng_gift_sell_title()
    };
    let label = if listed {
        tr::lng_gift_sell_update()
    } else {
        tr::lng_gift_sell_put()
    };
    let buttons = vec![BoxButton::default_btn("sell", label)];
    frame.card(&title, buttons, true, true).show(
        ctx,
        colors,
        |_| {},
        |ui| {
            let (note, is_error) = b.note();
            ui.horizontal(|ui| {
                ui.add_space(ROW_PADDING);
                let width = ui.available_width() - ROW_PADDING;
                let (id, value) = if b.only_ton {
                    ("gift_price_grams", &mut b.grams)
                } else {
                    ("gift_price_stars", &mut b.stars)
                };
                let field = InputField::single_line(
                    id,
                    value,
                    &title,
                    InputFieldStyle::default_input(colors),
                );
                let field = field.main_field().error(is_error).width(width);
                if field.show(ui).changed() {
                    b.floor = None;
                    b.bad = false;
                }
            });
            ui.add_space(8.0);
            let color = if is_error {
                "boxTextFgError"
            } else {
                "windowSubTextFg"
            };
            text(ui, &note, color, false, colors);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(ROW_PADDING);
                let (check, mark) = check_styles(colors);
                let only = tr::lng_gift_sell_only_ton();
                Checkbox::new(&mut b.only_ton, &only, check, mark).show(ui);
            });
            ui.add_space(6.0);
            let about = tr::lng_gift_sell_only_ton_about();
            text(ui, &about, "windowSubTextFg", false, colors);
            error_line(ui, error, colors);
        },
    )
}

fn show_name(
    ctx: &Context,
    b: &mut NameBox,
    error: Option<&str>,
    frame: Frame,
    colors: &dyn Colors,
) -> Option<String> {
    let is_new = b.id.is_none();
    let (title, label) = if is_new {
        let label = tr::lng_gift_collection_new_create();
        (tr::lng_gift_collection_new_title(), label)
    } else {
        (tr::lng_gift_collection_edit(), tr::lng_settings_save())
    };
    let buttons = vec![BoxButton::default_btn("save", label), cancel()];
    frame.card(&title, buttons, false, true).show(
        ctx,
        colors,
        |_| {},
        |ui| {
            if is_new {
                let about = tr::lng_gift_collection_new_text();
                text(ui, &about, "boxTextFg", false, colors);
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                ui.add_space(ROW_PADDING);
                let width = ui.available_width() - ROW_PADDING;
                let hint = tr::lng_gift_collection_new_ph();
                let style = InputFieldStyle::default_input(colors);
                let field =
                    InputField::single_line("gift_collection_name", &mut b.title, &hint, style)
                        .main_field()
                        .max_length(COLLECTION_NAME_LIMIT)
                        .error(b.bad)
                        .width(width);
                let field = field.show(ui);
                if field.changed() {
                    b.bad = false;
                } else if b.bad {
                    // `showError`: back to what is wrong.
                    field.request_focus();
                }
            });
            error_line(ui, error, colors);
            ui.add_space(8.0);
        },
    )
}

fn show_fill(
    ctx: &Context,
    b: &mut FillBox,
    error: Option<&str>,
    owner: PeerId,
    backend: &mut dyn InfoBackend,
    frame: Frame,
    colors: &dyn Colors,
) -> Option<String> {
    let title = tr::lng_gift_collection_add_title();
    let label = if !b.added.is_empty() && b.removed.is_empty() {
        tr::lng_gift_collection_add_button()
    } else {
        tr::lng_settings_save()
    };
    let buttons = vec![BoxButton::default_btn("save", label)];
    frame.card(&title, buttons, true, true).show(
        ctx,
        colors,
        |_| {},
        |ui| {
            let chosen = |gift: &SavedStarGift| b.has(gift);
            let clicked = gift_grid(ui, owner, &b.pager.gifts, Some(&chosen), colors);
            if let Some((key, _)) = clicked
                && let Some(gift) = b.pager.find(key).map(|item| item.saved.clone())
            {
                b.toggle(&gift);
            }
            if b.pager.is_fresh && b.pager.is_whole && b.pager.gifts.is_empty() {
                let note = tr::lng_peer_gifts_empty_search();
                text(ui, &note, "windowSubTextFg", true, colors);
            }
            price_note(ui, &b.pager.load, b.pager.is_whole, colors);
            error_line(ui, error, colors);
            if b.pager.load.refused.is_none() && is_near_end(ui) {
                b.pager.load_more(ctx, backend, owner);
            }
        },
    )
}
