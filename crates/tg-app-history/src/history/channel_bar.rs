//! The button in place of the message field of a chat the account cannot write to, and the gift
//! button beside it.
//!
//! Port of `HistoryView::ChannelBarButton`
//! (`history/view/controls/history_view_channel_bar.cpp`) and of `Ui::FlatButton` with
//! `st::historyComposeButton`. Rustgram has no page with the posts of News, so "Add to News" is not
//! here; a channel that is there already says so and can be moved to Chats or left.

use egui::{Id, Pos2, Rect, Role, Sense, Ui, Vec2, WidgetInfo};
use tg_app_core::history::peer_menu::ChannelMove;
use tg_app_info::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::PopupMenuStyle;
use tg_ui::tg_style::{Icon, st};

use crate::history::look;
use crate::history::theme::HistoryColors;

const TOGGLE_NOTIFICATIONS: &str = "channel_bar:notifications";
const TOGGLE_ARCHIVE: &str = "channel_bar:archive";
const REMOVE_FROM_CHATS: &str = "channel_bar:remove_from_chats";
const ADD_TO_CHATS: &str = "channel_bar:add_to_chats";
const REMOVE_FROM_NEWS: &str = "channel_bar:remove_from_news";

/// What the button says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BottomButton<'a> {
    /// `ChannelBarState::None`: the words alone, a click acts at once.
    Text(&'a str),
    /// `ChannelBarState::AddedToChats`: a joined channel, a click opens the menu.
    AddedToChats {
        /// The bell is crossed out.
        muted: bool,
        /// The chat is in the archive.
        archived: bool,
        /// It may go there or come back.
        can_archive: bool,
    },
    /// `ChannelBarState::AddedToNews`: only its posts are followed.
    AddedToNews,
}

/// What was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BottomButtonAction {
    /// The button without a menu.
    Clicked,
    /// "Notify" / "Do Not Notify".
    ToggleMute,
    /// "Archive" / "Unarchive".
    ToggleArchive,
    /// "Remove from Chats", "Add to Chats" or "Remove from News".
    Move(ChannelMove),
    /// The gift at the right.
    Gift,
}

