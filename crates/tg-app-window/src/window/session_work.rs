//! What the window asks the server for itself, away from the thread that draws: the owner of a set
//! of stickers changes it, and the sets on a photo are looked up.

use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::info::backend::InfoBackend;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::session_api::{AppSession, StickerSetPreview};
use tg_app_core::settings::backend::LANGUAGE_QUEUE;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_app_info::boxes::BoxKind;
use tg_app_info::boxes::attached_stickers::{AttachedStickersOutcome, classify_attached_stickers};
use tg_app_info::boxes::compose_ai::AiComposeTone;
use tg_app_info::boxes::sticker_set::{StickerSetBoxState, StickerSetOwnerAction};

use super::WindowController;

type End = Box<dyn FnOnce(&mut WindowController, &egui::Context) + Send>;

/// Changes of sets go out one after another, in the order of the clicks.
const OWN_SETS: PeerId = PeerId(0);

/// The set as it is now, or why it was not changed and the set as the server has it.
type SetAnswer = Result<Option<StickerSetPreview>, (String, Option<StickerSetPreview>)>;

/// The box shows a change before the server has it: after a refusal it needs the set again.
fn or_as_it_is(
    session: &mut dyn AppSession,
    answer: Result<Option<StickerSetPreview>, String>,
    name: &str,
    is_emoji: bool,
) -> SetAnswer {
    answer.map_err(|error| (error, session.resolve_sticker_set(name, is_emoji).ok()))
}

/// Questions of the window without an answer.
#[derive(Default)]
pub(super) struct SessionWork {
    running: Vec<(String, Later<End>)>,
    /// Counts the changes of own sets.
    set_changes: u64,
}

/// What was on screen when something was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClickedAt {
    chat: Option<PeerId>,
    boxes: usize,
}

fn set_box(preview: StickerSetPreview) -> BoxKind {
    BoxKind::StickerSet(StickerSetBoxState::from_preview(preview))
}

