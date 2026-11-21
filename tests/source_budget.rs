//! House rule guard: every Rust source file in `src/` and `tests/` stays
//! within 500 lines.
//!
//! The cap is per file with no structural exemptions: `mod.rs`, `lib.rs`,
//! `main.rs`, `foo.rs` + `foo/` pairs and test submodules all count. There is
//! no allowlist: a file over the cap fails here and must be split by
//! responsibility.

use std::fs;
use std::path::{Path, PathBuf};

use tpmcp_test_support::Must;

const MAX_LINES: usize = 500;

fn collect_rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).must_msg("read a source directory") {
        let path = entry.must_msg("read a source directory entry").path();
        if path.is_dir() {
            collect_rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The manifest-relative path with `/` separators, so a failure reads the same
/// on every platform.
fn relative_name(manifest: &Path, path: &Path) -> String {
    path.strip_prefix(manifest)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn source_files_stay_within_the_line_cap() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for root in ["src", "tests"] {
        collect_rust_files(&manifest.join(root), &mut files);
    }
    files.sort();

    assert!(
        files.len() > 50,
        "source walker found only {} files; the guard is not looking at the tree",
        files.len()
    );

    let mut oversized = Vec::new();
    for path in &files {
        let content = fs::read_to_string(path).must_msg("read a source file");
        let lines = content.lines().count();
        if lines > MAX_LINES {
            oversized.push(format!("{}: {lines} lines", relative_name(manifest, path)));
        }
    }

    assert!(
        oversized.is_empty(),
        "{} source file(s) exceed the {MAX_LINES}-line cap:\n{}\n\
         Split by responsibility; do not shave lines or exempt structural files.",
        oversized.len(),
        oversized.join("\n")
    );
}
