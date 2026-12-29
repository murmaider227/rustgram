//! What is done with the posts of the own profile: one from its menu or several that are chosen,
//! the order of an album, and the order of the albums (`info/media/info_media_list_widget.cpp`,
//! `info/stories/info_stories_inner_widget.cpp`, `Data::Stories::togglePinnedList`).

use std::collections::BTreeSet;

use egui::{CornerRadius, Ui};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;

use crate::info::backend::{InfoBackend, ProfileStoryAlbum, ProfileStoryItem, pins_after};
use crate::info::my_page::STORIES_PAGE;
use crate::info::peer_gifts::{Drag, move_to};
use crate::info::profile_work::Card;
use crate::info::story_grid::{GridOut, GridWith, story_grid_with};
use crate::info::wrap_widget::{InfoWrapEvent, InfoWrapWidget};

/// A line of the menu of a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StoryAct {
    /// To the top of the profile.
    Pin,
    /// Not on top any more.
    Unpin,
    /// The profile shows it.
    Post,
    /// Only the archive has it.
    Archive,
    /// For good.
    Delete,
    /// Several are chosen from now on.
    Select,
    /// None is chosen any more.
    Clear,
}

/// Which posts are on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum StoryList {
    /// All of the profile.
    #[default]
    Posts,
    /// Those of an album.
    Album(i32),
    /// The archive.
    Archive,
}

/// What is going on in a list of posts.
#[derive(Debug, Default)]
pub(super) struct StoryActs {
    of: StoryList,
    selected: BTreeSet<i32>,
    /// What the person is asked about before it is done.
    asks: Option<(StoryAct, Vec<i32>)>,
    drag: Option<Drag>,
    /// The order of the album as it was dragged, until the server has it.
    order: Vec<i32>,
    /// The albums can be dragged (`SubTabs::reorderEnabled`).
    pub(super) reorders_albums: bool,
    pub(super) album_drag: Option<Drag>,
    /// The same for the albums.
    album_order: Vec<i32>,
}

impl StoryActs {
    /// A question is on screen.
    pub(super) const fn is_asking(&self) -> bool {
        self.asks.is_some()
    }

    pub(super) fn close(&mut self) {
        self.asks = None;
    }

    /// The albums in the order the person gave them.
    pub(super) fn sort_albums(&mut self, albums: &mut [ProfileStoryAlbum]) {
        sort_by(&mut self.album_order, albums, |album| album.album_id);
    }
}

/// Puts `list` in the order of `order`; what is not in it stays at the end. Once the server has it
/// in that order `order` is done.
fn sort_by<T>(order: &mut Vec<i32>, list: &mut [T], id: impl Fn(&T) -> i32) {
    if list.iter().map(&id).eq(order.iter().copied()) {
        order.clear();
    }
    if !order.is_empty() {
        let place = |item: &T| order.iter().position(|known| *known == id(item));
        list.sort_by_key(|item| place(item).unwrap_or(order.len()));
    }
}

/// The lines for `stories`, which are chosen together (`ListWidget::showContextMenu`).
fn lines_for(stories: &[&ProfileStoryItem], is_chosen: bool) -> Vec<(StoryAct, String)> {
    let mut lines = Vec::new();
    if stories.iter().all(|story| story.in_profile) {
        lines.push((StoryAct::Archive, tr::lng_mediaview_archive_story()));
        if stories.iter().all(|story| story.pinned) {
            lines.push((StoryAct::Unpin, tr::lng_context_unpin_from_top()));
        } else {
            lines.push((StoryAct::Pin, tr::lng_context_pin_to_top()));
        }
    } else {
        lines.push((StoryAct::Post, tr::lng_mediaview_save_to_profile()));
    }
    if is_chosen {
        lines.push((StoryAct::Delete, tr::lng_context_delete_selected()));
        lines.push((StoryAct::Clear, tr::lng_context_clear_selection()));
    } else {
        lines.push((StoryAct::Delete, tr::lng_selected_delete()));
        lines.push((StoryAct::Select, tr::lng_context_select_msg()));
    }
    lines
}

fn question(act: StoryAct, count: usize) -> Option<String> {
    let many = i64::try_from(count).unwrap_or(i64::MAX);
    Some(match act {
        StoryAct::Post if count == 1 => tr::lng_stories_save_sure(),
        StoryAct::Post => tr::lng_stories_save_sure_many(many),
        StoryAct::Archive if count == 1 => tr::lng_stories_archive_sure(),
        StoryAct::Archive => tr::lng_stories_archive_sure_many(many),
        StoryAct::Delete if count == 1 => tr::lng_stories_delete_one_sure(),
        StoryAct::Delete => tr::lng_stories_delete_sure(many),
        _ => return None,
    })
}

