//! Chats the server did not answer for: they are asked about again later, so that a flood wait or
//! a lost connection leaves no number wrong for good.

use std::collections::BTreeMap;
use std::time::Duration;

use tg_api::InvocationError;
use tg_data::PeerId;
use tokio::time::Instant;

/// The wait after the first failure; it doubles with each further one.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The longest wait the server did not ask for.
const LONGEST_WAIT: Duration = Duration::from_secs(64);

#[derive(Debug, Clone, Copy)]
struct Retry {
    failures: u32,
    /// `None`: asked again, the answer is on its way.
    at: Option<Instant>,
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct Retries {
    waiting: BTreeMap<PeerId, Retry>,
}

impl Retries {
    /// The request about `peer` failed. `false`: the server refused it, asking again is of no use.
    pub(super) fn failed(&mut self, peer: PeerId, error: &InvocationError) -> bool {
        let asked_for = match error {
            InvocationError::Rpc(error) if error.is_flood_error() => {
                let secs = error.name.rsplit('_').next().and_then(|n| n.parse().ok());
                Duration::from_secs(secs.unwrap_or(0))
            }
            InvocationError::Rpc(error) if error.code >= 500 => Duration::ZERO,
            InvocationError::Transport(_) | InvocationError::Dropped => Duration::ZERO,
            _ => {
                self.waiting.remove(&peer);
                return false;
            }
        };
        let failures = self.waiting.get(&peer).map_or(0, |retry| retry.failures);
        let wait = (FIRST_WAIT * 2u32.saturating_pow(failures.min(6))).min(LONGEST_WAIT);
        let retry = Retry {
            failures: failures + 1,
            at: Some(Instant::now() + wait.max(asked_for)),
        };
        self.waiting.insert(peer, retry);
        true
    }

    pub(super) fn answered(&mut self, peer: PeerId) {
        self.waiting.remove(&peer);
    }

    /// The chats that are not to be asked about yet.
    pub(super) fn waiting(&self) -> impl Iterator<Item = PeerId> {
        let waits = self.waiting.iter().filter(|(_, retry)| retry.at.is_some());
        waits.map(|(&peer, _)| peer)
    }

    /// The chats to ask about again now.
    pub(super) fn take_due(&mut self) -> Vec<PeerId> {
        let now = Instant::now();
        let due = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        self.waiting
            .iter_mut()
            .filter(|(_, retry)| due(retry.at))
            .map(|(&peer, retry)| {
                retry.at = None;
                peer
            })
            .collect()
    }
}
