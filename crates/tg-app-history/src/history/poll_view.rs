//! A poll in a bubble: the question, its kind, the answers with their radio buttons or results,
//! "Add an option" and the line below.
//!
//! Port of `HistoryView::Poll` (`history/view/media/history_view_poll.cpp`): the heights of
//! `countHeight` of its parts and the order of `draw`. One [`PollView`] measures the poll for the
//! bubble and paints it, so nothing is drawn where the layout has no room for it.
//!
//! Not here: the animation of the results.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use tg_history::consts::{FontMetrics, MSG_FILE_MIN_WIDTH, MSG_PADDING};
use tg_history::{GifInput, GifKind, Size, count_gif_current_size};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::{Icon, Pixels, st};

use crate::history::backend::{HistoryMedia, PollAttachment};
use crate::history::look;
use crate::history::media::MediaInteraction;
use crate::history::sections_model::{PollMessageExtras, PollOptionAttachment};
use crate::history::theme::HistoryColors;
use tg_app_core::stand_in::types::MsgId;

const fn px(value: Pixels) -> f32 {
    value.raw() as f32
}

/// `PollAnswerMediaSize()` / `PollAnswerMediaSkip()`.
fn media_size() -> f32 {
    px(st::history_poll_radio.diameter) * 2.0
}

fn media_skip() -> f32 {
    px(st::history_poll_percent_skip) * 2.0
}

/// Height of the date and the usual font.
fn line() -> f32 {
    FontMetrics::default().normal.height as f32
}

/// `CountNicePercent` and `AdjustPercentCount`: whole percents that make a hundred when the votes
/// do. The largest rests are rounded up first, answers with as many votes all together or not at
/// all.
fn nice_percents(votes: &[u32], total: u32) -> Vec<u32> {
    let total = u64::from(total.max(1));
    // What is left of the division, the percents, and whose they are.
    let mut items: Vec<(u64, u64, usize)> = votes
        .iter()
        .enumerate()
        .map(|(index, &votes)| {
            let hundreds = u64::from(votes) * 100;
            (hundreds % total, hundreds / total, index)
        })
        .collect();
    let sum: u64 = items.iter().map(|(_, percent, _)| percent).sum();
    let mut left = 100_u64.saturating_sub(sum);
    if left > 0 && left <= items.len() as u64 {
        items.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for same in items.chunk_by_mut(|a, b| (a.0, a.1) == (b.0, b.1)) {
            if same[0].0 == 0 {
                break;
            }
            if same.len() as u64 <= left {
                left -= same.len() as u64;
                same.iter_mut().for_each(|item| item.1 += 1);
            }
        }
    }
    items.sort_by_key(|item| item.2);
    items
        .into_iter()
        .map(|(_, percent, _)| percent as u32)
        .collect()
}

/// What the line at the bottom is (`Poll::Footer::Layout::Kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FooterKind {
    Label,
    /// Opens the voters.
    Voters,
    /// "Vote" of a poll with several answers, before one is chosen.
    Submit,
}

struct Answer {
    text: Arc<Galley>,
    /// From the top of the options.
    top: f32,
    height: f32,
    /// From the top of the answer.
    text_top: f32,
    media_top: f32,
    votes_extra: f32,
    attachment: Option<PollOptionAttachment>,
}

/// A poll measured at one inner width.
pub(super) struct PollView<'a> {
    poll: &'a PollAttachment,
    inner_w: f32,
    /// What stands above the question, from the corner of the poll.
    media: Option<(&'a HistoryMedia, Rect)>,
    question: Arc<Galley>,
    question_top: f32,
    subtitle_top: f32,
    options_top: f32,
    answers: Vec<Answer>,
    any_media: bool,
    percents: Vec<u32>,
    add_option_top: Option<f32>,
    footer: (FooterKind, String),
    footer_text_top: f32,
    /// The time to the end on a line of its own below the footer.
    timer: Option<String>,
    height: f32,
}

/// Whose results are seen (`Poll::showVotes`).
fn shows_votes(poll: &PollAttachment, extras: Option<&PollMessageExtras>) -> bool {
    let voted = poll.options.iter().any(|option| option.chosen);
    if extras.is_some_and(|extras| extras.hide_results_until_close) {
        return poll.closed;
    }
    voted || poll.closed
}

fn question_font() -> FontId {
    font_id_from_style(st::history_poll_question_font)
}

fn text_font() -> FontId {
    font_id_from_style(st::normal_font)
}

