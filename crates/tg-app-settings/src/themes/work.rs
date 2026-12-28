//! What the theme studio asks the server, away from the thread that draws.
//!
//! The studio opens at once and shows what it has. What it saves goes one after the other, in
//! the order of the clicks. Answers are taken in every frame, also while the studio is closed;
//! those for an account that is not here any more are dropped.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::Context;
use tg_app_core::history::backend::ListState;

use super::ThemesStudio;
use super::backend::{
    CloudDocumentRef, CloudThemesResult, CloudWallPapersResult, PeerColorsResult,
    PeerProfileColorsResult, ShareThemeBackdropsResult, ThemesBackend, UniqueGiftChatThemesResult,
};
use super::chat_theme_picker::UNIQUE_GIFT_THEMES_PAGE_LIMIT;

/// A list the studio shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Themes,
    ChatThemes,
    Wallpapers,
    GiftThemes,
    Backdrops,
    PeerColors,
    ProfileColors,
}

impl Part {
    pub(super) const ALL: [Self; 7] = [
        Self::Themes,
        Self::ChatThemes,
        Self::Wallpapers,
        Self::GiftThemes,
        Self::Backdrops,
        Self::PeerColors,
        Self::ProfileColors,
    ];

    /// The method that lists it, for the log.
    pub(super) const fn method(self) -> &'static str {
        match self {
            Self::Themes => "getThemes",
            Self::ChatThemes => "getChatThemes",
            Self::Wallpapers => "getWallPapers",
            Self::GiftThemes => "getUniqueGiftChatThemes",
            Self::Backdrops => "getShareThemeBackdrops",
            Self::PeerColors => "getPeerColors",
            Self::ProfileColors => "getPeerProfileColors",
        }
    }
}

/// What the server listed.
pub(super) enum Listed {
    Themes(CloudThemesResult),
    ChatThemes(CloudThemesResult),
    Wallpapers(CloudWallPapersResult),
    GiftThemes(UniqueGiftChatThemesResult),
    Backdrops(ShareThemeBackdropsResult),
    PeerColors(PeerColorsResult),
    ProfileColors(PeerProfileColorsResult),
}

/// Asks for a list; `hash` names the one that is here.
pub(super) fn ask_list(
    backend: &dyn ThemesBackend,
    part: Part,
    hash: i64,
) -> Result<Listed, String> {
    // Three of the lists have hashes of 32 bits; these came from the same server.
    let short_hash = i32::try_from(hash).unwrap_or_default();
    Ok(match part {
        Part::Themes => Listed::Themes(backend.get_themes(hash)?),
        Part::ChatThemes => Listed::ChatThemes(backend.get_chat_themes(hash)?),
        Part::Wallpapers => Listed::Wallpapers(backend.get_wallpapers(hash)?),
        Part::GiftThemes => Listed::GiftThemes(backend.get_unique_gift_chat_themes(
            "",
            UNIQUE_GIFT_THEMES_PAGE_LIMIT,
            hash,
        )?),
        Part::Backdrops => Listed::Backdrops(backend.get_share_theme_backdrops(short_hash)?),
        Part::PeerColors => Listed::PeerColors(backend.get_peer_colors(short_hash)?),
        Part::ProfileColors => Listed::ProfileColors(backend.get_peer_profile_colors(short_hash)?),
    })
}

/// How far a list is.
#[derive(Debug, Clone, Copy, Default)]
struct Progress {
    is_here: bool,
    is_asked: bool,
    failures: u32,
    again_at: Option<Instant>,
    /// Grows with every change of the list: an answer from before one is asked for again.
    changes: u32,
}

/// The longest wait between two tries is 64 seconds.
const MOST_DOUBLINGS: u32 = 5;

/// What the studio asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Task {
    List(Part),
    MoreGiftThemes,
    PatternFile(i64),
    BackgroundLink,
    /// A theme on its way to be applied.
    Theme(u64),
    KeepTheme(u64),
    CloudSave,
    Background,
    SaveWallpaper,
    RemoveWallpaper,
    ChatTheme,
    ShareTheme,
    TellTheme,
}

/// Where a question waits its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Queue {
    /// What is saved: one after the other.
    Saves,
    /// Files of the gallery: one after the other, so that they do not take all of the line.
    Files,
    /// At once, next to the others.
    Now,
}

/// Something to tell.
pub(super) struct Note {
    pub text: String,
    /// Told also after the studio was closed.
    pub is_failure: bool,
}

impl Note {
    pub fn done(text: impl Into<String>) -> Option<Self> {
        Some(Self {
            text: text.into(),
            is_failure: false,
        })
    }

    pub fn failure(raw: &str) -> Option<Self> {
        Some(Self {
            text: tg_app_core::user_error::toast_error("themes", raw),
            is_failure: true,
        })
    }
}

/// What the studio does with an answer.
type End = Box<dyn FnOnce(&mut ThemesStudio) -> Option<Note> + Send>;
type Job = Box<dyn FnOnce() + Send>;

