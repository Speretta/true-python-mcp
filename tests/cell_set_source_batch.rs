//! `cell_set_source.updates`: one-or-many input, whole-cell replacement,
//! duplicate refusal, the failure modes, dry runs and stale conflicts.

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

fn three_updates() -> Value {
    json!([
        {"cell": 0, "source": "a = 10\n"},
        {"cell": 1, "source": "b = 20\n"},
        {"cell": 2, "source": "c = 30\n"}
    ])
}

#[test]
fn one_update_object_is_one_batch_entry() {
    let dir = temp_dir("source-batch-one");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": {"cell": 0, "source": "x = 9\n"}}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["mode"], "atomic", "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["applied"][0]["cell"], 0, "{sc}");
    assert_eq!(sc["applied"][0]["old_bytes"], 6, "{sc}");
    assert_eq!(sc["applied"][0]["new_bytes"], 6, "{sc}");
    assert_eq!(sc["applied"][0]["no_op"], false, "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert!(std::fs::read_to_string(&path).must().contains("x = 9"));
}

#[test]
fn source_file_supplies_each_entry() {
    let dir = temp_dir("source-batch-file");
    let path = dir.join("nb.ipynb");
    let first = dir.join("first.py");
    let second = dir.join("second.py");
    std::fs::write(&first, "a = 71\n").must();
    std::fs::write(&second, "b = 72\n").must();
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n"]);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "updates": [
            {"cell": 0, "source_file": first},
            {"cell": 1, "source_file": second}
        ]}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"].as_array().must().len(), 2, "{sc}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 71") && raw.contains("b = 72"), "{raw}");
}

#[test]
fn duplicate_cell_targets_are_refused() {
    let dir = temp_dir("source-batch-duplicate");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "updates": [
            {"cell": 0, "source": "a = 2\n"},
            {"cell": -2, "source": "a = 3\n"}
        ]}),
    );
    assert!(err, "duplicate targets must be refused: {text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("listed twice"), "{text}");
    assert_eq!(bytes(&path), before);
}

#[test]
fn atomic_one_invalid_writes_nothing_and_reports_every_failure() {
    let dir = temp_dir("source-batch-atomic");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "updates": [
            {"cell": 0, "source": "a = 10\n"},
            {"cell": 99, "source": "b = 20\n"},
            {"cell": 2, "source_file": dir.join("missing.py")}
        ]}),
    );
    assert!(
        err,
        "nothing written with failures is an error result: {text}"
    );
    assert_eq!(sc["mode"], "atomic", "{sc}");
    assert_eq!(sc["written"], false, "{sc}");
    assert_eq!(sc["applied"], json!([]), "applied means written: {sc}");
    assert_eq!(sc["validated"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["ok"], false, "{sc}");
    assert_eq!(sc["failed"].as_array().must().len(), 2, "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["failed"][1]["index"], 2, "{sc}");
    assert_eq!(bytes(&path), before, "atomic wrote nothing");
}

#[test]
fn atomic_modes_with_a_middle_failure() {
    let dir = temp_dir("source-batch-modes");
    let mut server = Server::start(BIN, &[]);

    // atomic: nothing written, failure at 1, the valid entries were only
    // applied in memory.
    let path = dir.join("atomic.ipynb");
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let before = bytes(&path);
    let updates = json!([
        {"cell": 0, "source": "a = 10\n"},
        {"cell": 99, "source": "b = 20\n"},
        {"cell": 2, "source": "c = 30\n"}
    ]);
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "updates": updates}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["applied"], json!([]), "{sc}");
    assert_eq!(sc["validated"].as_array().must().len(), 2, "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["ok"], false, "{sc}");
    assert_eq!(bytes(&path), before);

    // prefix: writes entry 0 and stops at entry 1.
    let path = dir.join("prefix.ipynb");
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "on_error": "prefix",
               "updates": updates}),
    );
    assert!(!err, "the prefix was written: {text}");
    assert_eq!(sc["written"], true, "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["not_attempted"], json!([2]), "{sc}");
    assert_eq!(sc["ok"], false, "{sc}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 10") && !raw.contains("c = 30"), "{raw}");

    // continue: writes entries 0 and 2.
    let path = dir.join("continue.ipynb");
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "on_error": "continue",
               "updates": updates}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"].as_array().must().len(), 2, "{sc}");
    assert_eq!(sc["validated"], json!([]), "{sc}");
    assert_eq!(sc["failed"][0]["index"], 1, "{sc}");
    assert_eq!(sc["ok"], false, "{sc}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 10") && raw.contains("c = 30"), "{raw}");
}