/// The bubble width the poll would like (`Poll::countOptimalSize`).
pub(super) fn optimal_width(
    painter: &Painter,
    poll: &PollAttachment,
    extras: Option<&PollMessageExtras>,
) -> i32 {
    let width = |text: &str, font: FontId| {
        painter
            .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
            .size()
            .x
            .ceil()
    };
    let any_media = extras.is_some_and(has_media);
    let media = if any_media {
        media_size() + media_skip()
    } else {
        0.0
    };
    let left = px(st::history_poll_answer_padding.left);
    let answers = poll
        .options
        .iter()
        .map(|option| left + width(&option.text, text_font()) + media);
    let widest = answers.fold(width(&poll.question, question_font()), f32::max);
    (widest as i32 + MSG_PADDING.horizontal()).max(MSG_FILE_MIN_WIDTH)
}

fn has_media(extras: &PollMessageExtras) -> bool {
    extras.option_attachments.iter().any(Option::is_some)
}

impl<'a> PollView<'a> {
    /// Measures the poll in a bubble `width` wide. `is_top`: nothing stands above it in the
    /// bubble; `info_skip` is the room of the time at the right end of the last line.
    pub(super) fn new(
        painter: &Painter,
        poll: &'a PollAttachment,
        extras: Option<&PollMessageExtras>,
        width: f32,
        is_top: bool,
        info_skip: f32,
        colors: &HistoryColors,
    ) -> Self {
        let inner_w = (width - MSG_PADDING.horizontal() as f32).max(80.0);
        let shows = shows_votes(poll, extras);
        let layout =
            |text: &str, font, wrap| painter.layout(text.to_owned(), font, colors.text_fg, wrap);

        let question = layout(&poll.question, question_font(), inner_w);
        // `Poll::Header::countQuestionTop`.
        let media = poll.media.as_deref().and_then(|media| {
            let side = px(st::history_poll_media_side_skip);
            let size = media_place(media, width - 2.0 * side, info_skip)?;
            let corner = Pos2::new(side, px(st::history_poll_media_top_skip));
            Some((media, Rect::from_min_size(corner, size)))
        });
        let question_top = if let Some((_, place)) = media {
            place.bottom() + px(st::history_poll_media_skip)
        } else if is_top {
            px(st::history_poll_question_top)
        } else {
            px(st::history_poll_question_top) - px(st::msg_file_top_minus)
        };
        let subtitle_top =
            question_top + question.size().y.ceil() + px(st::history_poll_subtitle_skip);
        let options_top = subtitle_top + line() + px(st::history_poll_answers_skip);

        let any_media = extras.is_some_and(has_media);
        let media_w = if any_media {
            media_size() + media_skip()
        } else {
            0.0
        };
        let text_w = (inner_w - px(st::history_poll_answer_padding.left) - media_w).max(1.0);
        let mut top = 0.0;
        let mut answers = Vec::with_capacity(poll.options.len());
        for (index, option) in poll.options.iter().enumerate() {
            let attachment = extras
                .and_then(|extras| extras.option_attachments.get(index).cloned())
                .flatten();
            let text = layout(&option.text, text_font(), text_w);
            let votes = if shows { option.votes } else { 0 };
            let answer = measure_answer(painter, text, votes, shows, attachment, text_w, top);
            top += answer.height;
            answers.push(answer);
        }

        let adds = extras.is_some_and(|extras| extras.open_answers) && !poll.closed;
        if adds {
            top += ((look::icon_size(st::history_poll_choice_right).y
                - px(st::history_poll_filling_height))
                / 2.0)
                .trunc();
        }
        let add_option_top = adds.then_some(options_top + top);
        let mut bottom = options_top + top;
        if adds {
            let padding = st::history_poll_answer_padding_no_media;
            bottom += px(padding.top) + line() + px(padding.bottom);
        }

        // `Poll::Footer::computeLayout`.
        let public = !poll.is_anonymous;
        let voted = poll.options.iter().any(|option| option.chosen);
        let count = i64::from(poll.total_voters);
        let label = match (poll.is_quiz, count) {
            (true, 0) => tr::lng_polls_answers_none(),
            (false, 0) => tr::lng_polls_votes_none(),
            (true, count) => tr::lng_polls_answers_count(count),
            (false, count) => tr::lng_polls_votes_count(count),
        };
        let compact = !public && !poll.multiple_choice;
        let voters_count = if voted && !shows {
            !public
        } else if shows {
            count == 0 || !public
        } else {
            !poll.multiple_choice
        };
        let kind = if compact || voters_count {
            FooterKind::Label
        } else if shows || (voted && public) {
            FooterKind::Voters
        } else {
            FooterKind::Submit
        };
        let mut timer = close_timer_text(poll, tg_app_core::dates::now_unix());
        let words_width = |text: &str, font| {
            painter
                .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
                .size()
                .x
        };
        // `centeredOverlapsInfo`: the time goes below words that reach it.
        let overlaps_info = |width: f32| (inner_w + width) / 2.0 > inner_w - info_skip;
        let mut folded = false;
        let text = match kind {
            // `timerFooterMultiline`.
            FooterKind::Label => {
                let full = timer
                    .as_ref()
                    .map(|timer| format!("{label} \u{b7} {timer}"));
                let full = full.filter(|full| {
                    let width = words_width(full, text_font());
                    !(voted && !shows) && width <= inner_w && !overlaps_info(width)
                });
                folded = full.is_some();
                full.unwrap_or(label)
            }
            FooterKind::Voters => tr::lng_polls_view_votes(count),
            FooterKind::Submit => tr::lng_polls_submit_votes(),
        };
        let top_skip = if adds {
            0.0
        } else {
            px(st::history_poll_total_votes_skip)
        };
        let padding_bottom = MSG_PADDING.bottom as f32;
        let (button_skip, text_y) = if compact {
            (0.0, padding_bottom)
        } else {
            (
                px(st::history_poll_bottom_button_skip),
                top_skip + padding_bottom + px(st::history_poll_bottom_button_top),
            )
        };
        if folded {
            timer = None;
        }
        let last_width = match (&timer, kind) {
            (Some(timer), _) => words_width(timer, text_font()),
            (None, FooterKind::Label) => words_width(&text, text_font()),
            (None, _) => words_width(&text, question_font()),
        };
        let date_skip = if !folded && overlaps_info(last_width) {
            line()
        } else {
            0.0
        };
        let timer_skip = if timer.is_some() { line() } else { 0.0 };
        let height =
            bottom + top_skip + button_skip + line() + timer_skip + date_skip + padding_bottom;
        let votes: Vec<u32> = poll.options.iter().map(|option| option.votes).collect();
        // More votes than voters: nothing can be said in percents.
        let known = poll.total_voters > 0 && votes.iter().all(|v| *v <= poll.total_voters);
        Self {
            poll,
            inner_w,
            media,
            question,
            question_top,
            subtitle_top,
            options_top,
            answers,
            any_media,
            percents: if known {
                nice_percents(&votes, poll.total_voters)
            } else {
                vec![0; votes.len()]
            },
            add_option_top,
            footer: (kind, text),
            footer_text_top: bottom + text_y,
            timer,
            height: height.ceil(),
        }
    }