struct Running {
    task: Task,
    answer: mpsc::Receiver<End>,
}

/// The questions of the studio, all of one account.
#[derive(Default)]
pub(super) struct StudioWork {
    running: Vec<Running>,
    /// The threads of the queues; one ends when its sender is gone and its work is done.
    saves: Option<mpsc::Sender<Job>>,
    files: Option<mpsc::Sender<Job>>,
    lists: [Progress; Part::ALL.len()],
    /// Files of patterns that did not load: how many times, and when they are asked for again.
    failed_patterns: Vec<(CloudDocumentRef, u32, Option<Instant>)>,
    /// "Refresh Cloud" was clicked and has not told how it went.
    pub refreshing: bool,
}

fn worker(name: &str) -> Option<mpsc::Sender<Job>> {
    let (sender, jobs) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            for job in jobs {
                // A panic ends the job, not its queue.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    tracing::error!("a question of the theme studio panicked");
                }
            }
        })
        .ok()
        .map(|_| sender)
}

impl StudioWork {
    /// Whether an answer to `task` is still to come.
    pub fn is_busy(&self, task: Task) -> bool {
        self.running.iter().any(|running| running.task == task)
    }

    /// Waits until what is saved was sent, before the program ends. Returns `false` after `limit`.
    pub fn finish(&self, limit: Duration) -> bool {
        let Some(saves) = &self.saves else {
            return true;
        };
        let (done, ended) = mpsc::channel();
        saves
            .send(Box::new(move || {
                let _ = done.send(());
            }))
            .is_ok()
            && ended.recv_timeout(limit).is_ok()
    }

    /// Whether every answer came.
    #[cfg(test)]
    pub fn is_quiet(&self) -> bool {
        self.running.is_empty()
    }

    /// The theme that is loaded to be applied.
    pub fn theme_on_its_way(&self) -> Option<u64> {
        self.running.iter().find_map(|running| match running.task {
            Task::Theme(id) => Some(id),
            _ => None,
        })
    }

    /// The answer to `task` does not matter any more.
    pub fn forget(&mut self, is_old: impl Fn(Task) -> bool) {
        self.running.retain(|running| !is_old(running.task));
    }

    fn list(&mut self, part: Part) -> &mut Progress {
        &mut self.lists[part as usize]
    }

    /// What the studio says about a list.
    pub fn state(&self, part: Part) -> ListState {
        let list = &self.lists[part as usize];
        if list.is_here {
            ListState::Ready
        } else if list.failures > 0 {
            ListState::Failed
        } else {
            ListState::Loading
        }
    }

    /// The list came, or did not.
    pub fn listed(&mut self, part: Part, came: bool) {
        let list = self.list(part);
        list.is_asked = false;
        if came {
            *list = Progress {
                is_here: true,
                changes: list.changes,
                ..Progress::default()
            };
        } else {
            let wait = Duration::from_secs(2 << list.failures.min(MOST_DOUBLINGS));
            list.failures += 1;
            list.again_at = Some(Instant::now() + wait);
        }
    }

    /// The list is asked for again, whatever is here.
    pub fn renew(&mut self, part: Part) {
        let list = self.list(part);
        *list = Progress {
            is_asked: list.is_asked,
            changes: list.changes + 1,
            ..Progress::default()
        };
    }

    /// Something in the list was saved or removed. An answer on its way may not know that.
    pub fn changed(&mut self, part: Part) {
        self.list(part).changes += 1;
    }

    /// Whether the list with `changes` is from before the last change. It is asked for again then.
    fn is_old(&mut self, part: Part, changes: u32) -> bool {
        let list = self.list(part);
        let is_old = list.changes != changes;
        if is_old {
            list.is_asked = false;
            list.is_here = false;
        }
        is_old
    }

    fn pattern_failed(&mut self, document: CloudDocumentRef) {
        let known = &mut self.failed_patterns;
        let at = known.iter().position(|(there, ..)| there.id == document.id);
        let times = at.map_or(0, |at| known.swap_remove(at).1);
        // The last tries are half a minute and a minute apart: then something else is wrong.
        let again =
            (times <= MOST_DOUBLINGS).then(|| Instant::now() + Duration::from_secs(2 << times));
        known.push((document, times + 1, again));
    }

    /// The files whose pause is over.
    fn patterns_due(&mut self, ctx: &Context) -> Vec<CloudDocumentRef> {
        let now = Instant::now();
        let mut due = Vec::new();
        for (document, _, again) in &mut self.failed_patterns {
            match again {
                Some(at) if *at <= now => {
                    *again = None;
                    due.push(document.clone());
                }
                Some(at) => ctx.request_repaint_after(*at - now),
                None => {}
            }
        }
        due
    }

