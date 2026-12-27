//! Whole runs against a fake GitHub on this machine.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::install::{Installer, LINUX, Platform, WINDOWS};
use crate::net::Net;
use crate::{Action, parse};

#[derive(Clone)]
enum Reply {
    Body(Vec<u8>),
    /// Announces the whole body, sends half of it and hangs up.
    Cut(Vec<u8>),
    Redirect(String),
    Status(u16),
}

/// What the server knows: replies by path, and the paths that were asked for.
#[derive(Default)]
struct Site {
    replies: HashMap<String, Reply>,
    asked: Vec<String>,
}

struct Fake {
    host: String,
    site: Arc<Mutex<Site>>,
    releases: Vec<serde_json::Value>,
    dir: TempDir,
}

impl Fake {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let site = Arc::new(Mutex::new(Site::default()));
        let shared = Arc::clone(&site);
        // Ends with the test program.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                // A client that hangs up early is part of the tests.
                let _ = answer(&stream.unwrap(), &shared);
            }
        });
        Self {
            host,
            site,
            releases: Vec::new(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn set(&self, path: &str, reply: Reply) {
        self.site
            .lock()
            .unwrap()
            .replies
            .insert(path.to_owned(), reply);
    }

    fn asked(&self) -> Vec<String> {
        self.site.lock().unwrap().asked.clone()
    }

    /// Publishes a release whose files are all right; `day` sets the order.
    fn release(&mut self, platform: &Platform, version: &str, day: u32, archive: &[u8]) -> String {
        let name = format!("rustgram-{version}-{}", platform.suffix);
        let sums = format!(
            "{}  other.deb\n{:x}  {name}\n",
            "0".repeat(64),
            Sha256::digest(archive)
        );
        let asset = |name: &str, size: usize| json!({"name": name, "size": size, "browser_download_url": format!("http://{}/{version}/{name}", self.host)});
        self.releases.push(json!({
            "tag_name": format!("v{version}"), "draft": false, "prerelease": true,
            "published_at": format!("2026-12-{day:02}T10:00:00Z"),
            "assets": [asset(&name, archive.len()), asset("SHA256SUMS.txt", sums.len())],
        }));
        // Like GitHub, the file itself comes from behind a redirect.
        self.set(
            &format!("/{version}/{name}"),
            Reply::Redirect(format!("http://{}/files/{name}", self.host)),
        );
        self.set(&format!("/files/{name}"), Reply::Body(archive.to_vec()));
        self.set(
            &format!("/{version}/SHA256SUMS.txt"),
            Reply::Body(sums.into_bytes()),
        );
        self.publish();
        name
    }

    fn publish(&self) {
        self.set(
            "/releases",
            Reply::Body(serde_json::to_vec(&self.releases).unwrap()),
        );
    }

    fn installer(&self, platform: &'static Platform) -> Installer {
        Installer {
            net: Net::local(&self.host),
            releases_api: format!("http://{}/releases", self.host),
            gh: self.dir.path().join("no-gh").into(),
            ..Installer::new(self.data().join("rustgram-desktop"), platform)
        }
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    /// The names in the parent folder, without the lock file: anything but the folder itself is a leftover.
    fn left(&self) -> Vec<String> {
        let entries = fs::read_dir(self.data()).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names
            .filter(|name| name != ".rustgram-desktop.lock")
            .collect();
        names.sort();
        names
    }
}

fn answer(mut stream: &TcpStream, site: &Mutex<Site>) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream).lines();
    let request = lines.next().unwrap_or_else(|| Ok(String::new()))?;
    while lines
        .next()
        .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
    {}
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    let reply = {
        let mut site = site.lock().unwrap();
        site.asked.push(path.clone());
        site.replies
            .get(&path)
            .cloned()
            .unwrap_or(Reply::Status(404))
    };
    let (status, header, body, send) = match reply {
        Reply::Body(body) => (200, String::new(), body.clone(), body.len()),
        Reply::Cut(body) => (200, String::new(), body.clone(), body.len() / 2),
        Reply::Redirect(to) => (302, format!("Location: {to}\r\n"), Vec::new(), 0),
        Reply::Status(status) => (status, String::new(), Vec::new(), 0),
    };
    let length = body.len();
    write!(
        stream,
        "HTTP/1.1 {status} X\r\n{header}Content-Length: {length}\r\nConnection: close\r\n\r\n"
    )?;
    stream.write_all(&body[..send])
}

