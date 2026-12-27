//! From files that came in to messages on their way: checks what the chat allows, opens the send files
//! box, and hands the messages to the upload queue. Used by every place that takes files, and by the
//! separate chat windows.
//!
//! Port origin: `HistoryWidget::confirmSendingFiles`, `showSendingFilesError`, `sendingFilesConfirmed`
//! (`history/history_widget.cpp`) and the same methods of `ScheduledWidget`, `ChatWidget`.

use egui::{Pos2, Ui, Vec2};
use tg_app_core::history::sections_model::{ReplyQuote, SlowModeState};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_chat::media_prepare::PreparedList;
use tg_lang::tr;

use crate::history::attach_files;
use crate::history::backend::{HistoryBackend, HistoryMessage, SendMessageExtended};
use crate::history::compose_boxes::{
    AttachFilesAction, AttachFilesBoxState, AttachFilesSubmission, ScheduleBoxAction,
    ScheduleBoxMode, ScheduleBoxState,
};
use crate::history::file_entry::{Arrived, FileEntry, FilePlace, refused_note};
use crate::history::theme::HistoryColors;

/// The choices of the place that go with the files.
#[derive(Debug, Clone, Default)]
pub struct SendTerms {
    /// The message that is answered.
    pub reply_to: Option<MsgId>,
    /// The quoted part of it.
    pub reply_quote: Option<ReplyQuote>,
    /// Without a sound.
    pub silent: bool,
    /// Who sends.
    pub send_as: Option<PeerId>,
}

/// What the person sees around the box.
#[derive(Debug, Clone)]
pub struct DeskView<'a> {
    /// Where the files go.
    pub place: FilePlace,
    /// Now, Unix time.
    pub now_unix: i64,
    /// Title of the chat.
    pub title: &'a str,
    /// Saved Messages: a time is a reminder.
    pub is_saved: bool,
    /// The time may be "when online".
    pub can_when_online: bool,
}

/// What the box asks for.
#[derive(Debug)]
pub enum DeskAction {
    /// Send the files, at this time if there is one.
    Submit(Box<AttachFilesSubmission>, Option<i32>),
    /// Put the files aside.
    Stash,
    /// The caption is too long.
    CaptionLimit,
    /// Something to tell.
    Note(String),
}

/// What became of the files.
#[derive(Debug, Default)]
pub struct SentFiles {
    /// The new messages, in order.
    pub messages: Vec<HistoryMessage>,
    /// Why nothing was sent: the chat does not allow it now.
    pub note: Option<String>,
    /// The error that stopped the rest; the rest is still in the box.
    pub refused: Option<String>,
    /// The text of the field went out as the caption.
    pub took_text: bool,
}

#[derive(Debug)]
struct Scheduling {
    time: ScheduleBoxState,
    files: Box<AttachFilesSubmission>,
}

/// The ways in, and the box of one window.
#[derive(Debug, Default)]
pub struct FileDesk {
    /// Dialog, drag and drop, clipboard.
    pub entry: FileEntry,
    open_for: Option<FilePlace>,
    /// The caption began as the text of the field.
    took_text: bool,
    text_on_cancel: String,
    scheduling: Option<Scheduling>,
}

/// The note when `list` cannot go to `place` (`GetErrorForSending`, `showSendingFilesError`).
/// `compress` is unknown before the person has chosen.
#[must_use]
pub fn refusal(
    place: FilePlace,
    list: &PreparedList,
    compress: Option<bool>,
    backend: &dyn HistoryBackend,
    now_unix: i64,
) -> Option<String> {
    let rights = backend.file_send_rights(place.peer_id, place.thread);
    if let Some(note) = rights
        .nothing_allowed()
        .or_else(|| rights.refusal(list, compress))
    {
        return Some(note.to_owned());
    }
    if rights.read_only {
        return Some("You can't send messages here.".to_owned());
    }
    if place.scheduled {
        return None;
    }
    let slow = backend.slow_mode_state(place.peer_id);
    match slow.remaining_secs(now_unix) {
        0 if slow.seconds > 0 && !list.can_be_sent_in_slowmode() => {
            Some(tr::lng_slowmode_no_many())
        }
        0 => None,
        left if left <= 60 => Some(tr::lng_slowmode_enabled(&tr::lng_slowmode_seconds(
            i64::from(left),
        ))),
        left => Some(tr::lng_slowmode_enabled(&SlowModeState::format_countdown(
            left,
        ))),
    }
}

impl FileDesk {
    /// Forgets the box: another place is on screen.
    pub fn close(&mut self) {
        self.open_for = None;
        self.took_text = false;
        self.text_on_cancel.clear();
        self.scheduling = None;
    }

    /// The box was opened for `place` with files that were put aside.
    pub fn restored(&mut self, place: FilePlace) {
        self.close();
        self.open_for = Some(place);
    }

    /// Where the open box sends to, if files brought it up.
    #[must_use]
    pub const fn open_for(&self) -> Option<FilePlace> {
        self.open_for
    }

