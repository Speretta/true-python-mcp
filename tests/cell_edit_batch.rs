//! `cell_edit.edits`: one-or-many input, the three failure modes, dry runs,
//! stale conflicts, and the one-or-many `cells` fields of the cell tools.

use std::path::Path;

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn create_notebook(server: &mut Server, path: &Path, sources: &[&str]) -> String {
    let cells: Vec<Value> = sources
        .iter()
        .map(|source| json!({"cell_type": "code", "source": source}))
        .collect();
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": cells, "format": "json"}),
    );
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

fn revision_now(server: &mut Server, path: &Path) -> String {
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).must()
}

fn edit_args(path: &Path, revision: &str) -> Value {
    json!({"path": path, "revision": revision, "format": "json"})
}

fn three_entries() -> Value {
    json!([
        {"cell": 0, "old_string": "a = 1", "new_string": "a = 10"},
        {"cell": 1, "old_string": "nope", "new_string": "b = 20"},
        {"cell": 2, "old_string": "c = 3", "new_string": "c = 30"}
    ])
}

#[test]
fn one_edit_object_is_one_batch_entry() {
    let dir = temp_dir("edit-batch-one");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json",
               "edits": {"cell": 0, "old_string": "x = 1", "new_string": "x = 2"}}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["mode"], "continue", "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["applied"][0]["index"], 0, "{sc}");
    assert_eq!(sc["applied"][0]["cell"], 0, "{sc}");
    assert_eq!(sc["failed"], json!([]), "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert_eq!(sc["dry_run"], false, "{sc}");

    let revision = revision_now(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json",
               "edits": [{"cell": 0, "old_string": "x = 2", "new_string": "x = 3"}]}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
    assert!(std::fs::read_to_string(&path).must().contains("x = 3"));
}

#[test]
fn atomic_middle_failure_writes_nothing() {
    let dir = temp_dir("edit-batch-atomic");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let before = bytes(&path);

    let mut args = edit_args(&path, &revision);
    args["on_error"] = json!("atomic");
    args["edits"] = three_entries();
    let (err, text, sc) = server.call("cell_edit", args);
    assert!(
        err,
        "nothing applied and a failure is an error result: {text}"
    );
    assert_eq!(sc["mode"], "atomic", "{sc}");
    assert_eq!(sc["written"], false, "{sc}");
    assert_eq!(sc["applied"], json!([]), "applied means written: {sc}");
    assert_eq!(sc["validated"][0]["index"], 0, "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["failed"][0]["error"], "anchor_not_found", "{sc}");
    assert_eq!(sc["not_attempted"], json!([2]), "{sc}");
    assert_eq!(sc["ok"], false, "{sc}");
    assert_eq!(bytes(&path), before, "atomic wrote nothing");
}

#[test]
fn prefix_middle_failure_writes_the_successful_prefix() {
    let dir = temp_dir("edit-batch-prefix");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);

    let mut args = edit_args(&path, &revision);
    args["on_error"] = json!("prefix");
    args["edits"] = three_entries();
    let (err, text, sc) = server.call("cell_edit", args);
    assert!(
        !err,
        "the prefix was written, so this is a partial success: {text}"
    );
    assert_eq!(sc["mode"], "prefix", "{sc}");
    assert_eq!(sc["written"], true, "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["not_attempted"], json!([2]), "{sc}");
    assert_eq!(sc["ok"], false, "a partial batch is not ok: {sc}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 10"), "{raw}");
    assert!(!raw.contains("b = 20") && !raw.contains("c = 30"), "{raw}");
}

