//! Unpacks a release archive into a new folder. Everything unusual is refused, not repaired.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use crate::Result;

#[derive(Clone, Copy)]
pub enum Kind {
    TarGz,
    Zip,
}

const MAX_ENTRIES: usize = 10_000;

/// `root` must be a new, empty folder: no entry may exist twice. `max_bytes` limits the unpacked size.
pub fn unpack(archive: &Path, kind: Kind, root: &Path, max_bytes: u64) -> Result<()> {
    let file =
        File::open(archive).map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
    let mut left = max_bytes;
    match kind {
        Kind::TarGz => unpack_tar(file, root, &mut left),
        Kind::Zip => unpack_zip(file, root, &mut left),
    }
}

fn broken(e: impl std::fmt::Display) -> String {
    format!("cannot unpack the archive: {e}")
}

fn unpack_tar(file: File, root: &Path, left: &mut u64) -> Result<()> {
    // The limit is on the whole stream, so it also covers headers and long names.
    let stream = Limited {
        inner: flate2::read::GzDecoder::new(BufReader::new(file)),
        left,
    };
    let mut archive = tar::Archive::new(stream);
    for (index, entry) in archive.entries().map_err(broken)?.enumerate() {
        check_count(index)?;
        let mut entry = entry.map_err(broken)?;
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(broken)?;
        let path = safe_path(&name)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            make_dir(&root.join(path))?;
        } else if kind.is_file() {
            let mode = entry.header().mode().map_err(broken)?;
            write_file(&root.join(path), &mut entry, mode)?;
        } else {
            return Err(not_a_file(&name));
        }
    }
    Ok(())
}

fn unpack_zip(file: File, root: &Path, left: &mut u64) -> Result<()> {
    const TYPE_MASK: u32 = 0o170_000;
    const REGULAR: u32 = 0o100_000;
    const DIRECTORY: u32 = 0o040_000;

    let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(broken)?;
    for index in 0..archive.len() {
        check_count(index)?;
        let entry = archive.by_index(index).map_err(broken)?;
        let name = entry.name().map_err(broken)?.into_owned();
        let path = safe_path(&name)?;
        let mode = entry.unix_mode().unwrap_or(0);
        if !matches!(mode & TYPE_MASK, 0 | REGULAR | DIRECTORY) {
            return Err(not_a_file(&name));
        }
        if entry.is_dir() {
            make_dir(&root.join(path))?;
        } else {
            write_file(&root.join(path), &mut Limited { inner: entry, left }, mode)?;
        }
    }
    Ok(())
}

fn check_count(index: usize) -> Result<()> {
    if index < MAX_ENTRIES {
        Ok(())
    } else {
        Err(broken(format!("more than {MAX_ENTRIES} files")))
    }
}

/// Releases hold no links. Without any link, a path without `..` cannot lead out of the folder.
fn not_a_file(name: &str) -> String {
    broken(format!("{name:?} is a link or a special file"))
}

/// The entry's path inside the folder. Refuses absolute paths, `..`, and names that Windows reads differently.
fn safe_path(name: &str) -> Result<PathBuf> {
    let refused = || broken(format!("the path {name:?} is not allowed"));
    if name.is_empty() || name.starts_with('/') || name.contains(['\\', ':', '\0']) {
        return Err(refused());
    }
    let mut path = PathBuf::new();
    for part in name.split('/').filter(|part| !matches!(*part, "" | ".")) {
        // This includes `..`; Windows drops dots and spaces at the end of a name.
        if part.ends_with(['.', ' ']) {
            return Err(refused());
        }
        path.push(part);
    }
    Ok(path)
}

fn make_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|e| format!("cannot make the folder {}: {e}", path.display()))
}

fn write_file(path: &Path, content: &mut impl Read, mode: u32) -> Result<()> {
    if let Some(parent) = path.parent() {
        make_dir(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if mode & 0o111 == 0 { 0o644 } else { 0o755 });
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options
        .open(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    io::copy(content, &mut file).map_err(|e| format!("cannot unpack {}: {e}", path.display()))?;
    Ok(())
}

/// Fails, instead of ending quietly, when more than `left` bytes come out.
struct Limited<'a, R> {
    inner: R,
    left: &'a mut u64,
}

impl<R: Read> Read for Limited<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        *self.left = self
            .left
            .checked_sub(count as u64)
            .ok_or_else(|| io::Error::other("the unpacked files are larger than allowed"))?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        assert_eq!(
            safe_path("rustgram/lib/a.so.1"),
            Ok(PathBuf::from("rustgram/lib/a.so.1"))
        );
        assert_eq!(safe_path("./rustgram//"), Ok(PathBuf::from("rustgram")));
        for bad in [
            "",
            "/etc/passwd",
            "..",
            "a/../../b",
            "a/..",
            "C:/x",
            "C:x",
            "a\\..\\b",
            "\\\\host\\x",
            "a. ",
            "a/b.",
        ] {
            assert!(safe_path(bad).is_err(), "{bad:?}");
        }
    }
}
