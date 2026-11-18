//! End-to-end contract for the delete answer's restore payload: the default
//! markdown answer carries the same `{"deleted": [...]}` object as the JSON
//! answer in one fenced block, and `cell_restore` rebuilds every field from
//! it. Sibling of tests/tools_cells_restore_markdown.rs.

use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// Every fenced block whose info string is `json`: (fence length, body). The
/// payload block's fence grows when a cell's own source contains a backtick
/// fence, so the parser reads the opening run instead of assuming three
/// backticks.
fn json_blocks(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut blocks = Vec::new();
    let mut position = 0;
    while position < lines.len() {
        let line = lines[position];
        let run = line.len() - line.trim_start_matches('`').len();
        if run < 3 {
            position += 1;
            continue;
        }
        let info = line[run..].trim();
        let mut end = position + 1;
        while end < lines.len() {
            let close = lines[end];
            let close_run = close.len() - close.trim_start_matches('`').len();
            if close_run >= run && close[close_run..].trim().is_empty() {
                break;
            }
            end += 1;
        }
        if info == "json" && end < lines.len() {
            blocks.push((run, lines[position + 1..end].join("\n")));
        }
        position = end + 1;
    }
    blocks
}

/// N3: the default markdown delete answer stays readable (header, brief
/// source, outputs summary) and carries the machine payload in exactly one
/// fenced JSON block. The old metadata summary is gone: the block has the
/// full metadata object.
#[test]
fn cell_delete_markdown_carries_the_restore_payload() {
    let dir = temp_dir("delete-markdown-payload");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 2, "id": "keep1",
                    "metadata": {"tags": ["keep"]},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["hi\n"]}],
                    "source": ["print(\"hi\")"]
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

    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision}),
    );
    assert!(!err, "{text}");
    // Readable human part: index, type, execution count, id, brief source and
    // the outputs summary.
    assert!(text.contains("### [0] code"), "{text}");
    assert!(text.contains("exec 2"), "{text}");
    assert!(text.contains("id keep1"), "{text}");
    assert!(text.contains("print(\"hi\")"), "{text}");
    assert!(text.contains("outputs(1): stream(stdout)"), "{text}");
    // The metadata summary is gone; the payload block carries the object.
    assert!(
        !text.contains("metadata: {\"tags\""),
        "the metadata line must be replaced by the payload: {text}"
    );
    let blocks = json_blocks(&text);
    assert_eq!(blocks.len(), 1, "exactly one fenced JSON block: {text}");
    let payload: Value = serde_json::from_str(&blocks[0].1).must_msg("the block body is JSON");
    assert_eq!(
        payload["deleted"][0]["extra"]["metadata"],
        json!({"tags": ["keep"]}),
        "{payload}"
    );
    assert_eq!(
        payload["deleted"][0]["extra"]["outputs"][0]["text"],
        json!(["hi\n"]),
        "{payload}"
    );
    assert_eq!(
        payload["deleted"][0]["source"], "print(\"hi\")",
        "{payload}"
    );
}

