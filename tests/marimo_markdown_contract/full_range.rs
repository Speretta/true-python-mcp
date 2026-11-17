//! Full-range and partial-range `cell_set_source` semantics, compiled into
//! the `marimo_markdown_contract` integration test binary.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, marimo_file};

#[test]
fn full_range_set_source_is_a_whole_cell_replacement() {
    let dir = temp_dir("marimo-markdown-full-range");
    let mut server = Server::start(BIN, &[]);

    // One-line markdown cell.
    let one = dir.join("one.py");
    std::fs::write(&one, marimo_file("    Start")).must();
    let (err, text, sc) = server.call("notebook_read", json!({"path": one, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": one, "cell": 1, "source": "mo.md(\"# Updated\")",
            "start_line": 1, "end_line": 1, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "# Updated", "{sc}");
    let written = std::fs::read_to_string(&one).must();
    assert_eq!(written.matches("mo.md(").count(), 1, "{written}");
    assert!(!written.contains("mo.md(r\"\"\"\n    mo.md("), "{written}");

    // Multi-line markdown cell: the whole logical body is the range.
    let multi = dir.join("multi.py");
    std::fs::write(&multi, marimo_file("    line one\n    line two")).must();
    let (err, text, sc) = server.call("notebook_read", json!({"path": multi, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": multi, "cell": 1, "source": "mo.md(\"# Two\\n\\nbody\")",
            "start_line": 1, "end_line": 2, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "# Two\n\nbody", "{sc}");
    let written = std::fs::read_to_string(&multi).must();
    assert_eq!(written.matches("mo.md(").count(), 1, "{written}");
}

/// A full-range wrapper with interpolated values still cannot become static
/// Markdown, and the refusal names the code-cell route.
#[test]
fn full_range_set_source_refuses_an_interpolated_wrapper() {
    let dir = temp_dir("marimo-markdown-full-range-refuse");
    let path = dir.join("app.py");
    std::fs::write(&path, marimo_file("    line one\n    line two")).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();
    let before = std::fs::read_to_string(&path).must();

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({
            "path": path, "cell": 1, "source": "mo.md(f\"Total: {total}\")",
            "start_line": 1, "end_line": 2, "revision": revision, "format": "json"
        }),
    );
    assert!(err, "{text}");
    assert!(text.contains("raw Markdown"), "{text}");
    assert!(text.contains("code cell"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);
}

/// A partial range stays a literal patch: a pasted wrapper is stored as
/// written, and notebook_check calls out the double wrap.
#[test]
fn partial_range_set_source_keeps_a_wrapper_literal() {
    let dir = temp_dir("marimo-markdown-partial-range");
    let path = dir.join("app.py");
    std::fs::write(
        &path,
        marimo_file("    line one\n    line two\n    line three"),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({
            "path": path, "cell": 1, "source": "mo.md(f\"Total: {total}\")",
            "start_line": 1, "end_line": 1, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let source = sc["cells"][1]["source"].as_str().must();
    assert!(source.contains("mo.md(f\"Total: {total}\")"), "{source}");

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"double-wrapped-markdown"), "{codes:?}");
}

/// A full-range replacement of a code cell stores code: the markdown wrapper
/// normalization applies only to markdown cells.
#[test]
fn full_range_set_source_on_a_code_cell_keeps_the_code() {
    let dir = temp_dir("marimo-code-full-range");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [{"cell_type": "code", "source": "total = 6\n"}],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();

    let source = "mo.md(f\"Total: {total}\")";
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": path, "cell": 0, "source": source,
            "start_line": 1, "end_line": 1, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], source, "{sc}");
    let written = std::fs::read_to_string(&path).must();
    assert!(written.contains(source), "{written}");
}

/// The whole-cell path writes the supplied bytes: a trailing newline is kept
/// or absent exactly as sent, and the answer states which.
#[test]
fn full_range_set_source_keeps_the_trailing_newline_contract() {
    let dir = temp_dir("marimo-markdown-trailing-newline");
    let path = dir.join("app.py");
    std::fs::write(&path, marimo_file("    Start")).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": path, "cell": 1, "source": "no trailing newline",
            "start_line": 1, "end_line": 1, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "no trailing newline", "{sc}");
    assert_eq!(sc["trailing_newline_after"], false, "{sc}");
    revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": path, "cell": 1, "source": "with trailing newline\n",
            "start_line": 1, "end_line": 1, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "with trailing newline\n", "{sc}");
    assert_eq!(sc["trailing_newline_after"], true, "{sc}");
    assert_eq!(sc["trailing_newline_changed"], true, "{sc}");
}