fn told(act: StoryAct, count: usize) -> String {
    let many = i64::try_from(count).unwrap_or(i64::MAX);
    match act {
        StoryAct::Pin if count == 1 => format!(
            "{}\n{}",
            tr::lng_mediaview_pin_story_done(),
            tr::lng_mediaview_pin_story_about()
        ),
        StoryAct::Pin => format!(
            "{}\n{}",
            tr::lng_mediaview_pin_stories_done(many),
            tr::lng_mediaview_pin_stories_about(many)
        ),
        StoryAct::Unpin if count == 1 => tr::lng_mediaview_unpin_story_done(),
        StoryAct::Unpin => tr::lng_mediaview_unpin_stories_done(many),
        StoryAct::Post if count == 1 => tr::lng_stories_save_done(),
        StoryAct::Post => tr::lng_stories_save_done_many(many),
        StoryAct::Archive if count == 1 => tr::lng_stories_archive_done(),
        StoryAct::Archive => tr::lng_stories_archive_done_many(many),
        StoryAct::Delete | StoryAct::Select | StoryAct::Clear => String::new(),
    }
}

impl InfoWrapWidget {
    /// The posts of `list` with their marks, menus and questions.
    #[expect(clippy::too_many_arguments, reason = "one list on one page")]
    pub(super) fn show_stories(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        list: StoryList,
        mut stories: Vec<ProfileStoryItem>,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        if self.own.acts.of != list {
            let old = std::mem::take(&mut self.own.acts);
            self.own.acts = StoryActs {
                of: list,
                reorders_albums: old.reorders_albums,
                album_drag: old.album_drag,
                album_order: old.album_order,
                ..StoryActs::default()
            };
        }
        // Without the list that is there nobody knows whether there is room for one more.
        let posts = backend.peer_pinned_stories(peer_id, 0, STORIES_PAGE);
        let on_top = posts.ok().map(|page| page.pinned_to_top);
        let on_top = on_top.as_deref();
        for story in &mut stories {
            story.pinned = on_top.is_some_and(|on_top| on_top.contains(&story.id));
        }
        let acts = &mut self.own.acts;
        sort_by(&mut acts.order, &mut stories, |story| story.id);
        // One that is gone meanwhile is not chosen any more.
        acts.selected
            .retain(|id| stories.iter().any(|story| story.id == *id));
        self.show_story_question(ui, peer_id, backend, colors);
        self.show_chosen(ui, &stories, peer_id, on_top, backend, colors, events);
        let is_album = matches!(list, StoryList::Album(_));
        let acts = &mut self.own.acts;
        let selected = &acts.selected;
        let is_choosing = !selected.is_empty();
        let menu = |story: &ProfileStoryItem| {
            if selected.contains(&story.id) {
                let chosen = stories.iter().filter(|other| selected.contains(&other.id));
                lines_for(&chosen.collect::<Vec<_>>(), true)
            } else {
                lines_for(&[story], false)
            }
        };
        let with = GridWith {
            chosen: is_choosing.then_some(selected),
            menu: Some(&menu),
            drag: (is_album && !is_choosing && stories.len() > 1).then_some(&mut acts.drag),
        };
        let GridOut {
            clicked,
            act,
            dropped,
        } = story_grid_with(ui, peer_id, &stories, with, &*backend, colors);
        if let Some(id) = clicked {
            if !is_choosing {
                events.push(InfoWrapEvent::OpenProfileStory {
                    peer_id,
                    story_id: id,
                });
            } else if !acts.selected.remove(&id) {
                acts.selected.insert(id);
            }
        }
        if let Some((act, id)) = act {
            let ids = if acts.selected.contains(&id) {
                acts.selected.iter().copied().collect()
            } else {
                vec![id]
            };
            self.story_act(act, ids, peer_id, on_top, backend, events);
        }
        if let (Some(drag), StoryList::Album(album)) = (dropped, list) {
            self.story_dropped(drag, &stories, peer_id, album, backend);
        }
    }

    fn story_dropped(
        &mut self,
        drag: Drag,
        stories: &[ProfileStoryItem],
        peer_id: PeerId,
        album: i32,
        backend: &mut dyn InfoBackend,
    ) {
        if drag.from == drag.to {
            return;
        }
        let mut order: Vec<i32> = stories.iter().map(|story| story.id).collect();
        move_to(&mut order, drag);
        self.own.acts.order.clone_from(&order);
        self.ask_order(
            backend,
            peer_id,
            move |backend| backend.reorder_album_stories(peer_id, album, &order),
            |acts| acts.order.clear(),
        );
    }

    /// `InnerWidget::flushAlbumReorder`.
    pub(super) fn album_dropped(
        &mut self,
        drag: Drag,
        albums: &[ProfileStoryAlbum],
        peer_id: PeerId,
        backend: &mut dyn InfoBackend,
    ) {
        if drag.from == drag.to {
            return;
        }
        let mut order: Vec<i32> = albums.iter().map(|album| album.album_id).collect();
        move_to(&mut order, drag);
        self.own.acts.album_order.clone_from(&order);
        self.ask_order(
            backend,
            peer_id,
            move |backend| backend.reorder_story_albums(peer_id, &order),
            |acts| acts.album_order.clear(),
        );
    }

