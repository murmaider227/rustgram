//! The theme and the wallpaper of one chat, as the server has them.
//!
//! Port of `SessionController::cachedChatThemeValue` / `cacheChatTheme`
//! (`window/window_session_controller.cpp`): the open chat asks for its look every frame; the
//! theme list, the pattern and the picture are loaded in the background, and until they are
//! there the chat looks like all others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use egui::{Context, Id};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::themes::backend::{
    ChatLook, CloudThemeRecord, CloudThemesResult, CloudWallPaperRecord, ThemesBackend,
    UniqueGiftChatThemesResult,
};
use tg_theme::{CloudTheme, chat_theme_palette, chat_theme_variant};
use tg_ui::theme::DayPalette;

use super::chat_background::{BackgroundConfig, active_chat_background};
use super::link::load_wallpaper;
use super::{AppThemesHost, UNIQUE_GIFT_THEMES_PAGE_LIMIT};

/// Chats whose look is kept (`kCustomThemesInMemory` and the wallpapers of `ChatBackground`).
const KEPT_CHATS: usize = 8;

/// The loaded look of one chat.
#[derive(Clone, Default)]
struct Loaded {
    palette: Option<Palette>,
    background: Option<BackgroundConfig>,
    /// Something did not come: it is asked for again later.
    incomplete: bool,
}

/// How long the first new try after a failure waits; each further one waits twice as long.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(5 * 60);

struct Entry {
    look: ChatLook,
    dark: bool,
    loading: Option<mpsc::Receiver<Loaded>>,
    palette: Option<Palette>,
    last_used: u64,
    /// When to try again, and how long the last wait was.
    retry: Option<(Instant, Duration)>,
}

#[derive(Default)]
struct ChatLooks {
    entries: HashMap<i64, Entry>,
    /// The account the entries belong to.
    account: Option<usize>,
    tick: u64,
}

fn looks(ctx: &Context) -> Arc<Mutex<ChatLooks>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<ChatLooks>>>(Id::unique("tg_app_chat_looks"))
            .clone()
    })
}

/// The theme with this emoji or gift name and the wallpaper it has in the mode.
fn find_theme(
    backend: &dyn ThemesBackend,
    token: &str,
    dark: bool,
) -> Result<Option<(CloudTheme, Option<CloudWallPaperRecord>)>, String> {
    let with_paper = |record: CloudThemeRecord| {
        let paper = chat_theme_variant(&record.theme, dark)
            .and_then(|(kind, _)| record.papers.get(&kind).cloned());
        (record.theme, paper)
    };
    if let CloudThemesResult::Themes { themes, .. } = backend.get_chat_themes(0)?
        && let Some(record) = themes.into_iter().find(|t| t.theme.emoticon == token)
    {
        return Ok(Some(with_paper(record)));
    }
    let gifts = backend.get_unique_gift_chat_themes("", UNIQUE_GIFT_THEMES_PAGE_LIMIT, 0)?;
    if let UniqueGiftChatThemesResult::Themes { themes, .. } = gifts
        && let Some(gift) = themes.into_iter().find(|t| t.slug == token)
    {
        let paper = chat_theme_variant(&gift.theme, dark)
            .and_then(|(_, settings)| settings.paper.clone())
            .map(|wallpaper| CloudWallPaperRecord {
                motion: wallpaper.background_colors.len() >= 3,
                is_no_file: true,
                document: None,
                wallpaper,
            });
        return Ok(Some((gift.theme, paper)));
    }
    Ok(None)
}

