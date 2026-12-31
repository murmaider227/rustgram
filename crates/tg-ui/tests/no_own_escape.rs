//! Lint: Escape is handed out once, by `tg_ui::over`.
//!
//! A widget that reads the key for itself closes together with whatever else does, so one press
//! closed a page and the chat under it. This test reads the sources of all crates and allows
//! `Key::Escape` and the Back button of the mouse only in the places below.

use std::fs;
use std::path::{Path, PathBuf};

/// File under `crates/`, how often it names the key, and why it may.
const ALLOWED: [(&str, usize, &str); 6] = [
    (
        "tg-ui/src/typed_letters.rs",
        1,
        "drops an Escape that was a letter, and reads none",
    ),
    ("tg-ui/src/over.rs", 3, "the one that hands it out"),
    ("tg-ui/src/key_order.rs", 2, "one frame gets one press"),
    (
        "tg-app-history/src/history/field_focus.rs",
        1,
        "a key that opened a chat writes nothing in it",
    ),
    (
        "tg-app-settings/src/settings/shortcuts.rs",
        1,
        "the recorder of shortcuts takes every key",
    ),
    (
        "tg-app-media/src/calls/group_settings.rs",
        1,
        "the recorder of push-to-talk takes every key",
    ),
];
const NAMES: [&str; 2] = ["Key::Escape", "PointerButton::Extra1"];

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

/// The code of a file: no comments, and no tests at its end.
fn code(source: &str) -> String {
    let end = ["#[cfg(test)]\nmod tests {", "#[cfg(test)]\npub mod tests {"]
        .iter()
        .filter_map(|start| source.find(start))
        .min();
    let lines = source[..end.unwrap_or(source.len())].lines();
    let code: Vec<&str> = lines
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    code.join("\n")
}

fn is_test(name: &str) -> bool {
    let words: Vec<&str> = name.trim_end_matches(".rs").split('_').collect();
    words.contains(&"tests") || words.contains(&"test")
}

fn uses(source: &str) -> usize {
    let code = code(source);
    // `use egui::Key::{self, Escape}` and `Key::*` would hide it.
    let hidden = ["Key::{", "Key::*"].iter().any(|import| {
        code.lines()
            .any(|line| line.trim_start().starts_with("use ") && line.contains(import))
    });
    NAMES
        .iter()
        .map(|name| code.matches(name).count())
        .sum::<usize>()
        + usize::from(hidden)
}

#[test]
fn nobody_reads_escape_for_itself() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = crates.parent().expect("the folder of the crates");
    let mut files = Vec::new();
    for entry in fs::read_dir(crates).expect("crates").flatten() {
        rust_files(&entry.path().join("src"), &mut files);
    }
    assert!(files.len() > 500, "the sources are there: {}", files.len());
    let mut found = Vec::new();
    let mut seen = 0;
    for file in files {
        let path = file.strip_prefix(crates).expect("in it");
        let path = path.to_string_lossy().replace('\\', "/");
        if path.split('/').any(is_test) {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a source");
        let count = uses(&source.replace("\r\n", "\n"));
        let allowed = ALLOWED.iter().find(|(name, ..)| *name == path);
        seen += usize::from(allowed.is_some());
        let may = allowed.map_or(0, |(_, count, _)| *count);
        if count != may {
            found.push(format!("crates/{path}: {count} times, allowed {may}"));
        }
    }
    assert_eq!(seen, ALLOWED.len(), "a file of the list is gone");
    assert!(
        found.is_empty(),
        "These read Escape (or the Back button of the mouse) by themselves:\n  {}\n\
         Say what is drawn with `tg_ui::over::Over::page`, `menu` or `strip` and ask its `back()`, \
         or `over::back_here(ctx)` for a part of it. One press is one step then, and the keys do not \
         reach what is under it.",
        found.join("\n  ")
    );
}

#[test]
fn a_new_reader_is_found() {
    let reads = "fn f() {\n    if i.key_pressed(egui::Key::Escape) {}\n}\n";
    assert_eq!(uses(reads), 1);
    assert_eq!(uses("// Key::Escape\n/// Key::Escape\n"), 0);
    let test = format!("fn f() {{}}\n#[cfg(test)]\nmod tests {{\n{reads}}}\n");
    assert_eq!(uses(&test), 0);
    assert_eq!(uses("use egui::Key::{self, Escape};"), 1);
    assert!(is_test("tests_places.rs") && is_test("live_tests.rs") && is_test("tests"));
    assert!(!is_test("attestation.rs"));
}