/// N10: the fenced block is a complete restore source. Delete a code cell
/// with an execute_result and metadata plus a markdown cell with an
/// attachment, parse the block out of the default markdown answer, restore
/// each `deleted` entry, and compare every stored field with the original.
#[test]
fn cell_delete_markdown_payload_round_trips_every_field() {
    let dir = temp_dir("delete-payload-roundtrip");
    let path = dir.join("nb.ipynb");
    let json_path = dir.join("json-copy.ipynb");
    let original = json!({
        "cells": [
            {
                "cell_type": "code", "execution_count": 7, "id": "code0001",
                "metadata": {"tags": ["keep"], "scrolled": true},
                "outputs": [{
                    "output_type": "execute_result",
                    "data": {"text/plain": ["42"], "text/html": ["<b>42</b>"]},
                    "metadata": {"needs_background": "light"},
                    "execution_count": 7
                }],
                "source": ["value = 42\n", "value"]
            },
            {
                "cell_type": "markdown", "id": "md000001",
                "metadata": {"tags": ["note"]},
                "attachments": {"image.png": {"image/png": "iVBORw0KGgo="}},
                "source": ["# Note\n", "\n", "![x](attachment:image.png)"]
            }
        ],
        "metadata": {"kernelspec": {"name": "python3"}},
        "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, serde_json::to_string(&original).must()).must();
    std::fs::write(&json_path, serde_json::to_string(&original).must()).must();
    let original_cells = original["cells"].clone();
    let mut server = Server::start(BIN, &[]);

    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, markdown, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": ["code0001", "md000001"], "revision": revision}),
    );
    assert!(!err, "{markdown}");
    let blocks = json_blocks(&markdown);
    assert_eq!(blocks.len(), 1, "exactly one fenced JSON block: {markdown}");
    let payload: Value = serde_json::from_str(&blocks[0].1).must_msg("the block body is JSON");
    let entries = payload["deleted"].as_array().must();
    assert_eq!(entries.len(), 2, "{payload}");

    // The JSON branch returns the same `deleted` array; its shape is
    // unchanged.
    let (_, _, sc) = server.call(
        "notebook_read",
        json!({"path": json_path, "format": "json"}),
    );
    let json_revision = sc["revision"].as_str().must().to_string();
    let (err, json_text, json_answer) = server.call(
        "cell_delete",
        json!({"path": json_path, "cells": ["code0001", "md000001"],
               "revision": json_revision, "format": "json"}),
    );
    assert!(!err, "{json_text}");
    assert_eq!(
        payload["deleted"], json_answer["deleted"],
        "the markdown block must hold the JSON branch's deleted array"
    );
    assert_eq!(
        json_answer["summary"],
        "deleted 2 cell(s) (0-based indexes)"
    );
    assert_eq!(json_answer["ok"], true, "{json_answer}");

    // Restore from the block alone, one entry at a time.
    let mut revision = revision_of(&markdown);
    for entry in entries {
        let (err, text, sc) = server.call(
            "cell_restore",
            json!({"path": path, "cell": entry, "revision": revision, "format": "json"}),
        );
        assert!(!err, "{text}");
        assert_eq!(sc["dropped_fields"], json!([]), "{sc}");
        assert_eq!(sc["already_present"], false, "{sc}");
        revision = sc["revision"].as_str().must().to_string();
    }

    let restored: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(
        restored["cells"][0], original_cells[0],
        "code cell field by field: source, outputs, execution_count, metadata, id"
    );
    assert_eq!(
        restored["cells"][1], original_cells[1],
        "markdown cell field by field: source, metadata, attachment, id"
    );
    assert_eq!(restored["cells"][0]["id"], "code0001", "{restored}");
    assert_eq!(
        restored["cells"][1]["attachments"],
        original_cells[1]["attachments"]
    );
}

/// N11: a 630-byte output cell keeps the default markdown answer compact:
/// the human part is a header, brief source and outputs summary; the payload
/// block is the only full copy.
#[test]
fn cell_delete_markdown_payload_stays_compact() {
    let dir = temp_dir("delete-markdown-size");
    let path = dir.join("nb.ipynb");
    let output = "z".repeat(630);
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [{
                "cell_type": "code", "execution_count": 1, "id": "size0001",
                "metadata": {},
                "outputs": [{
                    "output_type": "execute_result",
                    "data": {"text/plain": [output]},
                    "metadata": {},
                    "execution_count": 1
                }],
                "source": ["result"]
            }],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(
        text.len() < 1_300,
        "a 630 B output cell must stay under 1.3 KB, got {} bytes:\n{text}",
        text.len()
    );
    let blocks = json_blocks(&text);
    assert_eq!(blocks.len(), 1, "{text}");
    let payload: Value = serde_json::from_str(&blocks[0].1).must_msg("the block body is JSON");
    assert_eq!(
        payload["deleted"][0]["extra"]["outputs"][0]["data"]["text/plain"][0],
        json!(output),
        "{payload}"
    );
}

/// N12: a markdown cell whose own source contains a ``` fence cannot close
/// the payload block: the fence grows to four backticks and the body still
/// parses as the restore payload.
#[test]
fn cell_delete_payload_fence_grows_past_an_embedded_fence() {
    let dir = temp_dir("delete-payload-fence");
    let path = dir.join("nb.ipynb");
    let source = "```python\nx = 1\n```";
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [{
                "cell_type": "markdown", "id": "fence001",
                "metadata": {},
                "source": ["```python\n", "x = 1\n", "```"]
            }],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision}),
    );
    assert!(!err, "{text}");
    let blocks = json_blocks(&text);
    assert_eq!(blocks.len(), 1, "exactly one fenced JSON block: {text}");
    let (fence_len, body) = &blocks[0];
    assert_eq!(
        *fence_len, 4,
        "the payload fence must outgrow the source's ``` fence: {text}"
    );
    let payload: Value = serde_json::from_str(body).must_msg("the block body is JSON");
    assert_eq!(payload["deleted"][0]["source"], source, "{payload}");
}