    /// `Poll::countCurrentSize`.
    pub(super) const fn height(&self) -> f32 {
        self.height
    }

    /// What stands above the question and its place from the corner of the poll; the caller paints
    /// it as any media of a bubble.
    pub(super) const fn media(&self) -> Option<(&'a HistoryMedia, Rect)> {
        self.media
    }

    /// Paints the poll with its left edge and top at `origin` and returns what was pressed.
    /// `bubble` is the colour of the bubble under it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &self,
        ui: &mut Ui,
        msg_id: MsgId,
        origin: Pos2,
        extras: Option<&PollMessageExtras>,
        outgoing: bool,
        bubble: Color32,
        colors: &HistoryColors,
    ) -> Option<MediaInteraction> {
        let left = origin.x + MSG_PADDING.left as f32;
        let at = |y: f32| Pos2::new(left, origin.y + y);
        let look = PollLook::new(outgoing, colors);
        ui.painter()
            .galley(at(self.question_top), Arc::clone(&self.question), look.text);
        let subtitle = match (self.poll.closed, self.poll.is_quiz, self.poll.is_anonymous) {
            (true, ..) => tr::lng_polls_closed(),
            (_, true, true) => tr::lng_polls_anonymous_quiz(),
            (_, true, false) => tr::lng_polls_public_quiz(),
            (_, false, true) => tr::lng_polls_anonymous(),
            (_, false, false) => tr::lng_polls_public(),
        };
        let subtitle = ui
            .painter()
            .layout_no_wrap(subtitle, text_font(), look.date);
        let voters_left = subtitle.size().x.ceil() + px(st::history_poll_recent_voters_skip);
        ui.painter()
            .galley(at(self.subtitle_top), subtitle, look.date);
        self.paint_recent_voters(
            ui,
            at(self.subtitle_top) + Vec2::new(voters_left, 0.0),
            bubble,
            colors,
        );

        let shows = shows_votes(self.poll, extras);
        let mut action = None;
        for index in 0..self.answers.len() {
            let pressed = self.show_answer(ui, msg_id, index, at(0.0), shows, &look, colors);
            action = action.or(pressed);
        }
        if let Some(top) = self.add_option_top
            && self.show_add_option(ui, msg_id, at(top), &look, colors)
        {
            action = Some(MediaInteraction::OpenAddPollOption(msg_id));
        }
        if self.show_footer(ui, msg_id, at(self.footer_text_top), &look) {
            action = Some(MediaInteraction::OpenPollVoters(msg_id));
        }
        self.show_timer(ui, msg_id, at(self.footer_text_top), &look);
        // The explanation of a quiz: a click on the icon beside the kind shows it.
        if shows
            && self.poll.is_quiz
            && let Some(text) = self.poll.explanation.as_ref().filter(|t| !t.is_empty())
        {
            let icon = if outgoing {
                st::history_quiz_explain_out
            } else {
                st::history_quiz_explain_in
            };
            let size = look::icon_size(icon);
            let pos = at(self.subtitle_top)
                + Vec2::new(self.inner_w - size.x, ((line() - size.y) / 2.0).trunc());
            look::paint_icon(ui.painter(), pos, icon, None, colors);
            ui.interact(
                Rect::from_min_size(pos, size),
                Id::unique(("tg_poll_explanation", msg_id.0)),
                Sense::click(),
            )
            .on_hover_text(text);
        }
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn show_answer(
        &self,
        ui: &mut Ui,
        msg_id: MsgId,
        index: usize,
        origin: Pos2,
        shows: bool,
        look: &PollLook,
        colors: &HistoryColors,
    ) -> Option<MediaInteraction> {
        let answer = &self.answers[index];
        let option = &self.poll.options[index];
        let top = origin.y + self.options_top + answer.top;
        let row = Rect::from_min_size(
            Pos2::new(origin.x, top),
            Vec2::new(self.inner_w, answer.height),
        );
        let resp = ui.interact(
            row,
            Id::unique(("tg_poll_opt", msg_id.0, index)),
            Sense::click(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, !shows, option.chosen, &option.text)
        });
        let can_vote = !self.poll.closed;
        if resp.hovered() && can_vote {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let text_left = origin.x + px(st::history_poll_answer_padding.left);
        let text_top = top + answer.text_top;
        let media_w = if self.any_media {
            media_size() + media_skip()
        } else {
            0.0
        };
        let bar_w = (self.inner_w - px(st::history_poll_answer_padding.left) - media_w).max(1.0);
        if shows {
            let percent = self.percents[index];
            let words = format!("{percent}%");
            let galley = ui
                .painter()
                .layout_no_wrap(words, question_font(), look.text);
            let x = text_left - galley.size().x.ceil() - px(st::history_poll_percent_skip);
            ui.painter()
                .galley(Pos2::new(x, text_top), galley, look.text);
            if option.votes > 0 {
                let multiline = answer.text.size().y > line() + 1.0 || answer.votes_extra > 0.0;
                let y = if !multiline {
                    text_top
                } else if answer.votes_extra > 0.0 {
                    text_top + answer.text.size().y
                } else {
                    text_top + answer.text.size().y - line()
                };
                let votes = votes_text(option.votes);
                let galley = ui.painter().layout_no_wrap(votes, text_font(), look.date);
                let x =
                    text_left + bar_w - px(st::history_poll_filling_right) - galley.size().x.ceil();
                ui.painter().galley(Pos2::new(x, y), galley, look.date);
            }
            let content = answer.text.size().y + answer.votes_extra;
            let bar_top = text_top + line().max(content) + px(st::history_poll_filling_top);
            let bar = Rect::from_min_size(
                Pos2::new(text_left, bar_top),
                Vec2::new(
                    bar_w - px(st::history_poll_filling_right),
                    px(st::history_poll_filling_height),
                ),
            );
            self.paint_filling(ui.painter(), index, bar, look, colors);
        } else {
            self.paint_radio(
                ui,
                index,
                Pos2::new(origin.x, text_top),
                &resp,
                look,
                colors,
            );
        }
        let mut action = None;
        if let Some(attachment) = &answer.attachment {
            let side = media_size();
            let place = Rect::from_min_size(
                Pos2::new(origin.x + self.inner_w - side, top + answer.media_top),
                Vec2::splat(side),
            );
            let id = Id::unique(("tg_poll_opt_media", msg_id.0, index));
            if show_attachment(ui, id, place, attachment, look, colors)
                && let PollOptionAttachment::Link { url, .. } = attachment
            {
                action = Some(MediaInteraction::OpenLink(url.clone()));
            }
        }
        ui.painter().galley(
            Pos2::new(text_left, text_top),
            Arc::clone(&answer.text),
            look.text,
        );
        // The first answer to a quiz counts (`Poll::sendMultiOptions`, `sendingVotes`).
        let answered = self.poll.is_quiz && !self.poll.sending.is_empty();
        if action.is_none() && resp.clicked() && can_vote && !answered {
            action = Some(MediaInteraction::VotePoll {
                msg_id,
                option_index: index,
            });
        }
        action
    }

    /// `Poll::Options::paintRadio`.
    fn paint_radio(
        &self,
        ui: &Ui,
        index: usize,
        top_left: Pos2,
        resp: &egui::Response,
        look: &PollLook,
        colors: &HistoryColors,
    ) {
        let radio = &st::history_poll_radio;
        let thickness = px(radio.thickness);
        let outer = Rect::from_min_size(top_left, Vec2::splat(px(radio.diameter)));
        let rect = outer.shrink(thickness / 2.0);
        let corners = if self.poll.multiple_choice {
            CornerRadius::same(px(st::history_poll_checkbox_radius) as u8)
        } else {
            CornerRadius::same((rect.width() / 2.0) as u8)
        };
        if self.poll.sending.contains(&index) {
            paint_vote_on_its_way(ui, rect, thickness, look.service);
            return;
        }
        if self.poll.options[index].chosen {
            ui.painter().rect_filled(outer, corners, look.link);
            look::paint_icon_in_center(ui.painter(), outer, look.chosen_icon, None, colors);
            return;
        }
        let opacity = if resp.hovered() {
            st::history_poll_radio_opacity_over
        } else {
            st::history_poll_radio_opacity
        };
        ui.painter().rect_stroke(
            rect,
            corners,
            Stroke::new(thickness, look.date.gamma_multiply(opacity as f32)),
            StrokeKind::Middle,
        );
    }

    /// `Poll::Options::paintFilling`: the bar of an answer and the mark of a chosen one.
    fn paint_filling(
        &self,
        painter: &Painter,
        index: usize,
        bar: Rect,
        look: &PollLook,
        colors: &HistoryColors,
    ) {
        let option = &self.poll.options[index];
        // Only a quiz has a right answer; in a poll each is as good.
        let correct = option.correct || (option.chosen && !self.poll.is_quiz);
        let (color, icon) = if option.chosen && !correct {
            (
                look::named(colors, "boxTextFgError"),
                st::history_poll_choice_wrong,
            )
        } else if option.chosen && self.poll.is_quiz && !look.outgoing {
            (
                look::named(colors, "boxTextFgGood"),
                st::history_poll_choice_right,
            )
        } else {
            (look.file_bg, look.right_icon)
        };
        let radius = CornerRadius::same(px(st::history_poll_filling_radius) as u8);
        let faint = color.gamma_multiply(st::history_poll_filling_bg_opacity as f32);
        painter.rect_filled(bar, radius, faint);
        if option.chosen || correct {
            let size = look::icon_size(icon);
            let mark = Rect::from_min_size(
                Pos2::new(
                    bar.left() - px(st::history_poll_percent_skip) - size.x,
                    bar.top() - ((size.y - bar.height()) / 2.0).trunc(),
                ),
                size,
            );
            let corners = if self.poll.multiple_choice {
                CornerRadius::same(px(st::history_poll_checkbox_radius) as u8)
            } else {
                CornerRadius::same((size.x / 2.0).round() as u8)
            };
            painter.rect_filled(mark, corners, color);
            look::paint_icon(painter, mark.min, icon, None, colors);
        }
        let min = px(st::history_poll_filling_min);
        let filling = self.percents[index].min(100) as f32 / 100.0;
        let width = (min + (bar.width() - min) * filling).round();
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(width, bar.height())),
            radius,
            color,
        );
    }

    /// `Poll::AddOption::draw`.
    fn show_add_option(
        &self,
        ui: &mut Ui,
        msg_id: MsgId,
        top_left: Pos2,
        look: &PollLook,
        colors: &HistoryColors,
    ) -> bool {
        let padding = st::history_poll_answer_padding_no_media;
        let height = px(padding.top) + line() + px(padding.bottom);
        let row = Rect::from_min_size(top_left, Vec2::new(self.inner_w, height));
        let resp = ui.interact(
            row,
            Id::unique(("tg_poll_add_opt_btn", msg_id.0)),
            Sense::click(),
        );
        let label = tr::lng_polls_add_option();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let text_top = row.top() + px(padding.top);
        let icon = st::poll_box_outline_poll_add_icon;
        let size = look::icon_size(icon);
        let diameter = px(st::history_poll_radio.diameter);
        let icon_pos = Pos2::new(
            row.left() + ((diameter - size.x) / 2.0).trunc(),
            text_top + ((line() - size.y) / 2.0).trunc(),
        );
        look::paint_icon(ui.painter(), icon_pos, icon, Some(look.date), colors);
        let text_left = row.left() + px(st::history_poll_answer_padding.left);
        paint_line(
            ui,
            Pos2::new(text_left, text_top),
            label,
            text_font(),
            look.date,
        );
        resp.clicked()
    }

    /// `Poll::Header::paintRecentVoters`: the last voter lies on the others at the left.
    fn paint_recent_voters(
        &self,
        ui: &Ui,
        left_top: Pos2,
        bubble: Color32,
        colors: &HistoryColors,
    ) {
        let size = px(st::history_poll_recent_voter_size);
        let step = px(st::history_poll_recent_voter_skip);
        for (index, (peer, name)) in self.poll.recent_voters.iter().enumerate().rev() {
            let corner = left_top + Vec2::new(index as f32 * step, 0.0);
            let place = Rect::from_min_size(corner, Vec2::splat(size));
            if !tg_ui::userpic_images::paint_userpic_image_in_shape(ui.painter(), place, peer.0) {
                let colors = colors.ui_colors();
                tg_ui::userpic::EmptyUserpic::for_peer(peer.bare(), name, &colors).paint_for_peer(
                    ui.painter(),
                    place,
                    peer.0,
                );
            }
            let ring = Stroke::new(px(st::line_width), bubble);
            ui.painter().circle_stroke(place.center(), size / 2.0, ring);
        }
    }

    /// The time to the end: the line below the footer, the day of the end over it and the next
    /// second.
    fn show_timer(&self, ui: &Ui, msg_id: MsgId, footer: Pos2, look: &PollLook) {
        let now = tg_app_core::dates::now_unix();
        let Some(words) = close_timer_text(self.poll, now) else {
            return;
        };
        let left = self.poll.closes_at.unwrap_or(now) - now;
        let next = if left > DAY_SECS { left % DAY_SECS } else { 0 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(next.max(1).unsigned_abs()));
        let words = self.timer.clone().unwrap_or(words);
        let galley = ui.painter().layout_no_wrap(words, text_font(), look.date);
        let width = galley.size().x;
        let place = if self.timer.is_some() {
            let x = footer.x + ((self.inner_w - width) / 2.0).trunc();
            let place =
                Rect::from_min_size(Pos2::new(x, footer.y + line()), Vec2::new(width, line()));
            ui.painter().galley(place.min, galley, look.date);
            place
        } else {
            let full = ui
                .painter()
                .layout_no_wrap(self.footer.1.clone(), text_font(), look.date)
                .size()
                .x;
            let x = footer.x + ((self.inner_w - full) / 2.0).trunc() + full - width;
            Rect::from_min_size(Pos2::new(x, footer.y), Vec2::new(width, line()))
        };
        if let Some(closes_at) = self.poll.closes_at {
            ui.interact(
                place,
                Id::unique(("tg_poll_timer", msg_id.0)),
                Sense::hover(),
            )
            .on_hover_text(tg_app_core::dates::date_time_full(closes_at));
        }
    }

    /// The line at the bottom (`Poll::Footer::draw`); true when it was pressed.
    fn show_footer(&self, ui: &mut Ui, msg_id: MsgId, line_start: Pos2, look: &PollLook) -> bool {
        let (kind, text) = &self.footer;
        let (font, color) = match kind {
            FooterKind::Label => (text_font(), look.date),
            FooterKind::Submit => (question_font(), look.date),
            FooterKind::Voters => (question_font(), look.link),
        };
        let galley = ui.painter().layout_no_wrap(text.clone(), font, color);
        let left = line_start.x + ((self.inner_w - galley.size().x) / 2.0).trunc();
        ui.painter()
            .galley(Pos2::new(left, line_start.y), galley, color);
        if *kind != FooterKind::Voters {
            return false;
        }
        let rect = Rect::from_min_size(line_start, Vec2::new(self.inner_w, line()))
            .expand2(Vec2::new(0.0, px(st::history_poll_bottom_button_top)));
        let resp = ui.interact(
            rect,
            Id::unique(("tg_poll_voters_btn", msg_id.0)),
            Sense::click(),
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        resp.clicked()
    }
}

