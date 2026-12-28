//! The box behind the bar above the field: how the page of a link is shown and which link it is of,
//! what of the answered message is quoted, and what the forwarded messages say about their senders.
//!
//! Port of `DraftOptionsBox` (`history/view/controls/history_view_draft_options.cpp`).
//!
//! Not here: "Reply in Another Chat" (there is no list of chats for it yet).

use egui::{
    Align2, CornerRadius, CursorIcon, FontId, Id, Order, Pos2, Rect, Role, ScrollArea, Sense, Ui,
    Vec2, WidgetInfo, pos2, vec2,
};
use tg_app_core::core_types::dto::inline_media::{InlineMediaDescriptor, PhotoLoadState};
use tg_app_core::history::backend::{HistoryBackend, HistoryMessage, MessageExtra};
use tg_app_core::history::sections_model::{
    DraftPage, ForwardOptions, LinkPage, LinkPreviewAnswer, ReplyQuote, slice_text_with_entities,
};
use tg_app_core::info::backend::SharedMediaThumb;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_history::TextSelection;
use tg_lang::tr;
use tg_text::{EntityInText, EntityType, TextWithEntities};
use tg_ui::style::{FontSpec, RoundButtonStyle, SettingsSliderStyle, px};
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::resolve_color_ref;
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::sliders::SettingsSlider;

use super::HistoryWidget;
use super::attach_look::BoxColors;
use super::bubble::{MessagePaintEvent, paint_message_element_full};
use super::compose::{ComposeControls, ComposeMode};
use super::compose_extras::{link_ranges, shown_as};
use super::inline_media::HistoryMediaRuntime;
use super::media::{MediaAssetCache, VoicePlaybackState};
use super::paint_cache::MessagePaintCache;
use super::theme::HistoryColors;

/// The box in the order of what lies over the window ([`tg_ui::over`]).
const DRAFT_OPTIONS_BOX: &str = "tg_draft_options_box";

/// The messages of the box have ids of their own: the same message can be in the list behind it.
const FIRST_ID: i32 = i32::MIN + 1000;
/// That of the message with the link: its picture is not the one of the first message of a tab.
const LINK_ID: i32 = FIRST_ID - 1;
/// `quote_length_max`: more the server does not take as a quote.
const QUOTE_LENGTH_MAX: usize = 1024;

/// What the box is about; also the tabs, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// "Link".
    Link,
    /// "Reply".
    Reply,
    /// "Forward".
    Forward,
}

/// What was chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum DraftOptionsAction {
    /// "Save": everything as the box shows it.
    Save,
    /// "Do Not Preview", "Do Not Reply", "Do Not Forward": the rest is saved.
    Remove(Section),
    /// "Show in Chat".
    ShowInChat(MsgId),
    /// "Change Recipient".
    ChangeRecipient,
    /// "Cancel", Escape, a click beside the box.
    Cancelled,
}

#[derive(Debug, Clone)]
struct Link {
    /// The link of the text whose page it is.
    link: String,
    page: LinkPage,
    choice: DraftPage,
}

/// The page of another link was asked for (`requestAndSwitch`).
#[derive(Debug, Clone)]
struct Switching {
    link: String,
}

#[derive(Debug, Clone)]
struct Reply {
    msg_id: MsgId,
    message: HistoryMessage,
    /// What is quoted, in characters.
    quote: Option<(usize, usize)>,
    /// Where the pointer went down in the text.
    from: Option<usize>,
}

#[derive(Debug, Clone)]
struct Forward {
    messages: Vec<HistoryMessage>,
    options: ForwardOptions,
}

/// `DraftOptionsBox`.
#[derive(Debug)]
pub struct DraftOptionsBox {
    shown: Section,
    /// What is in the field.
    text: TextWithEntities,
    links: Vec<(std::ops::Range<usize>, String)>,
    link: Option<Link>,
    switching: Option<Switching>,
    reply: Option<Reply>,
    forward: Option<Forward>,
    /// A note for the window (`show->showToast`).
    note: Option<String>,
    /// A row or a tab was clicked in this frame, maybe with Enter.
    pressed: bool,
    /// The height of everything but the messages, in the last frame.
    rest: f32,
    paint: Painted,
}

/// What painting the messages needs from frame to frame.
#[derive(Default)]
struct Painted {
    assets: MediaAssetCache,
    voice: VoicePlaybackState,
    runtime: HistoryMediaRuntime,
    caches: Vec<MessagePaintCache>,
    /// The link whose picture the runtime has.
    picture_of: Option<String>,
}

