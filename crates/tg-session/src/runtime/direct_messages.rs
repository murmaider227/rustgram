//! Who wrote to the channels this account runs, for the chat list: their row counts people
//! (`SavedMessages::preloadSublists`, `SavedMessages::requestSomeStale` in
//! `data/data_saved_messages.cpp`).
//!
//! The first page is asked for once, further pages only by the view of the direct messages. The
//! requests run beside the actor loop.

use std::collections::BTreeSet;

use tg_api::saved::{apply_saved_dialogs_page, apply_tl_saved_dialogs};
use tg_api::{InvocationError, RpcClient};
use tg_data::{PeerId, SAVED_LIST_FIRST_PER_PAGE, Session};
use tg_tl::{enums as tl_enums, functions as tl_fns};
use tokio::task::{JoinError, JoinSet};
use tracing::debug;

use super::SessionActor;
use super::retries::Retries;
use tg_api::convert::input_peer_for as input_peer;

/// Channels asked about at the same time.
const CHANNELS_AT_ONCE: usize = 2;

/// The requests for the direct messages of the account's channels.
#[derive(Default)]
pub(super) struct DirectRequests {
    pub(super) running: JoinSet<DirectAnswer>,
    /// Channels in `running`.
    busy: BTreeSet<PeerId>,
    retries: Retries,
    /// Channels whose list is not given to this account: asking again is of no use.
    refused: BTreeSet<PeerId>,
}

/// What the server said about one channel.
pub(super) struct DirectAnswer {
    peer: PeerId,
    /// The people who were asked for, or none for the first page.
    people: Vec<PeerId>,
    answer: Result<tl_enums::messages::SavedDialogs, InvocationError>,
}

impl<C: RpcClient + Clone + 'static> SessionActor<C> {
    /// Asks for the people the session wants ([`tg_data::Session::next_direct_request`]).
    pub(super) async fn start_direct_request(&mut self) {
        let due = self.direct.retries.take_due();
        if !due.is_empty() {
            let mut session = self.session.write().await;
            for peer in due {
                session.retry_direct_request(peer);
            }
        }
        while self.direct.busy.len() < CHANNELS_AT_ONCE {
            let mut not_now = &self.direct.busy | &self.direct.refused;
            not_now.extend(self.direct.retries.waiting());
            let next = self.session.read().await;
            let Some(peer) = next.next_direct_request(&not_now) else {
                return;
            };
            drop(next);
            let mut session = self.session.write().await;
            let people = session.take_direct_request(peer);
            let Some(parent) = known_input(&session, peer) else {
                continue;
            };
            let single = tl_fns::messages::GetSavedDialogsByID {
                parent_peer: Some(parent.clone()),
                ids: people
                    .iter()
                    .filter_map(|&person| known_input(&session, person))
                    .collect(),
            };
            drop(session);
            self.direct.busy.insert(peer);
            let rpc = self.rpc.clone();
            self.direct.running.spawn(async move {
                let answer = if people.is_empty() {
                    let first = tl_fns::messages::GetSavedDialogs {
                        exclude_pinned: true,
                        parent_peer: Some(parent),
                        offset_date: 0,
                        offset_id: 0,
                        offset_peer: tl_enums::InputPeer::Empty,
                        limit: SAVED_LIST_FIRST_PER_PAGE,
                        hash: 0,
                    };
                    rpc.invoke(&first).await
                } else {
                    rpc.invoke(&single).await
                };
                DirectAnswer {
                    peer,
                    people,
                    answer: answer.map_err(Into::into),
                }
            });
        }
    }

    pub(super) async fn apply_direct(&mut self, done: Result<DirectAnswer, JoinError>) {
        let Ok(DirectAnswer {
            peer,
            people,
            answer,
        }) = done
        else {
            self.direct.busy.clear();
            return;
        };
        self.direct.busy.remove(&peer);
        let mut session = self.session.write().await;
        match answer {
            Ok(answer) => {
                self.direct.retries.answered(peer);
                if people.is_empty() {
                    apply_saved_dialogs_page(&mut session, peer.to_channel(), None, &answer);
                } else {
                    apply_tl_saved_dialogs(&mut session, peer.to_channel(), &answer, false);
                }
                session.direct_messages_loaded(peer);
                // Somebody who wrote meanwhile.
                session.retry_direct_request(peer);
            }
            Err(error) => {
                debug!(%error, "the direct messages of a channel did not come");
                let asks_again = self.direct.retries.failed(peer, &error);
                if asks_again {
                    session.keep_direct_people(peer, &people);
                } else if people.is_empty() {
                    self.direct.refused.insert(peer);
                }
            }
        }
    }
}

fn known_input(session: &Session, peer: PeerId) -> Option<tl_enums::InputPeer> {
    let input = input_peer(session, peer);
    (!matches!(input, tl_enums::InputPeer::Empty)).then_some(input)
}
