//! `cell_set_source` range guards: an inverted range on an empty cell is
//! refused before anything is written.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

/// An inverted range on an empty cell must fail before any write: `1..=0`
/// is not a full-body range, and the empty body has no line 0 to address.
#[test]
fn inverted_range_on_an_empty_cell_is_refused_without_mutation() {
    let dir = temp_dir("cell-source-inverted-range");
    let mut server = Server::start(BIN, &[]);
    for (name, label) in [("empty.ipynb", "jupyter"), ("empty.py", "marimo")] {
        let path = dir.join(name);
        let (err, text, _) = server.call(
            "notebook_create",
            json!({
                "path": path,
                "cells": [{"cell_type": "code", "source": ""}],
                "format": "json"
            }),
        );
        assert!(!err, "{label} create: {text}");
        let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
        assert!(!err, "{label} read: {text}");
        let cells = sc["cells"].as_array().must();
        let index = cells
            .iter()
            .position(|cell| cell["source"] == "" || cell["line_count"] == 0)
            .unwrap_or(0);
        let revision = sc["revision"].as_str().must().to_owned();
        let before = std::fs::read_to_string(&path).must();

        let (err, text, sc) = server.call(
            "cell_set_source",
            json!({
                "path": path,
                "cell": index,
                "source": "x = 1\n",
                "start_line": 1,
                "end_line": 0,
                "revision": revision,
                "format": "json"
            }),
        );
        assert!(err, "{label}: an inverted range must be refused: {text}");
        assert_eq!(sc["error"], "invalid_input", "{label}: {sc}");
        assert!(
            text.contains("line range 1..0 out of bounds"),
            "{label}: {text}"
        );
        assert!(text.contains("text has 0 lines"), "{label}: {text}");
        assert_eq!(
            std::fs::read_to_string(&path).must(),
            before,
            "{label}: a refused range must not write"
        );
    }
}