impl std::fmt::Debug for Painted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painted").finish_non_exhaustive()
    }
}

/// A row with an icon (`Settings::AddButtonWithIcon`).
struct Row {
    label: String,
    icon: Icon,
    attention: bool,
    does: Does,
}

#[derive(Clone, Copy)]
enum Does {
    MoveLink,
    ResizeLink,
    HideSenders,
    HideCaptions,
    End(End),
}

#[derive(Clone, Copy)]
enum End {
    Remove,
    ShowInChat,
    ChangeRecipient,
}

/// `message` for the box: with an id of its own, and without what can be pressed.
fn for_box(message: &HistoryMessage, number: usize) -> HistoryMessage {
    HistoryMessage {
        id: MsgId(FIRST_ID + number as i32),
        reactions: Vec::new(),
        extra: MessageExtra {
            reply_markup: None,
            replies_count: None,
            ..message.extra.clone()
        },
        ..message.clone()
    }
}

fn char_range(text: &str, range: &std::ops::Range<usize>) -> (usize, usize) {
    let from = text[..range.start].chars().count();
    (from, from + text[range.clone()].chars().count())
}

impl DraftOptionsBox {
    /// The box for what is above the field; `None` when there is nothing to choose.
    pub(super) fn of(
        compose: &ComposeControls,
        backend: &dyn HistoryBackend,
        find: impl Fn(PeerId, MsgId) -> Option<HistoryMessage>,
        chat: PeerId,
    ) -> Option<Self> {
        let preview = &compose.link_preview;
        let link = preview.page().zip(preview.link()).map(|(page, link)| Link {
            link: link.to_owned(),
            page: page.clone(),
            choice: preview.choice().clone(),
        });
        let mut paint = Painted::default();
        let mut register = |peer: PeerId, id: MsgId, shown: &HistoryMessage| {
            if let Some(media) = backend.inline_media_descriptor(peer, id) {
                paint.runtime.register_descriptor(shown.id, media);
            }
        };
        let mut reply = None;
        let mut forward = None;
        match &compose.mode {
            ComposeMode::Reply { msg_id, quote, .. } => {
                reply = find(chat, *msg_id).map(|message| {
                    let shown = for_box(&message, 0);
                    register(chat, *msg_id, &shown);
                    Reply {
                        msg_id: *msg_id,
                        quote: quote.as_ref().and_then(|q| quoted(&message.text.text, q)),
                        message: shown,
                        from: None,
                    }
                });
            }
            ComposeMode::Forward {
                from_peer,
                msg_ids,
                options,
                ..
            } => {
                let found = msg_ids.iter().filter_map(|id| find(*from_peer, *id));
                let messages = found.zip(0..).map(|(message, number)| {
                    let shown = for_box(&message, number);
                    register(*from_peer, message.id, &shown);
                    shown
                });
                forward = Some(Forward {
                    messages: messages.collect(),
                    options: *options,
                });
            }
            ComposeMode::Normal | ComposeMode::Edit { .. } => {}
        }
        let shown = if link.is_some() {
            Section::Link
        } else if reply.is_some() {
            Section::Reply
        } else if forward.is_some() {
            Section::Forward
        } else {
            return None;
        };
        let text = compose.field_text();
        Some(Self {
            shown,
            links: link_ranges(&text.text),
            text,
            link,
            switching: None,
            reply,
            forward,
            note: None,
            pressed: false,
            rest: 290.0,
            paint,
        })
    }

    /// Which tab is open.
    #[must_use]
    pub const fn section(&self) -> Section {
        self.shown
    }

    fn sections(&self) -> Vec<Section> {
        let mut sections = Vec::new();
        sections.extend(self.link.as_ref().map(|_| Section::Link));
        sections.extend(self.reply.as_ref().map(|_| Section::Reply));
        sections.extend(self.forward.as_ref().map(|_| Section::Forward));
        sections
    }

    fn title(&self) -> String {
        match self.shown {
            Section::Link => tr::lng_link_options_header(),
            Section::Reply if self.reply.as_ref().is_some_and(|r| r.quote.is_some()) => {
                tr::lng_reply_options_quote()
            }
            Section::Reply => tr::lng_reply_options_header(),
            Section::Forward => match self.forward_count() {
                1 => tr::lng_forward_title(),
                count => tr::lng_forward_many_title(count as i64),
            },
        }
    }

    fn forward_count(&self) -> usize {
        self.forward.as_ref().map_or(0, |f| f.messages.len())
    }

