//! House rule guard: every Rust source file in `src/` and `tests/` stays
//! within 500 lines.
//!
//! The cap is per file with no structural exemptions: `mod.rs`, `lib.rs`,
//! `main.rs`, `foo.rs` + `foo/` pairs and test submodules all count. The one
//! entry in [`PENDING_SPLITS`] is a migration marker for a file owned by a
//! parallel branch; the split that removes it must remove the entry too, which
//! the stale-entry check below enforces.

use std::fs;
use std::path::{Path, PathBuf};

use tpmcp_test_support::Must;

const MAX_LINES: usize = 500;

/// Files that still exceed the cap because another branch owns them. This is
/// a migration mechanism, not an exemption: an entry that is missing or no
/// longer over the cap fails the test, so the list cannot become permanent.
const PENDING_SPLITS: &[&str] = &["src/tools/cell/restore.rs"];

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

/// The manifest-relative path with `/` separators, so the allowlist matches on
/// every platform.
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

    let mut violations = Vec::new();
    let mut found_pending = Vec::new();
    for path in &files {
        let content = fs::read_to_string(path).must_msg("read a source file");
        let lines = content.lines().count();
        let name = relative_name(manifest, path);
        let pending = PENDING_SPLITS.contains(&name.as_str());
        if pending {
            found_pending.push(name.clone());
        }
        if lines > MAX_LINES && !pending {
            violations.push(format!("{name}: {lines} lines"));
        }
        if lines <= MAX_LINES && pending {
            violations.push(format!(
                "{name}: {lines} lines, remove the stale PENDING_SPLITS entry"
            ));
        }
    }
    for entry in PENDING_SPLITS {
        if !found_pending.iter().any(|name| name == entry) {
            violations.push(format!(
                "{entry}: no such file, remove the stale PENDING_SPLITS entry"
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "{} source file(s) break the {MAX_LINES}-line cap:\n{}\n\
         Split by responsibility; do not shave lines or exempt structural files.",
        violations.len(),
        violations.join("\n")
    );
}