    /// The number of the chosen posts and what can be done with them.
    #[expect(clippy::too_many_arguments, reason = "one line of a page")]
    fn show_chosen(
        &mut self,
        ui: &mut Ui,
        stories: &[ProfileStoryItem],
        peer_id: PeerId,
        on_top: Option<&[i32]>,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        let acts = &self.own.acts;
        if acts.selected.is_empty() || acts.is_asking() {
            return;
        }
        let selected = &acts.selected;
        let chosen: Vec<_> = stories
            .iter()
            .filter(|story| selected.contains(&story.id))
            .collect();
        let count = i64::try_from(chosen.len()).unwrap_or(i64::MAX);
        let mut clicked = None;
        egui::Frame::NONE
            .fill(colors.color("windowBgOver"))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(8))
            .outer_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let text = egui::RichText::new(tr::lng_media_selected_media(count))
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowBoldFg"));
                    ui.label(text);
                    for (act, label) in lines_for(&chosen, true) {
                        let label = if act == StoryAct::Delete {
                            let ink = colors.color("attentionButtonFg");
                            egui::RichText::new(label).color(ink)
                        } else {
                            egui::RichText::new(label)
                        };
                        if ui.button(label).clicked() {
                            clicked = Some(act);
                        }
                    }
                });
            });
        if let Some(act) = clicked {
            let ids = selected.iter().copied().collect();
            self.story_act(act, ids, peer_id, on_top, backend, events);
        }
    }

    /// A line of the menu was clicked.
    fn story_act(
        &mut self,
        act: StoryAct,
        ids: Vec<i32>,
        peer_id: PeerId,
        on_top: Option<&[i32]>,
        backend: &mut dyn InfoBackend,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        match act {
            StoryAct::Select => self.own.acts.selected.extend(ids),
            StoryAct::Clear => self.own.acts.selected.clear(),
            StoryAct::Pin | StoryAct::Unpin => {
                let Some(on_top) = on_top else {
                    events.push(InfoWrapEvent::Toast(tr::lng_contacts_loading()));
                    return;
                };
                let pin = act == StoryAct::Pin;
                let limit = backend.pinned_stories_limit();
                if pin && pins_after(on_top, &ids, pin).len() > limit {
                    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
                    let text = tr::lng_mediaview_pin_limit(limit);
                    events.push(InfoWrapEvent::Toast(text));
                    return;
                }
                self.own.acts.selected.clear();
                let count = ids.len();
                self.ask(backend, peer_id, "stories", move |backend| {
                    backend.pin_stories(peer_id, &ids, pin)?;
                    Ok(told(act, count))
                });
            }
            StoryAct::Post | StoryAct::Archive | StoryAct::Delete => {
                self.clear_inline_drafts();
                self.own.acts.asks = Some((act, ids));
            }
        }
    }

    /// The question before posts are shown, hidden or deleted.
    fn show_story_question(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) {
        let Some((act, ids)) = self.own.acts.asks.clone() else {
            return;
        };
        let Some(text) = question(act, ids.len()) else {
            return;
        };
        let is_busy = self.is_card_busy();
        let (mut yes, mut no) = (false, false);
        egui::Frame::NONE
            .fill(colors.color("windowBgOver"))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .outer_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let text = egui::RichText::new(text)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowFg"));
                ui.label(text);
                if let Some(error) = &self.own.card_error {
                    ui.colored_label(colors.color("boxTextFgError"), error);
                }
                ui.horizontal(|ui| {
                    let (label, ink) = if act == StoryAct::Delete {
                        (tr::lng_box_delete(), "attentionButtonFg")
                    } else {
                        (tr::lng_box_ok(), "windowActiveTextFg")
                    };
                    let label = egui::RichText::new(label).color(colors.color(ink));
                    yes = ui.add_enabled(!is_busy, egui::Button::new(label)).clicked();
                    no = ui.button(tr::lng_cancel()).clicked();
                    if is_busy {
                        ui.spinner();
                    }
                });
            });
        if no {
            self.card_closed();
            self.own.card_error = None;
            self.own.acts.asks = None;
        } else if yes {
            self.ask_card(Card::Stories, backend, peer_id, move |backend| {
                match act {
                    StoryAct::Delete => backend.delete_stories(peer_id, &ids)?,
                    act => {
                        let shows = act == StoryAct::Post;
                        backend.set_stories_in_profile(peer_id, &ids, shows)?;
                    }
                }
                Ok(told(act, ids.len()))
            });
        }
    }

    /// The answer to the question is here: nothing is chosen any more.
    pub(super) fn stories_changed(&mut self) {
        self.own.acts.asks = None;
        self.own.acts.selected.clear();
    }
}
