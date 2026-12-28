//! What the Business and Premium pages ask the server, away from the thread that draws.
//!
//! One thread owns the backend and works through the questions in the order they were asked, so
//! an older answer never replaces a newer state. A backend that answers from memory is asked at
//! once. Answers are taken in every frame, also while the pages are closed; they are dropped with
//! the pages of an account that was left, but what was saved is still sent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use egui::Context;
use tg_app_core::user_error::{self, UserFacingError};

use super::BusinessScreenHost;
use crate::business::backend::BusinessBackend;
use crate::business::model::BusinessShortcutId;

/// What the pages ask about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Everything the pages show.
    Overview,
    /// The settings of the greeting.
    Greeting,
    /// The settings of the away message.
    Away,
    /// Opening hours.
    Hours,
    /// Address and place on the map.
    Location,
    /// The start page.
    Intro,
    /// The connected bot.
    Chatbots,
    /// Looking for a bot.
    BotSearch,
    /// The form of a link to the chat.
    ChatLink,
    /// Links that are deleted.
    DeleteChatLink,
    /// A new shortcut.
    NewShortcut,
    /// The name or the end of a shortcut.
    Shortcut(BusinessShortcutId),
    /// A new message of a shortcut.
    AddMessage(BusinessShortcutId),
    /// A message of a shortcut that changes or goes.
    Message(i32),
    /// The emoji status.
    EmojiStatus,
    /// The switch for sponsored messages.
    Sponsored,
    /// The simulated Premium of the demo.
    Premium,
    /// Leaving channels nobody writes in.
    LeaveChannels,
    /// Taking a public link back.
    RevokeLink,
}

/// Something to tell.
pub(super) struct Note {
    pub text: String,
    /// Told also after the pages were closed.
    pub is_failure: bool,
}

impl Note {
    pub fn done(text: impl Into<String>) -> Option<Self> {
        Some(Self {
            text: text.into(),
            is_failure: false,
        })
    }

    /// `error` is what the official app says; where it says nothing the person still learns that
    /// it was not saved.
    pub fn failure(error: UserFacingError, raw: &str) -> Option<Self> {
        let text = error
            .into_text()
            .unwrap_or_else(|| user_error::toast_error("business", raw));
        Some(Self {
            text,
            is_failure: true,
        })
    }
}

/// What the pages do with an answer; `true`: nothing newer was asked about the same thing.
type End = Box<dyn FnOnce(&mut BusinessScreenHost, bool) -> Option<Note> + Send>;
type Job = Box<dyn FnOnce(&mut dyn BusinessBackend) + Send>;

enum Worker {
    /// It answers from memory.
    Here(Box<dyn BusinessBackend>),
    /// It asks a server. The thread ends when the sender is gone and its work is done.
    Thread(mpsc::Sender<Job>),
}

struct Running {
    task: Task,
    answer: mpsc::Receiver<End>,
}

/// The questions of the pages.
pub struct BusinessWork {
    worker: Worker,
    running: Vec<Running>,
    /// The window that is drawn again when an answer comes.
    window: Arc<Mutex<Option<Context>>>,
    /// The program ends: only what is saved is still sent.
    closes: Arc<AtomicBool>,
}

impl BusinessWork {
    /// Takes over a backend.
    #[must_use]
    pub fn new(mut backend: Box<dyn BusinessBackend>) -> Self {
        let worker = if backend.asks_a_server() {
            let (sender, jobs) = mpsc::channel::<Job>();
            let spawned = std::thread::Builder::new()
                .name("tg-business".to_owned())
                .spawn(move || {
                    for job in jobs {
                        // A panic ends the job, not the thread.
                        let run = std::panic::AssertUnwindSafe(|| job(backend.as_mut()));
                        if std::panic::catch_unwind(run).is_err() {
                            tracing::error!("a question of the business pages panicked");
                        }
                    }
                });
            if let Err(error) = spawned {
                tracing::error!(%error, "the business pages have no thread");
            }
            Worker::Thread(sender)
        } else {
            Worker::Here(backend)
        };
        Self {
            worker,
            running: Vec::new(),
            window: Arc::default(),
            closes: Arc::default(),
        }
    }

