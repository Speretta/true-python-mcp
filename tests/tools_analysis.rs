//! End-to-end tests that drive the real `tpmcp` binary over the MCP
//! stdio protocol: the verdict tools (`ruff_check`, `ruff_format`,
//! `ty_check`, `notebook_check`). Sibling of tests/tools.rs.

use tpmcp_test_support::{Must, Server, assert_revision_token, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::json;

#[test]
fn ruff_tools_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "ruff_check",
        json!({"path": "tests/data/lint_sample.py", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["diagnostic_count"], 3);
    let codes: Vec<&str> = sc["diagnostics"]
        .as_array()
        .must()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().must())
        .collect();
    assert_eq!(codes, vec!["F401", "F401", "F821"]);

    // notebook lint reports 0-based cells
    let (_, _, sc) = server.call(
        "ruff_check",
        json!({"path": "tests/data/lint_sample.ipynb", "format": "json"}),
    );
    let cells: Vec<u64> = sc["diagnostics"]
        .as_array()
        .must()
        .iter()
        .map(|diagnostic| diagnostic["cell"].as_u64().must())
        .collect();
    assert_eq!(cells, vec![1, 2], "0-based cell indexes");
}

#[test]
fn ty_check_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "ty_check",
        json!({"path": "tests/data/ty/bad.py", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["diagnostic_count"], 3);
    let codes: Vec<&str> = sc["diagnostics"]
        .as_array()
        .must()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().must())
        .collect();
    assert_eq!(
        codes,
        vec![
            "invalid-assignment",
            "invalid-explicit-return",
            "invalid-argument-type"
        ]
    );

    // notebook diagnostics carry a 0-based cell index
    let (_, _, sc) = server.call(
        "ty_check",
        json!({"path": "tests/data/ty/cross_cell.ipynb", "format": "json"}),
    );
    let cells: Vec<u64> = sc["diagnostics"]
        .as_array()
        .must()
        .iter()
        .map(|diagnostic| diagnostic["cell"].as_u64().must())
        .collect();
    assert_eq!(cells, vec![2], "0-based cell indexes");
}

