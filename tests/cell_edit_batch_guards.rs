//! Batch guard rails: form exclusivity, single-form option refusal, the
//! write-only format note, and one-or-many creation/formatting.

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

#[test]
fn exactly_one_form_is_required() {
    let dir = temp_dir("edit-batch-forms");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n"]);

    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision,
               "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "edits": [{"cell": 0, "old_string": "x = 1", "new_string": "x = 2"}]}),
    );
    assert!(err, "{text}");
    assert!(text.contains("exactly one form"), "{text}");

    let (err, text, _) = server.call("cell_edit", json!({"path": path, "revision": revision}));
    assert!(err, "{text}");
    assert!(
        text.contains("provide cell, old_string and new_string"),
        "{text}"
    );

    // A top-level replace_all belongs on the batch entry, not the call.
    let before = bytes(&path);
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "replace_all": true,
               "edits": [{"cell": 0, "old_string": "x = 1", "new_string": "x = 2"}]}),
    );
    assert!(err, "{text}");
    assert!(text.contains("replace_all is per entry"), "{text}");
    assert_eq!(bytes(&path), before);
}

/// The single forms always write; batch-only options are refused instead of
/// being silently ignored.
#[test]
fn single_forms_reject_batch_options() {
    let dir = temp_dir("batch-options-single");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n"]);
    let before = bytes(&path);

    for (dry_run, on_error) in [(true, Value::Null), (false, json!("atomic"))] {
        let mut args = json!({"path": path, "revision": revision, "format": "json",
                              "cell": 0, "old_string": "x = 1", "new_string": "x = 2"});
        if dry_run {
            args["dry_run"] = json!(true);
        }
        if !on_error.is_null() {
            args["on_error"] = on_error;
        }
        let (err, text, _) = server.call("cell_edit", args);
        assert!(err, "single cell_edit must refuse batch options: {text}");
        assert!(text.contains("apply to the batch form"), "{text}");
        assert_eq!(bytes(&path), before);
    }

    for (dry_run, on_error) in [(true, Value::Null), (false, json!("atomic"))] {
        let mut args = json!({"path": path, "revision": revision, "format": "json",
                              "cell": 0, "source": "x = 2\n"});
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

    // restore_initial is a single-form path and rejects them too.
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "restore_initial": true,
               "on_error": "atomic"}),
    );
    assert!(err, "{text}");
    assert!(text.contains("apply to the batch form"), "{text}");
    assert!(text.contains("Omit on_error and dry_run"), "{text}");
    assert!(!text.contains("pass updates"), "{text}");
    assert_eq!(bytes(&path), before);

    // An explicit dry_run=false is the ordinary single form and still writes.
    let revision = revision_now(&mut server, &path);
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "dry_run": false,
               "cell": 0, "old_string": "x = 1", "new_string": "x = 2"}),
    );
    assert!(!err, "{text}");
    assert!(std::fs::read_to_string(&path).must().contains("x = 2"));

    let revision = revision_now(&mut server, &path);
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "revision": revision, "format": "json", "dry_run": false,
               "cell": 0, "source": "x = 3\n"}),
    );
    assert!(!err, "{text}");
    assert!(std::fs::read_to_string(&path).must().contains("x = 3"));
}

/// The format note is attached only to a real write; a dry run or an atomic
/// failure validates in memory and stays quiet.
#[test]
fn format_note_is_attached_only_to_a_write() {
    let dir = temp_dir("batch-format-note");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);

    // Dry run: no note even though the edit would leave an unformatted cell.
    let revision = create_notebook(&mut server, &path, &["x=1\n"]);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "dry_run": true,
               "edits": [{"cell": 0, "old_string": "x=1", "new_string": "x=  1"}]}),
    );
    assert!(!err, "{text}");
    assert!(sc.get("format_hint").is_none(), "{sc}");
    let (_, markdown, _) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "dry_run": true,
               "edits": [{"cell": 0, "old_string": "x=1", "new_string": "x=  1"}]}),
    );
    assert!(!markdown.contains("format note"), "{markdown}");

    // Atomic failure: the prefix is only in memory, so no note.
    let revision = revision_now(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json", "on_error": "atomic",
        "edits": [
            {"cell": 0, "old_string": "x=1", "new_string": "x=  1"},
            {"cell": 9, "old_string": "nope", "new_string": "x"}
        ]}),
    );
    assert!(err, "{text}");
    assert!(sc.get("format_hint").is_none(), "{sc}");

    // A real write carries the note.
    let revision = revision_now(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "revision": revision, "format": "json",
               "edits": [{"cell": 0, "old_string": "x=1", "new_string": "x=  1"}]}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["format_hint"]["cells"]
            .as_array()
            .must()
            .contains(&json!(0)),
        "{sc}"
    );
}

/// `notebook_create.cells` and `ruff_format.cells` accept one item too.
#[test]
fn notebook_create_and_ruff_format_accept_one_item() {
    let dir = temp_dir("cells-create-format-one");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "format": "json",
               "cells": {"cell_type": "code", "source": "x=1\n"}}),
    );
    assert!(!err, "one cell object must create a notebook: {text}");
    assert_eq!(sc["cell_count"], 1, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "revision": revision, "format": "json", "check": true,
               "cells": 0}),
    );
    assert!(!err, "one cell reference must select one cell: {text}");
    assert_eq!(sc["cells"].as_array().must().len(), 1, "{sc}");
}

/// The schema and the runtime agree: a single `{}` is not a valid entry.
#[test]
fn missing_entry_fields_are_rejected_at_runtime() {
    let dir = temp_dir("batch-empty-entry");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path, &["x = 1\n"]);

    for (tool, args) in [
        (
            "cell_edit",
            json!({"path": path, "revision": revision, "edits": {}}),
        ),
        (
            "cell_set_source",
            json!({"path": path, "revision": revision, "updates": {}}),
        ),
        (
            "cell_insert",
            json!({"path": path, "revision": revision, "cells": {}}),
        ),
    ] {
        let (err, text, _) = server.call(tool, args);
        assert!(err, "{tool} must reject an empty entry: {text}");
        assert!(
            text.contains("missing field") || text.contains("required"),
            "{tool}: {text}"
        );
    }

    let created = dir.join("empty.ipynb");
    let (err, text, _) = server.call("notebook_create", json!({"path": created, "cells": {}}));
    assert!(err, "notebook_create must reject an empty cell: {text}");
    assert!(!created.exists(), "a refused create writes nothing");
}