/// The words about the end of an open poll (`Poll::Footer::closeTimerText`).
fn close_timer_text(poll: &PollAttachment, now: i64) -> Option<String> {
    let left = poll.closes_at.filter(|_| !poll.closed)? - now;
    if left <= 0 {
        return None;
    }
    let days = left / DAY_SECS;
    if days > 0 {
        return Some(if poll.hides_results {
            tr::lng_polls_results_in_days(days)
        } else {
            tr::lng_polls_ends_in_days(days)
        });
    }
    // `Ui::FormatDurationText`.
    let (hours, minutes, seconds) = (left / 3600, left % 3600 / 60, left % 60);
    let time = if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    };
    Some(if poll.hides_results {
        tr::lng_polls_results_in_time(&time)
    } else {
        tr::lng_polls_ends_in_time(&time)
    })
}

const DAY_SECS: i64 = 86400;

/// Width and height of what stands above the question (`Poll::Header::countTopMediaHeight`), when
/// it is something the bubble can show there.
fn media_place(media: &HistoryMedia, width: f32, info_width: f32) -> Option<Vec2> {
    let width = width.max(1.0);
    match media {
        HistoryMedia::Photo(photo) if photo.width > 0 && photo.height > 0 => {
            let height = (photo.height as f32 * width / photo.width as f32).floor();
            Some(Vec2::new(width, height.max(1.0)))
        }
        HistoryMedia::Photo(_) | HistoryMedia::Sticker(_) => {
            Some(Vec2::new(width, px(st::history_poll_media_height)))
        }
        HistoryMedia::Video(video) => {
            let input = GifInput {
                kind: if video.is_gif {
                    GifKind::Gif
                } else {
                    GifKind::VideoFile
                },
                dimensions: Size::new(video.width, video.height),
                has_bubble: true,
                min_width_for_media: info_width as i32,
                info_width: info_width as i32,
                ..GifInput::default()
            };
            let size = count_gif_current_size(&input, width as i32);
            Some(Vec2::new(size.width as f32, size.height as f32))
        }
        // `Poll::Header::countAttachHeight`: the row of the file as in any message.
        HistoryMedia::Document(document) => {
            let look = if document.thumb_rgb.is_some() {
                tg_history::consts::MSG_FILE_THUMB_LAYOUT
            } else {
                tg_history::consts::MSG_FILE_LAYOUT
            };
            let height = look.padding.vertical() + look.thumb_size;
            Some(Vec2::new(width, height as f32))
        }
        HistoryMedia::Location(_) => {
            let map = px(st::location_size.height) * width / px(st::location_size.width);
            Some(Vec2::new(width, map.round()))
        }
        _ => None,
    }
}