    /// The other links: `performSwitch`, once the server has said what they are.
    fn look_for_switch(&mut self, ui: &Ui, backend: &dyn HistoryBackend) {
        let Some(Switching { link }) = self.switching.clone() else {
            return;
        };
        match backend.link_page(&link) {
            LinkPreviewAnswer::Asked => {}
            LinkPreviewAnswer::BeingMade { ask_in } => {
                let later = std::time::Duration::from_secs(u64::from(ask_in.max(1)));
                ui.ctx().request_repaint_after(later);
            }
            LinkPreviewAnswer::None => {
                self.note = Some(tr::lng_preview_cant());
                self.switching = None;
            }
            LinkPreviewAnswer::Page(page) => {
                let before = self.link.take().map(|link| link.choice);
                self.link = Some(Link {
                    link,
                    choice: DraftPage {
                        url: page.shown.url.clone(),
                        manual: true,
                        ..before.unwrap_or_default()
                    },
                    page: *page,
                });
                self.paint.caches.clear();
                self.switching = None;
            }
        }
    }

    /// The message as it will be sent (`_draftItem`).
    fn draft_message(&self, link: &Link, backend: &dyn HistoryBackend) -> HistoryMessage {
        let mut text = self.text.clone();
        for (range, _) in &self.links {
            let start = tg_text::utf16_len(&text.text[..range.start]);
            let length = tg_text::utf16_len(&text.text[range.clone()]);
            let link = EntityInText::new(EntityType::Url, start as i32, length as i32);
            text.entities.push(link);
        }
        text.sort_entities();
        let (own, name) = backend.self_peer();
        let now = backend.current_unix_time().unwrap_or(1_795_340_000);
        HistoryMessage {
            id: MsgId(LINK_ID),
            peer_id: own,
            from_id: own,
            sender_name: name,
            date_unix: i32::try_from(now).unwrap_or_default(),
            outgoing: true,
            is_post: false,
            text,
            media: None,
            service: None,
            reply: None,
            forward: None,
            reactions: Vec::new(),
            views: None,
            edited: false,
            is_read: false,
            is_sending: false,
            is_pinned: false,
            extra: MessageExtra {
                link_preview: Some(shown_as(&link.page, &link.choice)),
                ..MessageExtra::default()
            },
        }
    }

    /// The forwarded messages with what `options` leave of them.
    fn forwarded(&self, forward: &Forward, backend: &dyn HistoryBackend) -> Vec<HistoryMessage> {
        let hidden = forward.options.drop_author || forward.options.drop_media_captions;
        let (own, name) = backend.self_peer();
        let mut messages = forward.messages.clone();
        for message in &mut messages {
            if message.forward.is_none() && !hidden {
                message.forward = Some(tg_app_core::history::backend::ForwardHeader {
                    from_name: message.sender_name.clone(),
                    from_peer: None,
                    original_date: String::new(),
                });
            }
            if hidden {
                message.forward = None;
            }
            if forward.options.drop_media_captions && message.media.is_some() {
                message.text = TextWithEntities::default();
            }
            message.outgoing = true;
            message.is_post = false;
            message.views = None;
            message.reply = None;
            message.from_id = own;
            message.sender_name.clone_from(&name);
        }
        messages
    }

