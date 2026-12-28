//! Topics the chat list needs: a group with topics is counted by them (`Forum::preloadTopics`,
//! `Forum::requestTopics`, `Forum::requestSomeStale` in `data/data_forum.cpp`).
//!
//! The first page of every group in a chat list is asked for once, further pages only by the view
//! of the topics. The requests run beside the actor loop.

use std::collections::BTreeSet;

use tg_api::forum::{
    apply_forum_topics_page, apply_tl_forum_topics_response, forum_topics_failed,
    forum_topics_request,
};
use tg_api::{InvocationError, RpcClient};
use tg_data::{ForumOffsets, ForumPage, MsgId, PeerId, Session};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::task::{JoinError, JoinSet};
use tracing::debug;

use super::retries::Retries;
use super::{SessionActor, now_unix_secs};
use tg_api::convert::input_peer_for as input_peer;

/// Groups asked about at the same time: a long chat list does not fill the connection.
const GROUPS_AT_ONCE: usize = 4;

type Answer = Result<tl_types::messages::ForumTopics, InvocationError>;

/// The requests for topics of the account.
#[derive(Default)]
pub(super) struct TopicRequests {
    pub(super) running: JoinSet<TopicsAnswer>,
    /// Groups in `running`.
    busy: BTreeSet<PeerId>,
    retries: Retries,
}

/// What the server said about the topics of one group.
pub(super) struct TopicsAnswer {
    peer: PeerId,
    asked: Asked,
    answer: Answer,
}

enum Asked {
    Page(ForumPage),
    Single(Vec<MsgId>),
}

enum Request {
    Page(tl_fns::messages::GetForumTopics),
    Single(tl_fns::messages::GetForumTopicsByID),
}

impl<C: RpcClient + Clone + 'static> SessionActor<C> {
    /// Asks for the topics the session wants ([`tg_data::Session::next_topic_request`]).
    pub(super) async fn start_topics_request(&mut self) {
        let due = self.topics.retries.take_due();
        if !due.is_empty() {
            let mut session = self.session.write().await;
            for peer in due {
                session.retry_topic_request(peer);
            }
        }
        while self.topics.busy.len() < GROUPS_AT_ONCE {
            let next = self.session.read().await;
            let Some(peer) = next.next_topic_request(&self.topics.busy) else {
                return;
            };
            drop(next);
            let mut session = self.session.write().await;
            session.take_topic_request(peer);
            let Some((asked, request)) = topics_request(&mut session, peer) else {
                continue;
            };
            drop(session);
            self.topics.busy.insert(peer);
            let rpc = self.rpc.clone();
            self.topics.running.spawn(async move {
                let answer = match request {
                    Request::Page(request) => rpc.invoke(&request).await,
                    Request::Single(request) => rpc.invoke(&request).await,
                };
                TopicsAnswer {
                    peer,
                    asked,
                    answer: answer
                        .map(|tl_enums::messages::ForumTopics::ForumTopics(topics)| topics)
                        .map_err(Into::into),
                }
            });
        }
    }

    pub(super) async fn apply_topics(&mut self, done: Result<TopicsAnswer, JoinError>) {
        let Ok(TopicsAnswer {
            peer,
            asked,
            answer,
        }) = done
        else {
            self.topics.busy.clear();
            return;
        };
        self.topics.busy.remove(&peer);
        let now = now_unix_secs();
        let mut session = self.session.write().await;
        match (answer, asked) {
            (Ok(topics), asked) => {
                self.topics.retries.answered(peer);
                match asked {
                    // The view of the topics may have loaded this page meanwhile, or the topics
                    // are loaded again: then this answer is older than what is wanted.
                    Asked::Page(page) if session.ensure_forum(peer).next_page() == page => {
                        apply_forum_topics_page(&mut session, None, peer, None, &topics, now);
                    }
                    Asked::Page(_) => {}
                    Asked::Single(_) => {
                        apply_tl_forum_topics_response(&mut session, None, peer, &topics, now);
                    }
                }
                session.request_stale_topics(peer);
            }
            (Err(error), asked) => {
                debug!(%error, "the topics of a group did not come");
                forum_topics_failed(&mut session, peer, &error);
                if self.topics.retries.failed(peer, &error)
                    && let Asked::Single(topics) = asked
                {
                    session.ensure_forum(peer).stale_root_ids.extend(topics);
                }
            }
        }
    }
}

/// What to ask the server about the topics of `peer` now.
fn topics_request(session: &mut Session, peer: PeerId) -> Option<(Asked, Request)> {
    let input = input_peer(session, peer);
    if matches!(input, tl_enums::InputPeer::Empty) {
        // Asked for again when the group is known and its row changes.
        session.ensure_forum(peer).preload_asked = false;
        return None;
    }
    let forum = session.ensure_forum(peer);
    let page = forum.next_page();
    if forum.offset == ForumOffsets::default()
        && let Some(request) = forum_topics_request(session, peer, None)
    {
        return Some((Asked::Page(page), Request::Page(request)));
    }
    let stale = session.ensure_forum(peer).take_stale_batch();
    let request = tl_fns::messages::GetForumTopicsByID {
        peer: input,
        topics: stale.iter().filter_map(|id| id.as_i32()).collect(),
    };
    (!stale.is_empty()).then_some((Asked::Single(stale), Request::Single(request)))
}