#[test]
fn continue_writes_every_valid_entry() {
    let dir = temp_dir("edit-batch-continue");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);

    let mut args = edit_args(&path, &revision);
    args["edits"] = three_entries();
    let (err, text, sc) = server.call("cell_edit", args);
    assert!(!err, "{text}");
    assert_eq!(sc["mode"], "continue", "{sc}");
    assert_eq!(sc["written"], true, "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 2, "{sc}");
    assert_eq!(sc["applied"][0]["index"], 0, "{sc}");
    assert_eq!(sc["applied"][1]["index"], 2, "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["not_attempted"], json!([]), "{sc}");
    assert_eq!(
        sc["ok"], false,
        "a failed entry keeps the batch not ok: {sc}"
    );
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 10") && raw.contains("c = 30"), "{raw}");
    assert!(
        raw.contains("b = 2"),
        "the failed entry was not applied: {raw}"
    );
}

#[test]
fn replace_all_and_repeated_cells_apply_in_array_order() {
    let dir = temp_dir("edit-batch-order");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\nx = 1\n"]);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "edits": [
            {"cell": 0, "old_string": "x = 1", "new_string": "x = 2", "replace_all": true},
            {"cell": 0, "old_string": "x = 2\nx = 2", "new_string": "x = 3\nx = 3"}
        ]}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"].as_array().must().len(), 2, "{sc}");
    assert_eq!(
        std::fs::read_to_string(&path)
            .must()
            .matches("x = 3")
            .count(),
        2,
        "{sc}"
    );
}

#[test]
fn an_exact_revision_missing_anchor_is_not_already_applied() {
    let dir = temp_dir("edit-batch-missing");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 2\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "edits": [
            {"cell": 0, "old_string": "x = 1", "new_string": "x = 2"}
        ]}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["failed"][0]["error"], "anchor_not_found", "{sc}");
    assert_eq!(sc["failed"][0]["index"], 0, "{sc}");
    assert!(text.contains("batch entry 0"), "{text}");
    assert!(text.contains("in-memory batch state"), "{text}");
    assert!(text.contains("top-level written"), "{text}");
    assert!(text.contains("same revision can repeat"), "{text}");
    assert!(
        !text.contains("the file is still at the revision"),
        "{text}"
    );
    assert_eq!(bytes(&path), before);
}

#[test]
fn identical_old_and_new_is_invalid_input() {
    let dir = temp_dir("edit-batch-identical");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n"]);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "edits": [
            {"cell": 0, "old_string": "x = 1", "new_string": "x = 1"}
        ]}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["failed"][0]["error"], "invalid_input", "{sc}");
}

#[test]
fn dry_run_writes_nothing_in_every_mode() {
    let dir = temp_dir("edit-batch-dry");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let before = bytes(&path);
    for mode in ["atomic", "prefix", "continue"] {
        let mut args = edit_args(&path, &revision);
        args["on_error"] = json!(mode);
        args["dry_run"] = json!(true);
        args["edits"] = three_entries();
        let (err, text, sc) = server.call("cell_edit", args);
        assert!(
            err,
            "{mode}: a dry run with a failure is an error result: {text}"
        );
        assert_eq!(sc["mode"], mode, "{sc}");
        assert_eq!(sc["dry_run"], true, "{sc}");
        assert_eq!(sc["written"], false, "{sc}");
        assert_eq!(sc["applied"], json!([]), "a dry run writes nothing: {sc}");
        assert!(
            !sc["validated"].as_array().must().is_empty(),
            "{mode}: valid entries are reported as validated: {sc}"
        );
        assert_eq!(sc["ok"], false, "{mode}: a failure keeps ok false: {sc}");
        assert_eq!(bytes(&path), before, "{mode} dry run wrote nothing");
    }

    // An all-valid dry run is a success and still writes nothing.
    let mut args = edit_args(&path, &revision);
    args["dry_run"] = json!(true);
    args["edits"] = json!([{"cell": 0, "old_string": "a = 1", "new_string": "a = 2"}]);
    let (err, text, sc) = server.call("cell_edit", args);
    assert!(!err, "{text}");
    assert_eq!(sc["dry_run"], true, "{sc}");
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(sc["applied"], json!([]), "{sc}");
    assert_eq!(sc["validated"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert_eq!(bytes(&path), before);

    // `dry_run` is not an on_error value.
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "on_error": "dry_run",
               "edits": [{"cell": 0, "old_string": "a = 1", "new_string": "a = 2"}]}),
    );
    assert!(err, "on_error=dry_run must be refused: {text}");
}