    fn rows(&self) -> Vec<Row> {
        let row = |label, icon, does| Row {
            label,
            icon,
            attention: false,
            does,
        };
        let remove = |label| Row {
            label,
            icon: st::menu_icon_delete_attention,
            attention: true,
            does: Does::End(End::Remove),
        };
        let mut rows = Vec::new();
        match self.shown {
            Section::Link => {
                let Some(link) = &self.link else {
                    return rows;
                };
                if !self.text.text.trim().is_empty() {
                    rows.push(if link.choice.above {
                        row(
                            tr::lng_link_move_down(),
                            st::menu_icon_below,
                            Does::MoveLink,
                        )
                    } else {
                        row(tr::lng_link_move_up(), st::menu_icon_above, Does::MoveLink)
                    });
                }
                if link.page.can_resize {
                    let is_large = shown_as(&link.page, &link.choice).large_media;
                    let label = match (is_large, link.page.is_video) {
                        (true, true) => tr::lng_link_shrink_video(),
                        (true, false) => tr::lng_link_shrink_photo(),
                        (false, true) => tr::lng_link_enlarge_video(),
                        (false, false) => tr::lng_link_enlarge_photo(),
                    };
                    let icon = if is_large {
                        st::menu_icon_shrink
                    } else {
                        st::menu_icon_enlarge
                    };
                    rows.push(row(label, icon, Does::ResizeLink));
                }
                rows.push(remove(tr::lng_link_remove()));
            }
            Section::Reply => {
                rows.push(row(
                    tr::lng_reply_show_in_chat(),
                    st::menu_icon_show_in_chat,
                    Does::End(End::ShowInChat),
                ));
                rows.push(remove(tr::lng_reply_remove()));
            }
            Section::Forward => {
                let Some(forward) = &self.forward else {
                    return rows;
                };
                let options = forward.options;
                let mut senders: Vec<&str> =
                    forward.messages.iter().map(|m| &*m.sender_name).collect();
                senders.sort_unstable();
                senders.dedup();
                let hidden = options.drop_author || options.drop_media_captions;
                let label = match (hidden, senders.len() == 1) {
                    (true, true) => tr::lng_forward_action_show_sender(),
                    (true, false) => tr::lng_forward_action_show_senders(),
                    (false, true) => tr::lng_forward_action_hide_sender(),
                    (false, false) => tr::lng_forward_action_hide_senders(),
                };
                let icon = if hidden {
                    st::menu_icon_user_show
                } else {
                    st::menu_icon_user_hide
                };
                rows.push(row(label, icon, Does::HideSenders));
                let captions = forward.messages.iter();
                let captions = captions.filter(|m| m.media.is_some() && !m.text.text.is_empty());
                let captions = captions.count();
                if captions > 0 {
                    let label = match (options.drop_media_captions, captions == 1) {
                        (true, true) => tr::lng_forward_action_show_caption(),
                        (true, false) => tr::lng_forward_action_show_captions(),
                        (false, true) => tr::lng_forward_action_hide_caption(),
                        (false, false) => tr::lng_forward_action_hide_captions(),
                    };
                    let icon = if options.drop_media_captions {
                        st::menu_icon_caption_show
                    } else {
                        st::menu_icon_caption_hide
                    };
                    rows.push(row(label, icon, Does::HideCaptions));
                }
                rows.push(row(
                    tr::lng_forward_action_change_recipient(),
                    st::menu_icon_replace,
                    Does::End(End::ChangeRecipient),
                ));
                rows.push(remove(tr::lng_forward_action_remove()));
            }
        }
        rows
    }

    /// The words under the rows.
    fn about(&self) -> Option<String> {
        match self.shown {
            Section::Link => (self.links.len() > 1).then(tr::lng_link_about_choose),
            Section::Reply => {
                let text = self.reply.as_ref().map(|r| &r.message.text.text);
                text.is_some_and(|text| !text.is_empty())
                    .then(tr::lng_reply_about_quote)
            }
            Section::Forward if self.forward_count() == 1 => Some(tr::lng_forward_about()),
            Section::Forward => Some(tr::lng_forward_many_about()),
        }
    }

    fn does(&mut self, does: Does) -> Option<DraftOptionsAction> {
        match does {
            Does::MoveLink => {
                if let Some(link) = &mut self.link {
                    link.choice.above = !link.choice.above;
                    link.choice.manual = true;
                }
            }
            Does::ResizeLink => {
                if let Some(link) = &mut self.link {
                    let is_large = shown_as(&link.page, &link.choice).large_media;
                    link.choice.large = Some(!is_large);
                    link.choice.manual = true;
                }
            }
            Does::HideSenders => {
                if let Some(forward) = &mut self.forward {
                    let options = &mut forward.options;
                    let hidden = options.drop_author || options.drop_media_captions;
                    // Captions without the names of the senders are not a choice.
                    *options = ForwardOptions {
                        drop_author: !hidden,
                        drop_media_captions: false,
                    };
                }
            }
            Does::HideCaptions => {
                if let Some(forward) = &mut self.forward {
                    let options = &mut forward.options;
                    *options = ForwardOptions {
                        drop_author: true,
                        drop_media_captions: !options.drop_media_captions,
                    };
                }
            }
            Does::End(End::Remove) => return Some(DraftOptionsAction::Remove(self.shown)),
            Does::End(End::ShowInChat) => {
                let reply = self.reply.as_ref()?;
                return Some(DraftOptionsAction::ShowInChat(reply.msg_id));
            }
            Does::End(End::ChangeRecipient) => return Some(DraftOptionsAction::ChangeRecipient),
        }
        // The message is another one now.
        self.paint.caches.clear();
        None
    }

