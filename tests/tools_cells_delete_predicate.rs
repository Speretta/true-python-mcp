//! `cell_delete` with a full-source predicate: Markdown and string carriers,
//! decoys, dry runs, confirmation, restore payloads and explicit errors.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// Write a Jupyter notebook whose cells are the given JSON objects.
fn write_jupyter(path: &std::path::Path, cells: Value) -> Value {
    let notebook = json!({
        "cells": cells,
        "metadata": {},
        "nbformat": 4,
        "nbformat_minor": 5
    });
    std::fs::write(path, serde_json::to_string(&notebook).must()).must();
    notebook
}

#[test]
fn predicate_deletes_full_source_carriers_and_restores_them() {
    let dir = temp_dir("delete-predicate-carriers");
    let path = dir.join("nb.ipynb");
    let original = write_jupyter(
        &path,
        json!([
            {
                "cell_type": "markdown", "id": "note0001",
                "metadata": {"tags": ["note"]},
                "source": ["## Old note\n", "\n", "REMOVE_ME from a Markdown note.\n"]
            },
            {
                "cell_type": "code", "execution_count": 3, "id": "str00001",
                "metadata": {"tags": ["code"]},
                "outputs": [{"output_type": "stream", "name": "stdout", "text": ["kept output\n"]}],
                "source": ["value = \"REMOVE_ME in a string\"\n"]
            },
            {
                "cell_type": "markdown", "id": "decoy001",
                "metadata": {},
                "source": ["## Archive status\n", "\n", "This note has no marker.\n"]
            },
            {
                "cell_type": "code", "execution_count": null, "id": "keep0001",
                "metadata": {}, "outputs": [],
                "source": ["keep = 1\n"]
            }
        ]),
    );
    let original_bytes = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    // A predicate delete is refused without confirmation, and the refusal
    // writes nothing.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "source_contains": "REMOVE_ME", "revision": revision,
               "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("confirm=true"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), original_bytes);

    // Dry run needs no confirmation, reports the two carriers and leaves the
    // bytes and revision untouched.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "source_contains": "REMOVE_ME", "dry_run": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc["dry_run"].as_bool().must(), "{sc}");
    assert!(
        sc["summary"]
            .as_str()
            .must()
            .contains("nothing was written"),
        "{sc}"
    );
    let would_delete = sc["would_delete"].as_array().must();
    assert_eq!(would_delete.len(), 2, "{sc}");
    assert_eq!(would_delete[0]["index"], 0, "{sc}");
    assert_eq!(would_delete[1]["index"], 1, "{sc}");
    assert_eq!(would_delete[0]["cell_type"], "markdown", "{sc}");
    assert_eq!(would_delete[0]["extra"]["id"], "note0001", "{sc}");
    assert_eq!(
        would_delete[1]["source"], "value = \"REMOVE_ME in a string\"\n",
        "{sc}"
    );
    assert!(
        sc.get("deleted").is_none(),
        "a dry run deletes nothing: {sc}"
    );
    assert_eq!(sc["revision"].as_str().must(), revision, "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), original_bytes);

    // Confirm: both carriers go; the marker-free decoy and the plain cell stay.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "source_contains": "REMOVE_ME", "confirm": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let deleted = sc["deleted"].as_array().must();
    assert_eq!(deleted.len(), 2, "{sc}");
    assert_eq!(deleted[0]["index"], 0, "{sc}");
    assert_eq!(deleted[1]["index"], 1, "{sc}");
    assert_eq!(deleted[0]["cell_type"], "markdown", "{sc}");
    assert_eq!(
        deleted[0]["extra"]["metadata"],
        json!({"tags": ["note"]}),
        "{sc}"
    );
    assert_eq!(deleted[1]["extra"]["id"], "str00001", "{sc}");
    assert_eq!(deleted[1]["extra"]["execution_count"], 3, "{sc}");
    let after_delete = std::fs::read_to_string(&path).must();
    assert!(!after_delete.contains("REMOVE_ME"), "{after_delete}");
    assert!(after_delete.contains("Archive status"), "{after_delete}");

    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(read["cell_count"], 2, "{read}");
    assert_eq!(read["cells"][0]["id"], "decoy001", "{read}");
    assert_eq!(read["cells"][1]["id"], "keep0001", "{read}");

    // The payload is a complete restore source for every matched carrier.
    let mut revision = sc["revision"].as_str().must().to_string();
    for entry in deleted {
        let (err, text, sc) = server.call(
            "cell_restore",
            json!({"path": path, "cell": entry, "revision": revision, "format": "json"}),
        );
        assert!(!err, "{text}");
        revision = sc["revision"].as_str().must().to_string();
    }
    let restored: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(restored["cells"], original["cells"], "round trip is exact");
}

#[test]
fn predicate_errors_are_explicit_and_never_write() {
    let dir = temp_dir("delete-predicate-errors");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([
            {
                "cell_type": "markdown", "id": "note0001",
                "metadata": {}, "source": ["## Note\n", "\n", "MARKER here.\n"]
            },
            {
                "cell_type": "markdown", "id": "decoy001",
                "metadata": {}, "source": ["## Decoy\n"]
            }
        ]),
    );
    let before = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let cases = [
        (
            json!({"path": path, "source_contains": "NO_SUCH_MARKER", "confirm": true,
                   "revision": revision}),
            "matched no cell",
        ),
        (
            json!({"path": path, "source_contains": "", "confirm": true,
                   "revision": revision}),
            "must not be empty",
        ),
        (
            json!({"path": path, "cells": [0], "source_contains": "MARKER",
                   "confirm": true, "revision": revision}),
            "mutually exclusive",
        ),
        (
            json!({"path": path, "source_contains": "MARKER", "revision": revision}),
            "confirm=true",
        ),
        (
            json!({"path": path, "revision": revision}),
            "provide cells or source_contains",
        ),
        (
            json!({"path": path, "cells": [], "revision": revision}),
            "cells must not be empty",
        ),
    ];
    for (arguments, expected) in cases {
        let (err, text, sc) = server.call("cell_delete", arguments);
        assert!(err, "{text}");
        assert_eq!(sc["error"], "invalid_input", "{sc}");
        assert!(text.contains(expected), "expected {expected:?} in: {text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }
}

#[test]
fn output_only_text_is_not_a_source_match() {
    let dir = temp_dir("delete-predicate-output");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([{
            "cell_type": "code", "execution_count": 1, "id": "output01",
            "metadata": {},
            "outputs": [{"output_type": "stream", "name": "stdout", "text": ["REMOVE_ME\n"]}],
            "source": ["print(\"hello\")\n"]
        }]),
    );
    let before = std::fs::read_to_string(&path).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "source_contains": "REMOVE_ME", "confirm": true,
               "revision": revision, "format": "json"}),
    );
    assert!(err, "{text}");
    assert!(text.contains("matched no cell"), "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);
}

