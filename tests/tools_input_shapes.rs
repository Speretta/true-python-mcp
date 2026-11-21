//! Wire regressions for the shared JSON-value-or-JSON-string input rule.
//!
//! The accepted form is exactly one: the expected JSON array/object, or a
//! string containing valid JSON of that value. Invalid JSON, a decoded value
//! of the wrong type, floats, booleans, null, and arrays/objects of the wrong
//! shape are refused with the accepted form and one corrected example. The
//! restore payload additionally accepts the `{"deleted":[entry]}` envelope
//! that cell_delete prints, and still refuses a notebook_read cell object.
//!
//! The tests are split by topic under `tools_input_shapes/` so each file stays
//! within the house 500-line cap; the shared fixtures and helpers live here.

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[path = "tools_input_shapes/cells.rs"]
mod cells;
#[path = "tools_input_shapes/metadata.rs"]
mod metadata;
#[path = "tools_input_shapes/refusals.rs"]
mod refusals;
#[path = "tools_input_shapes/restore.rs"]
mod restore;
#[path = "tools_input_shapes/schema.rs"]
mod schema;

fn write_notebook(path: &std::path::Path) {
    std::fs::write(
        path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 3, "id": "first",
                    "metadata": {"tags": ["keep"]},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["one\n"]}],
                    "source": ["a = 1\n"]
                },
                {
                    "cell_type": "code", "execution_count": 7, "id": "restore-me",
                    "metadata": {"tags": ["target"]},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["two\n"]}],
                    "source": ["b = 2\n"]
                },
                {
                    "cell_type": "code", "execution_count": null, "id": "last",
                    "metadata": {}, "outputs": [], "source": ["c = 3\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
}

fn read_revision(server: &mut Server, path: &std::path::Path) -> String {
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

fn raw_cell(path: &std::path::Path, index: usize) -> Value {
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(path).must()).must();
    raw["cells"][index].clone()
}
