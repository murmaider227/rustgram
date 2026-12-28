//! What the chat views need to know about sends and edits that go out in the background: the
//! views show them at once and hear later how they ended.

use tg_text::TextWithEntities;

use crate::core_types::dto::monoforum::SuggestOptions;
use crate::history::backend::{HistoryMessage, SendMessageExtended};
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

    /// The topic, comments or person; `None` for the chat itself and all its scheduled messages.
    #[must_use]
    pub const fn thread_key(&self) -> Option<ThreadKey> {
        match self.thread {
            ThreadKey::Main(_) => None,
            thread => Some(thread),
        }
    }

    /// The field whose text stays on this device, when the server has no draft for this place.
    #[must_use]
    pub fn local_field(&self, own_peer: PeerId) -> Option<LocalField> {
        match self.thread {
            thread if self.scheduled => Some(LocalField::Scheduled {
                peer_id: thread.peer_id(),
                topic_root_id: match thread {
                    ThreadKey::Topic { topic_root_id, .. } => Some(topic_root_id),
                    _ => None,
                },
            }),
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } if peer_id == own_peer => Some(LocalField::SavedNotes {
                peer_id,
                sublist_peer_id,
            }),
            _ => None,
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

/// Where something goes out from a field, and what goes with it (`Api::SendAction`): a sticker, a
/// poll, a forward and whatever else is not the typed text itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendAction {
    /// The place the field belongs to.
    pub place: SendPlace,
    /// The message it answers.
    pub reply_to: Option<MsgId>,
    /// The quoted part of that message.
    pub reply_quote: Option<ReplyQuote>,
    /// Without sound.
    pub silent: bool,
    /// When it goes out; always set for the list of scheduled messages.
    pub schedule_date: Option<i32>,
    /// Whom it is sent as.
    pub send_as: Option<PeerId>,
    /// The offer of a suggested post.
    pub suggest: Option<SuggestOptions>,
}

impl SendAction {
    /// Sends into `place` with nothing else to it.
    #[must_use]
    pub const fn to(place: SendPlace) -> Self {
        Self {
            place,
            reply_to: None,
            reply_quote: None,
            silent: false,
            schedule_date: None,
            send_as: None,
            suggest: None,
        }
    }

    /// The chat of the place.
    #[must_use]
    pub const fn peer_id(&self) -> PeerId {
        self.place.thread.peer_id()
    }

    /// The topic, comments or person it goes to; `None` for the chat itself.
    #[must_use]
    pub const fn thread_key(&self) -> Option<ThreadKey> {
        self.place.thread_key()
    }

    /// `request` with everything this says.
    #[must_use]
    pub fn fill(&self, request: SendMessageExtended) -> SendMessageExtended {
        SendMessageExtended {
            thread_key: self.thread_key(),
            reply_to: self.reply_to,
            reply_quote: self.reply_quote.clone(),
            silent: self.silent,
            schedule_date: self.schedule_date,
            send_as: self.send_as,
            suggest: self.suggest.clone(),
            ..request
        }
    }

