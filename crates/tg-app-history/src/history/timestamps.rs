//! What a time written in a message leads to: a moment of its own video, song or voice message,
//! or of the one it answers (`HistoryItem::withLocalEntities`).

use tg_app_core::stand_in::types::MsgId;
use tg_text::TextWithEntities;
use tg_text::timestamps::add_timestamp_links;
use tg_ui::entity_link::EntityLink;

use crate::history::backend::{HistoryMedia, HistoryMessage};
use crate::history::inline_media::HistoryMediaRuntime;
use crate::history::sections_model::LinkPreviewData;

/// `kMaxYouTubeTimestampDuration`: a YouTube page whose length the server did not tell.
const MAX_YOUTUBE_SECS: u32 = 100 * 60 * 60;

/// Where the times of one text lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TimestampLinks {
    /// Into the media of a message.
    Media { msg_id: MsgId, last_second: u32 },
    /// Into a page: `before` + `t=` + seconds + `after`.
    Page {
        before: String,
        after: String,
        last_second: u32,
    },
}

impl TimestampLinks {
    /// What the times in `msg` lead to. `caption_of` is the part of an album that has the text;
    /// `find` looks up the message that is answered, which counts when `msg` itself has no media.
    pub fn of_message<'a>(
        msg: &HistoryMessage,
        caption_of: Option<&HistoryMessage>,
        runtime: &HistoryMediaRuntime,
        find: impl FnOnce(MsgId) -> Option<&'a HistoryMessage>,
    ) -> Option<Self> {
        // Most messages have no time in them.
        if !msg.text.text.contains(':') {
            return None;
        }
        // `HistoryItem::generateLocalEntitiesByReply`: a picture, or a page that is no video, has
        // no moments of its own; the answered message counts then.
        let own = caption_of.unwrap_or(msg);
        let timed = match (&own.media, &own.extra.link_preview) {
            (Some(HistoryMedia::Video(_) | HistoryMedia::Voice(_)), _) => true,
            (Some(HistoryMedia::Document(_)), _) => runtime
                .descriptor(own.id)
                .is_some_and(|d| d.music_duration_secs.is_some()),
            (Some(_), _) => false,
            (None, page) => page.as_ref().is_some_and(|p| p.facts.video_secs.is_some()),
        };
        if timed {
            return Self::of_media(own, runtime);
        }
        if let Some(answered) = find(msg.reply.as_ref()?.reply_to_msg_id) {
            return Self::of_media(answered, runtime);
        }
        // It is not loaded, or in another chat.
        let answered = own.extra.answered.as_ref()?;
        if answered.message.media.is_none() {
            return Self::of_page(answered.message.extra.link_preview.as_ref()?);
        }
        (answered.secs > 0).then_some(Self::Media {
            msg_id: answered.message.id,
            last_second: answered.secs,
        })
    }

    fn of_media(msg: &HistoryMessage, runtime: &HistoryMediaRuntime) -> Option<Self> {
        let Some(media) = &msg.media else {
            return Self::of_page(msg.extra.link_preview.as_ref()?);
        };
        // `DurationForTimestampLinks`
        let last_second = match media {
            HistoryMedia::Video(video) if !video.is_gif => video.duration_secs,
            HistoryMedia::Voice(voice) if msg.outgoing || msg.extra.ttl_seconds.is_none() => {
                voice.duration_secs
            }
            HistoryMedia::Document(_) => runtime.descriptor(msg.id)?.music_duration_secs?,
            _ => return None,
        };
        (last_second > 0).then_some(Self::Media {
            msg_id: msg.id,
            last_second,
        })
    }

    /// `TimestampLinkBase(WebPageData)`: only YouTube takes `t=`.
    fn of_page(page: &LinkPreviewData) -> Option<Self> {
        let length = page.facts.video_secs?;
        if page.site_name != "YouTube" || page.url.is_empty() {
            return None;
        }
        let (address, anchor) = match page.url.split_once('#') {
            Some((address, anchor)) => (address, format!("#{anchor}")),
            None => (page.url.as_str(), String::new()),
        };
        let (path, query) = address.split_once('?').unwrap_or((address, ""));
        let mut before = format!("{path}?");
        for param in query.split('&') {
            if !param.is_empty() && !param.starts_with("t=") {
                before.push_str(param);
                before.push('&');
            }
        }
        Some(Self::Page {
            before,
            after: anchor,
            last_second: if length > 0 { length } else { MAX_YOUTUBE_SECS },
        })
    }

    /// Whether `target` is a time in a web page: another address than the "1:23" that is shown.
    pub fn leads_to_page(&self, target: &str) -> bool {
        matches!(self, Self::Page { before, .. } if target.strip_prefix(before.as_str())
            .is_some_and(|rest| rest.starts_with("t=")))
    }

    /// `text` with its times as links, `None` when it has none.
    pub fn add_to(&self, text: &TextWithEntities) -> Option<TextWithEntities> {
        match self {
            Self::Media {
                msg_id,
                last_second,
            } => add_timestamp_links(text, *last_second, |seconds| {
                EntityLink::MediaTimestamp {
                    msg_id: msg_id.0.into(),
                    seconds,
                }
                .target()
            }),
            Self::Page {
                before,
                after,
                last_second,
            } => add_timestamp_links(text, *last_second, |seconds| {
                format!("{before}t={seconds}{after}")
            }),
        }
    }
}
