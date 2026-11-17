//! End-to-end batch cell tests over the MCP stdio protocol: multi-cell
//! insert, delete, move and type changes, including the marimo markdown
//! scaffold that shifts indexes. Sibling of tests/tools_cells.rs.

use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// D11, batch type conversion: a marimo `cell_update` that converts several
/// cells to markdown adds the `mo` scaffold once, after the batch, and shifts
/// every reported index with it.
#[test]
fn marimo_batch_type_change_keeps_indexes_after_the_mo_scaffold() {
    let dir = temp_dir("marimo-batch-update");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "a = 1\n"},
            {"cell_type": "code", "source": "b = 2\n"}
        ], "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0, 1], "cell_type": "markdown",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let indices: Vec<Value> = sc["updated"]
        .as_array()
        .must()
        .iter()
        .map(|entry| entry["index"].clone())
        .collect();
    assert_eq!(Value::Array(indices), json!([1, 2]), "{sc}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("import marimo as mo"),
        "{sc}"
    );

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source"], "import marimo as mo", "{sc}");
    assert_eq!(sc["cells"][1]["cell_type"], "markdown", "{sc}");
    assert_eq!(sc["cells"][2]["cell_type"], "markdown", "{sc}");
}

/// P-03: a code cell that ran but stored no outputs still loses its
/// execution count on conversion to markdown, and that drop is reported on
/// its own (`outputs` was already empty, so `outputs_dropped` says nothing).
#[test]
fn type_conversion_reports_a_lone_execution_count_drop() {
    let dir = temp_dir("type-drop-count");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 3, "id": "a", "metadata": {},
                    "outputs": [],
                    "source": ["x = 1\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["updated"][0].get("outputs_dropped").is_none(),
        "no outputs were stored, so no outputs_dropped: {sc}"
    );
    assert_eq!(sc["updated"][0]["execution_count_dropped"], true, "{sc}");
    let warning = sc["warning"].as_str().must();
    assert!(warning.contains("dropped the execution count"), "{sc}");
    assert!(warning.contains("cell 0"), "{sc}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["cell_type"], "markdown", "{sc}");
    // The read view prints a missing count as null; the checker is the
    // authority that the field is gone rather than stored as null on a
    // markdown cell.
    assert!(sc["cells"][0]["execution_count"].is_null(), "{sc}");
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"unexpected-field"), "{codes:?}");
    assert!(!codes.contains(&"execution-count"), "{codes:?}");
}

/// P-04 / Q-05 B: `cell_delete` returns the full payload and `cell_restore`
/// puts the exact Jupyter cell back: source, metadata, outputs, execution
/// count and the original id. A payload whose id is taken gets a fresh id,
/// and the notebook stays free of duplicate ids.
#[test]
fn cell_delete_payload_restores_the_exact_jupyter_cell() {
    let dir = temp_dir("cell-restore");
    let path = dir.join("nb.ipynb");
    let cells = json!([
        {
            "cell_type": "code", "execution_count": 7, "id": "keepcell",
            "metadata": {"tags": ["keep"]},
            "outputs": [{"output_type": "stream", "name": "stdout", "text": ["hi\n"]}],
            "source": ["x = 1\n"]
        },
        {
            "cell_type": "code", "execution_count": null, "id": "other",
            "metadata": {}, "outputs": [], "source": ["y = 2\n"]
        },
        {"cell_type": "markdown", "id": "md", "metadata": {}, "source": ["# title\n"]}
    ]);
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let original_cell = cells[0].clone();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // Delete: the payload carries everything needed to rebuild the cell.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(payload["index"], 0, "{sc}");
    assert_eq!(payload["source"], "x = 1\n", "{sc}");
    assert_eq!(payload["extra"]["id"], "keepcell", "{sc}");
    assert_eq!(payload["extra"]["execution_count"], 7, "{sc}");
    assert_eq!(
        payload["extra"]["metadata"],
        json!({"tags": ["keep"]}),
        "{sc}"
    );
    assert_eq!(payload["extra"]["outputs"][0]["name"], "stdout", "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // Restore the payload verbatim at its recorded index.
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 0, "{sc}");
    assert_eq!(sc["id"], "keepcell", "{sc}");
    assert_eq!(sc["id_reused"], true, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(raw["cells"][0], original_cell, "the cell came back exactly");

    // A payload whose id is taken gets a fresh id, never a duplicate.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    revision = sc["revision"].as_str().must().to_string();
    let mut taken = sc["deleted"][0].clone();
    taken["extra"]["id"] = json!("other");
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": taken, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["id_reused"], false, "{sc}");
    assert_ne!(sc["id"], "other", "{sc}");
    let restored_id = sc["id"].as_str().must().to_string();
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"duplicate-cell-id"), "{codes:?}");
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(sc["cells"][0]["id"], restored_id, "{sc}");
}

/// P-04: the markdown surface of both halves carries the payload and the
/// restore summary with the revision.
#[test]
fn cell_delete_and_restore_render_markdown_payloads() {
    let dir = temp_dir("cell-restore-md");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 2, "id": "manualid",
                    "metadata": {}, "outputs": [], "source": ["value = 41\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("deleted 1 cell(s) (0-based indexes)"),
        "{text}"
    );
    assert!(text.contains("value = 41"), "the source is shown: {text}");
    let revision = revision_of(&text);

    let payload = json!({
        "index": 0,
        "cell_type": "code",
        "source": "value = 41\n",
        "extra": {"id": "manualid", "metadata": {}, "outputs": [], "execution_count": 2}
    });
    let (err, text, _) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("restored cell 0 (0-based, code)"), "{text}");
    assert!(text.contains("id: manualid (reused)"), "{text}");
    assert!(text.contains("revision: b3:"), "{text}");
}