    /// Waits until everything that was saved is sent, before the program ends. Returns `false` after
    /// `limit`.
    pub fn finish(&self, limit: Duration) -> bool {
        self.closes.store(true, Ordering::Release);
        let Worker::Thread(jobs) = &self.worker else {
            return true;
        };
        let (done, ended) = mpsc::channel();
        jobs.send(Box::new(move |_| {
            let _ = done.send(());
        }))
        .is_ok()
            && ended.recv_timeout(limit).is_ok()
    }

    /// The window the pages are in.
    pub(super) fn set_window(&self, ctx: &Context) {
        let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if window.is_none() {
            *window = Some(ctx.clone());
        }
    }

    /// Whether every answer came.
    #[cfg(test)]
    pub(super) fn is_quiet(&self) -> bool {
        self.running.is_empty()
    }

    /// Whether the answer to `task` is still to come.
    #[must_use]
    pub fn is_busy(&self, task: Task) -> bool {
        self.running.iter().any(|running| running.task == task)
    }

    /// Asks with `work`; `end` gets the answer. Nothing happens while the pages wait for the same
    /// `task`.
    pub(super) fn ask<T: Send + 'static>(
        &mut self,
        task: Task,
        work: impl FnOnce(&mut dyn BusinessBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut BusinessScreenHost, T, bool) -> Option<Note> + Send + 'static,
    ) {
        if !self.is_busy(task) {
            self.ask_again(task, work, end);
        }
    }

    /// The same for a state that can change again before the server answered.
    pub(super) fn ask_again<T: Send + 'static>(
        &mut self,
        task: Task,
        work: impl FnOnce(&mut dyn BusinessBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut BusinessScreenHost, T, bool) -> Option<Note> + Send + 'static,
    ) {
        let (sender, answer) = mpsc::channel::<End>();
        let window = Arc::clone(&self.window);
        let closes = Arc::clone(&self.closes);
        let job: Job = Box::new(move |backend| {
            if task == Task::Overview && closes.load(Ordering::Acquire) {
                return;
            }
            let result = work(backend);
            // Nobody waits any more after the account was left.
            let _ = sender.send(Box::new(move |host, is_newest| {
                end(host, result, is_newest)
            }));
            let window = window.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(ctx) = window.as_ref() {
                ctx.request_repaint();
            }
        });
        match &mut self.worker {
            Worker::Here(backend) => job(backend.as_mut()),
            // Without its thread the job is lost with its sender, and `take` says so.
            Worker::Thread(jobs) => drop(jobs.send(job)),
        }
        self.running.push(Running { task, answer });
    }

    /// The answers that came. No `End`: this one will not come. With the flag of [`End`].
    pub(super) fn take(&mut self) -> Vec<(Task, Option<End>, bool)> {
        let tasks: Vec<Task> = self.running.iter().map(|running| running.task).collect();
        let mut came = Vec::new();
        let mut index = 0;
        self.running.retain(|running| {
            let is_newest = !tasks[index + 1..].contains(&running.task);
            index += 1;
            let end = match running.answer.try_recv() {
                Ok(end) => Some(end),
                Err(mpsc::TryRecvError::Disconnected) => None,
                Err(mpsc::TryRecvError::Empty) => return true,
            };
            came.push((running.task, end, is_newest));
            false
        });
        came
    }
}

/// How far the overview is.
#[derive(Default)]
pub(super) struct OverviewLoad {
    pub is_here: bool,
    failures: u32,
    again_at: Option<Instant>,
    /// Something was saved after it was asked for.
    pub is_old: bool,
}

/// The longest wait between two tries is 64 seconds.
const MOST_DOUBLINGS: u32 = 5;

impl OverviewLoad {
    /// It came, whole or not.
    pub fn answered(&mut self, is_whole: bool) {
        if is_whole {
            self.failures = 0;
            self.again_at = None;
        } else {
            let wait = Duration::from_secs(2 << self.failures.min(MOST_DOUBLINGS));
            self.failures += 1;
            self.again_at = Some(Instant::now() + wait);
        }
    }

    /// Whether a try failed and none came through since.
    pub const fn has_failed(&self) -> bool {
        self.failures > 0
    }

    /// Whether the pause after a failure is over; draws the window again when it will be.
    pub fn is_due(&mut self, ctx: &Context) -> bool {
        let Some(at) = self.again_at else {
            return false;
        };
        let now = Instant::now();
        if at > now {
            ctx.request_repaint_after(at - now);
            return false;
        }
        self.again_at = None;
        true
    }
}
