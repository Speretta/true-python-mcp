//! Wire regressions for the shared JSON-value-or-JSON-string input rule.
//!
//! The accepted form is exactly one: the expected JSON array/object, or a
//! string containing valid JSON of that value. Invalid JSON, a decoded value
//! of the wrong type, floats, booleans, null, and arrays/objects of the wrong
//! shape are refused with the accepted form and one corrected example. The
//! restore payload additionally accepts the `{"deleted":[entry]}` envelope
//! that cell_delete prints, and still refuses a notebook_read cell object.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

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

#[test]
fn cells_accept_a_json_string_in_every_array_field() {
    let dir = temp_dir("input-shapes-cells-accepted");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);

    // notebook_create: the whole initial array as JSON text.
    let created = json!([
        {"cell_type": "code", "source": "a = 1\n"},
        {"cell_type": "code", "source": "b = 2\n"}
    ])
    .to_string();
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": created, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 2, "{sc}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // cell_insert: a batch array as JSON text.
    let batch = json!([{"cell_type": "code", "source": "c = 3\n"}]).to_string();
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "cells": batch, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["inserted"].as_array().must().len(), 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_move: a block of references as JSON text. After the two-cell
    // block is removed, one cell remains, so destination 1 appends.
    let block = json!([0, 1]).to_string();
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "cells": block, "to": 1, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["from"], json!([0, 1]), "{sc}");
    assert_eq!(sc["to"], 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_update: the target array as JSON text.
    let targets = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": targets, "clear_outputs": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"].as_array().must().len(), 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_delete: the reference array as JSON text.
    let deleted = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": deleted, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["deleted"].as_array().must().len(), 1, "{sc}");

    // ruff_format: the selected-cells array as JSON text.
    let selected = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": selected, "check": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cells"].as_array().must().len(), 1, "{sc}");
}

#[test]
fn metadata_accepts_a_json_string_and_keeps_the_previous_value() {
    let dir = temp_dir("input-shapes-metadata-accepted");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let metadata = json!({"tags": ["a"], "collapsed": false}).to_string();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": metadata,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["updated"][0]["previous_metadata"],
        json!({"tags": ["target"]}),
        "{sc}"
    );
    assert_eq!(
        raw_cell(&path, 1)["metadata"],
        json!({"tags": ["a"], "collapsed": false}),
        "the string decoded to the same object"
    );
}