    /// Paints the box over the window. Returns what was chosen, once.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        colors: &HistoryColors,
        backend: &dyn HistoryBackend,
    ) -> Option<DraftOptionsAction> {
        self.look_for_switch(ui, backend);
        let ctx = ui.ctx().clone();
        let over = tg_ui::over::Over::page(&ctx, DRAFT_OPTIONS_BOX);
        let screen = ctx.viewport_rect();
        let mut action = None;
        self.pressed = false;
        egui::Area::new(Id::unique((DRAFT_OPTIONS_BOX, "beside")))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                let dim = egui::Color32::from_black_alpha(110);
                ui.painter().rect_filled(rect, CornerRadius::ZERO, dim);
                if over.beside(response.clicked()) {
                    action = Some(DraftOptionsAction::Cancelled);
                }
            });
        egui::Area::new(Id::unique(DRAFT_OPTIONS_BOX))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(&ctx, |ui| {
                egui::Frame::NONE
                    .fill(colors.bar_bg)
                    .corner_radius(CornerRadius::same(px(st::box_radius) as u8))
                    .show(ui, |ui| {
                        let width = px(st::box_wide_width).min(screen.width() - 16.0);
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        if let Some(chosen) = self.show_contents(ui, width, colors, backend) {
                            action = Some(chosen);
                        }
                    });
            });
        if over.back() {
            action = Some(DraftOptionsAction::Cancelled);
        } else if action.is_none()
            && !self.pressed
            && ctx.input(|i| i.key_pressed(egui::Key::Enter))
        {
            action = Some(DraftOptionsAction::Save);
        }
        // `submit`: a quote that is too long is told, and the box stays.
        let is_long = |reply: &Reply| {
            let quote = reply.quoted_text();
            quote.is_some_and(|quote| tg_text::utf16_len(&quote.text) > QUOTE_LENGTH_MAX)
        };
        if action == Some(DraftOptionsAction::Save) && self.reply.as_ref().is_some_and(is_long) {
            self.note = Some(tr::lng_reply_quote_long_text());
            self.shown = Section::Reply;
            self.paint.caches.clear();
            return None;
        }
        action
    }

    fn show_contents(
        &mut self,
        ui: &mut Ui,
        width: f32,
        colors: &HistoryColors,
        backend: &dyn HistoryBackend,
    ) -> Option<DraftOptionsAction> {
        let palette = BoxColors(*colors);
        let top = ui.cursor().top();
        let sections = self.sections();
        if sections.len() > 1 {
            let labels = sections.iter().map(|section| match section {
                Section::Link => tr::lng_link_header_short(),
                Section::Reply => tr::lng_reply_header_short(),
                Section::Forward => tr::lng_forward_header_short(),
            });
            let labels: Vec<String> = labels.collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let before = sections.iter().position(|s| *s == self.shown).unwrap_or(0);
            let mut at = before;
            let style = SettingsSliderStyle::default_tabs_slider(&palette);
            let tabs = SettingsSlider::new("tg_draft_options_tabs", &mut at, &labels, style);
            tabs.width(width).show(ui);
            if at != before {
                self.shown = sections[at];
                self.pressed = true;
                if let Some(reply) = &mut self.reply {
                    reply.from = None;
                }
                self.paint.caches.clear();
            }
        } else {
            let height = px(st::box_title_height);
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let at = st::box_title_position;
            let font = FontSpec::from_tg(st::box_title.style.font).font_id();
            let at = rect.min + vec2(px(at.x), px(at.y));
            let title = self.title();
            let painter = ui.painter();
            painter.text(at, Align2::LEFT_TOP, title, font, colors.bold_fg);
        }

        let messages = self.show_messages(ui, width, colors, backend);

        ui.add_space(px(st::settings_privacy_skip_top));
        let mut action = None;
        for row in self.rows() {
            if show_row(ui, width, &row, colors, &palette) {
                self.pressed = true;
                action = self.does(row.does);
            }
        }
        ui.add_space(px(st::settings_privacy_skip_top));
        if let Some(about) = self.about() {
            show_about(ui, width, about, colors, &palette);
        }

        let has_quote =
            self.shown == Section::Reply && self.reply.as_ref().is_some_and(|r| r.quote.is_some());
        let save = if has_quote {
            tr::lng_reply_quote_selected()
        } else {
            tr::lng_settings_save()
        };
        let padding = st::default_box.button_padding;
        ui.add_space(px(padding.top));
        ui.allocate_ui_with_layout(
            vec2(width, px(st::default_box.button_height)),
            egui::Layout::right_to_left(egui::Align::Min),
            |ui| {
                ui.add_space(px(padding.right));
                let style = || RoundButtonStyle::default_box(&palette);
                if RoundButton::new(&save, style()).show(ui).clicked() {
                    action = Some(DraftOptionsAction::Save);
                }
                ui.add_space(px(padding.left));
                let cancel = tr::lng_cancel();
                if RoundButton::new(&cancel, style()).show(ui).clicked() {
                    action = Some(DraftOptionsAction::Cancelled);
                }
            },
        );
        ui.add_space(px(padding.bottom));
        // The buttons stay in the window, however many rows there are: the messages scroll.
        let rest = ui.cursor().top() - top - messages;
        if (rest - self.rest).abs() > 0.5 {
            self.rest = rest;
            ui.ctx().request_repaint();
        }
        action
    }

    /// The messages on the background of a chat (`PreviewWrap`); returns how high they are.
    fn show_messages(
        &mut self,
        ui: &mut Ui,
        width: f32,
        colors: &HistoryColors,
        backend: &dyn HistoryBackend,
    ) -> f32 {
        let (messages, selection) = match self.shown {
            Section::Link => {
                let Some(link) = self.link.clone() else {
                    return 0.0;
                };
                self.take_picture(ui, &link.link, backend);
                // The used one of several is marked (`highlightUsedLink`).
                let used = self.links.iter().find(|(_, of)| *of == link.link);
                let used = used.filter(|_| self.links.len() > 1);
                let used = used.map(|(range, _)| char_range(&self.text.text, range));
                (vec![self.draft_message(&link, backend)], used)
            }
            Section::Reply => {
                let Some(reply) = &self.reply else {
                    return 0.0;
                };
                (vec![reply.message.clone()], reply.quote)
            }
            Section::Forward => {
                let Some(forward) = &self.forward else {
                    return 0.0;
                };
                (self.forwarded(forward, backend), None)
            }
        };
        let selection = selection.map_or(TextSelection::EMPTY, |(from, to)| {
            let short = |at: usize| u16::try_from(at).unwrap_or(u16::MAX - 1);
            TextSelection::new(short(from), short(to))
        });
        self.paint
            .caches
            .resize_with(messages.len(), MessagePaintCache::default);
        let layouts: Vec<_> = messages
            .iter()
            .map(|message| super::inner::single_message_layout(ui, message, width, colors))
            .collect();
        let skip = 8.0;
        let heights = layouts
            .iter()
            .flatten()
            .map(|layout| layout.current_size.height as f32);
        let height = heights.sum::<f32>() + 2.0 * skip;
        let room = (ui.ctx().viewport_rect().height() - self.rest - 8.0).max(48.0);
        let paint = &mut self.paint;
        let mut events = Vec::new();
        let (_, frame) = ui.allocate_space(vec2(width, height.min(room)));
        ui.painter()
            .rect_filled(frame, CornerRadius::ZERO, colors.canvas_bg);
        ui.scope_builder(egui::UiBuilder::new().max_rect(frame), |ui| {
            ScrollArea::vertical()
                .id_salt("tg_draft_options_messages")
                .max_height(frame.height())
                .show(ui, |ui| {
                    let (_, content) = ui.allocate_space(vec2(width, height));
                    let mut top = content.top() + skip;
                    let painted = messages.iter().zip(&layouts).zip(&mut paint.caches);
                    for ((message, layout), cache) in painted {
                        let Some(layout) = layout else {
                            continue;
                        };
                        events.extend(paint_message_element_full(
                            ui,
                            message.peer_id,
                            message,
                            layout,
                            pos2(content.left(), top),
                            selection,
                            0.0,
                            false,
                            colors,
                            &mut paint.assets,
                            &mut paint.voice,
                            &mut paint.runtime,
                            None,
                            None,
                            true,
                            None,
                            cache,
                            None,
                            false,
                        ));
                        top += layout.current_size.height as f32;
                    }
                });
        });
        for event in events {
            self.message_pressed(event, backend);
        }
        frame.height()
    }

    fn message_pressed(&mut self, event: MessagePaintEvent, backend: &dyn HistoryBackend) {
        match event {
            // A click on a link generates its preview.
            MessagePaintEvent::OpenLink(url) | MessagePaintEvent::OpenHiddenLink(url)
                if self.shown == Section::Link =>
            {
                let pressed = self
                    .links
                    .iter()
                    .find(|(range, link)| *link == url || self.text.text[range.clone()] == url);
                let Some((_, link)) = pressed else {
                    return;
                };
                if self.link.as_ref().is_some_and(|now| now.link == *link) {
                    return;
                }
                let link = link.clone();
                // Asked for at once, without waiting for the next frame.
                let _ = backend.link_page(&link);
                self.switching = Some(Switching { link });
            }
            // `PreviewWrap::mousePressEvent`: only a part of the answered message is quoted.
            MessagePaintEvent::TextDragStart { char_index, .. } if self.shown == Section::Reply => {
                if let Some(reply) = &mut self.reply {
                    reply.from = Some(usize::from(char_index));
                    reply.quote = None;
                }
            }
            MessagePaintEvent::TextDragUpdate { char_index, .. }
                if self.shown == Section::Reply =>
            {
                if let Some(reply) = &mut self.reply
                    && let Some(from) = reply.from
                {
                    let now = usize::from(char_index);
                    let (from, to) = (from.min(now), from.max(now));
                    reply.quote = (from < to).then_some((from, to));
                }
            }
            _ => {}
        }
    }

    /// The picture of the page for the message in the box.
    fn take_picture(&mut self, ui: &Ui, link: &str, backend: &dyn HistoryBackend) {
        if self.paint.picture_of.as_deref() == Some(link) {
            return;
        }
        match backend.link_page_picture(link) {
            SharedMediaThumb::Ready { bytes } => {
                let media = InlineMediaDescriptor {
                    photo_load: Some(PhotoLoadState::Ready {
                        bytes: bytes.into(),
                    }),
                    ..InlineMediaDescriptor::default()
                };
                let runtime = &mut self.paint.runtime;
                runtime.register_descriptor(MsgId(LINK_ID), media);
            }
            SharedMediaThumb::Loading { .. } => {
                let later = std::time::Duration::from_millis(250);
                ui.ctx().request_repaint_after(later);
                return;
            }
            SharedMediaThumb::Unavailable => {}
        }
        self.paint.picture_of = Some(link.to_owned());
    }

    /// Writes what the box shows into the field (`finish`).
    fn save(self, compose: &mut ComposeControls, removed: Option<Section>) {
        let Self {
            link,
            reply,
            forward,
            ..
        } = self;
        match link {
            _ if removed == Some(Section::Link) => compose.link_preview.remove(),
            // Only what someone chose is kept for ever; the rest follows the text.
            Some(Link { link, page, choice }) if choice.manual => {
                compose.link_preview.choose(link, page, choice);
            }
            _ => {}
        }
        if matches!(removed, Some(Section::Reply | Section::Forward)) {
            compose.cancel_mode();
            return;
        }
        match &mut compose.mode {
            ComposeMode::Reply { msg_id, quote, .. } => {
                // A draft of another device can answer another message by now.
                if let Some(reply) = reply.filter(|reply| reply.msg_id == *msg_id) {
                    *quote = reply.quoted_text();
                }
            }
            ComposeMode::Forward { options, .. } => {
                if let Some(forward) = forward {
                    *options = forward.options;
                }
            }
            ComposeMode::Normal | ComposeMode::Edit { .. } => {}
        }
    }
}

