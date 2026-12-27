//! The proxy for ordinary web requests (updates, wallet, payments).
//!
//! Port of `Core::SettingsProxy` use in `core/update_checker.cpp` and `wallet/wallet_stream.cpp`: a SOCKS5 or
//! HTTP proxy chosen in the settings carries these requests too, so they do not show the user's address.
//! MTProto and Web proxies speak only Telegram's protocol and cannot carry them.
//!
//! The local machine is always reached directly: a proxy elsewhere would look for the address on
//! itself. `NO_PROXY` belongs to the proxy variables of the system, so it counts when the proxy
//! comes from them and not when the user chose one in the settings: that one hides the user's
//! address from every site.

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::proxy::{ProxyData, ProxyType};

/// Addresses of this machine, in the form of `NO_PROXY`.
const LOCAL: &str = "localhost,127.0.0.0/8,::1";

/// Which proxy ordinary web requests take. The entries of `no_proxy` are what
/// `reqwest::NoProxy::from_string` reads: a host or domain (with its subdomains, with or without
/// a dot in front), an IP address, a network in CIDR form or `*`.
#[derive(Clone, PartialEq, Eq)]
pub struct WebProxy {
    /// For `http://` addresses; `None` connects directly.
    pub http: Option<String>,
    /// For `https://` addresses; `None` connects directly.
    pub https: Option<String>,
    /// Addresses reached directly.
    pub no_proxy: String,
}

impl std::fmt::Debug for WebProxy {
    /// Without the addresses: they may hold a password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebProxy")
            .field("http", &self.http.is_some())
            .field("https", &self.https.is_some())
            .field("no_proxy", &self.no_proxy)
            .finish()
    }
}

#[derive(Clone)]
struct Current {
    url: Option<String>,
    from_system: bool,
}

/// `None` until the settings were read.
static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Current>> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remembers the proxy in use; call it whenever the effective proxy changes. `from_system`: it
/// comes from the proxy variables of the system, not from the settings.
pub fn set_current(proxy: &ProxyData, from_system: bool) {
    *lock() = Some(Current {
        url: proxy_url(proxy),
        from_system,
    });
}

/// The proxy to give an HTTP client, or `None` to let it connect as the system is set up.
#[must_use]
pub fn current() -> Option<WebProxy> {
    choose(lock().as_ref(), |name| std::env::var(name).ok())
}

fn choose(current: Option<&Current>, var: impl Fn(&str) -> Option<String>) -> Option<WebProxy> {
    if let Some(Current {
        url: Some(url),
        from_system,
    }) = current
    {
        return Some(WebProxy {
            http: Some(url.clone()),
            https: Some(url.clone()),
            no_proxy: if *from_system {
                no_proxy(&var)
            } else {
                LOCAL.to_owned()
            },
        });
    }
    // An HTTP client reads these variables by itself, but would send requests to this machine
    // through the proxy as well.
    let url = |names: [&str; 4]| names.iter().find_map(|name| web_url(&var(name)?));
    let http = url(["http_proxy", "HTTP_PROXY", "all_proxy", "ALL_PROXY"]);
    let https = url(["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"]);
    (http.is_some() || https.is_some()).then(|| WebProxy {
        http,
        https,
        no_proxy: no_proxy(&var),
    })
}

/// The value of a proxy variable if an HTTP client can use it.
fn web_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://").unwrap_or(("http", raw));
    let known = ["http", "https", "socks4", "socks4a", "socks5", "socks5h"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(scheme));
    (known && !rest.is_empty()).then(|| format!("{}://{rest}", scheme.to_ascii_lowercase()))
}

/// `NO_PROXY` or `no_proxy`, and this machine.
fn no_proxy(var: impl Fn(&str) -> Option<String>) -> String {
    let raw = no_proxy_var(var).unwrap_or_default();
    let mut out = LOCAL.to_owned();
    for entry in raw.split([',', ' ']).map(str::trim) {
        // `*.example.com` is a usual way to write `.example.com`.
        let entry = entry.strip_prefix("*.").unwrap_or(entry);
        if entry == "*" {
            // The client compares IP addresses with networks only.
            out.push_str(",*,0.0.0.0/0,::/0");
        } else if !entry.is_empty() {
            out.push(',');
            out.push_str(&entry.trim_matches(['[', ']']).to_ascii_lowercase());
        }
    }
    out
}

fn no_proxy_var(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["NO_PROXY", "no_proxy"]
        .iter()
        .find_map(|name| var(name).filter(|raw| !raw.trim().is_empty()))
}

/// Whether `NO_PROXY` excludes every address (`*`). `var` reads a variable of the system.
pub fn excludes_everything(var: impl Fn(&str) -> Option<String>) -> bool {
    no_proxy_var(var).is_some_and(|raw| raw.split([',', ' ']).any(|entry| entry.trim() == "*"))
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

    fn vars(values: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            let found = values.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        }
    }

    fn chosen(from_system: bool) -> Current {
        Current {
            url: Some("http://proxy.example:8080".to_owned()),
            from_system,
        }
    }

    #[test]
    fn the_systems_no_proxy_counts_for_the_systems_proxy_only() {
        let var = || vars(&[("no_proxy", "intranet.example, 10.0.0.0/8 *.svc,[fd00::1]")]);
        let system = choose(Some(&chosen(true)), var()).expect("proxy");
        assert_eq!(
            system.no_proxy,
            "localhost,127.0.0.0/8,::1,intranet.example,10.0.0.0/8,svc,fd00::1"
        );
        let settings = choose(Some(&chosen(false)), var()).expect("proxy");
        assert_eq!(settings.no_proxy, LOCAL);
        assert_eq!(settings.http, system.http);
    }

    #[test]
    fn a_star_excludes_everything_and_the_upper_case_name_wins() {
        let var = || vars(&[("NO_PROXY", "a.example,*"), ("no_proxy", "b.example")]);
        assert!(excludes_everything(var()));
        assert!(!excludes_everything(vars(&[("NO_PROXY", "*.example")])));
        assert!(!excludes_everything(vars(&[])));
        let proxy = choose(Some(&chosen(true)), var()).expect("proxy");
        assert_eq!(
            proxy.no_proxy,
            "localhost,127.0.0.0/8,::1,a.example,*,0.0.0.0/0,::/0"
        );
    }

    #[test]
    fn without_a_chosen_proxy_the_variables_decide_by_scheme() {
        assert_eq!(choose(None, vars(&[])), None);
        let proxy = choose(
            None,
            vars(&[
                ("HTTPS_PROXY", "secure.example:1"),
                ("ALL_PROXY", "SOCKS5://all.example:2"),
                ("HTTP_PROXY", "ftp://unknown.example:3"),
            ]),
        )
        .expect("proxy");
        assert_eq!(proxy.https.as_deref(), Some("http://secure.example:1"));
        assert_eq!(proxy.http.as_deref(), Some("socks5://all.example:2"));
        assert_eq!(proxy.no_proxy, LOCAL);
        assert!(!format!("{proxy:?}").contains("example"));
    }

    #[test]
    fn telegram_only_proxies_carry_no_web_requests() {
        for kind in [ProxyType::None, ProxyType::Mtproto, ProxyType::Web] {
            assert_eq!(proxy_url(&proxy(kind, "proxy.example", "", "secret")), None);
        }
    }
}
