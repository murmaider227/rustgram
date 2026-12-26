//! HTTP client that follows the proxy chosen in the settings.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Hands out one shared client and builds a new one only when the proxy changed.
#[derive(Debug, Clone)]
pub(crate) struct ProxiedClient {
    timeout: Duration,
    built: Arc<Mutex<(Option<String>, reqwest::Client)>>,
}

impl ProxiedClient {
    pub(crate) fn new(timeout: Duration) -> reqwest::Result<Self> {
        let proxy = tg_transport::http_proxy::current();
        let client = build(timeout, proxy.as_deref())?;
        Ok(Self {
            timeout,
            built: Arc::new(Mutex::new((proxy, client))),
        })
    }

    pub(crate) fn get(&self) -> reqwest::Result<reqwest::Client> {
        let proxy = tg_transport::http_proxy::current();
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        if built.0 != proxy {
            // On a failure the old client must not be used: it would connect around the proxy.
            *built = (proxy.clone(), build(self.timeout, proxy.as_deref())?);
        }
        Ok(built.1.clone())
    }
}

fn build(timeout: Duration, proxy: Option<&str>) -> reqwest::Result<reqwest::Client> {
    let builder = reqwest::Client::builder().timeout(timeout);
    match proxy {
        Some(url) => builder.proxy(reqwest::Proxy::all(url)?).build(),
        None => builder.build(),
    }
}