/// The place of the media itself: a sticker stands whole in a coloured box.
pub(super) fn media_frame(
    ui: &Ui,
    media: &HistoryMedia,
    place: Rect,
    outgoing: bool,
    colors: &HistoryColors,
) -> Rect {
    let HistoryMedia::Sticker(sticker) = media else {
        return place;
    };
    let name = if outgoing {
        "msgFileOutBg"
    } else {
        "msgFileInBg"
    };
    let radius = CornerRadius::same(px(st::round_radius_large) as u8);
    ui.painter()
        .rect_filled(place, radius, look::named(colors, name));
    let own = Vec2::new(sticker.width.max(1) as f32, sticker.height.max(1) as f32);
    let scale = (place.width() / own.x).min(place.height() / own.y);
    Rect::from_center_size(place.center(), own * scale)
}

/// `Lang::FormatCountDecimal`.
fn votes_text(votes: u32) -> String {
    let digits = votes.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `Poll::Options::countAnswerGeometry`.
fn measure_answer(
    painter: &Painter,
    text: Arc<Galley>,
    votes: u32,
    shows: bool,
    attachment: Option<PollOptionAttachment>,
    text_w: f32,
    top: f32,
) -> Answer {
    let media = if attachment.is_some() {
        media_size()
    } else {
        0.0
    };
    let padding = if attachment.is_some() {
        st::history_poll_answer_padding
    } else {
        st::history_poll_answer_padding_no_media
    };
    let text_h = text.size().y.ceil();
    let multiline = text_h > line() + 1.0;
    // `countVotesExtraHeight`: the count goes on a line of its own when the last one is full.
    let votes_extra = if votes > 0 {
        let count = painter
            .layout_no_wrap(votes_text(votes), text_font(), Color32::WHITE)
            .size()
            .x;
        let last = text.rows.last().map_or(0.0, |row| row.size.x);
        let room = px(st::history_poll_filling_right) + px(st::history_poll_percent_skip);
        if last + count + room <= text_w {
            0.0
        } else {
            line()
        }
    } else {
        0.0
    };
    let filling = if shows && (media > 0.0 || multiline || votes_extra > 0.0) {
        text_h.max(line())
            + votes_extra
            + px(st::history_poll_filling_top)
            + ((px(st::history_poll_filling_height)
                + look::icon_size(st::history_poll_choice_right).y)
                / 2.0)
                .trunc()
    } else {
        0.0
    };
    let text_top = px(padding.top) + ((media - text_h) / 2.0).trunc().max(0.0);
    let media_top = text_top + ((text_h - media) / 2.0).trunc();
    let bottom = (text_top + text_h.max(filling)).max(media_top + media);
    Answer {
        text,
        top,
        height: bottom + px(padding.bottom),
        text_top,
        media_top,
        votes_extra,
        attachment,
    }
}

fn paint_line(ui: &Ui, pos: Pos2, text: String, font: FontId, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text, font, color);
    ui.painter().galley(pos, galley, color);
}