impl Reply {
    fn quoted_text(&self) -> Option<ReplyQuote> {
        let (from, to) = self.quote?;
        let text = &self.message.text;
        let part = slice_text_with_entities(text, from, to);
        let before = text.text.chars().take(from);
        let offset: usize = before.map(char::len_utf16).sum();
        (!part.text.trim().is_empty()).then(|| ReplyQuote {
            text: part.text,
            entities: part.entities,
            offset_utf16: i32::try_from(offset).unwrap_or(0),
        })
    }
}

/// Where `quote` is in `text`, in characters.
fn quoted(text: &str, quote: &ReplyQuote) -> Option<(usize, usize)> {
    let offset = usize::try_from(quote.offset_utf16).ok()?;
    let at = tg_text::utf16_to_utf8_offset(text, offset);
    let at = at.filter(|at| text[*at..].starts_with(&quote.text));
    let at = at.or_else(|| text.find(&quote.text))?;
    Some(char_range(text, &(at..at + quote.text.len())))
}

fn show_row(
    ui: &mut Ui,
    width: f32,
    row: &Row,
    colors: &HistoryColors,
    palette: &BoxColors,
) -> bool {
    let style = if row.attention {
        &st::settings_attention_button_with_icon
    } else {
        &st::settings_button
    };
    let padding = style.padding;
    let height = px(padding.top) + px(style.height) + px(padding.bottom);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &row.label));
    if response.hovered() || response.has_focus() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, colors.bar_bg_over);
    }
    let color = if row.attention {
        colors.attention_fg
    } else {
        resolve_color_ref(st::menu_icon_color, palette)
    };
    let icon = Rect::from_center_size(
        pos2(rect.left() + px(style.icon_left) + 12.0, rect.center().y),
        Vec2::splat(24.0),
    );
    tg_app_core::ui_icons::paint_style_tinted(ui.painter(), icon, row.icon, color);
    let text = if row.attention {
        colors.attention_fg
    } else {
        colors.bold_fg
    };
    let font = FontSpec::from_tg(style.style.font).font_id();
    let at = pos2(rect.left() + px(padding.left), rect.center().y);
    ui.painter()
        .text(at, Align2::LEFT_CENTER, &row.label, font, text);
    response.clicked()
}

