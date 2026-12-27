//! What the chat views need to know about sends and edits that go out in the background: the
//! views show them at once and hear later how they ended.

use tg_text::TextWithEntities;

use crate::core_types::dto::monoforum::SuggestOptions;
use crate::history::backend::HistoryMessage;
use crate::history::sections_model::{ForwardOptions, ReplyQuote, ThreadKey};
use crate::stand_in::types::{MsgId, PeerId};

/// The list a message was sent from when that is not the plain chat: a topic, comments, direct
/// messages of a channel, or the scheduled messages of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SendPlace {
    /// The thread; [`ThreadKey::Main`] only together with `scheduled`.
    pub thread: ThreadKey,
    /// The message waits for its time in the list of scheduled messages.
    pub scheduled: bool,
}

impl SendPlace {
    /// A topic, comments or direct messages.
    #[must_use]
    pub const fn thread(thread: ThreadKey) -> Self {
        Self {
            thread,
            scheduled: false,
        }
    }

    /// The scheduled messages of a chat, or of one of its topics.
    #[must_use]
    pub const fn scheduled(peer_id: PeerId, topic_root_id: Option<MsgId>) -> Self {
        let thread = match topic_root_id {
            Some(topic_root_id) => ThreadKey::Topic {
                peer_id,
                topic_root_id,
            },
            None => ThreadKey::Main(peer_id),
        };
        Self {
            thread,
            scheduled: true,
        }
    }
}

/// A message the server refused. It stays in its list as not sent until its text is back in a
/// field ([`crate::history::backend::HistoryBackend::discard_refused_send`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSend {
    /// The local messages of this send.
    pub local_ids: Vec<MsgId>,
    /// The text as it was sent.
    pub text: TextWithEntities,
    /// The message it answered.
    pub reply_to: Option<MsgId>,
    /// The quoted part of that message.
    pub reply_quote: Option<ReplyQuote>,
    /// The offer that went with a suggested post.
    pub suggest: Option<SuggestOptions>,
    /// Set when only new terms for this post were sent: there is no text to give back.
    pub change_of: Option<MsgId>,
    /// The error to show; `None` after it was reported once.
    pub error: Option<String>,
}

/// An edit that was not saved yet (`Data::DraftKey::LocalEdit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditDraft {
    /// The message being edited.
    pub msg_id: MsgId,
    /// Its new text so far.
    pub text: TextWithEntities,
}

/// How an edit begins ([`crate::history::backend::HistoryBackend::begin_edit_message`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditStart {
    /// It is saved already.
    Saved(Box<HistoryMessage>),
    /// The server was asked; the answer comes as a [`FinishedSubmit`].
    Saving,
}

/// What a [`FinishedSubmit`] is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubmitKind {
    /// The text of a message.
    #[default]
    Edit,
    /// An Article, new or edited.
    Article,
    /// The caption or the file of a message.
    Caption,
    /// The time of a scheduled message.
    Reschedule,
    /// "Send now" of a scheduled message.
    SendNow,
    /// Forwarded messages.
    Forward,
    /// A new poll.
    Poll,
    /// A new checklist.
    Checklist,
    /// A place, a contact, a sticker or a GIF.
    Media,
}

/// The server answered an edit, or the send of a message that is not plain text. The answers to
/// several edits of one message come in the order of the edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FinishedSubmit {
    /// Chat of the message.
    pub peer_id: PeerId,
    /// The edited message, or the local id of the new one (the first of several).
    pub msg_id: MsgId,
    /// What was submitted.
    pub kind: SubmitKind,
    /// The message to show now, when it changed.
    pub message: Option<Box<HistoryMessage>>,
    /// Ids the server gave to new messages, as far as it told them.
    pub sent: Vec<MsgId>,
    /// Why the server refused.
    pub error: Option<String>,
}

/// Messages in the forward bar of a chat (`Data::ForwardDraft`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardDraft {
    /// Chat the messages come from.
    pub from_peer: PeerId,
    /// The messages.
    pub msg_ids: Vec<MsgId>,
    /// What is left out of them.
    pub options: ForwardOptions,
}

/// A field whose text stays on this device: the server has no draft for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalField {
    /// The field of the list of scheduled messages.
    Scheduled {
        /// The chat.
        peer_id: PeerId,
        /// The topic, when the list shows only its messages.
        topic_root_id: Option<MsgId>,
    },
    /// The notes field of one chat inside Saved Messages.
    SavedNotes {
        /// The own account.
        peer_id: PeerId,
        /// The chat the notes belong to.
        sublist_peer_id: PeerId,
    },
}

/// Something done in the background failed while its place was not on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundFailure {
    /// The server refused a message; its text is the draft of its list again.
    Send {
        /// The error.
        error: String,
    },
    /// The server refused to delete messages; they are back in their list.
    Delete {
        /// They are scheduled messages.
        scheduled: bool,
        /// How many.
        count: usize,
        /// The error.
        error: String,
    },
}