/// The square of what is attached to an answer; true when it was pressed. A picture has only its
/// name here, so both kinds are the placeholder of tdesktop (`webpagePlaceholder`).
fn show_attachment(
    ui: &mut Ui,
    id: Id,
    place: Rect,
    attachment: &PollOptionAttachment,
    look: &PollLook,
    colors: &HistoryColors,
) -> bool {
    let radius = CornerRadius::same(px(st::history_poll_answer_thumb_radius) as u8);
    let bar = look.reply_bar;
    ui.painter()
        .rect_filled(place, radius, bar.gamma_multiply(REPLY_BG_OPACITY));
    let icon = match attachment {
        PollOptionAttachment::Link { .. } => look.link_icon,
        PollOptionAttachment::Media { .. } => st::menu_icon_photo,
    };
    look::paint_icon_in_center(ui.painter(), place, icon, Some(bar), colors);
    let resp = ui.interact(place, id, Sense::click());
    let name = attachment.display_badge();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(name).clicked()
}

/// `kDefaultBgOpacity` of the cache of a reply.
const REPLY_BG_OPACITY: f32 = 0.12;

/// A turning arc in the circle of an answer (`_sendingAnimation`).
fn paint_vote_on_its_way(ui: &Ui, rect: Rect, thickness: f32, color: Color32) {
    let turn = (ui.input(|i| i.time) % 1.2 / 1.2) as f32 * std::f32::consts::TAU;
    let radius = rect.width() / 2.0;
    let points: Vec<Pos2> = (0..=16)
        .map(|i| {
            let angle = turn + i as f32 / 16.0 * std::f32::consts::PI;
            rect.center() + radius * Vec2::angled(angle)
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(thickness, color)));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
}