/// Paints the button over all of `rect`; `gift` adds `st::historyGiftToChannel` at the right.
pub(super) fn show(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    button: BottomButton<'_>,
    gift: bool,
    colors: &HistoryColors,
) -> Option<BottomButtonAction> {
    let gift_width = st::history_gift_to_channel.width.raw() as f32;
    let mut action = None;
    let resp = ui.interact(rect, id, Sense::click());
    let label = match button {
        BottomButton::Text(text) => text.to_owned(),
        BottomButton::AddedToChats { .. } => tr::lng_channel_added_to_chats().to_uppercase(),
        BottomButton::AddedToNews => tr::lng_channel_added_to_news().to_uppercase(),
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let gift_resp = gift.then(|| {
        let at = Pos2::new(rect.right() - gift_width, rect.top());
        ui.interact(
            Rect::from_min_size(at, Vec2::new(gift_width, rect.height())),
            id.with("gift"),
            Sense::click(),
        )
    });
    let over = resp.hovered();
    if over {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let bg = if over {
        "historyComposeButtonBgOver"
    } else {
        "historyComposeButtonBg"
    };
    ui.painter().rect_filled(rect, 0, look::named(colors, bg));

    let leading = match button {
        BottomButton::AddedToChats { muted: true, .. } => Some(st::history_channel_bar_muted_icon),
        BottomButton::AddedToChats { .. } => Some(st::history_channel_bar_unmuted_icon),
        BottomButton::Text(_) | BottomButton::AddedToNews => None,
    };
    let has_menu = !matches!(button, BottomButton::Text(_));
    let trailing = has_menu.then_some(st::history_channel_bar_arrow_icon);
    paint_group(ui, rect, &label, leading, trailing, colors);

    if gift_resp.is_some() {
        let pressed = look::icon_button(
            ui,
            Pos2::new(rect.right() - gift_width, rect.top()),
            id.with("gift"),
            &st::history_gift_to_channel,
            None,
            &tr::lng_gift_channel_title(),
            colors,
        );
        if pressed.clicked() {
            action = Some(BottomButtonAction::Gift);
        }
    }

    if !has_menu {
        return if resp.clicked() {
            Some(BottomButtonAction::Clicked)
        } else {
            action
        };
    }
    let menu_id = id.with("menu");
    let mut menu: EntryMenu = ui.data_mut(|d| d.get_temp(menu_id)).unwrap_or_default();
    let rows = menu_rows(button);
    let ui_colors = colors.ui_colors();
    let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, &ui_colors);
    if resp.clicked() {
        if menu.is_open() {
            menu.close();
        } else {
            // Over the middle of the button (`ChannelBarButton::showMenu`).
            let size = EntryMenu::size(ui.ctx(), &rows, &style);
            let left = rect.left() + ((rect.width() - size.x) / 2.0).trunc();
            menu.open_below(ui.ctx(), Pos2::new(left + size.x, rect.top() - size.y));
        }
    }
    if menu.is_open() {
        let resolver = tg_ui::theme::ColorsResolver(&ui_colors);
        let picked = menu.show(ui.ctx(), menu_id.with("popup"), &rows, &style, &resolver);
        action = picked.as_deref().and_then(picked_action).or(action);
    }
    ui.data_mut(|d| d.insert_temp(menu_id, menu));
    action
}

/// The menu of the button (`FillChatsMenu`, `FillNewsMenu`).
fn menu_rows(button: BottomButton<'_>) -> Vec<EntryMenuRow> {
    let BottomButton::AddedToChats {
        muted,
        archived,
        can_archive,
    } = button
    else {
        let text = tr::lng_channel_remove_from_news();
        let icon = st::menu_icon_news_remove_attention;
        return vec![
            EntryMenuRow::action(
                ADD_TO_CHATS,
                tr::lng_channel_add_to_chats(),
                Some(st::menu_icon_chats_add),
            ),
            EntryMenuRow::attention(REMOVE_FROM_NEWS, text, Some(icon)),
        ];
    };
    let (notify, bell) = if muted {
        (tr::lng_channel_notify(), st::menu_icon_unmute)
    } else {
        (tr::lng_channel_do_not_notify(), st::menu_icon_mute)
    };
    let mut rows = vec![EntryMenuRow::action(
        TOGGLE_NOTIFICATIONS,
        notify,
        Some(bell),
    )];
    if can_archive {
        let (text, icon) = if archived {
            (tr::lng_archived_remove(), st::menu_icon_unarchive)
        } else {
            (tr::lng_archived_add(), st::menu_icon_archive)
        };
        rows.push(EntryMenuRow::action(TOGGLE_ARCHIVE, text, Some(icon)));
    }
    rows.push(EntryMenuRow::attention(
        REMOVE_FROM_CHATS,
        tr::lng_channel_remove_from_chats(),
        Some(st::menu_icon_chats_remove_attention),
    ));
    rows
}

fn picked_action(row: &str) -> Option<BottomButtonAction> {
    Some(match row {
        TOGGLE_NOTIFICATIONS => BottomButtonAction::ToggleMute,
        TOGGLE_ARCHIVE => BottomButtonAction::ToggleArchive,
        REMOVE_FROM_CHATS => BottomButtonAction::Move(ChannelMove::OutOfChats),
        ADD_TO_CHATS => BottomButtonAction::Move(ChannelMove::IntoChats),
        REMOVE_FROM_NEWS => BottomButtonAction::Move(ChannelMove::OutOfNews),
        _ => return None,
    })
}

/// The icon, the words and the arrow in the middle of `rect` (`ChannelBarButton::paintEvent`).
fn paint_group(
    ui: &Ui,
    rect: Rect,
    label: &str,
    leading: Option<Icon>,
    trailing: Option<Icon>,
    colors: &HistoryColors,
) {
    let style = &st::history_compose_button;
    let font = font_id_from_style(style.font);
    let with_skip = |icon: Option<Icon>, skip: i32| {
        icon.map_or((0.0, 0.0), |icon| (look::icon_size(icon).x, skip as f32))
    };
    let (leading_w, leading_skip) = with_skip(leading, st::history_channel_bar_bell_skip.raw());
    let (trailing_w, trailing_skip) = with_skip(trailing, st::history_channel_bar_arrow_skip.raw());
    let edge = st::history_gift_to_channel
        .width
        .raw()
        .max(st::history_direct_message.width.raw()) as f32;
    let around = leading_w + leading_skip + trailing_skip + trailing_w;
    let available = (rect.width() - 2.0 * edge - around).max(0.0);
    let label = tg_ui::elide::elide_end(ui.painter(), label, &font, available);
    let fg = if trailing.is_some() {
        look::named(colors, "historyComposeAreaFg")
    } else {
        look::named(colors, "windowActiveTextFg")
    };
    let galley = ui.painter().layout_no_wrap(label, font, fg);
    let text_w = galley.size().x.ceil();
    let left = rect.left() + ((rect.width() - around - text_w) / 2.0).trunc();
    let icon = |left: f32, icon: Icon| {
        let top = rect.top() + ((rect.height() - look::icon_size(icon).y) / 2.0).trunc();
        look::paint_icon(ui.painter(), Pos2::new(left, top), icon, None, colors);
    };
    if let Some(leading) = leading {
        icon(left, leading);
    }
    let text_left = left + leading_w + leading_skip;
    ui.painter().galley(
        Pos2::new(text_left, rect.top() + style.text_top.raw() as f32),
        galley,
        fg,
    );
    if let Some(trailing) = trailing {
        icon(text_left + text_w + trailing_skip, trailing);
    }
}