/// A tar.gz of (path, content). The paths are written as they are, also the ones the `tar` crate refuses.
fn tar_gz(files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(gz());
    for (path, content) in files {
        let header = tar_header(path, content.len(), tar::EntryType::Regular);
        tar.append(&header, content.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn gz() -> flate2::write::GzEncoder<Vec<u8>> {
    flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast())
}

fn tar_header(path: &str, size: usize, kind: tar::EntryType) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
    header.set_size(size as u64);
    header.set_entry_type(kind);
    header.set_mode(if path.ends_with("/rustgram") {
        0o755
    } else {
        0o644
    });
    header.set_cksum();
    header
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, content) in files {
        zip.start_file(*path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn good_tar(content: &str) -> Vec<u8> {
    tar_gz(&[
        ("rustgram/rustgram", content),
        ("rustgram/lib/libav.so.1", "library"),
    ])
}

/// Installs version 1, offers a bad version 2, and checks that version 1 stays as it was.
fn failed_update_keeps_the_old_version(spoil: impl FnOnce(&mut Fake)) -> String {
    let mut fake = Fake::new();
    fake.release(&LINUX, "1.0.0", 1, &good_tar("one"));
    let installer = fake.installer(&LINUX);
    installer.install().unwrap();
    spoil(&mut fake);
    let error = installer.update().unwrap_err();
    assert_eq!(installer.usable(), Ok(Some("1.0.0".to_owned())), "{error}");
    assert_eq!(fs::read_to_string(installer.program()).unwrap(), "one");
    assert_eq!(fake.left(), ["rustgram-desktop"], "{error}");
    error
}

fn refused_archive(archive: Vec<u8>) -> String {
    failed_update_keeps_the_old_version(|fake| {
        fake.release(&LINUX, "2.0.0", 2, &archive);
    })
}

#[test]
fn installs_the_newest_release_with_a_file_for_the_system() {
    let mut fake = Fake::new();
    fake.release(&LINUX, "0.2.0-alpha.9", 9, &good_tar("nine"));
    fake.release(&LINUX, "0.2.0-alpha.10", 10, &good_tar("ten"));
    fake.release(&LINUX, "0.2.0-alpha.8", 8, &good_tar("eight"));
    fake.release(
        &WINDOWS,
        "0.2.0-alpha.11",
        11,
        &zip(&[("rustgram.exe", "eleven")]),
    );
    fake.release(&LINUX, "0.2.0-alpha.12", 12, &good_tar("draft"));
    fake.releases.last_mut().unwrap()["draft"] = true.into();
    fake.publish();

    let installer = fake.installer(&LINUX);
    assert_eq!(installer.usable(), Ok(None));
    installer.install().unwrap();
    assert_eq!(installer.usable(), Ok(Some("0.2.0-alpha.10".to_owned())));
    assert_eq!(fs::read_to_string(installer.program()).unwrap(), "ten");
    assert_eq!(
        fs::read_to_string(installer.folder.join("lib/libav.so.1")).unwrap(),
        "library"
    );
    assert_eq!(fake.left(), ["rustgram-desktop"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let executable =
            |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o100 != 0;
        assert!(executable(installer.program()));
        assert!(!executable(installer.folder.join("lib/libav.so.1")));
    }

    // A second install has nothing to do and asks nobody.
    let asked = fake.asked().len();
    installer.install().unwrap();
    assert_eq!(fake.asked().len(), asked);
}

#[test]
fn installs_the_windows_zip() {
    let mut fake = Fake::new();
    fake.release(
        &WINDOWS,
        "1.0.0",
        1,
        &zip(&[("rustgram.exe", "program"), ("sub/a.dll", "library")]),
    );
    let installer = fake.installer(&WINDOWS);
    installer.install().unwrap();
    assert_eq!(
        fs::read_to_string(installer.folder.join("rustgram.exe")).unwrap(),
        "program"
    );
    assert_eq!(
        fs::read_to_string(installer.folder.join("sub/a.dll")).unwrap(),
        "library"
    );
}

#[test]
fn a_system_without_a_file_gets_the_link() {
    let mut fake = Fake::new();
    fake.release(&WINDOWS, "1.0.0", 1, &zip(&[("rustgram.exe", "program")]));
    let error = fake.installer(&LINUX).install().unwrap_err();
    assert!(
        error.contains("https://github.com/murmaider227/rustgram/releases"),
        "{error}"
    );
}

#[test]
fn updates_only_to_another_version() {
    let mut fake = Fake::new();
    fake.release(
        &LINUX,
        "1.0.0",
        1,
        &tar_gz(&[("rustgram/rustgram", "one"), ("rustgram/old", "")]),
    );
    let installer = fake.installer(&LINUX);
    installer.install().unwrap();
    installer.update().unwrap();
    let archives = fake
        .asked()
        .iter()
        .filter(|path| path.starts_with("/files/"))
        .count();
    assert_eq!(archives, 1, "the same version was downloaded again");

    fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
    installer.update().unwrap();
    assert_eq!(installer.usable(), Ok(Some("2.0.0".to_owned())));
    assert_eq!(fs::read_to_string(installer.program()).unwrap(), "two");
    assert!(!installer.folder.join("old").exists());
    assert_eq!(fake.left(), ["rustgram-desktop"]);
}

#[test]
fn wrong_or_missing_checksum_is_refused() {
    let error = failed_update_keeps_the_old_version(|fake| {
        let name = fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        let sums = format!("{}  {name}\n", "0".repeat(64));
        fake.set("/2.0.0/SHA256SUMS.txt", Reply::Body(sums.into_bytes()));
    });
    assert!(error.contains("SHA-256"), "{error}");
    let error = failed_update_keeps_the_old_version(|fake| {
        fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.set(
            "/2.0.0/SHA256SUMS.txt",
            Reply::Body(b"nothing here\n".to_vec()),
        );
    });
    assert!(error.contains("no single, valid line"), "{error}");
    let error = failed_update_keeps_the_old_version(|fake| {
        fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.releases[1]["assets"].as_array_mut().unwrap().pop();
        fake.publish();
    });
    assert!(error.contains("has no SHA256SUMS.txt"), "{error}");
}

#[test]
fn missing_file_and_refused_requests_are_reported() {
    let error = failed_update_keeps_the_old_version(|fake| {
        let name = fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.set(&format!("/files/{name}"), Reply::Status(404));
    });
    assert!(error.contains("HTTP 404"), "{error}");
    let error =
        failed_update_keeps_the_old_version(|fake| fake.set("/releases", Reply::Status(403)));
    assert!(error.contains("try again later"), "{error}");
}

#[test]
fn interrupted_or_wrong_size_download_is_refused() {
    let error = failed_update_keeps_the_old_version(|fake| {
        let name = fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.set(&format!("/files/{name}"), Reply::Cut(good_tar("two")));
    });
    assert!(error.contains("download"), "{error}");
    let error = failed_update_keeps_the_old_version(|fake| {
        let name = fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.set(&format!("/files/{name}"), Reply::Body(vec![0; 100_000]));
    });
    assert!(error.contains("instead of"), "{error}");
}

#[test]
fn redirect_to_another_host_is_refused() {
    let error = failed_update_keeps_the_old_version(|fake| {
        let name = fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
        fake.set(
            &format!("/files/{name}"),
            Reply::Redirect("http://example.com/x".to_owned()),
        );
    });
    assert!(
        error.contains("refused to connect to http://example.com/x"),
        "{error}"
    );
}

#[test]
fn broken_archives_are_refused() {
    let good = good_tar("two");
    for archive in [
        b"not an archive".to_vec(),
        good[..good.len() / 2].to_vec(),
        tar_gz(&[("rustgram/readme", "x")]),
    ] {
        refused_archive(archive);
    }
}

#[test]
fn paths_and_links_that_lead_out_are_refused() {
    for path in [
        "../evil",
        "rustgram/../../evil",
        "/tmp/rustgram-desktop-evil",
        "rustgram\\..\\evil",
        "C:evil",
    ] {
        let error = refused_archive(tar_gz(&[("rustgram/rustgram", "two"), (path, "evil")]));
        assert!(error.contains("is not allowed"), "{path}: {error}");
    }
    assert!(!Path::new("/tmp/rustgram-desktop-evil").exists());
    for kind in [tar::EntryType::Symlink, tar::EntryType::Link] {
        let mut tar = tar::Builder::new(gz());
        let mut header = tar_header("rustgram/link", 0, kind);
        header.set_link_name("../../..").unwrap();
        header.set_cksum();
        tar.append(&header, &[][..]).unwrap();
        let error = refused_archive(tar.into_inner().unwrap().finish().unwrap());
        assert!(error.contains("is a link"), "{error}");
    }

    let mut fake = Fake::new();
    let mut link = zip::ZipWriter::new(Cursor::new(Vec::new()));
    link.add_symlink("link", "../..", zip::write::SimpleFileOptions::default())
        .unwrap();
    fake.release(&WINDOWS, "1.0.0", 1, &link.finish().unwrap().into_inner());
    let error = fake.installer(&WINDOWS).install().unwrap_err();
    assert!(error.contains("is a link"), "{error}");
    fake.release(
        &WINDOWS,
        "2.0.0",
        2,
        &zip(&[("rustgram.exe", ""), ("../evil", "evil")]),
    );
    let error = fake.installer(&WINDOWS).install().unwrap_err();
    assert!(error.contains("is not allowed"), "{error}");
    assert!(fake.left().is_empty());
}

#[test]
fn too_large_archives_are_refused() {
    let mut fake = Fake::new();
    let large = "x".repeat(50_000);
    fake.release(&LINUX, "1.0.0", 1, &good_tar(&large));
    fake.release(
        &WINDOWS,
        "1.0.1",
        1,
        &zip(&[("a", &large[..15_000]), ("rustgram.exe", &large[..15_000])]),
    );
    for platform in [&LINUX, &WINDOWS] {
        let error = Installer {
            max_unpacked: 20_000,
            ..fake.installer(platform)
        }
        .install()
        .unwrap_err();
        assert!(error.contains("larger than allowed"), "{error}");
    }
    fake.releases[0]["assets"][0]["size"] = (2_u64 << 30).into();
    fake.publish();
    let error = fake.installer(&LINUX).install().unwrap_err();
    assert!(error.contains("is larger than 1024 MB"), "{error}");
    assert!(fake.left().is_empty());
}

#[test]
fn a_killed_run_is_repaired() {
    let mut fake = Fake::new();
    fake.release(&LINUX, "1.0.0", 1, &good_tar("one"));
    let installer = fake.installer(&LINUX);
    installer.install().unwrap();
    // Killed during a download, and between the two renames of an update.
    fs::create_dir(fake.data().join(".rustgram-desktop.tmp")).unwrap();
    fs::write(fake.data().join(".rustgram-desktop.tmp/half"), "half").unwrap();
    fs::rename(&installer.folder, fake.data().join(".rustgram-desktop.old")).unwrap();
    installer.install().unwrap();
    assert_eq!(installer.usable(), Ok(Some("1.0.0".to_owned())));
    assert_eq!(fake.left(), ["rustgram-desktop"]);
}

#[test]
fn uninstall_asks_and_removes_only_its_folder() {
    let mut fake = Fake::new();
    fake.release(&LINUX, "1.0.0", 1, &good_tar("one"));
    let installer = fake.installer(&LINUX);
    installer
        .uninstall(|_| panic!("nothing to ask about"))
        .unwrap();
    installer.install().unwrap();
    // The client's own profile folder on Linux is a neighbour.
    fs::create_dir(fake.data().join("Rustgram")).unwrap();
    assert!(installer.uninstall(|_| false).is_err());
    assert!(installer.program().exists());
    installer
        .uninstall(|folder| folder == installer.folder)
        .unwrap();
    let left: Vec<_> = fs::read_dir(fake.data())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["Rustgram"]);
}

#[test]
fn a_folder_it_did_not_make_and_a_profile_in_its_folder_stay() {
    let mut fake = Fake::new();
    fake.release(&LINUX, "1.0.0", 1, &good_tar("one"));
    let installer = fake.installer(&LINUX);
    fs::create_dir_all(&installer.folder).unwrap();
    fs::write(installer.folder.join("mine"), "mine").unwrap();
    assert!(installer.install().is_err());
    assert!(installer.update().is_err());
    assert!(installer.uninstall(|_| true).is_err());
    assert!(installer.folder.join("mine").exists());

    fs::remove_dir_all(&installer.folder).unwrap();
    installer.install().unwrap();
    fake.release(&LINUX, "2.0.0", 2, &good_tar("two"));
    let profile = installer.folder.join("tdata");
    fs::create_dir(&profile).unwrap();
    assert!(installer.update().unwrap_err().contains("profile"));
    assert!(
        installer
            .uninstall(|_| true)
            .unwrap_err()
            .contains("profile")
    );
    assert!(profile.exists());
}

#[cfg(unix)]
mod unix {
    use super::*;

    fn script(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn asks_gh_when_it_is_logged_in_and_obeys() {
        let mut fake = Fake::new();
        let name = fake.release(&LINUX, "1.0.0", 1, &good_tar("one"));
        let (gh, log) = (fake.dir.path().join("gh"), fake.dir.path().join("log"));
        let installer = Installer {
            gh: gh.clone().into(),
            ..fake.installer(&LINUX)
        };
        let write_gh = |auth: u8, verify: u8| {
            script(
                &gh,
                &format!(
                    "echo \"$@\" >> '{}'\ncase \"$*\" in auth*) exit {auth};; *--help) exit 0;; esac\n\
                     echo 'no attestation' >&2\nexit {verify}",
                    log.display()
                ),
            );
        };

        write_gh(0, 1);
        let error = installer.install().unwrap_err();
        assert!(error.contains("no attestation"), "{error}");
        assert!(fake.left().is_empty());

        write_gh(0, 0);
        installer.install().unwrap();
        let log = fs::read_to_string(&log).unwrap();
        let verify = log.lines().last().unwrap();
        assert!(verify.starts_with("attestation verify /"), "{verify}");
        assert!(
            verify.ends_with(&format!(
                "{name} --repo murmaider227/rustgram --hostname github.com"
            )),
            "{verify}"
        );

        // Not logged in: the checksum alone has to do.
        write_gh(1, 1);
        installer.uninstall(|_| true).unwrap();
        installer.install().unwrap();
    }

    #[test]
    fn start_installs_first_and_passes_the_arguments_on() {
        let mut fake = Fake::new();
        let out = fake.dir.path().join("out");
        let program = format!(
            "#!/bin/sh\nprintf '%s|' \"$@\" > '{}'\nexit 7\n",
            out.display()
        );
        fake.release(&LINUX, "1.0.0", 1, &good_tar(&program));
        let args = ["-workdir", "a b"].map(OsString::from);
        let code = crate::start(&fake.installer(&LINUX), &args).unwrap();
        assert_eq!(
            format!("{code:?}"),
            format!("{:?}", std::process::ExitCode::from(7))
        );
        assert_eq!(fs::read_to_string(out).unwrap(), "-workdir|a b|");
    }

    #[test]
    fn folder_follows_the_xdg_rules() {
        let folder = |xdg: Option<&str>, home: Option<&str>| {
            crate::folder(|name| if name == "HOME" { home } else { xdg }.map(OsString::from))
        };
        assert_eq!(
            folder(Some("/x"), Some("/h")),
            Ok("/x/rustgram-desktop".into())
        );
        for xdg in [None, Some(""), Some("relative")] {
            assert_eq!(
                folder(xdg, Some("/h")),
                Ok("/h/.local/share/rustgram-desktop".into())
            );
        }
        assert!(folder(None, None).is_err());
    }
}

#[test]
fn command_line() {
    let parse = |line: &str| {
        parse(
            &line
                .split_whitespace()
                .map(OsString::from)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(parse(""), Ok(Action::Start(vec![])));
    assert_eq!(
        parse("-- update -x"),
        Ok(Action::Start(vec!["update".into(), "-x".into()]))
    );
    assert_eq!(parse("uninstall"), Ok(Action::Uninstall { yes: false }));
    assert_eq!(
        parse("uninstall --yes"),
        Ok(Action::Uninstall { yes: true })
    );
    assert_eq!(parse("--version"), Ok(Action::Version));
    for bad in [
        "upgrade",
        "install now",
        "uninstall --force",
        "-workdir x",
        "--yes",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}
