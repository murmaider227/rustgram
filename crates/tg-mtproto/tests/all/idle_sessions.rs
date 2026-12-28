//! A connection to another data center is closed when it had no request for 15 seconds
//! (`DownloadManagerMtproto::killSessionsSchedule`), and opened again without a new login.

use std::sync::Arc;
use std::time::Duration;

use tg_mtproto::crypto::AuthKey;
use tg_mtproto::dc_options::download_dc_id;
use tg_mtproto::idle_sessions::KILL_SESSION_TIMEOUT;
use tg_mtproto::tl::{Deserializable, Serializable, enums as tl_enums, functions as tl_functions};
use tg_mtproto::{Client, ClientConfig, FakeTransportFactory};

use crate::wave8_auth_transfer::serve;

fn key(seed: u8) -> AuthKey {
    let mut data = [0u8; 256];
    for (i, b) in data.iter_mut().enumerate() {
        *b = seed.wrapping_add((i as u8).wrapping_mul(37));
    }
    AuthKey::new(data)
}

fn nearest_dc(inner: &[u8]) -> Option<Vec<u8>> {
    tl_functions::help::GetNearestDc::from_bytes(inner).ok()?;
    let answer = tl_enums::NearestDc::NearestDc(tg_mtproto::tl::types::NearestDc {
        country: "UA".to_owned(),
        this_dc: 2,
        nearest_dc: 4,
    });
    Some(answer.to_bytes())
}

async fn client_of(connections: usize) -> (Client, Vec<tokio::task::JoinHandle<()>>) {
    let factory = Arc::new(FakeTransportFactory::new());
    let mut servers = Vec::new();
    for _ in 0..connections {
        let peer = factory.push_connection().await;
        servers.push(serve(peer, key(0x24), 0x4004, nearest_dc));
    }
    let config = ClientConfig {
        api_id: 4242,
        use_pfs: false,
        main_dc_id: 2,
        ping_interval: Duration::from_secs(300),
        ..ClientConfig::default()
    };
    let (client, _updates) = Client::with_transport(config, factory);
    client.import_persistent_keys(vec![(2, key(0x24)), (4, key(0x24))]);
    (client, servers)
}

#[tokio::test(start_paused = true)]
async fn an_idle_connection_to_another_dc_is_closed_and_opened_again() {
    let (client, servers) = client_of(2).await;
    let request = tl_functions::help::GetNearestDc {};
    let file_dc = download_dc_id(4, 0);
    client.invoke_in_dc(file_dc, &request).await.expect("first");
    assert!(client.has_session(file_dc));

    // A request in between starts the wait anew.
    tokio::time::sleep(KILL_SESSION_TIMEOUT - Duration::from_secs(1)).await;
    client.invoke_in_dc(file_dc, &request).await.expect("again");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(client.has_session(file_dc), "used a moment ago");
    tokio::time::sleep(KILL_SESSION_TIMEOUT).await;
    assert!(!client.has_session(file_dc));

    client.invoke_in_dc(file_dc, &request).await.expect("later");
    assert!(client.has_session(file_dc));
    client.shutdown();
    servers.iter().for_each(tokio::task::JoinHandle::abort);
}

#[tokio::test(start_paused = true)]
async fn the_connection_to_the_main_dc_stays() {
    let (client, servers) = client_of(1).await;
    let request = tl_functions::help::GetNearestDc {};
    client.invoke_in_dc(2, &request).await.expect("answer");
    tokio::time::sleep(KILL_SESSION_TIMEOUT * 3).await;
    assert!(client.has_session(2));
    client.shutdown();
    servers.iter().for_each(tokio::task::JoinHandle::abort);
}
