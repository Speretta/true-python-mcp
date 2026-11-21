//! Regression pins for the input forms the tool descriptions promise: an
//! index, line or destination may be an integer or a decimal string, the move
//! bounds error states the post-removal range, and a misspelled create field
//! is refused instead of silently creating an empty notebook.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::json;

fn create_four_cells(server: &mut Server, path: &std::path::Path) -> String {
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "format": "json", "cells": [
            {"cell_type": "code", "source": "a = 1\n"},
            {"cell_type": "code", "source": "b = 2\n"},
            {"cell_type": "code", "source": "c = 3\n"},
            {"cell_type": "code", "source": "d = 4\n"}
        ]}),
    );
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

/// A quoted number reaches every index-shaped field exactly like the integer:
/// the read window, the insert position, the move destination, the line range
/// and the restore index.
#[test]
fn decimal_strings_reach_every_index_field() {
    let dir = temp_dir("arg-strings");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    create_four_cells(&mut server, &path);

    // read window: start "1", limit "2" -> cells 1..3
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "start": "1", "limit": "2", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["range"], json!([1, 3]), "{sc}");
    assert_eq!(sc["cells"].as_array().must().len(), 2, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    // insert position: index "2"
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "index": "2", "cell_type": "code", "source": "e = 5\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["first_index"], 2, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    // move: from "4" (the last of five cells) to "0"
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": "4", "to": "0", "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["from"], json!([4]), "{sc}");
    assert_eq!(sc["to"], 0, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    // line range: start_line "1", end_line "1"
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "first = 0\n",
               "start_line": "1", "end_line": "1", "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "first = 0\n", "{sc}");

    // search window: start "0", limit "1"
    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "query": "=", "start": "0", "limit": "1",
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["hits"].as_array().must().len(), 1, "{sc}");

    // output cap: output_limit "10"
    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "full", "output_limit": "10"}),
    );
    assert!(!err, "{text}");
}

/// The restore payload's recorded index and the top-level insertion index
/// both accept a decimal string, so a quoted delete payload restores instead
/// of failing as "not a cell_delete entry".
#[test]
fn quoted_restore_indexes_are_accepted() {
    let dir = temp_dir("arg-restore");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_four_cells(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let mut deleted = sc["deleted"][0].clone();
    deleted["index"] = json!("1");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": deleted, "index": "1", "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert_eq!(sc["id_reused"], true, "{sc}");
}

/// A value that is not an index says what shape is accepted and keeps the
/// file untouched; a post-removal destination error names the valid range and
/// the pre-move length that explains the model's common off-by-one.
#[test]
fn invalid_index_values_and_move_bounds_are_actionable() {
    let dir = temp_dir("arg-invalid");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_four_cells(&mut server, &path);

    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "index": "two", "cell_type": "code", "source": "x\n",
               "revision": revision}),
    );
    assert!(err, "a non-numeric string must be refused");
    assert!(text.contains("non-negative integer"), "{text}");
    assert!(text.contains("decimal string"), "{text}");
    assert!(text.contains("\"two\""), "{text}");

    let (err, text, _) = server.call("notebook_read", json!({"path": path, "start": "-1"}));
    assert!(err, "a negative start must be refused");
    assert!(text.contains("non-negative integer"), "{text}");

    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": "1.5", "revision": revision}),
    );
    assert!(err, "a float string must be refused");
    assert!(text.contains("decimal string"), "{text}");

    // Four cells, one moved: post-removal length 3, so the pre-removal `4`
    // is out of bounds. The error names both facts.
    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 4, "revision": revision}),
    );
    assert!(err, "a pre-removal end index must be refused");
    assert!(text.contains("0..=3"), "{text}");
    assert!(text.contains("before the move"), "{text}");

    // Nothing was written by any refused call.
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 4, "{sc}");
}

/// A create call with a root-level `cell_type`/`source` or a misspelled cell
/// object used to succeed and write an empty notebook. It is now refused by
/// name, and the target file is never created.
#[test]
fn create_rejects_misplaced_cell_fields() {
    let dir = temp_dir("arg-create");
    let mut server = Server::start(BIN, &[]);

    let top_level = dir.join("top.ipynb");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": top_level, "cell_type": "code", "source": "x = 1\n"}),
    );
    assert!(err, "a root-level source must be refused");
    assert!(text.contains("unknown field"), "{text}");
    assert!(text.contains("source"), "{text}");
    assert!(!top_level.exists(), "a refused create writes nothing");

    let typo = dir.join("typo.ipynb");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": typo, "cells": [{"cell_type": "code", "content": "x = 1\n"}]}),
    );
    assert!(err, "a misspelled cell field must be refused");
    assert!(text.contains("unknown field"), "{text}");
    assert!(text.contains("content"), "{text}");
    assert!(!typo.exists(), "a refused create writes nothing");

    // notebook_read no longer silently ignores a `query` it never declared.
    let valid = dir.join("valid.ipynb");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": valid, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let (err, text, _) = server.call("notebook_read", json!({"path": valid, "query": "x"}));
    assert!(err, "notebook_read has no query parameter");
    assert!(text.contains("unknown field"), "{text}");
    assert!(text.contains("query"), "{text}");
}

/// The schema advertises the same union the runtime accepts, so a validating
/// client does not see a lie in either direction.
#[test]
fn create_and_read_schemas_reject_undeclared_fields() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    for name in ["notebook_create", "notebook_read"] {
        let tool = tools["tools"]
            .as_array()
            .must()
            .iter()
            .find(|tool| tool["name"] == name)
            .must();
        assert_eq!(
            tool["inputSchema"]["additionalProperties"], false,
            "{name} rejects fields it does not declare: {tool}"
        );
    }
    let create = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "notebook_create")
        .must();
    let serialized = serde_json::to_string(create).must();
    assert_eq!(
        serialized.matches("\"additionalProperties\":false").count(),
        2,
        "notebook_create and its NewCell both reject undeclared fields: {create}"
    );
}