#[test]
fn stale_revision_conflicts_in_every_mode() {
    let dir = temp_dir("edit-batch-stale");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n"]);
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": base, "format": "json",
               "edits": [{"cell": 1, "old_string": "b = 2", "new_string": "b = 3"}]}),
    );
    assert!(!err, "{text}");
    let before = bytes(&path);
    for mode in ["atomic", "prefix", "continue"] {
        let (err, text, sc) = server.call(
            "cell_edit",
            json!({"path": path, "revision": base, "format": "json", "on_error": mode,
                   "edits": [{"cell": 0, "old_string": "a = 1", "new_string": "a = 2"}]}),
        );
        assert!(err, "{mode}: a stale batch must conflict: {text}");
        assert_eq!(sc["error"], "conflict", "{mode}: {sc}");
        assert_eq!(bytes(&path), before, "{mode}: nothing was written");
    }
}

/// The `cells` fields accept one reference, one cell object, or an array, and
/// a bare id string is one reference (not malformed JSON).
#[test]
fn cells_fields_accept_one_or_many() {
    let dir = temp_dir("cells-one-or-many");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let mut revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "revision": revision, "format": "json", "cells": 0,
               "clear_outputs": true}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"].as_array().must().len(), 1, "{sc}");
    revision = revision_now(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "revision": revision, "format": "json",
               "cells": {"cell_type": "code", "source": "d = 4\n"}}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["inserted"].as_array().must().len(), 1, "{sc}");
    revision = revision_now(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "revision": revision, "format": "json", "cells": 3, "to": 0}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["from"], json!([3]), "{sc}");
    revision = revision_now(&mut server, &path);

    // A bare Jupyter id is a name-shaped reference, not a JSON document.
    let raw = std::fs::read_to_string(&path).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    let id = parsed["cells"][1]["id"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "revision": revision, "format": "json", "cells": id}),
    );
    assert!(!err, "a bare id must be one reference: {text}");
    assert_eq!(sc["deleted"].as_array().must().len(), 1, "{sc}");

    // The JSON-string array form still works.
    let revision = revision_now(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "revision": revision, "format": "json", "cells": "[0]"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["deleted"].as_array().must().len(), 1, "{sc}");
}

/// One JSON string containing the whole `edits` array still decodes.
#[test]
fn stringified_edit_array_is_accepted() {
    let dir = temp_dir("edit-batch-string");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n"]);

    let encoded = json!([{"cell": 0, "old_string": "x = 1", "new_string": "x = 2"}]).to_string();
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "edits": encoded}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
}

/// A partial write is not "the file was not changed": prefix and continue
/// report the write at the top level, and the failing entry says only that
/// the anchor missed the in-memory batch state.
#[test]
fn partial_write_anchor_error_does_not_claim_no_file_change() {
    let dir = temp_dir("edit-batch-partial-anchor");
    let mut server = Server::start(BIN, &[]);
    for mode in ["prefix", "continue"] {
        let path = dir.join(format!("{mode}.ipynb"));
        let revision = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
        let (err, text, sc) = server.call(
            "cell_edit",
            json!({"path": path, "revision": revision, "format": "json", "on_error": mode,
            "edits": [
                {"cell": 0, "old_string": "x = 1", "new_string": "x = 2"},
                {"cell": 1, "old_string": "x = 1", "new_string": "y = 3"}
            ]}),
        );
        assert!(!err, "{mode}: the first entry was written: {text}");
        assert_eq!(sc["written"], true, "{mode}: {sc}");
        assert_eq!(sc["applied"].as_array().must().len(), 1, "{mode}: {sc}");
        assert_eq!(sc["failed"][0]["index"], 1, "{mode}: {sc}");
        assert!(!text.contains("file was not changed"), "{mode}: {text}");
        assert!(text.contains("in-memory batch state"), "{mode}: {text}");
        assert!(text.contains("written"), "{mode}: {text}");
        assert!(text.contains("applied"), "{mode}: {text}");
        assert!(
            std::fs::read_to_string(&path).must().contains("x = 2"),
            "{mode}: the first entry landed"
        );
    }
}