fn load(backend: &dyn ThemesBackend, look: &ChatLook, dark: bool) -> Loaded {
    let mut out = Loaded::default();
    let mut paper = look.wallpaper.clone();
    if !look.theme_token.is_empty() {
        match find_theme(backend, &look.theme_token, dark) {
            Ok(Some((theme, theme_paper))) => {
                out.palette = chat_theme_palette(&theme, dark)
                    .map(|p| Palette::from_colors(&DayPalette::from_palette(p), dark));
                paper = paper.or(theme_paper);
            }
            Ok(None) => tracing::debug!("the theme of the chat is not in the list"),
            Err(err) => {
                out.incomplete = true;
                tracing::warn!(%err, "the chat themes did not load");
            }
        }
    }
    if let Some(paper) = paper {
        match load_wallpaper(backend, &paper) {
            Ok(mut background) => {
                // `SessionController::backgroundData`: a photo has no pattern, so its intensity is
                // the dimming the person chose for this chat.
                if background.custom_image.is_some() && !paper.wallpaper.is_pattern() {
                    background.dark_dimming = paper.wallpaper.intensity.clamp(0, 100) as u8;
                }
                out.background = Some(background);
            }
            Err(err) => {
                out.incomplete = true;
                tracing::warn!(%err, "the wallpaper of the chat did not load");
            }
        }
    }
    out
}

/// Colors of the messages in `peer_id`'s chat, if it has a theme of its own; also shows its
/// wallpaper. Called every frame by the open chat.
#[must_use]
pub fn chat_palette(ctx: &Context, peer_id: i64, dark: bool) -> Option<Palette> {
    let (backend, account) = AppThemesHost::backend_and_account(ctx)?;
    let look = backend.chat_look(peer_id);
    let looks = looks(ctx);
    let mut looks = looks.lock().ok()?;
    if looks.account != Some(account) {
        let old = std::mem::take(&mut looks.entries);
        looks.account = Some(account);
        if let Ok(mut background) = active_chat_background(ctx).lock() {
            for peer in old.into_keys() {
                background.clear_peer(peer);
            }
        }
    }
    looks.tick += 1;
    let tick = looks.tick;
    let none = look.theme_token.is_empty() && look.wallpaper.is_none();
    let known = looks
        .entries
        .get(&peer_id)
        .is_some_and(|e| e.look == look && e.dark == dark);
    if none {
        if looks.entries.remove(&peer_id).is_some()
            && let Ok(mut background) = active_chat_background(ctx).lock()
        {
            background.clear_peer(peer_id);
        }
        return None;
    }
    let now = tg_app_core::clock::now();
    let waited = looks
        .entries
        .get(&peer_id)
        .and_then(|e| e.retry)
        .filter(|(at, _)| known && *at <= now)
        .map(|(_, waited)| waited);
    if !known || waited.is_some() {
        let (tx, rx) = mpsc::channel();
        let (thread_look, thread_ctx) = (look.clone(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("tg-chat-look".to_owned())
            .spawn(move || {
                let _ = tx.send(load(backend.as_ref(), &thread_look, dark));
                thread_ctx.request_repaint();
            });
        if looks.entries.len() >= KEPT_CHATS
            && let Some(oldest) = looks
                .entries
                .iter()
                .filter(|(id, _)| **id != peer_id)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(id, _)| *id)
        {
            looks.entries.remove(&oldest);
            if let Ok(mut background) = active_chat_background(ctx).lock() {
                background.clear_peer(oldest);
            }
        }
        // The old colors stay until the new ones are there.
        let palette = looks.entries.remove(&peer_id).and_then(|e| e.palette);
        looks.entries.insert(
            peer_id,
            Entry {
                look,
                dark,
                loading: spawned.is_ok().then_some(rx),
                palette,
                last_used: tick,
                // Counts from the failure on, if there is one.
                retry: waited.map(|waited| (now + LAST_RETRY, waited)),
            },
        );
    }
    let entry = looks.entries.get_mut(&peer_id)?;
    entry.last_used = tick;
    if let Some(rx) = &entry.loading {
        match rx.try_recv() {
            Ok(loaded) => {
                entry.loading = None;
                entry.retry = loaded.incomplete.then(|| {
                    let last = entry.retry.map(|(_, waited)| waited * 2);
                    let wait = last.unwrap_or(FIRST_RETRY).min(LAST_RETRY);
                    ctx.request_repaint_after(wait);
                    (now + wait, wait)
                });
                entry.palette = loaded.palette;
                if let Ok(mut background) = active_chat_background(ctx).lock() {
                    match loaded.background {
                        Some(config) => background.set_peer(peer_id, config),
                        None => {
                            background.clear_peer(peer_id);
                        }
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => entry.loading = None,
        }
    }
    entry.palette
}
