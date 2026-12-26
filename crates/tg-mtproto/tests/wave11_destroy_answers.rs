//! The server may answer `destroy_auth_key` without an `rpc_result` around it (tdesktop 7.5
//! `3c7b3003`). The answer must reach the waiting request, or logging out waits for its timeout.

use tg_mtproto::auth_key::Dcenter;
use tg_mtproto::dc_options::DcType;
use tg_mtproto::message::{DecryptedEnvelope, next_request_id};
use tg_mtproto::session::{QueuedRequest, SessionEvent, SessionState};
use tg_mtproto::tl::mtproto::{functions as mtp_functions, types as mtp_types};
use tg_mtproto::tl::{Identifiable, Serializable, functions as tl_functions};
use tg_mtproto::{ClientConfig, MtprotoClock};

const SALT: u64 = 0x1111;

fn state_after_sending(body: Vec<u8>) -> (SessionState, u64) {
    let dcenter = Dcenter::new(2, None);
    dcenter.set_connection_inited(true);
    let mut state = SessionState::new(
        2,
        DcType::Regular,
        ClientConfig::default(),
        MtprotoClock::new(),
        dcenter,
        SALT,
    );
    let mut request = QueuedRequest::new(next_request_id(), body);
    request.needs_layer = false;
    state.enqueue_request(request);
    let sent = state.build_next_outbound().expect("one outbound message");
    (state, sent.msg_id)
}

fn receive(state: &mut SessionState, sent_msg_id: u64, body: Vec<u8>) -> Vec<Vec<u8>> {
    let outcome = state.handle_decrypted(DecryptedEnvelope {
        server_salt: SALT,
        session_id: state.session_id(),
        msg_id: (sent_msg_id & !3) + (1 << 20) + 1,
        seq_no: 1,
        body,
    });
    // A packet refused earlier would make "nothing arrived" true for the wrong reason.
    assert!(outcome.action.is_none(), "{:?}", outcome.action);
    outcome
        .events
        .into_iter()
        .filter_map(|event| match event {
            SessionEvent::RpcResult { body, .. } => Some(body),
            _ => None,
        })
        .collect()
}

#[test]
fn a_bare_answer_reaches_the_destroy_request_once() {
    for id in [
        mtp_types::DestroyAuthKeyOk::CONSTRUCTOR_ID,
        mtp_types::DestroyAuthKeyNone::CONSTRUCTOR_ID,
        mtp_types::DestroyAuthKeyFail::CONSTRUCTOR_ID,
    ] {
        let answer = id.to_le_bytes().to_vec();
        let (mut state, sent) = state_after_sending(mtp_functions::DestroyAuthKey.to_bytes());
        assert_eq!(
            receive(&mut state, sent, answer.clone()),
            vec![answer.clone()]
        );
        assert!(receive(&mut state, sent + (1 << 21), answer).is_empty());
    }
}

#[test]
fn a_bare_answer_is_not_given_to_another_request() {
    let (mut state, sent) = state_after_sending(tl_functions::help::GetConfig {}.to_bytes());
    let answer = mtp_types::DestroyAuthKeyOk::CONSTRUCTOR_ID
        .to_le_bytes()
        .to_vec();
    assert!(receive(&mut state, sent, answer).is_empty());
}
