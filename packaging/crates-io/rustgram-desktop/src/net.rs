//! Downloads over https from a fixed list of hosts.

use std::io::{self, Read, Write};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::http::{Response, Uri, header};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body};

use crate::Result;

/// github.com sends a download on to one of the last two.
const HOSTS: [&str; 4] = [
    "github.com",
    "api.github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const USER_AGENT: &str = concat!("rustgram-desktop/", env!("CARGO_PKG_VERSION"));
const MAX_REDIRECTS: usize = 5;

pub struct Net {
    agent: Agent,
    scheme: &'static str,
    hosts: Vec<String>,
}

impl Net {
    pub fn github() -> Self {
        // The certificates the system trusts, so that it also works behind a company proxy.
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = agent_config()
            .https_only(true)
            .tls_config(tls)
            .build()
            .new_agent();
        Self {
            agent,
            scheme: "https",
            hosts: HOSTS.map(str::to_owned).to_vec(),
        }
    }

    /// Plain http to a server on this machine. Exists only in tests: the program has no switch for it.
    #[cfg(test)]
    pub fn local(host: &str) -> Self {
        Self {
            agent: agent_config().proxy(None).build().new_agent(),
            scheme: "http",
            hosts: vec![host.to_owned()],
        }
    }

    fn check_address(&self, url: &str) -> Result<()> {
        let refused = || {
            format!(
                "refused to connect to {url}: not an {} address of GitHub",
                self.scheme
            )
        };
        let uri: Uri = url.parse().map_err(|_| refused())?;
        // The whole authority is compared: another port or a `user@` is refused too.
        let host_known = uri
            .authority()
            .is_some_and(|a| self.hosts.iter().any(|h| h == a.as_str()));
        if uri.scheme_str() == Some(self.scheme) && host_known {
            Ok(())
        } else {
            Err(refused())
        }
    }

    /// Follows redirects itself, to check every address on the way.
    fn get(&self, url: &str) -> Result<Response<Body>> {
        let mut address = url.to_owned();
        for _ in 0..=MAX_REDIRECTS {
            self.check_address(&address)?;
            let response = self
                .agent
                .get(&address)
                .call()
                .map_err(|e| format!("cannot load {url}: {e}"))?;
            match response.status().as_u16() {
                200 => return Ok(response),
                301 | 302 | 303 | 307 | 308 => {
                    let next = response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|v| v.to_str().ok());
                    address = next
                        .ok_or_else(|| format!("{url} redirects to nowhere"))?
                        .to_owned();
                }
                status @ (403 | 429) => {
                    return Err(format!(
                        "GitHub refused {url} (HTTP {status}). It allows a limited number of requests an hour \
                         from one address: try again later"
                    ));
                }
                status => return Err(format!("cannot load {url}: HTTP {status}")),
            }
        }
        Err(format!("{url} redirects too many times"))
    }

    /// A small file, as text.
    pub fn text(&self, url: &str, limit: u64) -> Result<String> {
        let mut text = String::new();
        let mut reader = self.get(url)?.into_body().into_reader().take(limit + 1);
        reader
            .read_to_string(&mut text)
            .map_err(|e| format!("cannot load {url}: {e}"))?;
        if text.len() as u64 > limit {
            return Err(format!("{url} is larger than {limit} bytes"));
        }
        Ok(text)
    }

    /// Writes a file of exactly `size` bytes to `out` and returns its SHA-256 in lower-case hex.
    pub fn download(
        &self,
        url: &str,
        size: u64,
        out: &mut impl Write,
        progress: impl Fn(u64),
    ) -> Result<String> {
        // One byte more than expected is enough to see that the file is too long.
        let mut reader = self.get(url)?.into_body().into_reader().take(size + 1);
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut done = 0;
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(format!(
                        "the download stopped after {done} of {size} bytes: {e}"
                    ));
                }
            };
            hash.update(&buffer[..count]);
            out.write_all(&buffer[..count])
                .map_err(|e| format!("cannot write the download: {e}"))?;
            done += count as u64;
            progress(done);
        }
        if done != size {
            return Err(format!("the download has {done} bytes instead of {size}"));
        }
        Ok(format!("{:x}", hash.finalize()))
    }
}

fn agent_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        // For the whole file: slow connections need long, but a dead one must end.
        .timeout_recv_body(Some(Duration::from_secs(60 * 60)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses_of_github_are_allowed() {
        let net = Net::github();
        for good in [
            "https://github.com/a",
            "https://api.github.com/b",
            "https://objects.githubusercontent.com/c",
        ] {
            assert_eq!(net.check_address(good), Ok(()));
        }
        for bad in [
            "http://github.com/a",
            "https://example.com/a",
            "https://github.com.example.com/a",
            "https://github.com@example.com/a",
            "https://user@github.com/a",
            "https://github.com:8443/a",
            "https://raw.githubusercontent.com/a",
            "file:///etc/passwd",
            "/relative",
            "",
        ] {
            assert!(net.check_address(bad).is_err(), "{bad}");
        }
    }
}
