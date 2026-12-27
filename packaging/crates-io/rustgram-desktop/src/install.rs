//! The folder with the client: install, update, remove.
//!
//! Everything happens in hidden siblings of the folder, so the folder itself is always complete:
//! `.rustgram-desktop.tmp` (download and unpacking; safe to delete), `.rustgram-desktop.old` (the previous
//! version while the new one takes its place) and `.rustgram-desktop.lock`.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::net::Net;
use crate::unpack::{Kind, unpack};
use crate::{RELEASES_PAGE, Result};

const RELEASES_API: &str =
    "https://api.github.com/repos/murmaider227/rustgram/releases?per_page=50";
const REPOSITORY: &str = "murmaider227/rustgram";
const SUMS_FILE: &str = "SHA256SUMS.txt";
/// In the folder: says that this program made it, and which version is in it.
const MARKER: &str = ".rustgram-desktop-version";
/// The client keeps its profile next to itself when one of these exists there (its portable mode).
const PORTABLE_PROFILE: [&str; 2] = ["RustgramForcePortable", "tdata"];

const MAX_LIST: u64 = 16 << 20;
const MAX_SUMS: u64 = 1 << 20;
const MAX_ARCHIVE: u64 = 1 << 30;
const MAX_UNPACKED: u64 = 3 << 30;

/// What the release files of one system look like.
pub struct Platform {
    pub suffix: &'static str,
    pub kind: Kind,
    /// The folder inside the archive that holds the client; empty when the files are at the top.
    pub root: &'static str,
    pub program: &'static str,
}

pub const WINDOWS: Platform = Platform {
    suffix: "win-x64-portable.zip",
    kind: Kind::Zip,
    root: "",
    program: "rustgram.exe",
};
pub const LINUX: Platform = Platform {
    suffix: "linux-x64.tar.gz",
    kind: Kind::TarGz,
    root: "rustgram",
    program: "rustgram",
};

impl Platform {
    pub fn current() -> Result<&'static Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Ok(&WINDOWS),
            ("linux", "x86_64") => Ok(&LINUX),
            (os, arch) => Err(format!(
                "there is no Rustgram build for this system ({os} {arch}), only for 64-bit x86 Windows and Linux.\n\
                 All releases: {RELEASES_PAGE}"
            )),
        }
    }
}

struct Asset {
    name: String,
    url: String,
    size: u64,
}

struct Release {
    version: String,
    archive: Asset,
    sums_url: Option<String>,
}

pub struct Installer {
    pub folder: PathBuf,
    pub platform: &'static Platform,
    pub net: Net,
    pub releases_api: String,
    pub gh: OsString,
    pub max_unpacked: u64,
}

impl Installer {
    pub fn new(folder: PathBuf, platform: &'static Platform) -> Self {
        Self {
            folder,
            platform,
            net: Net::github(),
            releases_api: RELEASES_API.to_owned(),
            gh: "gh".into(),
            max_unpacked: MAX_UNPACKED,
        }
    }

    pub fn program(&self) -> PathBuf {
        self.folder.join(self.platform.program)
    }

    /// The installed version. An error when the folder exists but is not ours.
    pub fn installed(&self) -> Result<Option<String>> {
        if !exists(&self.folder) {
            return Ok(None);
        }
        match fs::read_to_string(self.folder.join(MARKER)) {
            Ok(version) => Ok(Some(version.trim().to_owned())),
            Err(e) => Err(format!(
                "{} exists, but rustgram-desktop did not make it ({MARKER} in it: {e}). \
                 Move it away first; nothing was changed",
                self.folder.display()
            )),
        }
    }

    /// The installed version, when its program is there too.
    pub fn usable(&self) -> Result<Option<String>> {
        Ok(self.installed()?.filter(|_| self.program().is_file()))
    }

    /// Installs the newest release, unless some version is there already.
    pub fn install(&self) -> Result<()> {
        let _lock = self.begin()?;
        if let Some(version) = self.usable()? {
            eprintln!(
                "Rustgram {version} is already installed in {}.",
                self.folder.display()
            );
            return Ok(());
        }
        self.fetch(&self.newest()?)
    }

    /// Installs the newest release, unless it is there already.
    pub fn update(&self) -> Result<()> {
        let _lock = self.begin()?;
        let installed = self.usable()?;
        let newest = self.newest()?;
        if installed.as_ref() == Some(&newest.version) {
            eprintln!("Rustgram {} is the newest version.", newest.version);
            return Ok(());
        }
        self.fetch(&newest)
    }

    /// Removes the folder after `confirm` says yes.
    pub fn uninstall(&self, confirm: impl FnOnce(&Path) -> bool) -> Result<()> {
        if !exists(&self.folder) && !exists(&self.sibling("old")) {
            eprintln!(
                "Rustgram is not installed: there is no {}.",
                self.folder.display()
            );
            return Ok(());
        }
        let lock = self.begin()?;
        self.installed()?;
        self.refuse_portable_profile()?;
        if !confirm(&self.folder) {
            return Err("nothing was removed".to_owned());
        }
        // Renamed first: a half-deleted folder must not look like an installed one.
        let trash = self.sibling("tmp");
        rename(&self.folder, &trash)?;
        remove(&trash)?;
        drop(lock);
        let _ = fs::remove_file(self.sibling("lock"));
        eprintln!("Removed {}.", self.folder.display());
        Ok(())
    }