#[test]
fn explicit_mixed_ids_and_indices_still_work() {
    let dir = temp_dir("delete-mixed-refs");
    let path = dir.join("nb.ipynb");
    write_jupyter(
        &path,
        json!([
            {"cell_type": "code", "id": "alpha", "metadata": {}, "outputs": [],
             "execution_count": null, "source": ["a = 1\n"]},
            {"cell_type": "code", "id": "beta", "metadata": {}, "outputs": [],
             "execution_count": null, "source": ["b = 2\n"]},
            {"cell_type": "code", "id": "gamma", "metadata": {}, "outputs": [],
             "execution_count": null, "source": ["c = 3\n"]}
        ]),
    );
    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0, "beta"], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let indexes: Vec<u64> = sc["deleted"]
        .as_array()
        .must()
        .iter()
        .map(|entry| entry["index"].as_u64().must())
        .collect();
    assert_eq!(indexes, vec![0, 1], "{sc}");
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(read["cell_count"], 1, "{read}");
    assert_eq!(read["cells"][0]["id"], "gamma", "{read}");
}

#[test]
fn marimo_predicate_scans_code_and_markdown_sources() {
    use tpmcp::notebook::{Format as NotebookFormat, Notebook};

    let dir = temp_dir("delete-predicate-marimo");
    let path = dir.join("app.py");
    let mut notebook = tpmcp::notebook::create(NotebookFormat::Marimo);
    notebook
        .insert(0, "code", "value = \"REMOVE_ME in code\"\n")
        .must();
    notebook
        .insert(1, "markdown", "## Note\n\nREMOVE_ME in Markdown.")
        .must();
    notebook
        .insert(2, "markdown", "## Archive status\n\nNo marker here.")
        .must();
    std::fs::write(&path, notebook.serialize()).must();
    let before = std::fs::read_to_string(&path).must();

    let mut server = Server::start(BIN, &[]);
    let (_, _, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "source_contains": "REMOVE_ME", "confirm": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let deleted = sc["deleted"].as_array().must();
    assert_eq!(deleted.len(), 2, "{sc}");
    let types: Vec<&str> = deleted
        .iter()
        .map(|entry| entry["cell_type"].as_str().must())
        .collect();
    assert_eq!(types, vec!["code", "markdown"], "{sc}");
    let after = std::fs::read_to_string(&path).must();
    assert!(!after.contains("REMOVE_ME"), "{after}");
    assert!(after.contains("Archive status"), "{after}");
    assert_ne!(before, after);
}
