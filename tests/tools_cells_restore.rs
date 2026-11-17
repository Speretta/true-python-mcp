//! End-to-end cell identity tests over the MCP stdio protocol: duplicating
//! cells, rejecting block wrappers, and restoring deleted cells with their
//! exact Jupyter or marimo payload. Sibling of tests/tools_cells.rs.

use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// cell_duplicate: a fresh id and unexecuted runtime state by default, an
/// exact copy with with_outputs, and a marimo copy rebuilt from the source.
#[test]
fn cell_duplicate_copies_content_and_never_the_id() {
    let dir = temp_dir("cell-duplicate");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 5, "id": "original",
                    "metadata": {"tags": ["x"]},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["hi\n"]}],
                    "source": ["value = 1\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();

    // Default: content and metadata come along, runtime state does not.
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source_cell"], 0, "{sc}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert_eq!(sc["outputs_copied"], false, "{sc}");
    assert_ne!(sc["id"], "original", "{sc}");
    let revision = sc["revision"].as_str().must().to_string();
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let copy = &raw["cells"][1];
    assert_eq!(copy["source"], json!(["value = 1\n"]), "{raw}");
    assert_eq!(copy["metadata"], json!({"tags": ["x"]}), "{raw}");
    assert_eq!(copy["outputs"], json!([]), "{raw}");
    assert!(copy["execution_count"].is_null(), "{raw}");
    assert_eq!(copy["id"], sc["id"], "{raw}");

    // with_outputs copies the runtime state, still with a fresh id.
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "with_outputs": true, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outputs_copied"], true, "{sc}");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let copy = &raw["cells"][1];
    assert_eq!(copy["outputs"][0]["text"], json!(["hi\n"]), "{raw}");
    assert_eq!(copy["execution_count"], 5, "{raw}");
    assert_ne!(copy["id"], "original", "{raw}");
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"duplicate-cell-id"), "{codes:?}");

    // marimo: the copy is rebuilt from the source; with_outputs is refused.
    let dir = temp_dir("marimo-duplicate");
    let path = dir.join("app.py");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert!(sc["id"].is_null(), "{sc}");
    let revision = sc["revision"].as_str().must().to_string();
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(sc["cells"][1]["source"], "x = 1", "{sc}");
    let (err, text, _) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "with_outputs": true, "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("no outputs"), "{text}");
}

/// D15: a source that already carries a marimo block wrapper is refused,
/// not nested inside a second `@app.cell` with a dead inner def.
#[test]
fn marimo_rejects_a_pasted_block_wrapper() {
    let dir = temp_dir("marimo-wrapper");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let before = std::fs::read_to_string(&path).must();

    let wrapped = "@app.cell\ndef _():\n    y = 2\n    return\n";
    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "cell_type": "code", "source": wrapped, "index": 1,
               "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("block wrapper"), "{text}");
    assert!(text.contains("body only"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);

    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": wrapped, "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("block wrapper"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), before);
}

/// D15: a not-found cell edit shows the dedented body, so the caller sees
/// that file indentation is not part of the cell source.
#[test]
fn marimo_edit_not_found_shows_the_dedented_body() {
    let dir = temp_dir("marimo-preview");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\ny = 2\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "    x = 1",
               "new_string": "    x = 9", "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("target content:"), "{text}");
    assert!(text.contains("1 | x = 1"), "{text}");
    assert!(text.contains("body only"), "{text}");
}

/// D15: notebook_check flags a nested block wrapper and a dead inner `def`,
/// which the insert path can no longer create but a pasted file can carry.
#[test]
fn notebook_check_flags_nested_wrappers_and_dead_inner_defs() {
    let dir = temp_dir("marimo-wrapper-check");
    let nested = dir.join("nested.py");
    std::fs::write(
        &nested,
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef _():\n    @app.cell\n    def _():\n        x = 1\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n",
    )
    .must();
    let dead = dir.join("dead.py");
    std::fs::write(
        &dead,
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef _():\n    def _():\n        x = 1\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n",
    )
    .must();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_check", json!({"path": nested, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"nested-block-wrapper"), "{codes:?}");

    let (err, text, sc) = server.call("notebook_check", json!({"path": dead, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"dead-inner-def"), "{codes:?}");
}

/// D17: cell_set_source reports the byte delta and the trailing-newline
/// change, and never adds the missing newline. The 204 -> 203 byte case is
/// the H1 reference-vs-supplied shape.
#[test]
fn cell_set_source_reports_the_byte_diff_without_adding_a_newline() {
    let dir = temp_dir("source-diff");
    let path = dir.join("nb.ipynb");
    let with_newline = format!("# {}\n", "a".repeat(201));
    assert_eq!(with_newline.len(), 204);
    let without_newline = with_newline.trim_end_matches('\n').to_string();
    assert_eq!(without_newline.len(), 203);
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": null, "id": "a",
                    "metadata": {}, "outputs": [], "source": [with_newline.clone()]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let mut revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": without_newline, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["old_bytes"], 204, "{sc}");
    assert_eq!(sc["new_bytes"], 203, "{sc}");
    assert_eq!(sc["byte_delta"], -1, "{sc}");
    assert_eq!(sc["trailing_newline_before"], true, "{sc}");
    assert_eq!(sc["trailing_newline_after"], false, "{sc}");
    assert_eq!(sc["trailing_newline_changed"], true, "{sc}");
    assert_eq!(sc["line_count"], 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // The file holds exactly the supplied 203 bytes: no newline was added.
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    let written = raw["cells"][0]["source"]
        .as_array()
        .must()
        .iter()
        .map(|line| line.as_str().must())
        .collect::<String>();
    assert_eq!(written.len(), 203, "{written:?}");
    assert!(!written.ends_with('\n'));

    // Markdown says the same, and the reverse change names the addition.
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": with_newline, "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("bytes: 203 -> 204"), "{text}");
    assert!(text.contains("trailing newline: added"), "{text}");
}

/// Q-05 B marimo: restoring a markdown cell into a file with no `mo`
/// definition inserts the scaffold at index 0 and reports the cell's FINAL
/// index, not the pre-scaffold one.
#[test]
fn marimo_markdown_restore_reports_the_post_scaffold_index() {
    let dir = temp_dir("marimo-restore-md");
    let path = dir.join("app.py");
    std::fs::write(
        &path,
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef _():\n    x = 1\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n",
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let payload = json!({
        "index": 1,
        "cell_type": "markdown",
        "source": "# restored\n",
        "extra": {"marimo": {"kind": "cell"}}
    });
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["cell"], 2,
        "the scaffold shifted the restored cell: {sc}"
    );
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source"], "import marimo as mo", "{sc}");
    assert_eq!(sc["cells"][1]["source"], "x = 1", "{sc}");
    assert_eq!(sc["cells"][2]["cell_type"], "markdown", "{sc}");
    assert_eq!(sc["cells"][2]["source"], "# restored", "{sc}");
}
