//! End-to-end tests that drive the real `tpmcp` binary over the MCP stdio
//! protocol: `notebook_convert`, the copy/move conversion surface. Sibling of
//! tests/tools_create.rs.

use tpmcp_test_support::{
    CONVERT_CHECK, Must, Server, ground_truth_python, run_python, temp_dir, warnings_of,
};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// A minimal valid `.ipynb` from raw cell JSON objects.
fn ipynb(cells: Vec<Value>) -> String {
    json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5}).to_string()
}

fn code_cell(id: &str, source: &str) -> Value {
    json!({"cell_type": "code", "execution_count": null, "id": id, "metadata": {},
           "outputs": [], "source": source})
}

fn simple_ipynb(source: &str) -> String {
    ipynb(vec![code_cell("c1", source)])
}

/// A Jupyter notebook with a magic, a raw cell, a markdown cell and stored
/// outputs: every class a marimo target cannot carry.
const RICH_SOURCE: &str = r##"{
 "cells": [
  {"cell_type": "code", "execution_count": 1, "id": "a1", "metadata": {},
   "outputs": [{"output_type": "display_data", "metadata": {},
                "data": {"text/plain": "42", "image/png": "aGVsbG8="}}],
   "source": ["%matplotlib inline\n", "import math\n"]},
  {"cell_type": "raw", "id": "a2", "metadata": {}, "source": ["notes\n"]},
  {"cell_type": "markdown", "id": "a3", "metadata": {}, "source": ["# Title\n"]}
 ],
 "metadata": {}, "nbformat": 4, "nbformat_minor": 5
}"##;

/// Default mode is copy: the target is written in the extension's format and
/// the source stays. Warnings keep disclosing what the target cannot carry,
/// the markdown export works, marimo converts back to Jupyter, and `to` must
/// agree with a recognized extension.
#[test]
fn copy_converts_and_keeps_the_source() {
    let dir = temp_dir("convert-copy");
    let source = dir.join("source.ipynb");
    std::fs::write(&source, RICH_SOURCE).must();
    let mut server = Server::start(BIN, &[]);

    let target = dir.join("app.py");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"from_path": source, "path": target, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["target_format"], "marimo", "{sc}");
    assert_eq!(sc["cell_count"], 3, "{sc}");
    assert_eq!(sc["source_removed"], false, "{sc}");
    assert_eq!(sc["dry_run"], false, "{sc}");
    assert!(source.exists(), "copy keeps the source");
    let warnings = warnings_of(&sc);
    assert!(
        warnings.iter().any(|line| line.contains("%matplotlib")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|line| line.contains("raw cell")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|line| line.contains("not stored in marimo")),
        "{warnings:?}"
    );
    assert_eq!(sc["verification"]["checked"], true, "{sc}");
    let converted = std::fs::read_to_string(&target).must();
    assert!(converted.contains("%matplotlib inline"), "{converted}");
    assert!(converted.contains("import marimo"), "{converted}");

    // → markdown export: text outputs rendered, binaries dropped + warned.
    let export = dir.join("out.md");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"from_path": source, "path": export, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["target_format"], "markdown", "{sc}");
    assert!(
        warnings_of(&sc)
            .iter()
            .any(|line| line.contains("image/png")),
        "{sc}"
    );
    assert!(source.exists(), "the export keeps the source");
    let exported = std::fs::read_to_string(&export).must();
    assert!(exported.contains("# Title"), "{exported}");
    assert!(exported.contains("42"), "text output rendered: {exported}");
    assert!(!exported.contains("aGVsbG8="), "binary dropped: {exported}");

    // marimo → Jupyter.
    let back = dir.join("back.ipynb");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"from_path": "tests/data/marimo/emoji.py", "path": back, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["target_format"], "jupyter", "{sc}");
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&back).must()).must();
    assert_eq!(parsed["nbformat"], 4);
    assert!(std::path::Path::new("tests/data/marimo/emoji.py").exists());

    // `to` contradicts the .py extension, and an unknown extension without
    // `to` cannot infer a target.
    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"from_path": source, "path": dir.join("x.py"), "to": "jupyter"}),
    );
    assert!(err && text.contains("extension"), "{text}");
    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"from_path": source, "path": dir.join("x.txt")}),
    );
    assert!(err && text.contains("cannot infer"), "{text}");
}

/// A clean Jupyter source converts to a file real marimo loads and compiles.
#[test]
fn copy_output_matches_real_marimo() {
    let dir = temp_dir("convert-oracle");
    let mut server = Server::start(BIN, &[]);
    let target = dir.join("clean.py");
    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": "tests/data/vscode_sample.ipynb"}),
    );
    assert!(!err, "{text}");
    if let Some(py) = ground_truth_python() {
        let report = run_python(&py, CONVERT_CHECK, &[target.to_str().must()]);
        assert!(report.contains("cells:"), "{report}");
    }
}

