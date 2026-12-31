//! What the share box opens instead of choosing a chat itself, and sending there: the topics of a
//! forum, the chats of a community (`boxes/share_topic_grid.cpp`).

use tg_text::TextWithEntities;

use super::backend::InfoBackend;
use crate::history::backend::{HistoryBackend, HistoryMedia, ListState, SendMessageExtended};
use crate::history::pending_sends::{SendAction, SendPlace};
use crate::history::sections_model::{ContactAttachment, ForumTopic, ForwardOptions, ThreadKey};
use crate::stand_in::types::{MsgId, PeerId};

/// What is in a chat that is opened in the share box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareInside {
    /// The topics of a forum the account can write to.
    Topics(Vec<ForumTopic>, ListState),
    /// The chats of a community the account is in.
    Community(Vec<PeerId>, ListState),
}

/// What is sent into a topic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareContent {
    /// The chat of the messages that are forwarded.
    pub from_peer: Option<PeerId>,
    /// These messages.
    pub message_ids: Vec<i32>,
    /// The person whose contact is shared.
    pub contact: Option<PeerId>,
    /// The link and the comment.
    pub text: String,
    /// What the forwarded messages say about their senders.
    pub options: ForwardOptions,
}

/// The topics of `peer` for [`ShareInside`].
pub fn share_topics<B: HistoryBackend + ?Sized>(backend: &B, peer: PeerId) -> ShareInside {
    use crate::history::backend::ServerList;
    let mut topics = backend.forum_topics(peer);
    topics.retain(|topic| {
        let thread = ThreadKey::Topic {
            peer_id: peer,
            topic_root_id: topic.root_id,
        };
        // `Data::CanSend(topic, …)`: who runs the topics writes into a closed one too.
        !topic.is_closed || !backend.file_send_rights(peer, Some(thread)).read_only
    });
    ShareInside::Topics(topics, backend.list_state(ServerList::Topics(peer)))
}

/// Sends `content` into the topic `root` of `peer`; how many messages were forwarded.
pub fn share_into_topic<B>(
    backend: &mut B,
    peer: PeerId,
    root: MsgId,
    content: &ShareContent,
) -> Result<usize, String>
where
    B: HistoryBackend + InfoBackend + ?Sized,
{
    let action = SendAction::to(SendPlace::thread(ThreadKey::Topic {
        peer_id: peer,
        topic_root_id: root,
    }));
    let mut text = TextWithEntities::simple(content.text.trim());
    if let Some(person) = content.contact {
        let known = InfoBackend::contact_to_edit(backend, person);
        let contact = known
            .filter(|contact| !contact.phone.is_empty())
            .ok_or_else(|| "The phone number of this person is hidden.".to_owned())?;
        let request = SendMessageExtended {
            text: std::mem::take(&mut text),
            media: Some(HistoryMedia::Contact(ContactAttachment {
                user_id: Some(person),
                first_name: contact.first_name,
                last_name: contact.last_name,
                phone_number: tg_lang::countries::format_phone(&contact.phone),
            })),
            ..action.fill(SendMessageExtended::default())
        };
        backend.send_message_extended(peer, request)?;
    }
    let ids: Vec<MsgId> = content.message_ids.iter().copied().map(MsgId).collect();
    if let Some(from) = content.from_peer
        && !ids.is_empty()
    {
        backend.forward_messages_to(from, &ids, content.options, &action)?;
    }
    if !text.text.is_empty() {
        let request = SendMessageExtended {
            text,
            ..action.fill(SendMessageExtended::default())
        };
        backend.send_message_extended(peer, request)?;
    }
    Ok(ids.len())
}