/// `Ui::AddDividerText`.
fn show_about(ui: &mut Ui, width: f32, text: String, colors: &HistoryColors, palette: &BoxColors) {
    let padding = st::default_box_divider_label_padding;
    let room = width - px(padding.left) - px(padding.right);
    let font: FontId = FontSpec::from_tg(st::box_divider_label.style.font).font_id();
    let galley = ui.painter().layout(text, font, colors.sub_text_fg, room);
    let height = galley.size().y + px(padding.top) + px(padding.bottom);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    tg_ui::widgets::labels::paint_box_divider(ui.painter(), rect, palette);
    let at: Pos2 = rect.min + vec2(px(padding.left), px(padding.top));
    ui.painter().galley(at, galley, colors.sub_text_fg);
}

impl HistoryWidget {
    /// A press on the bar above the field (`HistoryWidget::editDraftOptions`).
    pub(super) fn open_draft_options(&mut self, chat: PeerId, backend: &dyn HistoryBackend) {
        let find = |peer: PeerId, id: MsgId| {
            let listed = (peer == chat).then(|| self.find_loaded_message(id));
            let listed = listed.flatten().cloned();
            listed.or_else(|| backend.known_message(peer, id))
        };
        self.draft_options = DraftOptionsBox::of(&self.compose, backend, find, chat).map(Box::new);
    }

