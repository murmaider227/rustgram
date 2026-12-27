//! HTTP client that follows the proxy chosen in the settings.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tg_transport::http_proxy::{self, WebProxy};

/// Hands out one shared client and builds a new one only when the proxy changed.
#[derive(Debug, Clone)]
pub(crate) struct ProxiedClient {
    timeout: Duration,
    built: Arc<Mutex<(Option<WebProxy>, reqwest::Client)>>,
}

impl ProxiedClient {
    pub(crate) fn new(timeout: Duration) -> reqwest::Result<Self> {
        let proxy = http_proxy::current();
        let client = build(timeout, proxy.as_ref())?;
        Ok(Self {
            timeout,
            built: Arc::new(Mutex::new((proxy, client))),
        })
    }

    pub(crate) fn get(&self) -> reqwest::Result<reqwest::Client> {
        let proxy = http_proxy::current();
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        if built.0 != proxy {
            // On a failure the old client must not be used: it would connect around the proxy.
            *built = (proxy.clone(), build(self.timeout, proxy.as_ref())?);
        }
        Ok(built.1.clone())
    }
}

fn build(timeout: Duration, proxy: Option<&WebProxy>) -> reqwest::Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().timeout(timeout);
    for proxy in reqwest_proxies(proxy)? {
        builder = builder.proxy(proxy);
    }
    builder.build()
}

/// [`WebProxy`] for a `reqwest` client builder. Without one the client connects as the system is
/// set up; with one it asks nobody else.
pub fn reqwest_proxies(proxy: Option<&WebProxy>) -> reqwest::Result<Vec<reqwest::Proxy>> {
    let Some(proxy) = proxy else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    if let Some(url) = &proxy.http {
        out.push(reqwest::Proxy::http(url)?);
    }
    if let Some(url) = &proxy.https {
        out.push(reqwest::Proxy::https(url)?);
    }
    let no_proxy = reqwest::NoProxy::from_string(&proxy.no_proxy);
    Ok(out
        .into_iter()
        .map(|p| p.no_proxy(no_proxy.clone()))
        .collect())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};

    use super::*;

    /// A server on this machine that answers everything with its name.
    fn serve(name: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.read(&mut [0; 4096]);
                let len = name.len();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{name}"
                );
            }
        });
        addr
    }

    /// Who answers a request to `host` with this `no_proxy`: "proxy" or "direct".
    async fn answer_of(
        proxy: SocketAddr,
        target: SocketAddr,
        no_proxy: &str,
        host: &str,
    ) -> String {
        let web = WebProxy {
            http: Some(format!("http://{proxy}")),
            https: None,
            no_proxy: no_proxy.to_owned(),
        };
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .resolve(host, target);
        for proxy in reqwest_proxies(Some(&web)).expect("proxies") {
            builder = builder.proxy(proxy);
        }
        let url = format!("http://{host}:{}/", target.port());
        let response = builder.build().expect("client").get(url).send().await;
        response.expect("answer").text().await.expect("text")
    }

    #[tokio::test]
    async fn excluded_addresses_are_reached_directly() {
        let (proxy, target) = (serve("proxy"), serve("direct"));
        for (no_proxy, host, expected) in [
            ("", "shop.example", "proxy"),
            ("shop.example", "shop.example", "direct"),
            ("shop.example", "www.shop.example", "direct"),
            (".shop.example", "www.shop.example", "direct"),
            ("shop.example", "myshop.example", "proxy"),
            ("other.example,shop.example", "shop.example", "direct"),
            ("127.0.0.1", "127.0.0.1", "direct"),
            ("127.0.0.0/8", "127.0.0.1", "direct"),
            ("10.0.0.0/8", "127.0.0.1", "proxy"),
            ("*,0.0.0.0/0,::/0", "shop.example", "direct"),
            ("*,0.0.0.0/0,::/0", "127.0.0.1", "direct"),
        ] {
            assert_eq!(
                answer_of(proxy, target, no_proxy, host).await,
                expected,
                "{host} with NO_PROXY={no_proxy}"
            );
        }
    }
}
