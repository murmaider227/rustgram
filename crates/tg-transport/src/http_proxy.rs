//! The proxy for ordinary web requests (updates, wallet, payments).
//!
//! Port of `Core::SettingsProxy` use in `core/update_checker.cpp` and `wallet/wallet_stream.cpp`: a SOCKS5 or
//! HTTP proxy chosen in the settings carries these requests too, so they do not show the user's address.
//! MTProto and Web proxies speak only Telegram's protocol and cannot carry them.

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::proxy::{ProxyData, ProxyType};

/// `None` until the settings were read.
static CURRENT: Mutex<Option<Option<String>>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Option<String>>> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remembers the proxy in use; call it whenever the effective proxy changes.
pub fn set_current(proxy: &ProxyData) {
    *lock() = Some(proxy_url(proxy));
}

/// The address to give an HTTP client, or `None` to let it connect as the system is set up.
#[must_use]
pub fn current() -> Option<String> {
    lock().clone().flatten()
}

/// Whether the settings were read. A request sent before that would go around the proxy.
#[must_use]
pub fn is_known() -> bool {
    lock().is_some()
}

/// `socks5h` lets the proxy look the names up, so DNS does not tell where the user goes either.
fn proxy_url(proxy: &ProxyData) -> Option<String> {
    let scheme = match proxy.proxy_type {
        ProxyType::Socks5 => "socks5h",
        ProxyType::Http => "http",
        ProxyType::None | ProxyType::Mtproto | ProxyType::Web => return None,
    };
    if proxy.host.is_empty() || proxy.port == 0 {
        return None;
    }
    let host = if proxy.host.contains(':') && !proxy.host.starts_with('[') {
        format!("[{}]", proxy.host)
    } else {
        proxy.host.clone()
    };
    let login = if proxy.user.is_empty() {
        String::new()
    } else {
        format!("{}:{}@", encode(&proxy.user), encode(&proxy.password))
    };
    Some(format!("{scheme}://{login}{host}:{}", proxy.port))
}

fn encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(proxy_type: ProxyType, host: &str, user: &str, password: &str) -> ProxyData {
        ProxyData {
            proxy_type,
            host: host.to_owned(),
            port: 1080,
            user: user.to_owned(),
            password: password.to_owned(),
            ..ProxyData::default()
        }
    }

    #[test]
    fn socks_and_http_proxies_become_addresses() {
        assert_eq!(
            proxy_url(&proxy(ProxyType::Socks5, "proxy.example", "", "")).as_deref(),
            Some("socks5h://proxy.example:1080")
        );
        assert_eq!(
            proxy_url(&proxy(ProxyType::Http, "::1", "me@home", "a:b/c")).as_deref(),
            Some("http://me%40home:a%3Ab%2Fc@[::1]:1080")
        );
    }

    #[test]
    fn telegram_only_proxies_carry_no_web_requests() {
        for kind in [ProxyType::None, ProxyType::Mtproto, ProxyType::Web] {
            assert_eq!(proxy_url(&proxy(kind, "proxy.example", "", "secret")), None);
        }
    }
}
