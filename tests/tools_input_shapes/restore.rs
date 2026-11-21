//! Restore payload forms and the read-cell refusal.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, raw_cell, read_revision, write_notebook};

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