#[test]
fn an_identical_source_is_a_no_op_success() {
    let dir = temp_dir("source-batch-noop");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": {"cell": 0, "source": "a = 1\n"}}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["applied"], json!([]), "{sc}");
    assert_eq!(sc["validated"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["validated"][0]["no_op"], true, "{sc}");
    assert_eq!(sc["written"], false, "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(bytes(&path), before, "a no-op never writes");
}

#[test]
fn dry_run_writes_nothing_in_every_mode() {
    let dir = temp_dir("source-batch-dry");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let before = bytes(&path);
    let updates = json!([
        {"cell": 0, "source": "a = 10\n"},
        {"cell": 99, "source": "b = 20\n"},
        {"cell": 2, "source": "c = 30\n"}
    ]);
    for mode in ["atomic", "prefix", "continue"] {
        let (err, text, sc) = server.call(
            "cell_set_source",
            json!({"path": path, "revision": revision, "format": "json", "on_error": mode,
                   "dry_run": true, "updates": updates}),
        );
        assert!(
            err,
            "{mode}: a dry run with a failure is an error result: {text}"
        );
        assert_eq!(sc["mode"], mode, "{sc}");
        assert_eq!(sc["dry_run"], true, "{sc}");
        assert_eq!(sc["written"], false, "{sc}");
        assert_eq!(sc["applied"], json!([]), "{sc}");
        assert!(!sc["validated"].as_array().must().is_empty(), "{sc}");
        assert_eq!(bytes(&path), before, "{mode} dry run wrote nothing");
    }

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "dry_run": true,
               "updates": three_updates()}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["dry_run"], true, "{sc}");
    assert_eq!(sc["applied"], json!([]), "{sc}");
    assert_eq!(sc["validated"].as_array().must().len(), 3, "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert_eq!(bytes(&path), before);
}

#[test]
fn stale_revision_conflicts_in_every_mode() {
    let dir = temp_dir("source-batch-stale");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n"]);
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": base, "format": "json",
               "updates": {"cell": 0, "source": "a = 2\n"}}),
    );
    assert!(!err, "{text}");
    let before = bytes(&path);
    for mode in ["atomic", "prefix", "continue"] {
        let (err, text, sc) = server.call(
            "cell_set_source",
            json!({"path": path, "revision": base, "format": "json", "on_error": mode,
                   "updates": {"cell": 0, "source": "a = 3\n"}}),
        );
        assert!(err, "{mode}: a stale batch must conflict: {text}");
        assert_eq!(sc["error"], "conflict", "{mode}: {sc}");
        assert_eq!(bytes(&path), before, "{mode}: nothing was written");
    }
}

#[test]
fn the_batch_form_rejects_the_single_cell_arguments() {
    let dir = temp_dir("source-batch-forms");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n"]);

    for extra in [
        json!({"restore_initial": true}),
        json!({"start_line": 1, "end_line": 1}),
        json!({"cell": 0, "source": "a = 2\n"}),
    ] {
        let mut args = json!({"path": path, "revision": revision,
                              "updates": {"cell": 0, "source": "a = 2\n"}});
        if let Value::Object(map) = &extra {
            for (key, value) in map {
                args[key] = value.clone();
            }
        }
        let (err, text, _) = server.call("cell_set_source", args);
        assert!(err, "{extra} must be refused with updates: {text}");
    }

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "updates": []}),
    );
    assert!(err, "{text}");
    assert!(text.contains("must not be empty"), "{text}");
}

