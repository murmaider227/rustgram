//! Messages and peers the server marks as restricted.
//!
//! Port of `HistoryItem::computeUnavailableReason` (`history/history_item.cpp`),
//! `PeerData::computeUnavailableReason` and `Data::UnavailableReason::Compute`
//! (`data/data_peer.cpp`), and of the reaction to `AppConfig::ignoredRestrictionReasonsChanges`
//! (`Session::registerRestricted`, `data/data_session.cpp`).
//!
//! Internal design differs from tdesktop: there every place that shows a message asks for the
//! reason first. Here a restricted message holds the reason as its content and keeps the
//! original aside, so the chat, the chat list, reply headers, the viewer, copy, search and
//! notifications cannot show what is restricted, whichever of them forgets to ask.

use super::*;
use crate::peer::UnavailableReason;
use crate::text::{TextEntity, TextWithEntities};

/// Flags that describe the text or media of a message, set aside together with it.
const CONTENT_FLAGS: MessageFlags = MessageFlags::CAN_BE_SUMMARIZED
    .union(MessageFlags::HAS_TEXT_LINKS)
    .union(MessageFlags::ONLY_EMOJI_AND_SPACES)
    .union(MessageFlags::ONLY_EMOJI_AND_SPACES_SET)
    .union(MessageFlags::INVERT_MEDIA);

/// Restriction reasons of a message (`HistoryMessageRestrictions`) and, while one of them
/// applies, the content it hides.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRestrictions {
    reasons: Vec<UnavailableReason>,
    hidden: Option<(MessageContent, MessageFlags)>,
}

fn italic(text: &str) -> TextWithEntities {
    let length = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
    TextWithEntities::new(text, vec![TextEntity::new(0, length, EntityKind::Italic)])
}

fn applying<'a>(reasons: &'a [UnavailableReason], ignored: &[String]) -> Option<&'a str> {
    UnavailableReason::compute(reasons, ignored).filter(|text| !text.is_empty())
}

impl Message {
    /// Sets the server's `restriction_reason`s. The `sensitive` mark becomes a flag; any other
    /// reason replaces the content until the app config says it is ignored
    /// ([`Session::set_ignored_restriction_reasons`]).
    pub fn set_restrictions(&mut self, mut reasons: Vec<UnavailableReason>) {
        let count = reasons.len();
        reasons.retain(|reason| !reason.is_sensitive());
        if reasons.len() != count {
            self.flags.insert(MessageFlags::SENSITIVE_CONTENT);
        }
        self.flags
            .set(MessageFlags::HAS_RESTRICTIONS, !reasons.is_empty());
        if !reasons.is_empty() {
            self.restrictions = Some(Box::new(MessageRestrictions {
                reasons,
                hidden: None,
            }));
            let _ = self.apply_restrictions(&[]);
        }
    }

    /// Whether the message shows the server's reason instead of its content.
    #[must_use]
    pub fn is_restricted(&self) -> bool {
        self.restrictions
            .as_ref()
            .is_some_and(|restrictions| restrictions.hidden.is_some())
    }

    /// Hides or shows the content for the `ignored` reasons. Returns whether that changed.
    pub(super) fn apply_restrictions(&mut self, ignored: &[String]) -> bool {
        let Some(restrictions) = self.restrictions.as_deref_mut() else {
            return false;
        };
        match (
            applying(&restrictions.reasons, ignored),
            &restrictions.hidden,
        ) {
            (Some(reason), hidden) => {
                if hidden.is_none() && !matches!(self.content, MessageContent::Regular { .. }) {
                    return false;
                }
                let shown = MessageContent::Regular {
                    text: italic(reason),
                    media: MessageMedia::Empty,
                };
                if self.content == shown && hidden.is_some() {
                    return false;
                }
                let original = std::mem::replace(&mut self.content, shown);
                if restrictions.hidden.is_none() {
                    restrictions.hidden = Some((original, self.flags & CONTENT_FLAGS));
                    self.flags.remove(CONTENT_FLAGS);
                }
                true
            }
            (None, Some(_)) => {
                if let Some((content, flags)) = restrictions.hidden.take() {
                    self.content = content;
                    self.flags.remove(CONTENT_FLAGS);
                    self.flags.insert(flags);
                }
                true
            }
            (None, None) => false,
        }
    }
}

impl Session {
    /// Why `peer` cannot be opened, in the server's words (`PeerData::computeUnavailableReason`).
    #[must_use]
    pub fn peer_unavailable_reason(&self, peer: PeerId) -> Option<&str> {
        let reasons = &self.peer(peer)?.common().unavailable_reasons;
        applying(reasons, &self.ignored_restriction_reasons)
    }

    /// Applies `ignore_restriction_reasons` of the app config
    /// (`AppConfig::updateIgnoredRestrictionReasons`) to every loaded message. Returns whether
    /// the list changed.
    pub fn set_ignored_restriction_reasons(&mut self, mut ignored: Vec<String>) -> bool {
        ignored.sort_unstable();
        ignored.dedup();
        if ignored == self.ignored_restriction_reasons {
            return false;
        }
        self.ignored_restriction_reasons = ignored;
        let mut changed = Vec::new();
        for (&id, message) in &mut self.messages {
            if message.apply_restrictions(&self.ignored_restriction_reasons) {
                changed.push(id);
            }
        }
        let mut peers = BTreeSet::new();
        for id in changed {
            self.media_dirty.insert(id);
            peers.insert(id.peer);
            self.changes.message_updated(
                id,
                MessageUpdateFlags::EDITED | MessageUpdateFlags::DIALOG_ROW_REPAINT,
            );
        }
        for peer in peers {
            self.sync_dialog_lists(peer);
        }
        true
    }
}
