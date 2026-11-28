//! TGB-2944: test code renders on the GPU only through
//! `tg_test_support::serialized_wgpu_renderer`.
//!
//! A harness with its own wgpu device (`HarnessBuilder::wgpu()`, `WgpuTestRenderer`,
//! `egui_kittest::wgpu::*`) rendering in parallel with other harnesses kills the whole test
//! process on Windows with `STATUS_ACCESS_VIOLATION` (see `src/lib.rs`). This test scans every
//! Rust file of the workspace's crates and tools and fails on such a call outside this crate.

use std::path::{Path, PathBuf};

/// What creates a kittest wgpu device or renderer directly. Built from pieces so this file
/// does not match itself in a plain text search.
fn forbidden() -> [String; 4] {
    [
        format!(".{}()", "wgpu"),
        format!(".{}(", "wgpu_setup"),
        format!("{}TestRenderer", "Wgpu"),
        format!("egui_kittest::{}::", "wgpu"),
    ]
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != ".git" {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn test_code_creates_no_wgpu_renderer_of_its_own() {
    let this_crate = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = this_crate
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tg-test-support");
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("tools"), &mut files);
    assert!(
        files.len() > 100,
        "found only {} Rust files under {}",
        files.len(),
        root.display()
    );

    let needles = forbidden();
    let mut hits = Vec::new();
    for file in files.iter().filter(|f| !f.starts_with(this_crate)) {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if needles.iter().any(|needle| line.contains(needle.as_str())) {
                let shown = file.strip_prefix(root).unwrap_or(file);
                hits.push(format!(
                    "{}:{}: {}",
                    shown.display(),
                    index + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "test code creates its own wgpu renderer; use \
         `.renderer(tg_test_support::serialized_wgpu_renderer())` instead (TGB-2944):\n{}",
        hits.join("\n")
    );
}
