//! End-to-end cell mutation tests over the MCP stdio protocol: source
//! replacement, move validation, output clearing, and addressing by id,
//! name and signed index. Sibling of tests/tools_cells.rs.

use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// cell_move error paths and cell_clear_outputs shapes over the wire: an
/// out-of-range `from`/`to` is a caller error (no write), and clearing a
/// single cell reports its index in `cleared_cells`, as does clearing all of
/// a notebook whose cells already have no outputs.
#[test]
fn cell_move_errors_and_clear_outputs_shape() {
    let dir = temp_dir("cellmove");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "a = 1\n"},
            {"cell_type": "code", "source": "b = 2\n"},
            {"cell_type": "code", "source": "c = 3\n"}
        ]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    // An out-of-range `from` is a caller error, not a write.
    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "from": 3, "to": 0, "revision": revision}),
    );
    assert!(err, "out-of-range from must be rejected");
    assert!(text.contains("cell index 3 out of bounds"), "{text}");

    // `to == len` (the destination is interpreted after removal) is out of
    // bounds too.
    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 3, "revision": revision}),
    );
    assert!(err, "out-of-range to must be rejected");
    assert!(text.contains("destination index 3 out of bounds"), "{text}");

    // cell_clear_outputs single-cell path reports the cleared index in JSON.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"clear_outputs": true,"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["index"], 1);
    assert_eq!(sc["updated"][0]["outputs_cleared"], true);
    let revision = sc["revision"].as_str().must().to_string();

    // Clearing a notebook whose cells already have no outputs is a no-op that
    // still reports every code cell's index.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"clear_outputs": true,"path": path, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let indices: Vec<Value> = sc["updated"]
        .as_array()
        .must()
        .iter()
        .map(|entry| entry["index"].clone())
        .collect();
    assert_eq!(Value::Array(indices), json!([0, 1, 2]));
}

/// Cells are addressed by index (negative counts from the end), Jupyter id
/// or marimo name — a stable reference survives reordering, and a file
/// whose cells carry neither says so instead of guessing.
#[test]
fn cells_are_addressed_by_id_name_and_signed_index() {
    let dir = temp_dir("cell-refs");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "a = 1\n"},
            {"cell_type": "code", "source": "b = 2\n"},
            {"cell_type": "code", "source": "c = 3\n"},
        ]}),
    );
    assert!(!err, "{text}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let id = read["cells"][2]["id"].as_str().must().to_string();
    let mut revision = read["revision"].as_str().must().to_string();

    // By id: convert the last cell to markdown.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [id], "cell_type": "markdown",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["index"], 2);
    revision = sc["revision"].as_str().must().to_string();

    // By negative index: -1 is the same cell, back to code.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [-1], "cell_type": "code",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["index"], 2);
    revision = sc["revision"].as_str().must().to_string();

    // An unknown name is an error naming what was looked for.
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "nope", "old_string": "a", "new_string": "a",
               "revision": revision}),
    );
    assert!(err && text.contains("no cell with id or name"), "{text}");

    // marimo: named cells resolve by name, like ids.
    let (err, text, read) = server.call(
        "notebook_read",
        json!({"path": "tests/data/marimo/toplevel.py", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(read["cells"][2]["name"], "addition", "{read}");
    let revision = read["revision"].as_str().must().to_string();
    // A named, editable cell resolves by name (the read-only @app.function
    // blocks are named too — addressing finds them; editing still refuses).
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": "tests/data/marimo/toplevel.py",
               "cells": ["cell_with_ref_and_def"],
               "cell_type": "code", "revision": revision}),
    );
    assert!(!err, "{text}");
}

