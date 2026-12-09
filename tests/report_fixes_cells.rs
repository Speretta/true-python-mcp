//! The 07b report's cell-identity findings: Jupyter ids on insert/update,
//! `format:"md"` with a structured revision, and the existing block move.

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn write_notebook(path: &std::path::Path, cells: Value) {
    let fixture = json!({
        "cells": cells,
        "metadata": {},
        "nbformat": 4,
        "nbformat_minor": 5,
    });
    std::fs::write(path, serde_json::to_string(&fixture).must()).must();
}

fn base_cell() -> Value {
    json!({
        "cell_type": "code",
        "execution_count": 7,
        "id": "old1",
        "metadata": {"tags": ["keep"]},
        "outputs": [{"output_type": "stream", "name": "stdout", "text": ["saved\n"]}],
        "source": ["old = 1\n"],
    })
}

fn read_revision(server: &mut Server, path: &std::path::Path) -> (String, Value) {
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "format": "json", "with_outputs": "full"}),
    );
    assert!(!err, "{text}");
    (sc["revision"].as_str().must().to_string(), sc)
}

/// `format` omitted and `format:"md"` both return markdown text with the
/// revision in structuredContent; `format:"json"` still returns the payload.
#[test]
fn markdown_and_md_alias_carry_the_revision_in_structured_content() {
    let dir = temp_dir("report-md-revision");
    let path = dir.join("nb.ipynb");
    write_notebook(&path, json!([base_cell()]));
    let mut server = Server::start(BIN, &[]);
    let (mut revision, _) = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "a = 1\n", "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.starts_with("inserted 1 cell(s)"), "{text}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert_eq!(sc["path"], path.display().to_string(), "{sc}");
    assert!(sc["summary"].as_str().must().contains("inserted"), "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "b = 2\n",
               "revision": revision, "format": "md"}),
    );
    assert!(!err, "{text}");
    assert!(text.starts_with("inserted 1 cell(s)"), "{text}");
    assert!(sc["revision"].as_str().is_some(), "md still chains: {sc}");

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "c = 3\n",
               "revision": sc["revision"], "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["inserted"].as_array().must().len(), 1, "{sc}");
    assert_eq!(sc["ok"], true, "{sc}");
}

/// Insert with meaningful Jupyter ids, refuse duplicates and invalid bytes,
/// and rename while preserving outputs and metadata.
#[test]
fn jupyter_ids_can_be_assigned_on_insert_and_renamed_on_update() {
    let dir = temp_dir("report-cell-ids");
    let path = dir.join("nb.ipynb");
    write_notebook(&path, json!([base_cell()]));
    let mut server = Server::start(BIN, &[]);
    let (mut revision, _) = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "index": 0, "cells": [
            {"cell_type": "markdown", "source": "# C05c\n", "id": "c05c_md"},
            {"cell_type": "code", "source": "cache = {}\n", "id": "c05c_code"},
        ], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["inserted"][0]["id"], "c05c_md", "{sc}");
    assert_eq!(sc["inserted"][1]["id"], "c05c_code", "{sc}");
    revision = sc["revision"].as_str().must().to_string();
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][0]["id"], "c05c_md", "{read}");
    assert_eq!(read["cells"][1]["id"], "c05c_code", "{read}");

    // An existing id is refused; nothing is written.
    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "dup = 1\n",
               "id": "c05c_md", "revision": revision}),
    );
    assert!(err, "duplicate id must be refused");
    assert!(text.contains("already used by cell"), "{text}");
    assert!(text.contains("c05c_md"), "{text}");

    // The nbformat id alphabet is byte-wise: space and punctuation fail.
    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "bad = 1\n",
               "id": "not a cell id", "revision": revision}),
    );
    assert!(err, "invalid id must be refused");
    assert!(text.contains("is not valid"), "{text}");
    assert!(text.contains("ASCII letters"), "{text}");

    // Rename the fixture cell; its outputs, metadata and execution count stay.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": ["old1"], "id": "c05c_renamed",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["previous_id"], "old1", "{sc}");
    assert_eq!(sc["id"], "c05c_renamed", "{sc}");
    assert_eq!(sc["id_renamed"], true, "{sc}");
    revision = sc["revision"].as_str().must().to_string();
    let (_revision, read) = read_revision(&mut server, &path);
    let renamed = read["cells"]
        .as_array()
        .must()
        .iter()
        .find(|cell| cell["id"] == "c05c_renamed")
        .must();
    assert_eq!(renamed["source"], "old = 1\n", "{renamed}");
    assert_eq!(renamed["execution_count"], 7, "{renamed}");
    assert_eq!(
        renamed["outputs"][0]["text"],
        json!(["saved\n"]),
        "{renamed}"
    );
    // metadata is passthrough at the file level; the read JSON view omits it.
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let stored = raw["cells"]
        .as_array()
        .must()
        .iter()
        .find(|cell| cell["id"] == "c05c_renamed")
        .must();
    assert_eq!(stored["metadata"], json!({"tags": ["keep"]}), "{stored}");

    // Renaming onto an existing id is refused.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": ["c05c_renamed"], "id": "c05c_md",
               "revision": revision}),
    );
    assert!(err, "rename onto an existing id must be refused");
    assert!(text.contains("already used by cell"), "{text}");
}