#[test]
fn entry_source_and_source_file_are_exclusive() {
    let dir = temp_dir("source-batch-entry");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n"]);

    for entry in [
        json!({"cell": 0, "source": "a = 2\n", "source_file": dir.join("x.py")}),
        json!({"cell": 0}),
    ] {
        let (err, text, sc) = server.call(
            "cell_set_source",
            json!({"path": path, "revision": revision, "format": "json",
                   "updates": [entry]}),
        );
        assert!(err, "{entry} must be refused: {text}");
        assert_eq!(sc["failed"][0]["error"], "invalid_input", "{sc}");
    }
}

/// The single-cell form always writes; batch-only options are refused.
#[test]
fn single_form_rejects_batch_options() {
    let dir = temp_dir("source-batch-options-single");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n"]);
    let before = bytes(&path);

    for (dry_run, on_error) in [(true, Value::Null), (false, json!("atomic"))] {
        let mut args = json!({"path": path, "revision": revision, "format": "json",
                              "cell": 0, "source": "a = 2\n"});
        if dry_run {
            args["dry_run"] = json!(true);
        }
        if !on_error.is_null() {
            args["on_error"] = on_error;
        }
        let (err, text, _) = server.call("cell_set_source", args);
        assert!(
            err,
            "single cell_set_source must refuse batch options: {text}"
        );
        assert!(text.contains("apply to the batch form"), "{text}");
        assert_eq!(bytes(&path), before);
    }

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "restore_initial": true,
               "dry_run": true}),
    );
    assert!(err, "{text}");
    assert!(text.contains("apply to the batch form"), "{text}");
    assert_eq!(bytes(&path), before);
}

/// A written batch keeps no-op entries in `applied`, marks them, and counts
/// them in the summary while the changed entry is written.
#[test]
fn mixed_no_op_and_change_is_explicit() {
    let dir = temp_dir("source-batch-noop-mixed");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n"]);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "updates": [
            {"cell": 0, "source": "a = 1\n"},
            {"cell": 1, "source": "b = 3\n"}
        ]}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["written"], true, "{sc}");
    assert_eq!(sc["applied"].as_array().must().len(), 2, "{sc}");
    assert_eq!(sc["applied"][0]["no_op"], true, "{sc}");
    assert_eq!(sc["applied"][1]["no_op"], false, "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    let summary = sc["summary"].as_str().must();
    assert!(summary.contains("no-op: 1"), "{summary}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 1") && raw.contains("b = 3"), "{raw}");
}

/// The schema and runtime agree on null: exactly one non-null source form.
#[test]
fn null_source_follows_the_one_of_rule() {
    let dir = temp_dir("source-batch-null");
    let path = dir.join("nb.ipynb");
    let source_file = dir.join("replacement.py");
    std::fs::write(&source_file, "a = 2\n").must();
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["a = 1\n"]);
    let before = bytes(&path);

    // A null-only source is not a source.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": [{"cell": 0, "source": null}]}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["failed"][0]["error"], "invalid_input", "{sc}");
    assert_eq!(bytes(&path), before);

    // Null source plus a source_file is the file branch only.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": [{"cell": 0, "source": null, "source_file": source_file}]}),
    );
    assert!(!err, "the file branch must accept a null source: {text}");
    assert_eq!(sc["written"], true, "{sc}");
    assert!(std::fs::read_to_string(&path).must().contains("a = 2"));

    // Both non-null is two sources and is refused.
    let revision = revision_now(&mut server, &path);
    let before = bytes(&path);
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": [{"cell": 0, "source": "a = 3\n", "source_file": source_file}]}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["failed"][0]["error"], "invalid_input", "{sc}");
    assert_eq!(bytes(&path), before);

    // Neither is refused too.
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json",
               "updates": [{"cell": 0}]}),
    );
    assert!(err, "{text}");
    assert_eq!(bytes(&path), before);
}