/// Batch insert and batch delete: one call adds several cells in order, one
/// call removes several (all references resolve before any removal, so the
/// caller's indexes mean the same notebook). Duplicates are refused.
#[test]
fn batches_insert_and_delete_several_cells_at_once() {
    let dir = temp_dir("cell-batch");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "keep = 1\n"},
            {"cell_type": "code", "source": "drop_a = 1\n"},
            {"cell_type": "code", "source": "drop_b = 2\n"},
        ]}),
    );
    assert!(!err, "{text}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = read["revision"].as_str().must().to_string();

    // One call: a markdown header followed by its code cell.
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "index": 0, "cells": [
            {"cell_type": "markdown", "source": "# Section\n"},
            {"cell_type": "code", "source": "section = True\n"},
        ], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        Value::Array(sc["inserted"].as_array().must().clone()),
        json!([
            {"index": 0, "cell_type": "markdown"}, {"index": 1, "cell_type": "code"}
        ])
    );
    revision = sc["revision"].as_str().must().to_string();

    // One call: delete both drop cells together (original indexes).
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [3, 4], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["deleted"].as_array().must().len(), 2);
    revision = sc["revision"].as_str().must().to_string();

    // Listing a cell twice is an error, not a double delete.
    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1, 1], "revision": revision}),
    );
    assert!(err && text.contains("listed twice"), "{text}");
}

/// cell_update applies every requested property in one pass: type,
/// metadata and cleared outputs together, echoing what it replaced.
#[test]
fn cell_update_changes_properties_in_one_call() {
    let dir = temp_dir("cell-update");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = read["revision"].as_str().must().to_string();

    // All three properties in one call.
    let tags = json!({"tags": ["parameters"]});
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown", "metadata": tags,
               "clear_outputs": true, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let entry = &sc["updated"][0];
    assert_eq!(entry["cell_type"], "markdown");
    assert_eq!(entry["previous_type"], "code");
    assert_eq!(entry["previous_metadata"], json!({}));
    assert_eq!(entry["outputs_cleared"], true);
    revision = sc["revision"].as_str().must().to_string();

    // Type and metadata changes must name their cells; only clearing
    // outputs may target every code cell implicitly.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cell_type": "code", "revision": revision}),
    );
    assert!(err && text.contains("cells is required"), "{text}");
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "clear_outputs": true, "revision": revision}),
    );
    assert!(!err, "{text}");
}

/// D10: the move and delete affordances are part of the tool contract a model
/// reads before choosing. Move preserves the cell; insert starts a fresh cell;
/// delete is permanent but returns a restore payload.
#[test]
fn cell_tool_descriptions_separate_move_insert_and_delete() {
    let mut server = Server::start(BIN, &[]);
    let descriptions = server.tool_descriptions();

    let insert = &descriptions["cell_insert"];
    assert!(insert.contains("cell_move"), "{insert}");
    assert!(insert.contains("FRESH cell"), "{insert}");
    assert!(insert.contains("0-based"), "{insert}");

    let move_ = &descriptions["cell_move"];
    assert!(move_.contains("preserving the cell object"), "{move_}");
    assert!(move_.contains("id, source, outputs"), "{move_}");
    assert!(move_.contains("0-based"), "{move_}");
    assert!(move_.contains("AFTER removing"), "{move_}");

    let delete = &descriptions["cell_delete"];
    assert!(delete.contains("permanently"), "{delete}");
    assert!(delete.contains("restore payload"), "{delete}");
    assert!(delete.contains("cell_restore"), "{delete}");
    assert!(delete.contains("cell_move"), "{delete}");

    let duplicate = &descriptions["cell_duplicate"];
    assert!(duplicate.contains("new identity"), "{duplicate}");
    assert!(duplicate.contains("NOT copied by default"), "{duplicate}");
    assert!(duplicate.contains("0-based"), "{duplicate}");
}