    /// Runs `work` on another thread; `studio.settle` hands its answer to `end`.
    pub fn start<T: Send + 'static>(
        &mut self,
        ctx: &Context,
        backend: &Arc<dyn ThemesBackend>,
        (queue, task): (Queue, Task),
        work: impl FnOnce(&dyn ThemesBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut ThemesStudio, T) -> Option<Note> + Send + 'static,
    ) {
        let (sender, answer) = mpsc::channel::<End>();
        let (ctx, backend) = (ctx.clone(), Arc::clone(backend));
        let job: Job = Box::new(move || {
            let result = work(backend.as_ref());
            // Nobody waits any more after a change of the account.
            let _ = sender.send(Box::new(move |studio| end(studio, result)));
            ctx.request_repaint();
        });
        let worker = match queue {
            Queue::Saves => self.saves.get_or_insert_with_option("tg-theme-saves"),
            Queue::Files => self.files.get_or_insert_with_option("tg-theme-files"),
            Queue::Now => {
                let _ = std::thread::Builder::new()
                    .name("tg-theme-ask".to_owned())
                    .spawn(job);
                self.running.push(Running { task, answer });
                return;
            }
        };
        // A job that found no thread is lost with its sender, and `take` says so.
        let _ = worker.map(|worker| worker.send(job));
        self.running.push(Running { task, answer });
    }

    /// The answers that came. `None`: this one will not come.
    fn take(&mut self) -> Vec<(Task, Option<End>)> {
        let mut came = Vec::new();
        self.running
            .retain(|running| match running.answer.try_recv() {
                Ok(end) => {
                    came.push((running.task, Some(end)));
                    false
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    came.push((running.task, None));
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
            });
        came
    }
}

/// A thread that is started when it is needed first.
trait Worker {
    fn get_or_insert_with_option(&mut self, name: &str) -> Option<&mpsc::Sender<Job>>;
}

impl Worker for Option<mpsc::Sender<Job>> {
    fn get_or_insert_with_option(&mut self, name: &str) -> Option<&mpsc::Sender<Job>> {
        if self.is_none() {
            *self = worker(name);
        }
        self.as_ref()
    }
}

impl ThemesStudio {
    /// Takes the answers that came.
    pub(super) fn settle(&mut self) {
        for (task, end) in self.work.take() {
            let note = match (end, task) {
                (Some(end), _) => end(self),
                (None, Task::List(part)) => {
                    self.work.listed(part, false);
                    None
                }
                (None, Task::PatternFile(_) | Task::TellTheme) => None,
                (None, task) => {
                    self.lost(task);
                    Some(Note {
                        text: tg_app_core::user_error::no_answer_text(),
                        is_failure: true,
                    })
                }
            };
            if let Some(note) = note {
                self.tell(note);
            }
        }
        if self.work.refreshing
            && !Part::ALL.iter().any(|part| {
                let list = &self.work.lists[*part as usize];
                list.is_asked || !list.is_here && list.failures == 0
            })
        {
            self.work.refreshing = false;
            let all_here = Part::ALL
                .iter()
                .all(|part| self.work.state(*part) == ListState::Ready);
            self.tell(Note {
                text: if all_here {
                    "Refreshed cloud themes & wallpapers".to_owned()
                } else {
                    crate::settings::strings::READ_FAILED.to_owned()
                },
                is_failure: false,
            });
        }
    }

    /// Asks for the lists that are not here, a failed one more and more seldom.
    pub(super) fn load_lists(&mut self, ctx: &Context) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let now = Instant::now();
        for part in Part::ALL {
            let hash = self.list_hash(part);
            let list = self.work.list(part);
            if list.is_here || list.is_asked {
                continue;
            }
            if let Some(at) = list.again_at.filter(|at| *at > now) {
                ctx.request_repaint_after(at - now);
                continue;
            }
            list.is_asked = true;
            let changes = list.changes;
            self.work.start(
                ctx,
                &backend,
                (Queue::Now, Task::List(part)),
                move |backend| ask_list(backend, part, hash),
                move |studio, answer| {
                    match answer {
                        Ok(_) if studio.work.is_old(part, changes) => {}
                        Ok(listed) => studio.put_list(listed),
                        Err(raw) => {
                            tracing::warn!(error = %raw, "{} failed", part.method());
                            studio.work.listed(part, false);
                        }
                    }
                    None
                },
            );
        }
        self.load_patterns(ctx, &backend);
    }

    /// Fetches the files of the patterns in the gallery.
    fn load_patterns(&mut self, ctx: &Context, backend: &Arc<dyn ThemesBackend>) {
        let mut wanted = std::mem::take(&mut self.wanted_patterns);
        wanted.extend(self.work.patterns_due(ctx));
        for document in wanted {
            let id = document.id;
            if self.work.is_busy(Task::PatternFile(id)) {
                continue;
            }
            self.work.start(
                ctx,
                backend,
                (Queue::Files, Task::PatternFile(id)),
                {
                    let document = document.clone();
                    move |backend| backend.download_wallpaper_bytes(&document)
                },
                move |studio, answer| {
                    match answer {
                        Ok(bytes) => studio.bg_picker.set_pattern(id, bytes),
                        Err(raw) => {
                            tracing::warn!(error = %raw, "a pattern did not load");
                            studio.work.pattern_failed(document);
                        }
                    }
                    None
                },
            );
        }
    }
}