/// Ids are Jupyter-only: a marimo cell is renamed by `name`, so an id is a
/// clear error on both insert and update, and the file is not touched.
#[test]
fn ids_are_refused_on_a_marimo_notebook() {
    let path = "tests/data/marimo/emoji.py";
    let mut server = Server::start(BIN, &[]);
    let (revision, _) = read_revision(&mut server, std::path::Path::new(path));

    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": "x = 1\n",
               "id": "c05c_code", "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("cell ids are Jupyter-only"), "{text}");
    assert!(text.contains("cell_update.name"), "{text}");

    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "id": "c05c_code", "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("cell ids are Jupyter-only"), "{text}");
}

/// The batch success path (not only `mutation_result`) carries the core
/// envelope in markdown as well.
#[test]
fn a_markdown_batch_answer_carries_the_revision() {
    let dir = temp_dir("report-batch-revision");
    let path = dir.join("nb.ipynb");
    write_notebook(&path, json!([base_cell()]));
    let mut server = Server::start(BIN, &[]);
    let (revision, _) = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "edits": [
            {"cell": 0, "old_string": "old = 1", "new_string": "old = 10"}
        ], "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("edited 1 of 1 batch entry"), "{text}");
    assert!(sc["revision"].as_str().is_some(), "batch chains: {sc}");
    assert_eq!(sc["ok"], true, "{sc}");
    assert!(
        sc["summary"].as_str().must().contains("edited 1 of 1"),
        "{sc}"
    );
}

/// The existing `cell_move.cells` block path moves a two-cell block together
/// and preserves ids, order, source, outputs and metadata.
#[test]
fn a_cell_move_block_keeps_every_moved_field() {
    let dir = temp_dir("report-block-move");
    let path = dir.join("nb.ipynb");
    let cell = |id: &str, source: &str, tag: &str| {
        json!({
            "cell_type": "code",
            "execution_count": 1,
            "id": id,
            "metadata": {"tags": [tag]},
            "outputs": [{"output_type": "stream", "name": "stdout", "text": [format!("{tag}\n")]}],
            "source": [source],
        })
    };
    write_notebook(
        &path,
        json!([
            cell("a", "a = 1\n", "a"),
            cell("b", "b = 2\n", "b"),
            cell("c", "c = 3\n", "c"),
            cell("d", "d = 4\n", "d"),
        ]),
    );
    let mut server = Server::start(BIN, &[]);
    let (revision, _) = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "cells": ["b", "c"], "to": 0,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["count"], 2, "{sc}");
    assert_eq!(sc["range"], json!([0, 1]), "{sc}");

    let (err, text, read) = server.call(
        "notebook_read",
        json!({"path": path, "format": "json", "with_outputs": "full"}),
    );
    assert!(!err, "{text}");
    let cells = read["cells"].as_array().must();
    let ids: Vec<&str> = cells
        .iter()
        .map(|cell| cell["id"].as_str().must())
        .collect();
    assert_eq!(ids, vec!["b", "c", "a", "d"], "{read}");
    for (cell, tag) in cells.iter().zip(["b", "c", "a", "d"]) {
        assert_eq!(
            cell["outputs"][0]["text"],
            json!([format!("{tag}\n")]),
            "{cell}"
        );
    }
    // metadata is passthrough at the file level; the read JSON view omits it.
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let stored = raw["cells"].as_array().must();
    for (cell, tag) in stored.iter().zip(["b", "c", "a", "d"]) {
        assert_eq!(cell["metadata"], json!({"tags": [tag]}), "{cell}");
    }
    assert_eq!(cells[0]["source"], "b = 2\n", "{read}");
    assert_eq!(cells[1]["source"], "c = 3\n", "{read}");
    assert_eq!(cells[2]["source"], "a = 1\n", "{read}");
    assert_eq!(cells[3]["source"], "d = 4\n", "{read}");
}