    /// Whether the time is being chosen over the box.
    #[must_use]
    pub const fn asks_time(&self) -> bool {
        self.scheduling.is_some()
    }

    /// Opens the file dialog, or says why nothing can be sent there (`chooseAttach`).
    pub fn choose(
        &mut self,
        place: FilePlace,
        as_photos: Option<bool>,
        backend: &dyn HistoryBackend,
        now_unix: i64,
        ctx: &egui::Context,
    ) -> Option<String> {
        let note = refusal(place, &PreparedList::default(), None, backend, now_unix);
        if note.is_none() {
            self.entry.open_dialog(place, as_photos, ctx);
        }
        note
    }

    /// Puts files that came in into the box, `text` of the field as the caption. Returns what the
    /// person should know (`confirmSendingFiles`).
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        place: FilePlace,
        arrived: Arrived,
        text: &str,
        sendbox: &mut Option<AttachFilesBoxState>,
        is_premium: bool,
        backend: &dyn HistoryBackend,
        now_unix: i64,
        ctx: &egui::Context,
    ) -> Option<String> {
        self.text_on_cancel.push_str(&arrived.text_on_cancel);
        let slowmode = !place.scheduled && backend.slow_mode_state(place.peer_id).seconds > 0;
        let note = refused_note(&arrived.files.refused, is_premium);
        if arrived.files.files.is_empty() && arrived.picture.is_none() {
            return note;
        }
        if let Some(path) = &arrived.replaces {
            // The box may be gone, or the file in it: then nothing is replaced.
            let new = arrived.files.files.into_iter().next();
            let (Some(files), Some(new)) = (sendbox.as_mut(), new) else {
                return note;
            };
            let Some(list) = files.list_with(path, &new) else {
                return note;
            };
            if let Some(refused) = refusal(place, &list, None, backend, now_unix) {
                return Some(refused);
            }
            files.replace(path, new);
            return note;
        }
        let mut before = sendbox.take();
        let mut next = match &before {
            Some(_) => None,
            None => {
                let mut fresh =
                    AttachFilesBoxState::with_files(Default::default(), slowmode, is_premium);
                text.clone_into(&mut fresh.caption);
                if let Some(as_photos) = arrived.as_photos {
                    fresh.way.set_send_images_as_photos(as_photos);
                }
                Some(fresh)
            }
        };
        let Some(target) = before.as_mut().or(next.as_mut()) else {
            return note;
        };
        let count = target.candidates.len();
        target.add_files(arrived.files);
        if let Some(picture) = arrived.picture {
            target.add_picture(picture, ctx);
        }
        if let Some(refused) = refusal(place, &target.prepared, None, backend, now_unix) {
            // The box stays as it was.
            while target.candidates.len() > count {
                target.remove_item(count);
            }
            *sendbox = before;
            return Some(refused);
        }
        if next.is_some() {
            self.open_for = Some(place);
            self.took_text = !text.trim().is_empty();
        }
        *sendbox = before.or(next);
        note
    }

    /// Text from the clipboard that belongs into the field again once the box is gone
    /// (`insertTextOnCancel`).
    pub fn text_back(&mut self, sendbox: &Option<AttachFilesBoxState>) -> Option<String> {
        if sendbox.is_some() || self.text_on_cancel.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.text_on_cancel))
    }

    /// Shows the box, or the choice of the time over it.
    pub fn show_box(
        &mut self,
        ui: &mut Ui,
        view: &DeskView<'_>,
        sendbox: &mut Option<AttachFilesBoxState>,
        colors: &HistoryColors,
    ) -> Option<DeskAction> {
        if sendbox.is_none() {
            self.scheduling = None;
            return None;
        }
        if let Some(scheduling) = &mut self.scheduling {
            let answer = scheduling.time.show(ui, colors, false)?;
            let files = self.scheduling.take()?.files;
            return match answer {
                ScheduleBoxAction::Confirmed { target, .. } => {
                    Some(DeskAction::Submit(files, Some(target.to_time_id())))
                }
                ScheduleBoxAction::Cancelled => None,
            };
        }
        let files = sendbox.as_mut()?;
        files.asks_time = view.place.scheduled;
        // `canSetTtl`: a timer is for one person.
        files.timer_allowed = view.can_when_online && !view.place.scheduled;
        match files.show(ui, colors)? {
            AttachFilesAction::Send(files)
                if files.ttl_seconds.is_some() && !files.can_have_timer() =>
            {
                // The box stays: nothing goes out without the timer that was chosen.
                Some(DeskAction::Note(
                    "Only photos and videos can have a timer. Send them as photos, or turn the timer \
                     off."
                        .to_owned(),
                ))
            }
            AttachFilesAction::Send(files) if view.place.scheduled || files.schedule => {
                let mode = if view.is_saved {
                    ScheduleBoxMode::SetReminder
                } else {
                    ScheduleBoxMode::ScheduleMessage
                };
                let now = i32::try_from(view.now_unix).unwrap_or(i32::MAX);
                self.scheduling = Some(Scheduling {
                    time: ScheduleBoxState::new(mode, now, view.can_when_online, view.title),
                    files,
                });
                ui.ctx().request_repaint();
                None
            }
            AttachFilesAction::Send(files) => Some(DeskAction::Submit(files, None)),
            AttachFilesAction::StashFiles => Some(DeskAction::Stash),
            AttachFilesAction::CaptionLimitExceeded { .. } => Some(DeskAction::CaptionLimit),
            AttachFilesAction::AddFiles => {
                self.entry.open_dialog(view.place, None, ui.ctx());
                None
            }
            AttachFilesAction::Replace(path) => {
                self.entry.open_replace(view.place, path, ui.ctx());
                None
            }
            AttachFilesAction::FilesGone(names) => {
                if sendbox.as_ref().is_some_and(|b| b.candidates.is_empty()) {
                    *sendbox = None;
                }
                Some(DeskAction::Note(gone_note(&names)))
            }
            AttachFilesAction::Cancelled => {
                *sendbox = None;
                None
            }
        }
    }

    /// Hands the files to the upload queue, in order. What is refused stays in the box
    /// (`sendingFilesConfirmed`).
    #[allow(clippy::too_many_arguments)]
    pub fn send(
        &mut self,
        files: &AttachFilesSubmission,
        schedule_date: Option<i32>,
        place: FilePlace,
        terms: &SendTerms,
        sendbox: &mut Option<AttachFilesBoxState>,
        backend: &mut dyn HistoryBackend,
        now_unix: i64,
    ) -> SentFiles {
        let mut done = SentFiles::default();
        let list = PreparedList {
            files: files.groups.iter().flat_map(|g| g.files.clone()).collect(),
            ..PreparedList::default()
        };
        let place = FilePlace {
            scheduled: place.scheduled || schedule_date.is_some(),
            ..place
        };
        let compress = Some(files.way.send_images_as_photos());
        if let Some(note) = refusal(place, &list, compress, &*backend, now_unix) {
            done.note = Some(note);
            return done;
        }
        let mut count = 0;
        for (request, holds) in attach_files::requests_for(files) {
            let request = SendMessageExtended {
                reply_to: terms.reply_to,
                reply_quote: terms.reply_quote.clone(),
                silent: terms.silent || files.silent,
                send_as: terms.send_as,
                schedule_date,
                thread_key: place.thread,
                ..request
            };
            match backend.send_message_extended(place.peer_id, request) {
                Ok(message) => {
                    count += holds;
                    done.messages.push(message);
                }
                Err(error) => {
                    done.refused = Some(error);
                    break;
                }
            }
        }
        if count > 0 {
            done.took_text = std::mem::take(&mut self.took_text);
            if !place.scheduled && backend.slow_mode_state(place.peer_id).seconds > 0 {
                backend.record_slow_mode_send(place.peer_id, now_unix);
            }
        }
        if done.refused.is_none() {
            *sendbox = None;
            self.close();
        } else if count > 0
            && let Some(rest) = sendbox
        {
            rest.drop_sent(count);
        }
        done
    }
}