/// Colours and icons of `MessageStyle` for one side.
struct PollLook {
    outgoing: bool,
    text: Color32,
    date: Color32,
    /// `msgFileThumbLinkFg`.
    link: Color32,
    /// `msgServiceFg`.
    service: Color32,
    /// `msgFileBg`.
    file_bg: Color32,
    reply_bar: Color32,
    chosen_icon: Icon,
    right_icon: Icon,
    link_icon: Icon,
}

impl PollLook {
    fn new(outgoing: bool, colors: &HistoryColors) -> Self {
        let side = |incoming, own| look::named(colors, if outgoing { own } else { incoming });
        Self {
            outgoing,
            text: side("historyTextInFg", "historyTextOutFg"),
            date: side("msgInDateFg", "msgOutDateFg"),
            link: side("msgFileThumbLinkInFg", "msgFileThumbLinkOutFg"),
            service: side("msgInServiceFg", "msgOutServiceFg"),
            file_bg: side("msgFileInBg", "msgFileOutBg"),
            reply_bar: side("msgInReplyBarColor", "msgOutReplyBarColor"),
            chosen_icon: if outgoing {
                st::history_poll_out_chosen
            } else {
                st::history_poll_in_chosen
            },
            right_icon: if outgoing {
                st::history_poll_out_choice_right
            } else {
                st::history_poll_in_choice_right
            },
            link_icon: if outgoing {
                st::history_poll_link_out_icon
            } else {
                st::history_poll_link_in_icon
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percents_make_a_hundred_and_equal_votes_look_equal() {
        assert_eq!(nice_percents(&[1, 1, 1], 3), [33, 33, 33]);
        assert_eq!(nice_percents(&[2, 1], 3), [67, 33]);
        assert_eq!(nice_percents(&[0, 0], 0), [0, 0]);
        assert_eq!(votes_text(1_234_567), "1,234,567");
    }

    /// "+ Add Option" and the attachments used to be painted over the question and the time.
    #[test]
    fn answers_the_new_option_and_the_last_line_do_not_overlap() {
        let ctx = egui::Context::default();
        tg_ui::fonts::ensure_tdesktop_fonts(&ctx);
        let option = |text: &str, votes| crate::history::backend::PollOption {
            text: text.to_owned(),
            votes,
            chosen: votes == 2,
            correct: false,
        };
        let poll = PollAttachment {
            question: "Where do we meet?".to_owned(),
            is_quiz: false,
            is_anonymous: true,
            multiple_choice: false,
            closed: false,
            options: vec![option("At the station", 2), option("In the park", 1)],
            total_voters: 3,
            explanation: None,
            sending: Vec::new(),
            ..Default::default()
        };
        let extras = PollMessageExtras {
            open_answers: true,
            option_attachments: vec![
                Some(PollOptionAttachment::Link {
                    url: "https://example.com".to_owned(),
                    title: None,
                }),
                None,
            ],
            ..PollMessageExtras::default()
        };
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let palette = tg_app_core::stand_in::theme::Palette::day();
            let colors = look::history_colors(&palette);
            let view = PollView::new(
                ui.painter(),
                &poll,
                Some(&extras),
                300.0,
                true,
                60.0,
                &colors,
            );
            assert!(view.question_top + view.question.size().y <= view.subtitle_top);
            assert!(view.subtitle_top + line() <= view.options_top);
            let first = &view.answers[0];
            assert!(first.height >= media_size());
            assert!(view.answers[1].top >= first.top + first.height);
            let last = &view.answers[1];
            let add = view.add_option_top.expect("answers are open");
            assert!(add >= view.options_top + last.top + last.height);
            assert!(view.footer_text_top >= add + line());
            assert!(view.height() >= view.footer_text_top + line());
        });
        out.textures_delta.clear();
    }
}