/// A same-format move is a byte-exact relocation into a newly created parent
/// directory. A stale revision refuses the whole move before anything is
/// written, and move without a revision is a caller error.
#[test]
fn move_same_format_is_byte_exact() {
    let dir = temp_dir("convert-move-same");
    let source = dir.join("src.ipynb");
    std::fs::copy("tests/data/noncanonical.ipynb", &source).must();
    let original = std::fs::read(&source).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    // A stale source revision refuses the move: no target, source intact.
    let stale = dir.join("stale.ipynb");
    let (err, _, refused) = server.call(
        "notebook_convert",
        json!({"path": stale, "from_path": source, "mode": "move",
               "source_revision": "0000000000000000", "format": "json"}),
    );
    assert!(err, "a stale source revision must refuse: {refused}");
    assert!(!stale.exists(), "a refused move must not write the target");
    assert!(source.exists(), "a refused move must keep the source");

    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"path": dir.join("no-rev.ipynb"), "from_path": source, "mode": "move"}),
    );
    assert!(err && text.contains("requires source_revision"), "{text}");

    // The clean relocation: bytes copied unchanged, parent created, source gone.
    let target = dir.join("fresh").join("nested").join("dst.ipynb");
    let (err, text, moved) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(moved["source_removed"], true, "{moved}");
    assert!(target.exists(), "the target stands");
    assert!(!source.exists(), "the move removes the source");
    assert_eq!(std::fs::read(&target).must(), original, "byte-exact move");
    assert_eq!(moved["cell_count"], 1, "{moved}");
    assert_eq!(moved["byte_exact"], true, "{moved}");
    assert_eq!(moved["verification"]["passed"], true, "{moved}");
}

/// A cross-format move writes the target, verifies it, then removes the
/// source only because the conversion is lossless and the revision matches.
#[test]
fn move_cross_format_removes_source_after_verification() {
    let dir = temp_dir("convert-move-cross");
    let source = dir.join("src.ipynb");
    std::fs::write(&source, simple_ipynb("x = 1\n")).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let target = dir.join("app.py");
    let (err, text, moved) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(moved["target_format"], "marimo", "{moved}");
    assert_eq!(moved["cell_count"], 1, "{moved}");
    assert!(warnings_of(&moved).is_empty(), "{moved}");
    assert_eq!(moved["source_removed"], true, "{moved}");
    assert_eq!(moved["verification"]["checked"], true, "{moved}");
    assert_eq!(moved["verification"]["passed"], true, "{moved}");
    assert!(target.exists());
    assert!(
        !source.exists(),
        "a verified lossless move removes the source"
    );
    let converted = std::fs::read_to_string(&target).must();
    assert!(converted.contains("import marimo"), "{converted}");
}

/// `dry_run` reports the plan and writes nothing, even for mode=move.
#[test]
fn dry_run_writes_nothing() {
    let dir = temp_dir("convert-dry-run");
    let source = dir.join("src.ipynb");
    std::fs::write(&source, simple_ipynb("x = 2\n")).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let target = dir.join("app.py");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "dry_run": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["dry_run"], true, "{sc}");
    assert_eq!(sc["target_format"], "marimo", "{sc}");
    assert_eq!(sc["cell_count"], 1, "{sc}");
    assert_eq!(sc["source_removed"], false, "{sc}");
    assert_eq!(sc["would_remove_source"], true, "{sc}");
    assert!(!target.exists(), "dry run writes no target");
    assert!(source.exists(), "dry run deletes nothing");
}