#[test]
fn ruff_revision_chains_into_fix_and_format() {
    let dir = temp_dir("ruffchain");
    let path = dir.join("sample.py");
    std::fs::copy("tests/data/lint_sample.py", &path).must();

    let mut server = Server::start(BIN, &[]);
    // A plain check reports the current revision in both formats...
    let (err, text, _) = server.call("ruff_check", json!({"path": path}));
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    assert_revision_token(&revision);
    let (_, _, sc) = server.call("ruff_check", json!({"path": path, "format": "json"}));
    assert_eq!(sc["revision"].as_str().must(), revision);

    // ...so a fix can chain straight onto it without another read.
    let (err, text, _) = server.call(
        "ruff_check",
        json!({"path": path, "fix": true, "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("applied automatic fixes"), "{text}");
    let fixed = std::fs::read_to_string(&path).must();
    assert!(!fixed.contains("import os"), "{fixed}");
    assert!(
        fixed.contains("return undefined_var"),
        "F821 stays: {fixed}"
    );

    // A format dry run reports the revision for the in-place call.
    let (_, text, _) = server.call("ruff_format", json!({"path": path, "check": true}));
    assert!(text.contains("revision: "), "{text}");
    let revision = revision_of(&text);
    let (err, text, _) = server.call("ruff_format", json!({"path": path, "revision": revision}));
    assert!(!err, "{text}");
    assert!(
        text.contains("formatted") || text.contains("already formatted"),
        "{text}"
    );
}

/// ruff_check fix=true and ruff_format on a notebook at the wire layer: a
/// plain check reports the revision and both diagnostics, the fix chains onto
/// that revision (F401 removed, F821 stays, 0-based cell retained), and a
/// format dry run reports the notebook's revision without a text diff.
#[test]
fn ruff_notebook_fix_and_format_over_the_wire() {
    let dir = temp_dir("ruff-nb");
    let path = dir.join("lint_sample.ipynb");
    std::fs::copy("tests/data/lint_sample.ipynb", &path).must();
    // Mirror the fixture's governing config (select=["F"]) so the temp copy
    // lints identically to the in-tree notebook.
    std::fs::copy("tests/data/ruff.toml", dir.join("ruff.toml")).must();

    let mut server = Server::start(BIN, &[]);

    // Plain check: two diagnostics (F401 + F821) and a chaining revision.
    let (err, _, sc) = server.call("ruff_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{sc}");
    assert_eq!(sc["diagnostic_count"], 2);
    let revision = sc["revision"].as_str().must().to_string();

    // fix=true applies the safe F401 fix; the F821 stays, still cell-mapped.
    let (err, text, sc) = server.call(
        "ruff_check",
        json!({"path": path, "fix": true, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["changed"], true);
    assert_ne!(sc["revision"].as_str().must(), revision);
    assert_eq!(sc["diagnostic_count"], 1);
    assert_eq!(sc["diagnostics"][0]["code"], "F821");
    assert_eq!(sc["diagnostics"][0]["cell"], 2);
    let fixed = std::fs::read_to_string(&path).must();
    assert!(!fixed.contains("import os"), "F401 was fixed: {fixed}");

    // ruff_format dry run on the notebook: revision present, no text diff.
    let (err, _, sc) = server.call(
        "ruff_format",
        json!({"path": path, "check": true, "format": "json"}),
    );
    assert!(!err, "{sc}");
    assert!(sc["revision"].is_string(), "{sc}");
    let status = sc["status"].as_str().must();
    assert!(status == "unchanged" || status == "would_reformat", "{sc}");
    assert!(
        sc["diff"].is_null(),
        "notebooks carry no plain-text diff: {sc}"
    );
}

/// notebook_check over the wire: JSON and markdown rendering, revision
/// chaining, marimo graph findings, and error propagation.
#[test]
fn notebook_check_over_the_wire() {
    let mut server = Server::start(BIN, &[]);

    // Jupyter schema issues (8 errors + 1 warning), with a revision that
    // matches notebook_read for chaining.
    let (err, _, read_sc) = server.call(
        "notebook_read",
        json!({"path": "tests/data/schema_issues.ipynb", "format": "json"}),
    );
    assert!(!err);
    let (err, text, sc) = server.call(
        "notebook_check",
        json!({"path": "tests/data/schema_issues.ipynb", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["revision"], read_sc["revision"]);
    assert_eq!(sc["error_count"].as_u64(), Some(8), "{sc}");
    assert_eq!(sc["warning_count"].as_u64(), Some(1), "{sc}");
    assert_eq!(sc["info_count"].as_u64(), Some(0), "{sc}");
    let findings = sc["findings"].as_array().must();
    assert_eq!(findings.len(), 9, "{sc}");
    assert_eq!(findings[0]["code"], "cell-id");
    assert_eq!(findings[0]["cell"], 1);
    assert_eq!(findings[7]["code"], "conflict-marker");
    assert_eq!(findings[7]["severity"], "warning");

    // Markdown rendering
    let (err, text, _) = server.call(
        "notebook_check",
        json!({"path": "tests/data/schema_issues.ipynb"}),
    );
    assert!(!err);
    assert!(
        text.contains("9 finding(s): 8 error(s), 1 warning(s), 0 info"),
        "{text}"
    );
    assert!(text.contains("- error cell 1 `cell-id`:"), "{text}");
    assert!(
        text.contains("- warning cell 4 `conflict-marker`:"),
        "{text}"
    );

    // Clean notebook
    let (err, _, sc) = server.call(
        "notebook_check",
        json!({"path": "tests/data/vscode_sample.ipynb", "format": "json"}),
    );
    assert!(!err);
    assert_eq!(sc["findings"].as_array().must().len(), 0, "{sc}");

    // A clean notebook is described as passing *this* check (a documented
    // subset), never overclaimed as "valid".
    let (err, text, _) = server.call(
        "notebook_check",
        json!({"path": "tests/data/vscode_sample.ipynb"}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("passes this check"), "{text}");
    assert!(!text.contains("is valid"), "{text}");

    // marimo graph findings flow through the same tool
    let (err, _, sc) = server.call(
        "notebook_check",
        json!({"path": "tests/data/marimo/graph_cycle.py", "format": "json"}),
    );
    assert!(!err);
    assert_eq!(sc["error_count"].as_u64(), Some(1), "{sc}");
    assert_eq!(sc["findings"][0]["code"], "cycle");

    // A missing file is a tool error
    let (err, text, _) = server.call("notebook_check", json!({"path": "nope_missing.ipynb"}));
    assert!(err, "{text}");
}

/// D12: `ruff_format cells` formats selected Jupyter cells in isolation and
/// writes them through the notebook serializer. Each selected cell is a
/// standalone fixed point, every other cell stays byte-identical, and a
/// second call is unchanged.
#[test]
fn ruff_format_selected_cells_is_a_per_cell_fixed_point() {
    use tpmcp::notebook::{Format as NotebookFormat, Notebook};

    let dir = temp_dir("ruff-format-cells");
    let path = dir.join("nb.ipynb");
    let mut notebook = tpmcp::notebook::create(NotebookFormat::Jupyter);
    notebook.insert(0, "code", "x=1\n").must();
    notebook.insert(1, "code", "y = 2\n").must();
    notebook.insert(2, "markdown", "# title\n").must();
    let original = notebook.serialize();
    std::fs::write(&path, &original).must();
    let before: serde_json::Value = serde_json::from_str(&original).must();
    let untouched_code = before["cells"][1].clone();
    let untouched_markdown = before["cells"][2].clone();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // Dry run: reports the diff and writes nothing.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0], "check": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "would_reformat", "{sc}");
    assert_eq!(sc["cells"][0]["index"], 0, "{sc}");
    assert!(
        sc["cells"][0]["diff"].as_str().must().contains("+x = 1"),
        "{sc}"
    );
    assert_eq!(std::fs::read_to_string(&path).must(), original);

    // In place: the selected cell is formatted, the others are untouched.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "formatted", "{sc}");
    assert_eq!(sc["changed_count"], 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();
    assert_revision_token(&revision);

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(raw["cells"][0]["source"], json!(["x = 1\n"]), "{raw}");
    assert_eq!(raw["cells"][1], untouched_code, "{raw}");
    assert_eq!(raw["cells"][2], untouched_markdown, "{raw}");

    // The selected cell is now its own standalone formatting fixed point.
    let formatted = tpmcp::ruff::format_cell(&path, "x = 1\n").must();
    assert_eq!(formatted, "x = 1\n");

    // A second call finds nothing to do and reports the same revision.
    let after_first = std::fs::read_to_string(&path).must();
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0], "check": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "unchanged", "{sc}");
    assert_eq!(sc["revision"], revision, "{sc}");

    // In place with nothing to change must not rewrite the file either.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "unchanged", "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), after_first);

    // An empty selection is a caller error, not a whole-notebook format.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [], "check": true, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
}

/// `cells` is a notebook-only filter: a .py file has no cells to target.
#[test]
fn ruff_format_cells_rejects_a_plain_python_file() {
    let dir = temp_dir("ruff-format-cells-py");
    let path = dir.join("a.py");
    std::fs::write(&path, "x=1\n").must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0], "check": true, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("Jupyter"), "{text}");
}

/// P-01: `ruff_format cells` treats only code cells as Python sources. A
/// markdown cell whose text is valid Python (`model.fit(X,y)`) must never be
/// handed to the formatter; it is skipped, reported, and the file bytes stay
/// untouched.
#[test]
fn ruff_format_cells_never_formats_markdown_as_python() {
    use tpmcp::notebook::{Format as NotebookFormat, Notebook};

    let dir = temp_dir("ruff-format-markdown");
    let path = dir.join("nb.ipynb");
    let mut notebook = tpmcp::notebook::create(NotebookFormat::Jupyter);
    notebook.insert(0, "code", "x=1\n").must();
    // Unformatted on purpose: `ruff format` would insert the space after the
    // comma, so a byte-identical file proves the markdown cell was skipped.
    notebook.insert(1, "markdown", "model.fit(X,y)\n").must();
    let original = notebook.serialize();
    std::fs::write(&path, &original).must();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    // A markdown cell alone: skipped, changed false, nothing written.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "skipped_non_code", "{sc}");
    assert_eq!(sc["changed"], false, "{sc}");
    assert_eq!(sc["changed_count"], 0, "{sc}");
    assert_eq!(sc["skipped_non_code_cells"][0]["index"], 1, "{sc}");
    assert_eq!(
        sc["skipped_non_code_cells"][0]["cell_type"], "markdown",
        "{sc}"
    );
    assert_eq!(std::fs::read_to_string(&path).must(), original);

    // The dry run says the same and writes nothing.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [1], "check": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "skipped_non_code", "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), original);

    // Mixed selection: the code cell formats, the markdown cell is skipped
    // and its bytes survive.
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": [0, 1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["status"], "formatted", "{sc}");
    assert_eq!(sc["changed_count"], 1, "{sc}");
    assert_eq!(sc["skipped_non_code_cells"][0]["index"], 1, "{sc}");
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(raw["cells"][0]["source"], json!(["x = 1\n"]), "{raw}");
    assert_eq!(
        raw["cells"][1]["source"],
        json!(["model.fit(X,y)\n"]),
        "{raw}"
    );
}