#[test]
fn metadata_null_is_absent_and_the_schema_says_so() {
    let dir = temp_dir("input-shapes-metadata-null");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    // Explicit null is a second spelling of omission, matching the schema's
    // `default: null` and its `null` type. With another property it changes
    // nothing except that property, exactly like omission.
    let revision = read_revision(&mut server, &path);
    let before_metadata = raw_cell(&path, 1)["metadata"].clone();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "clear_outputs": true, "metadata": null,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["outputs_cleared"], true, "{sc}");
    assert!(
        sc["updated"][0].get("previous_metadata").is_none(),
        "null must not replace metadata: {sc}"
    );
    assert_eq!(
        raw_cell(&path, 1)["metadata"],
        before_metadata,
        "null left metadata unchanged"
    );
    assert_eq!(raw_cell(&path, 1)["outputs"], json!([]));

    // Null alone is the same as omission: no property was supplied. Both
    // fail with the semantic "provide at least one" message, not a type
    // error.
    let revision = read_revision(&mut server, &path);
    for args in [
        json!({"path": path, "cells": [1], "metadata": null, "revision": revision}),
        json!({"path": path, "cells": [1], "revision": revision}),
    ] {
        let (err, text, _) = server.call("cell_update", args);
        assert!(err, "{text}");
        assert!(
            text.contains("provide at least one of cell_type, metadata, clear_outputs, name"),
            "{text}"
        );
    }

    // The expected object form still replaces metadata.
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": {"tags": ["object"]},
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["updated"][0]["previous_metadata"], before_metadata,
        "{sc}"
    );
    assert_eq!(raw_cell(&path, 1)["metadata"], json!({"tags": ["object"]}));

    // The JSON-string form still replaces metadata.
    let revision = read_revision(&mut server, &path);
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": "{\"tags\": [\"string\"]}",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(raw_cell(&path, 1)["metadata"], json!({"tags": ["string"]}));

    // Invalid values are refused, including a string that only spells null.
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read_to_string(&path).must();
    for argument in [
        json!("[1]"),
        json!("[]"),
        json!([]),
        json!(1.5),
        json!(true),
        json!("null"),
        json!("{bad"),
    ] {
        let (err, text, _) = server.call(
            "cell_update",
            json!({"path": path, "cells": [1], "metadata": argument, "revision": revision}),
        );
        assert!(err, "metadata={argument} must be refused: {text}");
        assert!(text.contains("`metadata` must be a JSON object"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }

    // The advertised schema and the runtime agree on all five forms.
    let tools = server.tools();
    let metadata = &tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_update")
        .must()["inputSchema"]["properties"]["metadata"];
    assert_eq!(
        metadata["type"],
        json!(["object", "string", "null"]),
        "the null form is advertised: {metadata}"
    );
    assert_eq!(
        metadata["default"],
        json!(null),
        "the default is the accepted null form: {metadata}"
    );
    assert_eq!(metadata["additionalProperties"], true, "{metadata}");
}

#[test]
fn stringified_cells_and_metadata_refuse_wrong_shapes_without_writing() {
    let dir = temp_dir("input-shapes-refused");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read_to_string(&path).must();

    // The decoded value, not the string form, decides the shape.
    for argument in [
        json!("[0,"),
        json!("{}"),
        json!("[0.5]"),
        json!("[true]"),
        json!("[null]"),
        json!("\"[0]\""),
        json!({"index": 0}),
        json!([0.5]),
        json!([true]),
        json!([null]),
        json!(true),
        json!(null),
    ] {
        let (err, text, _) = server.call(
            "cell_move",
            json!({"path": path, "cells": argument, "to": 0, "revision": revision}),
        );
        assert!(err, "cells={argument} must be refused: {text}");
        assert!(text.contains("`cells` must be a JSON array"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }

    for argument in [
        json!("[1]"),
        json!("[]"),
        json!([]),
        json!(1.5),
        json!(true),
        json!("{bad"),
    ] {
        let (err, text, _) = server.call(
            "cell_update",
            json!({"path": path, "cells": [0], "metadata": argument, "revision": revision}),
        );
        assert!(err, "metadata={argument} must be refused: {text}");
        assert!(text.contains("`metadata` must be a JSON object"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }
}

#[test]
fn restore_accepts_a_string_and_the_deleted_envelope_with_identity_intact() {
    let dir = temp_dir("input-shapes-restore-accepted");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(payload["extra"]["id"], "restore-me", "{payload}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // A JSON string containing the entry: the shape the model sends.
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": serde_json::to_string(&payload).must(),
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert_eq!(sc["id_reused"], true, "{sc}");
    assert_eq!(sc["already_present"], false, "{sc}");
    let restored = raw_cell(&path, 1);
    assert_eq!(restored["id"], "restore-me", "{restored}");
    assert_eq!(restored["source"], json!(["b = 2\n"]), "{restored}");
    assert_eq!(
        restored["metadata"],
        json!({"tags": ["target"]}),
        "{restored}"
    );
    assert_eq!(restored["execution_count"], 7, "{restored}");
    assert_eq!(
        restored["outputs"][0]["text"],
        json!(["two\n"]),
        "outputs survive the string payload"
    );
    revision = sc["revision"].as_str().must().to_string();

    // The `{"deleted":[entry]}` envelope that cell_delete prints.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    revision = sc["revision"].as_str().must().to_string();
    let envelope = json!({"deleted": [payload]});
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": envelope, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["id_reused"], true, "{sc}");
    let restored = raw_cell(&path, 1);
    assert_eq!(restored["id"], "restore-me", "{restored}");
    assert_eq!(
        restored["outputs"][0]["text"],
        json!(["two\n"]),
        "outputs survive the object envelope"
    );
    revision = sc["revision"].as_str().must().to_string();

    // The envelope as JSON text, the shape a model copying the markdown
    // fenced block might send.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    revision = sc["revision"].as_str().must().to_string();
    let envelope = json!({"deleted": [payload]}).to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": envelope, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["id_reused"], true, "{sc}");
    assert_eq!(
        raw_cell(&path, 1)["outputs"][0]["text"],
        json!(["two\n"]),
        "outputs survive the string envelope"
    );
}

#[test]
fn restore_still_refuses_read_cells_and_malformed_payloads_without_writing() {
    let dir = temp_dir("input-shapes-restore-refused");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = read["revision"].as_str().must().to_string();
    let read_cell = read["cells"][1].clone();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    let revision = sc["revision"].as_str().must().to_string();
    let before = std::fs::read_to_string(&path).must();

    // A notebook_read cell object (or the same object as a string) exposes
    // id/outputs at the top level; accepting it would lose them.
    for cell in [
        read_cell.clone(),
        json!(serde_json::to_string(&read_cell).must()),
    ] {
        let (err, text, _) = server.call(
            "cell_restore",
            json!({"path": path, "cell": cell, "revision": revision}),
        );
        assert!(err, "{text}");
        assert!(text.contains("unknown field(s)"), "{text}");
        assert!(text.contains("notebook_read cell object"), "{text}");
        assert!(text.contains("Example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }

    for cell in [
        json!("{not json"),
        json!([payload.clone()]),
        json!({"deleted": []}),
        json!({"deleted": [payload.clone(), payload.clone()]}),
        json!({"deleted": payload.clone(), "note": "extra"}),
        json!(null),
    ] {
        let (err, text, _) = server.call(
            "cell_restore",
            json!({"path": path, "cell": cell, "revision": revision}),
        );
        assert!(err, "cell={cell} must be refused: {text}");
        assert!(
            text.contains("one entry of the `deleted` array")
                || text.contains("not a cell_delete entry object"),
            "{text}"
        );
        assert!(text.contains("Nothing was written"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }
}

#[test]
fn schemas_advertise_the_string_forms_and_keep_the_restore_entry_strict() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let find = |name: &str| {
        tools["tools"]
            .as_array()
            .must()
            .iter()
            .find(|tool| tool["name"] == name)
            .must()
            .clone()
    };

    for (tool, field) in [
        ("cell_insert", "cells"),
        ("cell_delete", "cells"),
        ("cell_move", "cells"),
        ("cell_update", "cells"),
        ("ruff_format", "cells"),
    ] {
        let properties = &find(tool)["inputSchema"]["properties"];
        assert_eq!(
            properties[field]["type"],
            json!(["array", "string"]),
            "{tool}.{field} advertises both accepted forms"
        );
    }
    assert_eq!(
        find("notebook_create")["inputSchema"]["properties"]["cells"]["type"],
        json!(["array", "string"])
    );
    assert_eq!(
        find("cell_update")["inputSchema"]["properties"]["metadata"]["type"],
        json!(["object", "string", "null"])
    );
    assert_eq!(
        find("cell_update")["inputSchema"]["properties"]["metadata"]["default"],
        json!(null)
    );

    let restore = find("cell_restore");
    let cell = &restore["inputSchema"]["properties"]["cell"];
    let alternatives = cell["anyOf"].as_array().must();
    assert!(
        alternatives.iter().any(|schema| schema["type"] == "string"),
        "the string form is advertised: {cell}"
    );
    let reference = alternatives
        .iter()
        .find_map(|schema| schema["$ref"].as_str())
        .must();
    let definition = reference.rsplit('/').next().must();
    let entry = &restore["inputSchema"]["$defs"][definition];
    assert_eq!(entry["additionalProperties"], false, "{entry}");
    assert_eq!(
        entry["properties"].as_object().must().len(),
        4,
        "exactly the cell_delete entry fields: {entry}"
    );
    for name in ["index", "cell_type", "source", "extra"] {
        assert!(
            entry["properties"].get(name).is_some(),
            "missing {name}: {entry}"
        );
    }
    let envelope = alternatives
        .iter()
        .find(|schema| schema["required"] == json!(["deleted"]))
        .must();
    assert_eq!(
        envelope["properties"]["deleted"]["maxItems"], 1,
        "the envelope advertises exactly one entry: {envelope}"
    );
}