    /// Scrolls the list on screen to a message and lights it up.
    pub(super) fn show_message_in_list(
        &mut self,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
        now_ms: i64,
    ) {
        let chat = self.field_place().thread.peer_id();
        let kind = backend.peer_info(chat).map(|info| info.summary.kind);
        let kind = kind.unwrap_or(tg_app_core::stand_in::types::PeerKind::User);
        self.list_mut()
            .jump_to_message(msg_id, backend, kind, now_ms);
    }

    /// The open box with the options, if there is one.
    #[must_use]
    pub fn draft_options(&self) -> Option<&DraftOptionsBox> {
        self.draft_options.as_deref()
    }

    /// Paints the box and does what is chosen in it.
    pub(super) fn show_draft_options(
        &mut self,
        ui: &mut Ui,
        colors: &HistoryColors,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<super::HistoryAction> {
        let options = self.draft_options.as_mut()?;
        let chosen = options.show(ui, colors, backend);
        if let Some(note) = options.note.take() {
            self.show_toast(note, now_secs);
        }
        let chosen = chosen?;
        let options = *self.draft_options.take()?;
        let now_ms = (now_secs * 1000.0).max(0.0) as u64;
        match chosen {
            DraftOptionsAction::Cancelled => return None,
            DraftOptionsAction::Save => options.save(&mut self.compose, None),
            DraftOptionsAction::Remove(section) => options.save(&mut self.compose, Some(section)),
            DraftOptionsAction::ShowInChat(msg_id) => {
                self.show_message_in_list(msg_id, backend, now_ms as i64);
                return None;
            }
            DraftOptionsAction::ChangeRecipient => {
                let ComposeMode::Forward {
                    from_peer, msg_ids, ..
                } = self.compose.mode.clone()
                else {
                    return None;
                };
                // The names that were hidden stay hidden, and the page is as the box showed it.
                let chosen = options.forward.as_ref().map(|forward| forward.options);
                options.save(&mut self.compose, Some(Section::Forward));
                self.compose.draft_scheduler.mark_edited(now_ms);
                return Some(super::HistoryAction::ForwardMessages {
                    from_peer,
                    msg_ids,
                    options: chosen.unwrap_or_default(),
                });
            }
        }
        self.compose.draft_scheduler.mark_edited(now_ms);
        self.compose.focus_requested = true;
        None
    }
}