fn gone_note(names: &[String]) -> String {
    match names {
        [name] => format!("{name} is not there any more or was changed, so it was left out."),
        _ => format!(
            "{} files are not there any more or were changed, so they were left out: {}.",
            names.len(),
            names.join(", ")
        ),
    }
}

/// The attach button in the field of a section; the chat itself has its own.
#[derive(Debug, Clone, Default)]
pub struct AttachButton {
    /// Files can come in.
    pub shown: bool,
    /// Pressed: files as photos, as files, or as the box says.
    pub pressed: Option<Option<bool>>,
}

impl AttachButton {
    /// How much narrower the field is.
    #[must_use]
    pub const fn width(&self) -> f32 {
        if self.shown { 36.0 } else { 0.0 }
    }

    /// Paints the button, with "Photo or Video" and "File" on the right click.
    pub fn show(&mut self, ui: &mut Ui, colors: &HistoryColors) {
        if !self.shown {
            return;
        }
        let (rect, response) = ui.allocate_exact_size(Vec2::new(28.0, 24.0), egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Attach"));
        let color = if response.hovered() || response.has_focus() {
            colors.accent
        } else {
            colors.sub_text_fg
        };
        tg_app_core::ui_icons::paint_style_tinted(
            ui.painter(),
            egui::Rect::from_center_size(
                Pos2::new(rect.center().x, rect.center().y),
                Vec2::splat(32.0),
            ),
            tg_ui::tg_style::st::history_attach.icon,
            color,
        );
        if response.clicked() {
            self.pressed = Some(None);
        }
        response.context_menu(|ui| {
            for (label, as_photos) in [
                (tr::lng_attach_photo_or_video(), true),
                (tr::lng_attach_file(), false),
            ] {
                if ui.button(label).clicked() {
                    self.pressed = Some(Some(as_photos));
                    ui.close();
                }
            }
        });
    }
}
