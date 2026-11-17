//! The revision contract: every mutating tool reports the new revision in
//! both response formats, and a conflict error names the path, the current
//! revision, and the retry route.

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, assert_revision_token, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

/// Call `tool` in markdown format, require success and a `revision:` line,
/// and return that revision.
fn markdown_mutation(server: &mut Server, tool: &str, mut args: Value) -> String {
    args["format"] = json!("markdown");
    let (err, text, _) = server.call(tool, args);
    assert!(!err, "{tool}: {text}");
    let revision = revision_of(&text);
    assert_revision_token(&revision);
    revision
}

/// Call `tool` in JSON format, require success and a string `revision`, and
/// return that revision.
fn json_mutation(server: &mut Server, tool: &str, mut args: Value) -> String {
    args["format"] = json!("json");
    let (err, text, sc) = server.call(tool, args);
    assert!(!err, "{tool}: {text}");
    let revision = sc["revision"]
        .as_str()
        .unwrap_or_else(|| tpmcp_test_support::fail(format!("{tool}: no revision in {sc}")))
        .to_string();
    assert_revision_token(&revision);
    revision
}

/// Read a file's revision through `py_read` (a read-only tool).
fn read_revision(server: &mut Server, path: &std::path::Path) -> String {
    let (err, text, sc) = server.call("py_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

#[test]
fn every_mutating_tool_reports_a_revision_in_both_formats() {
    let dir = temp_dir("revision-contract");
    let mut server = Server::start(BIN, &["--file-tools"]);

    // notebook_create: one markdown answer and one JSON answer, on separate
    // targets (a create requires a missing path).
    let notebook = dir.join("nb.ipynb");
    let mut revision = markdown_mutation(
        &mut server,
        "notebook_create",
        json!({
            "path": notebook,
            "cells": [
                {"cell_type": "code", "source": "x = 1\n"},
                {"cell_type": "markdown", "source": "# Title\n"},
                {"cell_type": "code", "source": "y = 2\n"}
            ]
        }),
    );
    let second = dir.join("nb2.ipynb");
    let _ = json_mutation(
        &mut server,
        "notebook_create",
        json!({"path": second, "cells": [{"cell_type": "code", "source": "z = 0\n"}]}),
    );

    // Cell edit, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_edit",
        json!({"path": notebook, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_edit",
        json!({"path": notebook, "cell": 0, "old_string": "x = 2", "new_string": "x = 3",
               "revision": revision}),
    );

    // Set source, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_set_source",
        json!({"path": notebook, "cell": 0, "source": "x = 4\n", "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_set_source",
        json!({"path": notebook, "cell": 0, "source": "x = 5\n", "revision": revision}),
    );

    // Insert, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_insert",
        json!({"path": notebook, "cell_type": "code", "source": "a = 1\n", "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_insert",
        json!({"path": notebook, "cell_type": "code", "source": "b = 2\n", "revision": revision}),
    );

    // Duplicate, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_duplicate",
        json!({"path": notebook, "cell": 0, "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_duplicate",
        json!({"path": notebook, "cell": 0, "revision": revision}),
    );

    // Move, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_move",
        json!({"path": notebook, "from": 0, "to": 1, "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_move",
        json!({"path": notebook, "from": 1, "to": 0, "revision": revision}),
    );

    // Update, both formats.
    revision = markdown_mutation(
        &mut server,
        "cell_update",
        json!({"path": notebook, "clear_outputs": true, "revision": revision}),
    );
    revision = json_mutation(
        &mut server,
        "cell_update",
        json!({"path": notebook, "cells": [0], "metadata": {"tags": ["checked"]},
               "revision": revision}),
    );

    // Delete markdown, then delete JSON to get a structured restore payload
    // for the markdown restore. The payload is data and may be reused.
    revision = markdown_mutation(
        &mut server,
        "cell_delete",
        json!({"path": notebook, "cells": [1], "revision": revision}),
    );
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": notebook, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    revision = sc["revision"].as_str().must().to_string();
    assert_revision_token(&revision);
    revision = markdown_mutation(
        &mut server,
        "cell_restore",
        json!({"path": notebook, "cell": payload, "revision": revision}),
    );

    // A second delete supplies the payload for the JSON restore.
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": notebook, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    revision = sc["revision"].as_str().must().to_string();
    revision = json_mutation(
        &mut server,
        "cell_restore",
        json!({"path": notebook, "cell": payload, "revision": revision}),
    );
    assert!(!revision.is_empty());

    // ruff_check fix=true, markdown then JSON. The second run applies no fix
    // (the first already did) and must still report the current revision.
    let script = dir.join("lint.py");
    std::fs::write(&script, "import os\nx = 1\n").must();
    let mut file_revision = read_revision(&mut server, &script);
    file_revision = markdown_mutation(
        &mut server,
        "ruff_check",
        json!({"path": script, "fix": true, "revision": file_revision}),
    );
    file_revision = json_mutation(
        &mut server,
        "ruff_check",
        json!({"path": script, "fix": true, "revision": file_revision}),
    );
    // The no-op fix reported the same revision it was given.
    assert_eq!(file_revision, read_revision(&mut server, &script));

    // ruff_format in place, markdown then JSON (the second is a no-op and
    // still reports the current revision).
    std::fs::write(&script, "x=1\n").must();
    let mut file_revision = read_revision(&mut server, &script);
    file_revision = markdown_mutation(
        &mut server,
        "ruff_format",
        json!({"path": script, "revision": file_revision}),
    );
    file_revision = json_mutation(
        &mut server,
        "ruff_format",
        json!({"path": script, "revision": file_revision}),
    );
    assert_eq!(file_revision, read_revision(&mut server, &script));

    // Python file write and edit, both formats.
    let text_file = dir.join("notes.py");
    let mut text_revision = markdown_mutation(
        &mut server,
        "py_write",
        json!({"path": text_file, "content": "value = 1\n"}),
    );
    text_revision = json_mutation(
        &mut server,
        "py_write",
        json!({"path": text_file, "content": "value = 2\n", "revision": text_revision}),
    );
    text_revision = markdown_mutation(
        &mut server,
        "py_edit",
        json!({"path": text_file, "old_string": "value = 2", "new_string": "value = 3",
               "revision": text_revision}),
    );
    let _ = json_mutation(
        &mut server,
        "py_edit",
        json!({"path": text_file, "old_string": "value = 3", "new_string": "value = 4",
               "revision": text_revision}),
    );

    // File transfer and delete, both formats.
    let source = dir.join("source.bin");
    std::fs::write(&source, b"payload").must();
    let copy_one = dir.join("copy-one.bin");
    let _ = markdown_mutation(
        &mut server,
        "file_copy",
        json!({"source": source, "dest": copy_one}),
    );
    let copy_two = dir.join("copy-two.bin");
    let _ = json_mutation(
        &mut server,
        "file_copy",
        json!({"source": source, "dest": copy_two}),
    );

    let move_one = dir.join("move-one.bin");
    std::fs::write(&move_one, b"move me").must();
    let moved_one = dir.join("moved-one.bin");
    let _ = markdown_mutation(
        &mut server,
        "file_move",
        json!({"source": move_one, "dest": moved_one}),
    );
    let move_two = dir.join("move-two.bin");
    std::fs::write(&move_two, b"move me too").must();
    let moved_two = dir.join("moved-two.bin");
    let _ = json_mutation(
        &mut server,
        "file_move",
        json!({"source": move_two, "dest": moved_two}),
    );

    let gone_one = dir.join("gone-one.bin");
    let gone_two = dir.join("gone-two.bin");
    std::fs::write(&gone_one, b"bye").must();
    std::fs::write(&gone_two, b"bye").must();
    let _ = markdown_mutation(&mut server, "file_delete", json!({"path": gone_one}));
    let _ = json_mutation(&mut server, "file_delete", json!({"path": gone_two}));
}

/// A conflict names the path, both revisions, and the retry route in text and
/// JSON, so a model never has to guess why a write was refused.
#[test]
fn conflict_errors_name_the_path_current_revision_and_retry() {
    let dir = temp_dir("revision-conflict");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");

    // cell_set_source carries the exact-revision contract without cell_edit's
    // rebase, so the plain conflict message is the one under test here.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "y = 2\n",
               "revision": "b3:0000000000000000", "format": "json"}),
    );
    assert!(err, "a stale revision must be refused: {text}");
    assert!(text.contains("revision conflict"), "{text}");
    assert!(text.contains("re-read the file and retry"), "{text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(sc["path"].as_str().must(), path.display().to_string());
    let current = sc["current_revision"].as_str().must();
    assert_revision_token(current);
    assert_ne!(sc["expected_revision"].as_str().must(), current);
}