    fn sibling(&self, kind: &str) -> PathBuf {
        let name = self
            .folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        self.folder.with_file_name(format!(".{name}.{kind}"))
    }

    /// Locks out other runs, then repairs what an interrupted one left.
    fn begin(&self) -> Result<Lock> {
        if let Some(parent) = self.folder.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot make the folder {}: {e}", parent.display()))?;
        }
        let path = self.sibling("lock");
        let lock =
            File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err("another rustgram-desktop is working right now".to_owned());
            }
            Err(TryLockError::Error(e)) => {
                return Err(format!("cannot lock {}: {e}", path.display()));
            }
        }
        let lock = Lock(lock);
        remove(&self.sibling("tmp"))?;
        let old = self.sibling("old");
        if exists(&old) && !exists(&self.folder) {
            rename(&old, &self.folder)?;
        } else {
            remove(&old)?;
        }
        Ok(lock)
    }

    /// The most recently published release with a file for this system. Pre-releases count: so far there is
    /// nothing else.
    fn newest(&self) -> Result<Release> {
        let list = self.net.text(&self.releases_api, MAX_LIST)?;
        let list: Value = serde_json::from_str(&list)
            .map_err(|e| format!("GitHub's list of releases is not readable: {e}"))?;
        let releases = list
            .as_array()
            .ok_or("GitHub's list of releases is not a list")?;
        let newest = releases
            .iter()
            .filter(|release| release["draft"] != true)
            .filter_map(|release| {
                Some((
                    release["published_at"].as_str()?,
                    self.read_release(release)?,
                ))
            })
            // The dates are all like 2026-12-26T18:45:30Z: the order of the text is the order of time.
            .max_by(|a, b| a.0.cmp(b.0));
        match newest {
            Some((_, release)) => Ok(release),
            None => Err(format!(
                "no release has a file for this system. All releases: {RELEASES_PAGE}"
            )),
        }
    }

    fn read_release(&self, release: &Value) -> Option<Release> {
        let tag = release["tag_name"].as_str()?;
        let version = tag.strip_prefix('v').unwrap_or(tag);
        // It becomes part of a file name.
        if !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
        {
            return None;
        }
        let asset = |name: &str| {
            let asset = release["assets"]
                .as_array()?
                .iter()
                .find(|asset| asset["name"] == name)?;
            Some(Asset {
                name: name.to_owned(),
                url: asset["browser_download_url"].as_str()?.to_owned(),
                size: asset["size"].as_u64()?,
            })
        };
        Some(Release {
            version: version.to_owned(),
            archive: asset(&format!("rustgram-{version}-{}", self.platform.suffix))?,
            sums_url: asset(SUMS_FILE).map(|sums| sums.url),
        })
    }

    fn refuse_portable_profile(&self) -> Result<()> {
        match PORTABLE_PROFILE
            .iter()
            .map(|name| self.folder.join(name))
            .find(|path| exists(path))
        {
            Some(path) => Err(format!(
                "{} is a Rustgram profile (portable mode) inside the program's folder. \
                 Move it away first; nothing was changed",
                path.display()
            )),
            None => Ok(()),
        }
    }

    /// Downloads, checks and unpacks a release, then puts it in place of the installed one.
    fn fetch(&self, release: &Release) -> Result<()> {
        self.refuse_portable_profile()?;
        let work = self.sibling("tmp");
        let result = self.fetch_in(release, &work);
        let cleaned = remove(&work);
        result?;
        cleaned?;
        eprintln!(
            "Installed Rustgram {} in {}.",
            release.version,
            self.folder.display()
        );
        Ok(())
    }

    fn fetch_in(&self, release: &Release, work: &Path) -> Result<()> {
        let archive = &release.archive;
        if archive.size > MAX_ARCHIVE {
            return Err(format!(
                "{} is larger than {} MB",
                archive.name,
                MAX_ARCHIVE >> 20
            ));
        }
        let sums_url = release.sums_url.as_ref().ok_or_else(|| {
            format!(
                "release {} has no {SUMS_FILE}, so its files cannot be checked",
                release.version
            )
        })?;
        let expected = find_sum(&self.net.text(sums_url, MAX_SUMS)?, &archive.name)?;

        let unpacked = work.join("unpacked");
        fs::create_dir_all(&unpacked)
            .map_err(|e| format!("cannot make the folder {}: {e}", unpacked.display()))?;
        let file = work.join(&archive.name);
        eprintln!("Downloading {} ({} MB)", archive.url, archive.size >> 20);
        let mut out =
            File::create(&file).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        let actual =
            self.net
                .download(&archive.url, archive.size, &mut out, progress(archive.size))?;
        drop(out);
        if actual != expected {
            return Err(format!(
                "{} is damaged or was changed: its SHA-256 is {actual}, but {SUMS_FILE} says {expected}. \
                 The file was deleted",
                archive.name
            ));
        }
        eprintln!("The SHA-256 matches {SUMS_FILE}.");
        self.verify_attestation(&file)?;

        unpack(&file, self.platform.kind, &unpacked, self.max_unpacked)?;
        let new = unpacked.join(self.platform.root);
        if !new.join(self.platform.program).is_file() {
            return Err(format!(
                "{} holds no {}",
                archive.name, self.platform.program
            ));
        }
        let marker = new.join(MARKER);
        fs::write(&marker, format!("{}\n", release.version))
            .map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
        self.swap_in(&new)
    }

    fn swap_in(&self, new: &Path) -> Result<()> {
        if !exists(&self.folder) {
            return rename(new, &self.folder);
        }
        let old = self.sibling("old");
        rename(&self.folder, &old)?;
        if let Err(e) = rename(new, &self.folder) {
            rename(&old, &self.folder)?;
            return Err(e);
        }
        // The new version is in place: leftovers of the old one are not a failure. The next run removes them.
        if let Err(e) = remove(&old) {
            eprintln!("Note: {e}");
        }
        Ok(())
    }

    /// With a logged-in GitHub CLI: was the file built by the repository's own workflow?
    fn verify_attestation(&self, file: &Path) -> Result<()> {
        let quiet = |args: &[&str]| {
            let mut command = Command::new(&self.gh);
            command
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            command.status()
        };
        let skipped = match quiet(&["auth", "status", "--hostname", "github.com"]) {
            Err(_) => Some("the GitHub CLI (gh) is not installed"),
            Ok(status) if !status.success() => Some("the GitHub CLI (gh) is not logged in"),
            Ok(_) => match quiet(&["attestation", "verify", "--help"]) {
                Ok(status) if status.success() => None,
                _ => Some("this version of the GitHub CLI (gh) cannot do it"),
            },
        };
        if let Some(reason) = skipped {
            eprintln!("The build attestation was not checked: {reason}.");
            return Ok(());
        }
        let output = Command::new(&self.gh)
            .args(["attestation", "verify"])
            .arg(file)
            .args(["--repo", REPOSITORY, "--hostname", "github.com"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run gh: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "`gh attestation verify` did not confirm that {REPOSITORY} built this file. The file was deleted. \
                 It said:\n{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        eprintln!("The build attestation is good: {REPOSITORY} built this file.");
        Ok(())
    }
}

/// Holds the lock file. Closing the file is not enough: a child process that is just starting may still share it.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // On failure the lock ends with the process.
        let _ = self.0.unlock();
    }
}