impl WindowController {
    /// Asks with `ask` and gives the answer to `end`. Nothing happens while the same is being
    /// asked already.
    fn ask_session<T: Send + 'static>(
        &mut self,
        ctx: &egui::Context,
        about: String,
        chat: Option<PeerId>,
        ask: impl FnOnce(&mut dyn AppSession) -> T + Send + 'static,
        end: impl FnOnce(&mut Self, &egui::Context, T) + Send + 'static,
    ) {
        if self
            .session_work
            .running
            .iter()
            .any(|(asked, _)| *asked == about)
        {
            return;
        }
        let later = Later::ask_session(&mut *self.session_backend, chat, move |session| -> End {
            let answer = ask(session);
            Box::new(move |window, ctx| end(window, ctx, answer))
        });
        self.session_work.running.push((about, later));
        self.settle_session_work(ctx);
    }

    /// Handles the answers that came in.
    pub(super) fn settle_session_work(&mut self, ctx: &egui::Context) {
        for (about, later) in std::mem::take(&mut self.session_work.running) {
            match later.poll_in_session(&*self.session_backend) {
                Progress::Waiting => self.session_work.running.push((about, later)),
                Progress::Done(end) => end(self, ctx),
                Progress::Lost => self.show_toast(user_error::no_answer_text()),
            }
        }
    }

    /// Reports the advertisement of a video, and tells what the server said.
    pub(super) fn report_video_ad(&mut self, ctx: &egui::Context, random_id: Vec<u8>) {
        use tg_app_core::core_types::dto::sponsored::SponsoredReportOutcome;
        let about = format!("ad {random_id:?}");
        let report = move |session: &mut dyn AppSession| {
            let extras = HistoryBackend::as_layer233_extras_mut(session)?;
            let outcome = extras.report_sponsored_message(&random_id, &[]);
            Some(outcome.unwrap_or_else(SponsoredReportOutcome::Error))
        };
        self.ask_session(ctx, about, None, report, |window, _, outcome| {
            window.show_toast(match outcome {
                None => return,
                // Nothing is reported yet: the server asks what is wrong with the ad.
                Some(SponsoredReportOutcome::ChooseOption { title, .. }) => title,
                Some(SponsoredReportOutcome::Error(raw)) => {
                    user_error::toast_error("messages.reportSponsoredMessage", &raw)
                }
                Some(SponsoredReportOutcome::PremiumRequired) => {
                    "Telegram Premium is required to hide advertisements.".to_owned()
                }
                Some(SponsoredReportOutcome::AdsHidden | SponsoredReportOutcome::Silence) => {
                    "Sponsored messages hidden".to_owned()
                }
                Some(SponsoredReportOutcome::Reported) => "Sponsored message reported".to_owned(),
            });
        });
    }

    /// Switches the program to another language.
    pub(super) fn switch_language(&mut self, ctx: &egui::Context, code: String) {
        let asked = code.clone();
        let ask = move |s: &mut dyn AppSession| InfoBackend::set_language(s, &asked);
        let about = format!("language {code}");
        let lane = Some(LANGUAGE_QUEUE);
        self.ask_session(
            ctx,
            about,
            lane,
            ask,
            move |window, _, answer| match answer {
                Ok(()) => {
                    window.strings.refresh();
                    window.show_toast(format!("Language switched to '{code}'"));
                }
                Err(raw) => window.show_user_error(user_error::switch_language(&raw)),
            },
        );
    }

    /// Joins the chats of a shared folder.
    pub(super) fn join_folder(&mut self, ctx: &egui::Context, slug: String, peers: Vec<PeerId>) {
        let about = format!("folder {slug}");
        let ask = move |s: &mut dyn AppSession| s.join_chatlist_invite(&slug, &peers);
        self.ask_session(ctx, about, None, ask, |window, _, answer| match answer {
            Ok(count) => window.show_toast(format!("Added folder with {count} chat(s)")),
            Err(raw) => window.show_user_error(user_error::join_chatlist(&raw)),
        });
    }

    /// The open box of the set, if there is one.
    fn box_of_set(&mut self, id: u64, name: &str) -> Option<&mut StickerSetBoxState> {
        match self.box_host.top_kind_mut() {
            Some(BoxKind::StickerSet(set)) => {
                let is_same = (id != 0 && set.set_id == id)
                    || (!name.is_empty() && set.short_name.eq_ignore_ascii_case(name));
                is_same.then_some(set)
            }
            _ => None,
        }
    }

    /// Does what the owner of a set clicked in its box.
    pub(super) fn change_own_set(&mut self, ctx: &egui::Context, action: StickerSetOwnerAction) {
        let what = format!(" {action:?}");
        let mut running = self.session_work.running.iter().rev();
        let last = running.find(|(about, _)| about.starts_with("own set "));
        if last.is_some_and(|(about, _)| about.ends_with(&what)) {
            // Clicked twice. The same after another change is a change again: there and back.
            return;
        }
        self.session_work.set_changes += 1;
        let about = format!("own set {}{what}", self.session_work.set_changes);
        let is_emoji = match self.box_host.top_kind_mut() {
            Some(BoxKind::StickerSet(set)) => set.is_emoji,
            _ => false,
        };
        let lane = Some(OWN_SETS);
        match action {
            StickerSetOwnerAction::RenamePack {
                set_id,
                short_name,
                new_title,
            } => {
                let (name, title) = (short_name.clone(), new_title.clone());
                let ask = move |s: &mut dyn AppSession| {
                    let answer = s.rename_sticker_set_preview(set_id, &name, &title);
                    or_as_it_is(s, answer, &name, is_emoji)
                };
                self.ask_session(ctx, about, lane, ask, move |window, _, answer| {
                    if let Err((error, _)) = &answer
                        && let Some(set) = window.box_of_set(set_id, &short_name)
                        && !set.rename_open
                    {
                        // What was typed is there for another try.
                        set.rename_open = true;
                        set.rename_draft.clone_from(&new_title);
                        set.rename_error = Some(user_error::box_error("own set", error));
                    }
                    let shown = answer.as_ref().ok().and_then(Option::as_ref);
                    let title = shown.map_or(new_title, |p| p.title.clone());
                    let done = format!("Renamed sticker pack to \"{title}\"");
                    window.own_set_changed((set_id, &short_name), answer, done);
                });
            }
            StickerSetOwnerAction::ReorderSticker {
                set_id,
                short_name,
                document_id,
                new_position,
            } => {
                let name = short_name.clone();
                let ask = move |s: &mut dyn AppSession| {
                    let answer =
                        s.change_sticker_position_preview(set_id, &name, document_id, new_position);
                    or_as_it_is(s, answer, &name, is_emoji)
                };
                self.ask_session(ctx, about, lane, ask, move |window, _, answer| {
                    let done = format!("Moved sticker to position #{}", new_position + 1);
                    window.own_set_changed((set_id, &short_name), answer, done);
                });
            }
            StickerSetOwnerAction::RemoveSticker {
                set_id,
                short_name,
                document_id,
            } => {
                let name = short_name.clone();
                let ask = move |s: &mut dyn AppSession| {
                    let answer = s.remove_sticker_from_set_preview(set_id, &name, document_id);
                    or_as_it_is(s, answer, &name, is_emoji)
                };
                self.ask_session(ctx, about, lane, ask, move |window, _, answer| {
                    let done = "Removed sticker from pack".to_owned();
                    window.own_set_changed((set_id, &short_name), answer, done);
                });
            }
            StickerSetOwnerAction::DeletePack { set_id, short_name } => {
                let name = short_name.clone();
                let ask = move |s: &mut dyn AppSession| {
                    let answer = s.delete_sticker_set_preview(set_id, &name);
                    or_as_it_is(s, answer.map(|()| None), &name, is_emoji)
                };
                self.ask_session(ctx, about, lane, ask, move |window, _, answer| {
                    if answer.is_ok() && window.box_of_set(set_id, &short_name).is_some() {
                        window.box_host.pop_immediate();
                    }
                    let done = format!("Deleted sticker pack \"{short_name}\"");
                    window.own_set_changed((set_id, &short_name), answer, done);
                });
            }
        }
    }

    /// Shows a changed set in its own box and says how it went.
    fn own_set_changed(&mut self, (id, name): (u64, &str), answer: SetAnswer, done: String) {
        let preview = match answer {
            Ok(preview) => {
                self.show_toast(done);
                preview
            }
            Err((error, as_it_is)) => {
                self.show_user_error(user_error::sticker_set_owner_edit(&error));
                as_it_is
            }
        };
        // The answer to a later change is newer than this one.
        let running = &self.session_work.running;
        let changed_again = running
            .iter()
            .any(|(about, _)| about.starts_with("own set "));
        if let Some(preview) = preview
            && !changed_again
            && let Some(set) = self.box_of_set(id, name)
        {
            set.apply_preview(preview);
        }
    }

    fn clicked_at(&self) -> ClickedAt {
        ClickedAt {
            chat: self.session.as_ref().map(|session| session.active_peer()),
            boxes: self.box_host.len(),
        }
    }

    /// Opens the box a click asked for, unless the person went on to another chat or box.
    fn open_asked_box(&mut self, ctx: &egui::Context, asked: ClickedAt, kind: BoxKind) {
        if self.clicked_at() == asked {
            self.box_host.push(ctx, kind, &self.theme_manager);
        }
    }

    /// Looks up the sets on a photo (`messages.getAttachedStickers`) and opens their box:
    /// `StickerSetBox` for one, a list for several, a note for none
    /// (`api/api_attached_stickers.cpp`).
    pub fn open_attached_stickers_modal(
        &mut self,
        ctx: &egui::Context,
        media: &tg_app_core::chat_helpers::backend::AttachedStickersMedia,
        media_label: &str,
    ) {
        let (about, media) = (format!("sets on {media:?}"), media.clone());
        let label = media_label.to_owned();
        let asked = self.clicked_at();
        let ask = move |session: &mut dyn AppSession| {
            let sets = session.get_attached_stickers(&media)?;
            Ok(classify_attached_stickers(sets, label, |only| {
                session
                    .resolve_sticker_set(&only.short_name, only.is_emoji)
                    .ok()
            }))
        };
        self.ask_session(
            ctx,
            about,
            None,
            ask,
            move |window, ctx, answer: Result<_, String>| {
                let found = match answer {
                    Ok(AttachedStickersOutcome::NotFound) => {
                        Err("no attached sticker sets".to_owned())
                    }
                    Ok(AttachedStickersOutcome::SingleSet(set)) => Ok(BoxKind::StickerSet(set)),
                    Ok(AttachedStickersOutcome::MultipleSets(sets)) => {
                        Ok(BoxKind::AttachedStickers(sets))
                    }
                    Err(error) => Err(error),
                };
                match found {
                    Ok(kind) => window.open_asked_box(ctx, asked, kind),
                    Err(error) => window.show_user_error(user_error::attached_stickers(&error)),
                }
            },
        );
    }

    /// Opens the pack of a clicked sticker (`Sticker::link`).
    pub(super) fn open_set_of_sticker(
        &mut self,
        ctx: &egui::Context,
        set: tg_app_core::history::backend::StickerSetId,
    ) {
        let ask = move |session: &mut dyn AppSession| {
            session.resolve_sticker_set_by_id(set.id, set.access_hash)
        };
        let about = format!("set {}", set.id);
        let asked = self.clicked_at();
        let end = move |window: &mut Self,
                        ctx: &egui::Context,
                        answer: Result<StickerSetPreview, String>| match answer {
            Ok(preview) => window.open_asked_box(ctx, asked, set_box(preview)),
            Err(error) => window.show_user_error(user_error::sticker_set(&error)),
        };
        self.ask_session(ctx, about, None, ask, end);
    }

    /// Opens a set chosen among those on a photo or video. `known` is shown when the server does
    /// not name its stickers.
    pub(super) fn open_attached_set(&mut self, ctx: &egui::Context, known: StickerSetPreview) {
        if known.short_name.is_empty() {
            self.box_host.push(ctx, set_box(known), &self.theme_manager);
            return;
        }
        let about = format!("set {}", known.short_name);
        let ask = move |session: &mut dyn AppSession| {
            session
                .resolve_sticker_set(&known.short_name, known.is_emoji)
                .unwrap_or(known)
        };
        let asked = self.clicked_at();
        self.ask_session(ctx, about, None, ask, move |window, ctx, preview| {
            window.open_asked_box(ctx, asked, set_box(preview));
        });
    }

    /// Adds an AI style to the own ones, or takes it away.
    pub(super) fn toggle_ai_tone(
        &mut self,
        ctx: &egui::Context,
        tone: AiComposeTone,
        unsave: bool,
    ) {
        let (about, title) = (format!("AI style {}", tone.id), tone.title.clone());
        let ask = move |session: &mut dyn AppSession| {
            session
                .as_compose_ai_backend()
                .ok_or_else(|| "AI compose styles are unavailable.".to_owned())
                .and_then(|ai| ai.save_ai_tone(&tone, unsave))
        };
        self.ask_session(
            ctx,
            about,
            None,
            ask,
            move |window, _, answer| match answer {
                Ok(()) => window.show_toast(if unsave {
                    format!("Removed AI style \"{title}\"")
                } else {
                    format!("Added AI style \"{title}\"")
                }),
                Err(error) => {
                    window.show_user_error(user_error::save_ai_tone(&error, unsave, false));
                }
            },
        );
    }

    /// Shows another example of the AI style in the open box.
    pub(super) fn next_ai_example(&mut self, ctx: &egui::Context) {
        let Some(BoxKind::PreviewAiTone(shown)) = self.box_host.top_kind_mut() else {
            return;
        };
        let (id, mut copy) = (shown.tone.id, shown.clone());
        let ask = move |session: &mut dyn AppSession| {
            if let Some(ai) = session.as_compose_ai_backend() {
                copy.load_next_example(ai);
            }
            copy
        };
        let about = format!("example of AI style {id}");
        self.ask_session(ctx, about, None, ask, move |window, _, copy| {
            if let Some(BoxKind::PreviewAiTone(shown)) = window.box_host.top_kind_mut()
                && shown.tone.id == id
            {
                *shown = copy;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_session::MockSession;
    use tg_app_core::stand_in::settings::ShellSettings;

    const SET: (u64, &str) = (951, "foxes");

    fn window() -> WindowController {
        WindowController::with_session(
            MockSession::new(true),
            ShellSettings::default(),
            std::env::temp_dir().join("rustgram_session_work.json"),
        )
    }

    fn move_to(new_position: usize) -> StickerSetOwnerAction {
        StickerSetOwnerAction::ReorderSticker {
            set_id: SET.0,
            short_name: SET.1.to_owned(),
            document_id: 7,
            new_position,
        }
    }

    /// `action` was clicked and the server has not answered yet.
    fn still_asked(window: &mut WindowController, action: &StickerSetOwnerAction) {
        let work = |_: &mut dyn AppSession| -> End { Box::new(|_, _| {}) };
        let later = Later::ask_session(&mut *window.session_backend, None, work);
        let work = &mut window.session_work;
        work.set_changes += 1;
        let about = format!("own set {} {action:?}", work.set_changes);
        work.running.push((about, later));
    }

    #[test]
    fn a_sticker_that_is_moved_there_back_and_there_again_is_moved_three_times() {
        let ctx = egui::Context::default();
        let mut ctrl = window();
        still_asked(&mut ctrl, &move_to(1));
        still_asked(&mut ctrl, &move_to(0));
        ctrl.change_own_set(&ctx, move_to(1));
        let told = ctrl.layer_stack.toast_text().map(str::to_owned);
        assert_eq!(told.as_deref(), Some("Moved sticker to position #2"));

        let mut ctrl = window();
        still_asked(&mut ctrl, &move_to(0));
        still_asked(&mut ctrl, &move_to(1));
        ctrl.change_own_set(&ctx, move_to(1));
        assert_eq!(ctrl.layer_stack.toast_text(), None, "a double click");
    }

    #[test]
    fn a_box_does_not_open_over_what_the_person_went_on_to() {
        let ctx = egui::Context::default();
        let set = || {
            set_box(StickerSetPreview {
                set_id: SET.0,
                access_hash: 0,
                title: "Foxes".to_owned(),
                short_name: SET.1.to_owned(),
                count: 0,
                is_emoji: false,
                installed: false,
                archived: false,
                official: false,
                items: Vec::new(),
            })
        };
        let mut ctrl = window();
        let asked = ctrl.clicked_at();
        ctrl.open_asked_box(&ctx, asked, set());
        assert_eq!(ctrl.box_host.len(), 1);
        ctrl.open_asked_box(&ctx, asked, set());
        assert_eq!(ctrl.box_host.len(), 1, "another box was opened meanwhile");

        let mut ctrl = window();
        let asked = ctrl.clicked_at();
        let session = ctrl.session_mut().expect("session");
        session.show_peer_history(
            PeerId::from_user(1002),
            crate::window::section::SectionShow::clear_stack(),
            tg_app_core::stand_in::types::MsgId::SHOW_AT_UNREAD,
        );
        assert_ne!(ctrl.clicked_at(), asked);
        ctrl.open_asked_box(&ctx, asked, set());
        assert!(ctrl.box_host.is_empty(), "another chat was opened");
    }
}
