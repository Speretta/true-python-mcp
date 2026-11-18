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
}

/// The payload's id belongs to a different cell: the first restore inserts one
/// copy under a fresh id and names the taken id, and repeating it finds that
/// copy by its stored form. One cell is added in total, and the no-op names
/// both the taken id and the copy's index.
#[test]
fn a_taken_id_retry_finds_the_copy_the_first_restore_inserted() {
    let dir = temp_dir("restore-taken-id");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let mut payload = sc["deleted"][0].clone();
    let revision = sc["revision"].as_str().must().to_string();
    // The deleted id now belongs to the other cell.
    payload["extra"]["id"] = json!("other");

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    assert_eq!(sc["id_reused"], false, "{sc}");
    assert_eq!(sc["taken_id"], "other", "{sc}");
    let fresh = sc["id"].as_str().must().to_string();
    assert_ne!(fresh, "other", "a fresh id must not collide: {sc}");
    assert_eq!(sc["idempotent"], true, "{sc}");
    let first_revision = sc["revision"].as_str().must().to_string();
    let after_first = std::fs::read(&path).must();
    let raw: Value = serde_json::from_slice(&after_first).must();
    let ids: Vec<&str> = raw["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| cell["id"].as_str().must())
        .collect();
    assert_eq!(
        ids,
        [fresh.as_str(), "other"],
        "one copy at the recorded index: {raw}"
    );

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "a retry must not add a copy: {text}");
    assert_eq!(sc["already_present"], true, "{sc}");
    assert_eq!(sc["cell"], 0, "the copy keeps its index: {sc}");
    assert_eq!(sc["id"], fresh, "the no-op names the copy's id: {sc}");
    assert_eq!(
        sc["taken_id"], "other",
        "the no-op names the taken id: {sc}"
    );
    assert_eq!(
        sc["revision"], first_revision,
        "the revision must not change"
    );
    let warning = sc["summary"].as_str().must();
    assert!(warning.contains("is already present"), "{sc}");
    assert_eq!(
        std::fs::read(&path).must(),
        after_first,
        "the retry must not write"
    );
    let raw: Value = serde_json::from_slice(&std::fs::read(&path).must()).must();
    assert_eq!(
        raw["cells"].as_array().must().len(),
        2,
        "exactly one cell was added in total: {raw}"
    );
}

/// A payload without `extra` is the minimal cell_delete entry: it restores a
/// code cell with empty outputs and metadata, mints an id on nbformat 4.5, and
/// says that a retry cannot be recognized, so a second call adds a copy.
#[test]
fn a_partial_payload_restores_empty_extras_and_warns_on_a_retry() {
    let dir = temp_dir("restore-partial-payload");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let partial = json!({"cell_type": "code", "source": "print(1)"});

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": partial, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    assert_eq!(sc["dropped_fields"], json!([]), "{sc}");
    assert_eq!(sc["taken_id"], Value::Null, "{sc}");
    assert_eq!(
        sc["idempotent"], false,
        "a payload without an id cannot be matched: {sc}"
    );
    let warning = sc["warning"].as_str().must();
    assert!(warning.contains("inserts a second copy"), "{sc}");
    let fresh = sc["id"].as_str().must().to_string();
    assert_ne!(fresh, "keepcell", "nbformat 4.5 mints a fresh id: {sc}");
    let first_revision = sc["revision"].as_str().must().to_string();
    let raw: Value = serde_json::from_slice(&std::fs::read(&path).must()).must();
    let cell = &raw["cells"][0];
    assert_eq!(cell["id"], fresh, "{raw}");
    assert_eq!(cell["source"], json!(["print(1)"]), "{raw}");
    assert_eq!(cell["outputs"], json!([]), "{raw}");
    assert_eq!(cell["metadata"], json!({}), "{raw}");
    assert_eq!(cell["execution_count"], Value::Null, "{raw}");

    // The warning is the contract: the same payload again is a second copy,
    // because the payload carries no id a repeat could match.
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": partial, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    assert_eq!(sc["idempotent"], false, "{sc}");
    let raw: Value = serde_json::from_slice(&std::fs::read(&path).must()).must();
    assert_eq!(
        raw["cells"].as_array().must().len(),
        4,
        "the documented duplicate, not a silent surprise: {raw}"
    );
}

/// nbformat 4.4 has no cell ids at all, so a retried restore has nothing to
/// match: the answer says so in JSON and in the markdown line, and the second
/// call is the duplicate the warning promised.
#[test]
fn an_id_less_nbformat_44_restore_warns_instead_of_claiming_idempotency() {
    let dir = temp_dir("restore-no-ids");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [{
                "cell_type": "code", "execution_count": null, "metadata": {},
                "outputs": [], "source": ["x = 1\n"]
            }],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 4
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert!(
        payload["extra"].get("id").is_none(),
        "a 4.4 payload carries no id: {payload}"
    );
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["id"], Value::Null, "4.4 stores no ids: {sc}");
    assert_eq!(sc["idempotent"], false, "{sc}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("inserts a second copy"),
        "{sc}"
    );
    let first_revision = sc["revision"].as_str().must().to_string();

    // The markdown answer carries the same caveat as a line.
    let (err, text, _) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": first_revision}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("warning: a repeat of this restore inserts a second copy"),
        "{text}"
    );
    let raw: Value = serde_json::from_slice(&std::fs::read(&path).must()).must();
    assert_eq!(
        raw["cells"].as_array().must().len(),
        2,
        "the retry is the documented duplicate: {raw}"
    );
}

/// A marimo anonymous cell has no name and therefore no identity a repeat can
/// match: the restore succeeds with the caveat, and a retry adds a copy.
#[test]
fn an_anonymous_marimo_restore_warns_about_a_repeat() {
    let dir = temp_dir("restore-anonymous-marimo");
    let path = dir.join("anon.py");
    std::fs::write(
        &path,
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n\
         @app.cell\ndef _():\n    print(1)\n    return\n\n\n\
         if __name__ == \"__main__\":\n    app.run()\n",
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert!(
        payload["extra"]["marimo"].get("name").is_none(),
        "an anonymous cell carries no name: {payload}"
    );
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["idempotent"], false, "{sc}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("inserts a second copy"),
        "{sc}"
    );
    let first_revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_present"], false, "{sc}");
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(
        sc["cells"].as_array().must().len(),
        2,
        "the retry is the documented duplicate: {sc}"
    );
}