/// P-04: marimo restores an app code or markdown cell from the payload
/// source, and refuses a setup/function/class block whose full text the
/// payload does not carry.
#[test]
fn marimo_cell_restore_rebuilds_app_cells_and_refuses_blocks() {
    let dir = temp_dir("marimo-restore");
    let path = dir.join("app.py");
    std::fs::copy("tests/data/marimo/toplevel.py", &path).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    assert_eq!(sc["cells"][0]["cell_type"], "code", "{sc}");

    // Cell 0 is the setup block: its payload is the body only, so a restore
    // would change its kind. Refuse, and leave the delete in place.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(payload["extra"]["marimo"]["kind"], "setup", "{sc}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("setup block"), "{text}");
    assert!(
        text.contains("cannot") || text.contains("Re-create"),
        "{text}"
    );

    // A plain app cell restores from its source, with a new graph identity.
    let dir = temp_dir("marimo-restore-app");
    let path = dir.join("app.py");
    std::fs::write(
        &path,
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef _():\n    x = 1\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n",
    )
    .must();
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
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
    assert_eq!(sc["cell"], 0, "{sc}");
    assert!(sc["id"].is_null(), "marimo has no ids: {sc}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(
        sc["cells"][0]["source"].as_str().must().contains("x = 1"),
        "{sc}"
    );
}

/// D13: a 9-cell block moves in one call. The block keeps its internal
/// order, the answer names the final range, and one revision covers it.
#[test]
fn cell_move_moves_a_nine_cell_block_in_one_call() {
    let dir = temp_dir("move-block");
    let path = dir.join("nb.ipynb");
    let cells: Vec<Value> = (0..12)
        .map(|index| {
            json!({
                "cell_type": "code", "execution_count": null, "id": format!("c{index}"),
                "metadata": {}, "outputs": [], "source": [format!("cell {index}\n")]
            })
        })
        .collect();
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();

    // Move 1..=9 after cell 11: the remaining cells are 0, 10, 11, so the
    // block lands at 3..=11.
    let (err, text, sc) = server.call(
        "cell_move",
        json!({
            "path": path, "cells": [1, 2, 3, 4, 5, 6, 7, 8, 9], "after_id": "c11",
            "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["count"], 9, "{sc}");
    assert_eq!(sc["range"], json!([3, 11]), "{sc}");
    assert_eq!(sc["cells"], json!([3, 4, 5, 6, 7, 8, 9, 10, 11]), "{sc}");
    assert_eq!(sc["from"], json!([1, 2, 3, 4, 5, 6, 7, 8, 9]), "{sc}");
    let moved_revision = sc["revision"].as_str().must().to_string();
    assert_ne!(moved_revision, revision, "one write, one new revision");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let order: Vec<String> = sc["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| cell["source"].as_str().must().trim().to_string())
        .collect();
    assert_eq!(
        order,
        vec![
            "cell 0", "cell 10", "cell 11", "cell 1", "cell 2", "cell 3", "cell 4", "cell 5",
            "cell 6", "cell 7", "cell 8", "cell 9"
        ],
        "{sc}"
    );

    // A `to` destination is post-removal for a block too: move the first two
    // cells to the end (10 cells remain, so 10 is the append position).
    let (err, text, sc) = server.call(
        "cell_move",
        json!({
            "path": path, "cells": [0, 1], "to": 10, "revision": moved_revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["range"], json!([10, 11]), "{sc}");
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let order: Vec<String> = sc["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| cell["source"].as_str().must().trim().to_string())
        .collect();
    assert_eq!(
        order,
        vec![
            "cell 11", "cell 1", "cell 2", "cell 3", "cell 4", "cell 5", "cell 6", "cell 7",
            "cell 8", "cell 9", "cell 0", "cell 10"
        ],
        "{sc}"
    );
}

/// D14: a downward move can name an anchor instead of computing a
/// post-removal index, a numeric string says how to fix it, and an anchor
/// inside the moved block is refused rather than guessed.
#[test]
fn cell_move_anchors_and_numeric_hints() {
    let dir = temp_dir("move-anchors");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "a\n"},
            {"cell_type": "code", "source": "b\n"},
            {"cell_type": "code", "source": "c\n"},
            {"cell_type": "code", "source": "d\n"}
        ]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    // before_id moves the last cell to the front in one call.
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 3, "before_id": 0, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["to"], 0, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(sc["cells"][0]["source"], "d\n", "{sc}");

    // after_id moves cell 1 down behind cell 3 without an off-by-one.
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 1, "after_id": 3, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["to"], 3, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    // A quoted numeric reference is read as an index when no id or name
    // matches; fresh Jupyter ids are opaque, so this is the common case.
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": "2", "to": 0, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["to"], 0, "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    // An anchor inside the moved block is ambiguous, not silently clamped.
    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "cells": [0, 1, 2], "after_id": 1, "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("one of the moved cells"), "{text}");
}
