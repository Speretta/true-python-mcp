//! `cell_set_source(restore_initial=true)`: exact first-read bytes, stable
//! identity matching, and the honest refusals.

use serde_json::json;
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn source_of(path: &std::path::Path, index: usize) -> String {
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).must()).must();
    raw["cells"][index]["source"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            raw["cells"][index]["source"].as_array().map(|lines| {
                lines
                    .iter()
                    .map(|line| line.as_str().unwrap_or(""))
                    .collect::<String>()
            })
        })
        .must()
}

#[test]
fn restore_initial_returns_the_exact_first_read_bytes() {
    let dir = temp_dir("restore-initial");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let initial = "test_size = 0.2\n# holdout split\n";
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": initial},
            {"cell_type": "code", "source": "other = 1\n"}
        ]}),
    );
    assert!(!err, "{text}");
    let mut revision = revision_of(&text);
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    // Tune the value and rewrite the comment, then restore.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0,
               "source": "test_size = 0.25\n# holdout split, tuned\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["restored"], true, "{text}");
    assert_eq!(sc["restored_from"], "initial", "{text}");
    assert_eq!(sc["matched_by"], "id", "{text}");
    assert_eq!(sc["exact_bytes"], true, "{text}");
    assert_eq!(sc["source"], initial, "{text}");
    assert_eq!(sc["new_bytes"], initial.len(), "{text}");
    assert_eq!(sc["trailing_newline_after"], true, "{text}");
    assert_eq!(source_of(&path, 0), initial);
    let revision = sc["revision"].as_str().must().to_string();

    // A second restore is a no-op with the same revision.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["restored"], false, "{text}");
    assert_eq!(sc["revision"], revision, "{text}");
}

#[test]
fn restore_initial_needs_a_read_and_rejects_a_source_argument() {
    let dir = temp_dir("restore-initial-refusals");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true, "revision": revision}),
    );
    assert!(err, "no baseline must be refused: {text}");
    assert!(text.contains("no initial snapshot"), "{text}");

    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true, "source": "x = 2\n",
               "revision": revision}),
    );
    assert!(err, "restore_initial with source must be refused: {text}");
    assert!(text.contains("do not pass source"), "{text}");
}

#[test]
fn a_cell_added_after_the_first_read_has_no_initial_source() {
    let dir = temp_dir("restore-initial-added");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let mut revision = revision_of(&text);
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "index": 1, "cell_type": "code", "source": "new = 2\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 1, "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(
        err,
        "a cell added after the first read has no baseline: {text}"
    );
    assert!(text.contains("no matching cell"), "{text}");
}

#[test]
fn restore_initial_preserves_crlf_line_endings() {
    let dir = temp_dir("restore-initial-crlf");
    let path = dir.join("nb.ipynb");
    let initial = "x = 1\r\n# keep\r\n";
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {"cell_type": "code", "execution_count": null, "id": "crlf",
                 "metadata": {}, "outputs": [], "source": initial}
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][0]["eol"], "crlf", "{text}");
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 2\n# keep\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["exact_bytes"], true, "{text}");
    assert_eq!(sc["source"], initial, "{text}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][0]["eol"], "crlf", "{text}");
    assert_eq!(read["cells"][0]["source"], initial, "{text}");
}

#[test]
fn an_id_less_notebook_restores_by_index_and_says_so() {
    let dir = temp_dir("restore-initial-noids");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {"cell_type": "code", "metadata": {}, "outputs": [], "source": ["x = 1\n"]},
                {"cell_type": "code", "metadata": {}, "outputs": [], "source": ["y = 2\n"]}
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 4
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = read["revision"].as_str().must().to_string();
    // No ids on either side: the index fallback is the only match.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_by"], "index", "{text}");
    assert_eq!(sc["restored"], false, "{text}");
}