/// D10: cell_move moves the Cell struct, so id, outputs, execution_count,
/// metadata and attachments survive. This is the property the E2 delete plus
/// insert workflow lost.
#[test]
fn cell_move_preserves_the_cell_object() {
    let dir = temp_dir("move-preserves");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 7, "id": "keep-me", "metadata": {"tags": ["x"]},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["out\n"]}],
                    "source": ["answer = 42\n"]
                },
                {"cell_type": "markdown", "id": "b", "metadata": {}, "source": ["# title\n"]}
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
        "cell_move",
        json!({"path": path, "from": 0, "to": 1, "revision": revision}),
    );
    assert!(!err, "{text}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["cell_type"], "code", "{sc}");
    assert_eq!(sc["cells"][1]["id"], "keep-me", "{sc}");
    assert_eq!(sc["cells"][1]["execution_count"], 7, "{sc}");
    assert_eq!(sc["cells"][1]["source"], "answer = 42\n", "{sc}");

    // The read view summarizes outputs; the file itself must still carry the
    // full cell object (id, outputs, execution_count, metadata, source).
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let moved = &raw["cells"][1];
    assert_eq!(moved["id"], "keep-me", "{raw}");
    assert_eq!(moved["execution_count"], 7, "{raw}");
    assert_eq!(moved["metadata"], json!({"tags": ["x"]}), "{raw}");
    assert_eq!(moved["outputs"][0]["text"], json!(["out\n"]), "{raw}");
    assert_eq!(moved["source"], json!(["answer = 42\n"]), "{raw}");
}

/// D10: cell_delete answers with the deleted source and format extras, so the
/// exact cell can be restored without a re-read. The markdown answer also
/// carries the deleted body.
#[test]
fn cell_delete_returns_a_restore_payload() {
    let dir = temp_dir("delete-payload");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "restore_me = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let id = sc["cells"][0]["id"].as_str().must().to_string();
    let mut revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "metadata": {"tags": ["saved"]},
               "revision": revision}),
    );
    assert!(!err, "{text}");
    revision = revision_of(&text);

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let deleted = &sc["deleted"][0];
    assert_eq!(deleted["source"], "restore_me = 1\n", "{sc}");
    assert_eq!(deleted["cell_type"], "code", "{sc}");
    assert_eq!(deleted["extra"]["id"], id, "{sc}");
    assert_eq!(
        deleted["extra"]["metadata"],
        json!({"tags": ["saved"]}),
        "{sc}"
    );
    assert!(
        sc["summary"].as_str().must().contains("0-based"),
        "the summary names the index convention: {sc}"
    );

    // Restore from the answer alone: insert the source, then put the metadata
    // back. A real restore cannot resurrect the old id (ids are unique), but
    // every editable field is present in the payload.
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": deleted["cell_type"],
               "source": deleted["source"], "revision": revision}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "metadata": deleted["extra"]["metadata"],
               "revision": revision}),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(
        sc["cells"][0]["source"], "restore_me = 1\n",
        "source restored: {sc}"
    );
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(
        raw["cells"][0]["metadata"],
        json!({"tags": ["saved"]}),
        "{raw}"
    );
}

/// D11: a batch insert into a marimo file without `mo` must not shift its own
/// indexes. The scaffold is inserted after the whole batch; the returned
/// indexes and the final order both name the inserted cells.
#[test]
fn marimo_batch_insert_keeps_indexes_after_the_mo_scaffold() {
    let dir = temp_dir("marimo-batch-insert");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}],
               "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "index": 0, "cells": [
            {"cell_type": "markdown", "source": "# Title\n"},
            {"cell_type": "code", "source": "section = True\n"}
        ], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["first_index"], 1, "{sc}");
    assert_eq!(
        sc["inserted"],
        json!([
            {"index": 1, "cell_type": "markdown"},
            {"index": 2, "cell_type": "code"}
        ]),
        "{sc}"
    );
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
    assert_eq!(sc["cells"][1]["source"], "# Title", "{sc}");
    assert_eq!(sc["cells"][2]["cell_type"], "code", "{sc}");
    assert_eq!(sc["cells"][2]["source"], "section = True", "{sc}");
    assert_eq!(sc["cells"][3]["source"], "x = 1", "{sc}");
}
