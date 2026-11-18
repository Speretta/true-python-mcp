//! Restore payload strictness and idempotency over the MCP stdio protocol.
//!
//! A `notebook_read` cell object has the same top-level shape as a
//! `cell_delete` entry but keeps id/metadata/outputs at the top level; it must
//! be refused without touching the file. Restoring the same payload twice must
//! insert one cell and report the second call as a no-op.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// One canonical two-cell notebook: a code cell with stored outputs and an id,
/// plus a second code cell whose id is used by the conflict test.
fn write_notebook(path: &std::path::Path) -> Value {
    let cell = json!({
        "cell_type": "code", "execution_count": 7, "id": "keepcell",
        "metadata": {"tags": ["keep"]},
        "outputs": [{"output_type": "stream", "name": "stdout", "text": ["hi\n"]}],
        "source": ["x = 1\n"]
    });
    std::fs::write(
        path,
        serde_json::to_string(&json!({
            "cells": [
                cell,
                {
                    "cell_type": "code", "execution_count": null, "id": "other",
                    "metadata": {}, "outputs": [], "source": ["y = 2\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    cell
}

/// A payload copied from `notebook_read` is refused: the top-level id,
/// execution_count, outputs, line_count and name are named, the answer says
/// where the right payload comes from, and the file bytes never change.
#[test]
fn notebook_read_cell_shape_is_refused_and_leaves_the_file_untouched() {
    let dir = temp_dir("restore-read-shape");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let read_cell = sc["cells"][0].clone();
    assert_eq!(read_cell["id"], "keepcell", "{read_cell}");
    assert_eq!(read_cell["line_count"], 1, "{read_cell}");
    let before = std::fs::read(&path).must();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": read_cell, "revision": revision, "format": "json"}),
    );
    assert!(err, "a notebook_read cell is not a restore payload: {text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    for field in [
        "`id`",
        "`execution_count`",
        "`outputs`",
        "`line_count`",
        "`name`",
    ] {
        assert!(text.contains(field), "the answer must name {field}: {text}");
    }
    assert!(text.contains("cell_delete"), "{text}");
    assert!(text.contains("format=\"json\""), "{text}");
    assert_eq!(
        std::fs::read(&path).must(),
        before,
        "the file must not change"
    );

    // The refused call consumed no revision: the same token still changes the
    // notebook, so the error did not lock the caller out.
    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision}),
    );
    assert!(!err, "{text}");
}

/// An unknown field inside the `cell` payload is a typo, not something to
/// ignore: it is refused by name and the file stays exactly as it was.
#[test]
fn an_unknown_restore_payload_field_is_refused() {
    let dir = temp_dir("restore-unknown-field");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (_, _, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    let mut payload = sc["deleted"][0].clone();
    payload["mystery"] = json!(true);
    let revision = sc["revision"].as_str().must().to_string();
    let before = std::fs::read(&path).must();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("`mystery`"), "{text}");
    assert_eq!(
        std::fs::read(&path).must(),
        before,
        "the file must not change"
    );
}

/// The same payload restored twice adds exactly one cell. The second call is a
/// no-op: it reports already_present, keeps the revision, and does not rewrite
/// a byte. A payload whose id belongs to a different cell still inserts a copy
/// with a fresh id, and says which id was taken.
#[test]
fn a_second_restore_of_the_same_payload_is_a_reported_no_op() {
    let dir = temp_dir("restore-idempotent");
    let path = dir.join("nb.ipynb");
    let original = write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    assert_eq!(sc["id"], "keepcell", "{sc}");
    assert_eq!(sc["id_reused"], true, "{sc}");
    let first_revision = sc["revision"].as_str().must().to_string();
    let after_first = std::fs::read(&path).must();
    let raw: Value = serde_json::from_slice(&after_first).must();
    assert_eq!(raw["cells"].as_array().must().len(), 2, "{raw}");
    assert_eq!(
        raw["cells"][0], original,
        "the restored cell is the original"
    );

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], true, "{sc}");
    assert_eq!(sc["cell"], 0, "{sc}");
    assert_eq!(sc["id"], "keepcell", "{sc}");
    assert_eq!(
        sc["revision"], first_revision,
        "the revision must not change"
    );
    assert!(
        sc["summary"].as_str().must().contains("is already present"),
        "{sc}"
    );
    assert_eq!(
        std::fs::read(&path).must(),
        after_first,
        "the second call must not write"
    );

    // A different cell already holds the payload's id: the restore keeps the
    // current behavior (a copy under a fresh id) and names the taken id.
    let mut taken = payload;
    taken["extra"]["id"] = json!("other");
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": taken, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    assert_eq!(sc["id_reused"], false, "{sc}");
    assert_eq!(sc["taken_id"], "other", "{sc}");
    assert_ne!(sc["id"], "other", "{sc}");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let ids: Vec<&str> = raw["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| cell["id"].as_str().must())
        .collect();
    assert_eq!(ids.len(), 3, "a differing cell is still restored: {raw}");
    assert_eq!(
        ids.iter().filter(|id| **id == "other").count(),
        1,
        "the taken id stays unique: {ids:?}"
    );
}