/// The hash of `name` in the output format of `sha256sum`.
fn find_sum(sums: &str, name: &str) -> Result<String> {
    let mut found = sums.lines().filter_map(|line| {
        let (hash, file) = line.trim_end().split_once(' ')?;
        // A space (text) or a star (binary) stands before the name.
        (file.strip_prefix([' ', '*'])? == name).then_some(hash)
    });
    match (found.next(), found.next()) {
        (Some(hash), None) if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(hash.to_ascii_lowercase())
        }
        _ => Err(format!("{SUMS_FILE} has no single, valid line for {name}")),
    }
}

/// Shows the percentage on a terminal, nothing elsewhere.
fn progress(size: u64) -> impl Fn(u64) {
    let shown = std::cell::Cell::new(None);
    let terminal = io::stderr().is_terminal();
    move |done| {
        let percent = done * 100 / size.max(1);
        if terminal && shown.replace(Some(percent)) != Some(percent) {
            eprint!("\r{percent:3} %{}", if done == size { "\n" } else { "" });
        }
    }
}

/// Also true for a link that leads nowhere.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to).map_err(|e| {
        format!(
            "cannot rename {} to {}: {e}. If Rustgram is running, close it and try again",
            from.display(),
            to.display()
        )
    })
}

/// Removes a folder of ours. A link is removed itself, not what it leads to.
fn remove(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_need_one_valid_line_for_the_file() {
        let hash = "AB".repeat(32);
        let lower = hash.to_lowercase();
        assert_eq!(
            find_sum(&format!("{hash}  a.zip\n"), "a.zip"),
            Ok(lower.clone())
        );
        assert_eq!(find_sum(&format!("{hash} *a.zip\r\n"), "a.zip"), Ok(lower));
        for bad in [
            String::new(),
            format!("{hash}  b.zip\n"),
            format!("{hash}  a.zip.exe\n"),
            "abc  a.zip\n".to_owned(),
            format!("{hash}  a.zip\n{hash}  a.zip\n"),
        ] {
            assert!(find_sum(&bad, "a.zip").is_err(), "{bad:?}");
        }
    }
}
