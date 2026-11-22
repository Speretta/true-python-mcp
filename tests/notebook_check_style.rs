//! `notebook_check` report-only style section: per-cell ruff-format
//! diagnostics, no writes, unchanged revision, both notebook formats, and an
//! explicit unavailable result instead of a guessed pass.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

fn write_jupyter(path: &std::path::Path, cells: Value) {
    std::fs::write(
        path,
        serde_json::to_string(&json!({
            "cells": cells,
            "metadata": {},
            "nbformat": 4,
            "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
}

#[test]
fn missing_trailing_comma_cell_is_reported_with_its_index_and_diff() {
    let dir = temp_dir("check-style-trailing-comma");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([
            {
                "cell_type": "code", "execution_count": null, "id": "print001",
                "metadata": {}, "outputs": [],
                "source": [
                    "print(\n",
                    "    f\"count={len(items)} total={total:.2f} average={average:.2f}\"\n",
                    ")\n"
                ]
            },
            {
                "cell_type": "code", "execution_count": null, "id": "clean001",
                "metadata": {}, "outputs": [],
                "source": ["x = 1\n"]
            }
        ]),
    );
    let before = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["findings"].as_array().must().len(), 0, "{sc}");
    assert_eq!(sc["style"]["status"], "checked", "{sc}");
    assert_eq!(sc["style"]["checked_cells"], 2, "{sc}");
    assert_eq!(sc["style"]["issue_count"], 1, "{sc}");
    let issue = &sc["style"]["issues"][0];
    assert_eq!(issue["cell"], 0, "{sc}");
    let diff = issue["diff"].as_str().must();
    assert!(
        diff.contains("-print("),
        "the diff shows the old shape: {diff}"
    );
    assert!(
        diff.contains("+print("),
        "the diff shows the exact change: {diff}"
    );
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);

    let (err, text, _) = server.call("notebook_check", json!({"path": path}));
    assert!(!err, "{text}");
    assert!(text.contains("style (ruff format, report only)"), "{text}");
    assert!(
        text.contains("cell 0: not a ruff format fixed point"),
        "{text}"
    );
    assert!(text.contains("```diff"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);
}

#[test]
fn a_clean_cell_produces_no_style_issue() {
    let dir = temp_dir("check-style-clean");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([{
            "cell_type": "code", "execution_count": null, "id": "clean001",
            "metadata": {}, "outputs": [],
            "source": ["x = 1\n"]
        }]),
    );
    let before = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["style"]["status"], "checked", "{sc}");
    assert_eq!(sc["style"]["checked_cells"], 1, "{sc}");
    assert_eq!(sc["style"]["issue_count"], 0, "{sc}");
    assert_eq!(sc["style"]["issues"], json!([]), "{sc}");
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);

    let (_, text, _) = server.call("notebook_check", json!({"path": path}));
    assert!(
        text.contains("every code cell is a ruff format fixed point"),
        "{text}"
    );
    assert_eq!(std::fs::read_to_string(&path).must(), before);
}

#[test]
fn both_notebook_formats_are_checked() {
    let dir = temp_dir("check-style-both-formats");
    let jupyter = dir.join("nb.ipynb");
    let marimo = dir.join("app.py");
    write_jupyter(
        &jupyter,
        json!([{
            "cell_type": "code", "execution_count": null, "id": "jup00001",
            "metadata": {}, "outputs": [],
            "source": ["x=1\n"]
        }]),
    );
    let marimo_source = "import marimo\n\n__generated_with = \"0.25.1\"\n\
        app = marimo.App()\n\n\n@app.cell\ndef _():\n    x=1\n    return (x,)\n\n\n\
        if __name__ == \"__main__\":\n    app.run()\n";
    std::fs::write(&marimo, marimo_source).must();
    let jupyter_before = std::fs::read_to_string(&jupyter).must();
    let marimo_before = std::fs::read_to_string(&marimo).must();

    let mut server = Server::start(BIN, &[]);
    for path in [&jupyter, &marimo] {
        let (err, text, sc) =
            server.call("notebook_check", json!({"path": path, "format": "json"}));
        assert!(!err, "{text}");
        assert_eq!(sc["style"]["status"], "checked", "{path:?}: {sc}");
        assert_eq!(sc["style"]["checked_cells"], 1, "{path:?}: {sc}");
        assert_eq!(sc["style"]["issue_count"], 1, "{path:?}: {sc}");
        assert_eq!(sc["style"]["issues"][0]["cell"], 0, "{path:?}: {sc}");
    }
    assert_eq!(std::fs::read_to_string(&jupyter).must(), jupyter_before);
    assert_eq!(std::fs::read_to_string(&marimo).must(), marimo_before);
}

#[test]
fn unparsable_cell_reports_style_unavailable_instead_of_clean() {
    let dir = temp_dir("check-style-unavailable");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([{
            "cell_type": "code", "execution_count": null, "id": "broken001",
            "metadata": {}, "outputs": [],
            "source": ["def broken(:\n"]
        }]),
    );
    let before = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["style"]["status"], "unavailable", "{sc}");
    assert_eq!(sc["style"]["checked_cells"], 1, "{sc}");
    assert_eq!(sc["style"]["issue_count"], 0, "{sc}");
    assert_eq!(sc["style"]["unavailable"][0]["cell"], 0, "{sc}");
    assert!(
        !sc["style"]["unavailable"][0]["message"]
            .as_str()
            .must()
            .is_empty(),
        "{sc}"
    );
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);

    let (_, text, _) = server.call("notebook_check", json!({"path": path}));
    assert!(text.contains("style unavailable"), "{text}");
    assert!(
        !text.contains("every code cell is a ruff format fixed point"),
        "{text}"
    );
}

#[test]
fn markdown_only_notebook_reports_no_code_cells() {
    let dir = temp_dir("check-style-markdown-only");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([{
            "cell_type": "markdown", "id": "note0001",
            "metadata": {}, "source": ["# Note\n"]
        }]),
    );
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["style"]["status"], "no_code_cells", "{sc}");
    assert_eq!(sc["style"]["checked_cells"], 0, "{sc}");
    assert_eq!(sc["style"]["issue_count"], 0, "{sc}");
}
