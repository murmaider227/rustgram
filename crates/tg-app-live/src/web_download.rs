//! A file a Mini App asks to download from the web.
//!
//! Port of `InlineBots::Downloads` over `WebLoadManager` (`inline_bots/inline_bot_downloads.cpp`,
//! `storage/file_download_web.cpp`): the file is loaded on a thread, through the proxy of the
//! settings.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use tg_app_core::webview::backend::WebDownloadStep;

use crate::session::mark_downloaded_file_zone_identifier;

/// `kMaxFileSize` of `inline_bot_downloads.cpp`.
const MAX_SIZE: u64 = 4000 * 1024 * 1024;
const PART: usize = 64 * 1024;

/// Loads `url` into a new file at `path`.
pub(crate) fn start(url: String, path: PathBuf) -> mpsc::Receiver<WebDownloadStep> {
    let (tx, rx) = mpsc::channel();
    let report = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("mini app download".to_owned())
        .spawn(move || {
            let step = match load(&url, &path, &report) {
                Ok(total) => WebDownloadStep::Done { total },
                Err(err) => {
                    tracing::warn!("a download of a mini app failed: {err}");
                    WebDownloadStep::Failed
                }
            };
            let _ = report.send(step);
        });
    if spawned.is_err() {
        let _ = tx.send(WebDownloadStep::Failed);
    }
    rx
}

fn load(url: &str, path: &Path, report: &mpsc::Sender<WebDownloadStep>) -> Result<u64, String> {
    // The error of reqwest names the address, which may hold a token.
    let failed = |err: reqwest::Error| err.without_url().to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("not a web address".to_owned());
    }
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(None);
    let proxy = tg_transport::http_proxy::current();
    for proxy in tg_wallet::reqwest_proxies(proxy.as_ref()).map_err(|err| err.to_string())? {
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(failed)?;
    let answer = client.get(url).send().and_then(|a| a.error_for_status());
    let mut answer = answer.map_err(failed)?;
    let total = answer.content_length().unwrap_or(0);
    if total > MAX_SIZE {
        return Err(format!("{total} bytes are too many"));
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|err| err.to_string())?;
    }
    let mut file = std::fs::File::create_new(path).map_err(|err| err.to_string())?;
    let mut write = || -> Result<u64, String> {
        let mut part = vec![0; PART];
        let mut ready = 0;
        loop {
            let read = answer.read(&mut part).map_err(|err| err.to_string())?;
            if read == 0 {
                break;
            }
            ready += read as u64;
            if ready > MAX_SIZE {
                return Err("the file does not end".to_owned());
            }
            file.write_all(&part[..read])
                .map_err(|err| err.to_string())?;
            // Nobody listens: the window of the Mini App is closed.
            let step = WebDownloadStep::Progress { ready, total };
            report.send(step).map_err(|_| "cancelled".to_owned())?;
        }
        if ready == 0 || (total > 0 && ready != total) {
            return Err(format!("{ready} of {total} bytes came"));
        }
        file.flush().map_err(|err| err.to_string())?;
        Ok(ready)
    };
    let written = write();
    drop(file);
    match written {
        Ok(ready) => {
            mark_downloaded_file_zone_identifier(path);
            Ok(ready)
        }
        Err(err) => {
            let _ = std::fs::remove_file(path);
            Err(err)
        }
    }
}
