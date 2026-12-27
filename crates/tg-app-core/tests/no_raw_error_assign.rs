//! Lint (TGB-2977): no toast, label or error line in the UI crates takes a raw error string
//! directly (`toast = Some(err)`, `self.error = Some(err.clone())`, `show_toast(err)`).
//!
//! `no_raw_error_text.rs` catches `format!` calls; this test catches the direct assignments. A
//! backend error is a string such as `RPC error 400: CHANNELS_TOO_MUCH`, and tdesktop never shows
//! it: map a request failure with `tg_app_core::user_error` (a function citing the tdesktop
//! `.fail()` handler) and show its `UserFacingError`, or put it into the line with `box_error` and
//! `toast_error`.
//!
//! A local error (file, OS, parse, a check done before any request) may stay: mark the line with
//! a trailing `// local error: <reason>` comment. No other exception is left.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const ERROR_VARS: [&str; 4] = ["err", "e", "error", "why"];
const SUFFIXES: [&str; 5] = ["", ".clone()", ".to_string()", ".to_owned()", ".into()"];
/// Words in the assigned place that make it visible text.
const SINK_WORDS: [&str; 5] = ["error", "toast", "notice", "status", "message"];
const LOCAL_MARK: &str = "// local error:";

fn workspace_crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    name.contains("test") || name.starts_with("mock") || name.contains("shots")
}

/// The source without its inline `mod tests { ... }` block (an external `mod tests;` stays).
fn non_test_part(src: &str) -> &str {
    src.find("#[cfg(test)]\nmod tests {")
        .or_else(|| src.find("#[cfg(test)]\r\nmod tests {"))
        .map_or(src, |at| &src[..at])
}

/// `true` when `line` puts an error variable as-is into a visible-text place.
fn is_raw_assignment(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or_default();
    for var in ERROR_VARS {
        for suffix in SUFFIXES {
            let wrapped = format!("Some({var}{suffix})");
            if let Some(at) = code.find(&wrapped) {
                let before = &code[..at];
                let Some(eq) = before.rfind('=') else {
                    continue;
                };
                if before[eq..].trim_start_matches('=').trim().is_empty()
                    && !before[..eq].ends_with(['=', '!', '<', '>'])
                {
                    let place = before[..eq].to_ascii_lowercase();
                    let place = place.rsplit("=>").next().unwrap_or_default();
                    if SINK_WORDS.iter().any(|w| place.contains(w)) {
                        return true;
                    }
                }
            }
            // `BoxEvent::Toast(err)` and the like; the pattern of a match arm is no raw text.
            if code.contains(&format!("show_toast({var}{suffix})"))
                || code.contains(&format!("show_toast({var}{suffix},"))
                || (code.contains(&format!("Toast({var}{suffix})"))
                    && !code.contains(&format!("Toast({var}{suffix}) =>")))
            {
                return true;
            }
        }
    }
    false
}

/// `path under crates/` → its raw assignments.
fn scan() -> BTreeMap<String, Vec<String>> {
    let crates = workspace_crates();
    let mut files = Vec::new();
    for entry in fs::read_dir(&crates).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "tg-app" || name.starts_with("tg-app-") {
            rust_files(&entry.path().join("src"), &mut files);
        }
    }
    assert!(
        files.len() > 100,
        "found only {} UI source files",
        files.len()
    );
    let mut found = BTreeMap::new();
    for file in files.iter().filter(|f| !is_test_file(f)) {
        let Ok(full) = fs::read_to_string(file) else {
            continue;
        };
        let rel = file
            .strip_prefix(&crates)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let raw: Vec<_> = non_test_part(&full)
            .lines()
            .filter(|l| !l.contains(LOCAL_MARK) && is_raw_assignment(l))
            .map(|l| l.trim().to_owned())
            .collect();
        if !raw.is_empty() {
            found.insert(rel, raw);
        }
    }
    found
}

#[test]
fn detector_matches_the_raw_shapes_only() {
    for raw in [
        "Err(e) => toast = Some(e),",
        "self.error = Some(err.clone());",
        "Err(err) => modal.error = Some(err),",
        "*toast = Some(err);",
        "self.controller.show_toast(err);",
        "self.show_toast(error, now_secs);",
        "state.proxy_form.error = Some(e.to_string()),",
        "self.status_notice = Some(err.clone());",
        "Err(err) => events.push(BoxEvent::Toast(err)),",
        "action = Some(MonoforumSectionAction::Toast(err));",
    ] {
        assert!(is_raw_assignment(raw), "{raw}");
    }
    for mapped in [
        "Err(err) => toast = user_error::send_message(&err, target).into_text(),",
        "self.error = Some(tr::lng_attach_failed());",
        "self.error = Some(err.clone()); // local error: file read",
        "let peer = Some(e);",
        "if self.error == Some(err) {",
        "self.cache = Some(err.clone());",
        "self.error = Some(user_error::box_error(\"share\", &err));",
        "events.push(BoxEvent::Toast(user_error::toast_error(\"share\", &err)));",
        "HistoryAction::Toast(err) => user_error::toast_error(\"chat\", &err),",
    ] {
        let line = mapped.split(LOCAL_MARK).next().unwrap_or_default();
        assert!(
            !is_raw_assignment(line) || mapped.contains(LOCAL_MARK),
            "{mapped}"
        );
    }
}

#[test]
fn ui_crates_do_not_assign_raw_errors_to_visible_text() {
    let mut report = String::new();
    for (path, lines) in scan() {
        for line in lines {
            let _ = writeln!(report, "  crates/{path}: {line}");
        }
    }
    assert!(
        report.is_empty(),
        "Raw error strings reach a toast, label or error line:\n{report}\n\
         A request failure must show what tdesktop shows at that call site: map it with \
         tg_app_core::user_error (a function citing the tdesktop .fail() handler, \
         error_type_toast / silent, or box_error / toast_error) and show the UserFacingError \
         (TGB-2977). A local error (file, OS, parse, a check before any request) may stay with a \
         trailing `{LOCAL_MARK} <reason>` comment on the line."
    );
}
