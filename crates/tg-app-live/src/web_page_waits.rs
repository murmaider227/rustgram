//! Link previews that come later than their messages.
//!
//! Port origin: `ApiWrap::requestWebPageDelayed`, `resolveWebPages`, `gotWebPages`
//! (`apiwrap.cpp`) and `WebPageData::ApplyChanges` (`data/data_web_page.cpp`).
//!
//! The server first says that a page is being made and sends it with `updateWebPage` when it is
//! done. When it said nothing until `pendingTill`, one message with the page is asked for again;
//! what does not come with it either is given up.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tg_api::RpcClient;
use tg_api::convert::{apply_tl_users_and_chats, apply_tl_web_page, input_channel_for};
use tg_api::rpc::InvocationError;
use tg_data::{ChannelId, FullMsgId, Session, WebPageId};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::sync::{Notify, RwLock};
use tracing::debug;

use crate::bridge::LiveBridgeState;
use crate::convert::now_unix_i32;

/// How long one request may take.
const ASK_WITHIN: Duration = Duration::from_secs(30);

/// Messages in one request (`messages.getMessages` takes no more).
const ASK_AT_ONCE: usize = 100;

/// Asks for the pages whose time is over, until the session is gone. `changed`: a page began to
/// wait, or one came.
pub(crate) async fn run_web_page_waits<C: RpcClient>(
    rpc: C,
    session: Weak<RwLock<Session>>,
    changed: Arc<Notify>,
) {
    loop {
        let next = match session.upgrade() {
            Some(session) => session.read().await.next_due_web_page(),
            None => return,
        };
        let Some(next) = next else {
            changed.notified().await;
            continue;
        };
        let left = next.saturating_sub(server_now(&rpc));
        if left > 0 {
            // `ApiWrap::resolveWebPages` sleeps a day at most.
            let left = Duration::from_secs(left.unsigned_abs().min(86_400).into());
            tokio::select! {
                () = tokio::time::sleep(left) => {}
                () = changed.notified() => {}
            }
            continue;
        }
        let Some(session) = session.upgrade() else {
            return;
        };
        ask_for_due(&rpc, &session).await;
    }
}

/// The times of pages are those of the server, whatever the clock of the computer says.
fn server_now<C: RpcClient>(rpc: &C) -> i32 {
    let shift = i32::try_from(rpc.server_time_shift()).unwrap_or_default();
    now_unix_i32().saturating_add(shift)
}

async fn ask_for_due<C: RpcClient>(rpc: &C, session: &RwLock<Session>) {
    let due = session.write().await.take_due_web_pages(server_now(rpc));
    let mut places: HashMap<Option<ChannelId>, Vec<(WebPageId, FullMsgId)>> = HashMap::new();
    for (page, message) in due {
        let place = places.entry(message.peer.to_channel()).or_default();
        place.push((page, message));
    }
    for (channel, asked) in places {
        for asked in asked.chunks(ASK_AT_ONCE) {
            ask(rpc, session, channel, asked).await;
        }
    }
}

async fn ask<C: RpcClient>(
    rpc: &C,
    session: &RwLock<Session>,
    channel: Option<ChannelId>,
    asked: &[(WebPageId, FullMsgId)],
) {
    let id = asked
        .iter()
        .map(|(_, message)| {
            tl_enums::InputMessage::ID(tl_types::InputMessageID {
                id: i32::try_from(message.msg.0).unwrap_or_default(),
            })
        })
        .collect();
    let answer = if let Some(channel) = channel {
        let channel = input_channel_for(&*session.read().await, channel);
        let request = tl_fns::channels::GetMessages { channel, id };
        tokio::time::timeout(ASK_WITHIN, rpc.invoke(&request)).await
    } else {
        let request = tl_fns::messages::GetMessages { id };
        tokio::time::timeout(ASK_WITHIN, rpc.invoke(&request)).await
    };
    let answer = answer.map_or(Err(InvocationError::Cancelled), |answer| {
        answer.map_err(Into::into)
    });
    let pages: Vec<WebPageId> = asked.iter().map(|(page, _)| *page).collect();
    let mut session = session.write().await;
    // A refusal is an answer, too: the pages do not come this way.
    let came = matches!(answer, Ok(_) | Err(InvocationError::Rpc(_)));
    match answer {
        Ok(answer) => apply_pages_of(&mut session, answer),
        Err(error) => debug!(%error, "waiting link previews were not asked for"),
    }
    session.web_pages_answered(&pages, came, server_now(rpc));
}

/// `WebPageData::ApplyChanges`: takes the pages of the messages, and nothing else of them.
fn apply_pages_of(session: &mut Session, answer: tl_enums::messages::Messages) {
    use tl_enums::messages::Messages;
    let (messages, users, chats) = match answer {
        Messages::Messages(m) => (m.messages, m.users, m.chats),
        Messages::Slice(m) => (m.messages, m.users, m.chats),
        Messages::ChannelMessages(m) => (m.messages, m.users, m.chats),
        Messages::NotModified(_) => return,
    };
    apply_tl_users_and_chats(session, &users, &chats);
    for message in &messages {
        if let tl_enums::Message::Message(message) = message
            && let Some(tl_enums::MessageMedia::WebPage(media)) = &message.media
        {
            apply_tl_web_page(session, &media.webpage);
        }
    }
}

/// A page changed. The messages with it are told of on their own; an answer to one of them shows
/// its picture, too.
pub(crate) async fn tell_answers(
    session: &RwLock<Session>,
    state: &LiveBridgeState,
    page: WebPageId,
) {
    let session = session.read().await;
    for id in session.answers_to(&session.messages_with_web_page(page)) {
        state.record_message_edited(id.peer, id.msg);
    }
}