    /// A message with `text` that is not the text of the field.
    #[must_use]
    pub fn text_request(&self, text: impl Into<String>) -> SendMessageExtended {
        self.fill(SendMessageExtended {
            text: TextWithEntities::simple(text.into()),
            ..SendMessageExtended::default()
        })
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
    /// Its link preview was removed.
    pub no_webpage: bool,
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

/// An everyday action that shows at once and goes to the server in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatAction {
    /// A vote in a poll or quiz.
    Vote,
    /// The own vote taken back.
    RetractVote,
    /// A poll closed.
    StopPoll,
    /// A reaction put on a message or taken away.
    Reaction,
    /// A reaction with Stars.
    PaidReaction,
    /// Who is seen as the sender of paid reactions.
    PaidPrivacy,
    /// A message pinned.
    Pin,
    /// A message unpinned.
    Unpin,
    /// All messages unpinned.
    UnpinAll,
    /// Tasks of a checklist ticked, or the ticks taken away.
    Tick,
    /// Tasks added to a checklist: their texts.
    AddTasks(Vec<String>),
    /// The title or the tasks of a checklist changed.
    EditChecklist,
    /// Notifications of a chat turned off, on, or off for a time.
    Mute,
    /// The sound of a chat.
    Sound,
    /// A chat moved into the archive or out of it.
    Archive,
    /// A chat pinned or unpinned.
    PinChat,
    /// A chat put into a folder or taken out of it.
    Folder,
    /// A topic pinned or unpinned.
    PinTopic,
    /// A topic closed, or opened again.
    CloseTopic,
    /// The translate bar of a chat hidden.
    HideTranslation,
    /// The name of a tag in Saved Messages.
    RenameTag,
    /// The list of recent stickers emptied.
    ClearRecentStickers,
    /// A set of stickers or emoji taken away.
    RemoveStickerSet,
    /// A set of stickers put into the archive or taken out of it.
    ArchiveStickerSet,
    /// The order of the pinned chats, or of the topics.
    OrderPins,
    /// A chat marked as unread (`true`), or the mark taken away.
    MarkUnread(bool),
    /// All mentions, reactions or votes of a chat marked as read.
    ReadAll,
    /// The messages of a chat deleted.
    ClearHistory,
    /// A chat deleted, or a group or channel left.
    DeleteChat,
    /// Someone blocked (`true`) or unblocked.
    Block(bool),
    /// A chat reported as spam.
    ReportSpam,
    /// Someone added to the contacts.
    AddContact,
    /// The reaction a double click puts on a message.
    DefaultReaction,
    /// A topic, or a chat of Saved Messages, deleted.
    DeleteTopic,
    /// A sticker put among the favorite ones or taken away.
    FaveSticker,
    /// A set of stickers or emoji added.
    AddStickerSet,
    /// A GIF saved or taken away.
    SaveGif,
    /// The reaction of someone else reported.
    ReportReaction,
    /// The reaction of someone else deleted.
    DeleteReaction,
    /// A request to join accepted or turned down.
    JoinRequest,
    /// A story deleted.
    DeleteStory,
    /// A story put on the profile (`true`) or taken away from it.
    StoryInProfile(bool),
    /// A story pinned to the top of the profile, or unpinned.
    PinStory,
    /// The order of the stories in an album.
    StoryOrder,
    /// The stories of someone hidden (`true`) or shown again.
    HideStories(bool),
    /// The own views of stories hidden.
    StealthMode,
    /// The own stories hidden from someone (`true`) or shown to them again.
    HideMyStories(bool),
    /// A command sent to a bot, or a bot started.
    BotCommand,
    /// A result of an inline bot sent into the chat.
    InlineResult,
    /// A bot put into the attachment menu (`true`) or taken out of it.
    AttachMenu(bool),
    /// Chats or people shared with a bot.
    SharePeers,
    /// The own phone number shown to someone.
    SharePhone,
    /// An answer added to a poll of someone else.
    AddPollOption,
    /// The "/start" for a bot that was unblocked.
    StartBot,
    /// A group (`true`) or a channel joined.
    Join(bool),
    /// Something in the settings of the account.
    Setting,
    /// Someone taken off the frequent contacts.
    RemoveTopPeer,
    /// An announcement above the chats hidden.
    HideAnnouncement,
    /// The bot of a business in a chat: paused, resumed or taken away.
    BusinessBot,
    /// As whom one writes in a chat.
    SendAs,
    /// As whom one joins the calls of a group.
    JoinCallAs,
    /// A planned call started.
    StartCall,
    /// The reminder of a planned call.
    CallReminder,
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
    /// The server refused an action or did not answer; what it changed is back as it was.
    Action {
        /// What was done.
        action: ChatAction,
        /// The error.
        error: String,
    },
}

impl BackgroundFailure {
    /// It is about money: its note must be seen.
    #[must_use]
    pub const fn is_payment(&self) -> bool {
        matches!(
            self,
            Self::Action {
                action: ChatAction::PaidReaction,
                ..
            }
        )
    }
}