/// Verification failure keeps the source of a move; verify=false skips the
/// check and records no verification object.
#[test]
fn verification_and_verify_false() {
    let dir = temp_dir("convert-verify");
    let source = dir.join("magic.ipynb");
    std::fs::write(&source, RICH_SOURCE).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    // allow_lossy bypasses the warning gate; the marimo target still fails
    // verification (the magic is a syntax error there), so the source stays.
    let target = dir.join("app.py");
    let (err, text, kept) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "allow_lossy": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(kept["verification"]["checked"], true, "{kept}");
    assert_eq!(kept["verification"]["passed"], false, "{kept}");
    assert_eq!(kept["source_removed"], false, "{kept}");
    assert!(
        kept["source_kept_reason"]
            .as_str()
            .must()
            .contains("failed verification"),
        "{kept}"
    );
    assert!(source.exists(), "a failed verification keeps the source");

    // verify=false skips the structural check and removes the source.
    let second = dir.join("app2.py");
    let (err, text, moved) = server.call(
        "notebook_convert",
        json!({"path": second, "from_path": source, "mode": "move",
               "source_revision": revision, "allow_lossy": true, "verify": false,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(moved["verification"], Value::Null, "{moved}");
    assert_eq!(moved["source_removed"], true, "{moved}");
    assert!(!source.exists());
}

/// A stale `source_revision` on a copy is a read guard: conflict, no write.
#[test]
fn stale_source_revision_conflicts_before_writing() {
    let dir = temp_dir("convert-stale-copy");
    let source = dir.join("src.ipynb");
    std::fs::write(&source, simple_ipynb("x = 1\n")).must();
    let mut server = Server::start(BIN, &[]);
    let target = dir.join("app.py");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "source_revision": "0000000000000000",
               "format": "json"}),
    );
    assert!(err, "{text}");
    assert!(text.contains("revision conflict"), "{text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert!(!target.exists(), "a stale guard writes nothing");
    assert!(source.exists());
}

/// An existing target is refused and its bytes are untouched.
#[test]
fn existing_target_is_refused() {
    let dir = temp_dir("convert-exists");
    let source = dir.join("src.ipynb");
    std::fs::write(&source, simple_ipynb("x = 1\n")).must();
    let target = dir.join("app.py");
    std::fs::write(&target, "old data\n").must();
    let mut server = Server::start(BIN, &[]);

    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "format": "json"}),
    );
    assert!(err && text.contains("already exists"), "{text}");
    assert_eq!(std::fs::read_to_string(&target).must(), "old data\n");
    assert!(source.exists());
}

/// A lossy conversion writes the target but keeps the source of a move
/// unless `allow_lossy=true` says the warnings are acceptable.
#[test]
fn move_with_warnings_requires_allow_lossy() {
    let dir = temp_dir("convert-lossy");
    let source = dir.join("src.ipynb");
    let cell = json!({"cell_type": "code", "execution_count": 1, "id": "o1",
                      "metadata": {},
                      "outputs": [{"output_type": "stream", "name": "stdout",
                                   "text": ["hi\n"]}],
                      "source": "print('hi')\n"});
    std::fs::write(&source, ipynb(vec![cell])).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let target = dir.join("kept.py");
    let (err, text, kept) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(!warnings_of(&kept).is_empty(), "{kept}");
    assert_eq!(kept["source_removed"], false, "{kept}");
    assert!(
        kept["source_kept_reason"]
            .as_str()
            .must()
            .contains("allow_lossy"),
        "{kept}"
    );
    assert!(target.exists(), "the target is written");
    assert!(source.exists(), "the lossy move keeps the source");

    let allowed = dir.join("moved.py");
    let (err, text, moved) = server.call(
        "notebook_convert",
        json!({"path": allowed, "from_path": source, "mode": "move",
               "source_revision": revision, "allow_lossy": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(moved["source_removed"], true, "{moved}");
    assert!(!source.exists(), "allow_lossy accepts the warnings");
}

/// The cell count in the summary covers a many-cell notebook end to end.
#[test]
fn summary_counts_many_cells() {
    let dir = temp_dir("convert-many");
    let source = dir.join("many.ipynb");
    let cells: Vec<Value> = (0..105)
        .map(|index| code_cell(&format!("c{index}"), &format!("x{index} = {index}\n")))
        .collect();
    std::fs::write(&source, ipynb(cells)).must();
    let mut server = Server::start(BIN, &[]);

    let target = dir.join("many.py");
    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 105, "{sc}");
    assert!(sc["summary"].as_str().must().contains("105 cells"), "{sc}");
    assert!(source.exists(), "copy keeps the source");
    let (err, text, read) = server.call("notebook_read", json!({"path": target, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cell_count"], 105, "{read}");
}

/// A markdown export is not a verifiable notebook: a move keeps the source
/// unless `allow_lossy=true` explicitly accepts the one-way export, even when
/// the export itself has no warnings.
#[test]
fn move_to_markdown_needs_allow_lossy() {
    let dir = temp_dir("convert-markdown-move");
    let source = dir.join("src.ipynb");
    std::fs::write(&source, simple_ipynb("x = 3\n")).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": source, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let target = dir.join("kept.md");
    let (err, text, kept) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "mode": "move",
               "source_revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(warnings_of(&kept).is_empty(), "{kept}");
    assert_eq!(kept["source_removed"], false, "{kept}");
    assert!(
        kept["source_kept_reason"]
            .as_str()
            .must()
            .contains("markdown"),
        "{kept}"
    );
    assert!(target.exists() && source.exists());

    let allowed = dir.join("moved.md");
    let (err, text, moved) = server.call(
        "notebook_convert",
        json!({"path": allowed, "from_path": source, "mode": "move",
               "source_revision": revision, "allow_lossy": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(moved["source_removed"], true, "{moved}");
    assert!(!source.exists(), "allow_lossy accepts the one-way export");
}
