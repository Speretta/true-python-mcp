//! Every mutating tool answers in markdown with the compact
//! `{ok, summary, path, revision}` envelope in `structuredContent`, so a
//! caller that omits `format` can still chain the revision.

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn envelope(label: &str, result: (bool, String, Value)) -> String {
    let (err, text, sc) = result;
    assert!(!err, "{label}: {text}");
    assert!(!text.trim().is_empty(), "{label}: empty markdown");
    assert_eq!(sc["ok"], true, "{label}: {sc}");
    assert!(
        sc["summary"]
            .as_str()
            .is_some_and(|summary| !summary.is_empty()),
        "{label}: missing summary: {sc}"
    );
    assert!(
        sc["path"].as_str().is_some_and(|path| !path.is_empty()),
        "{label}: missing path: {sc}"
    );
    assert!(
        sc["revision"].as_str().is_some(),
        "{label}: missing revision: {sc}"
    );
    let revision = sc["revision"].as_str().must();
    assert!(revision.starts_with("b3:"), "{label}: {revision}");
    revision.to_string()
}

#[test]
fn markdown_mutations_all_carry_the_core_envelope() {
    let dir = temp_dir("envelope");
    let notebook = dir.join("nb.ipynb");
    let target = dir.join("copy.ipynb");
    let dry_target = dir.join("dry.ipynb");
    let python = dir.join("f.py");
    let copied = dir.join("copied.py");
    let moved = dir.join("moved.py");
    let mut server = Server::start(BIN, &["--file-tools"]);

    let rev = envelope(
        "notebook_create",
        server.call(
            "notebook_create",
            json!({"path": notebook, "cells": [
                {"cell_type": "code", "source": "x = 1\n"}
            ]}),
        ),
    );
    let rev = envelope(
        "cell_insert",
        server.call(
            "cell_insert",
            json!({"path": notebook, "cell_type": "code", "source": "y = 2\n",
                   "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_edit",
        server.call(
            "cell_edit",
            json!({"path": notebook, "cell": 0, "old_string": "x = 1",
                   "new_string": "x = 10", "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_set_source",
        server.call(
            "cell_set_source",
            json!({"path": notebook, "cell": 1, "source": "y = 20\n", "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_update",
        server.call(
            "cell_update",
            json!({"path": notebook, "cells": [0], "id": "envelope_cell",
                   "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_duplicate",
        server.call(
            "cell_duplicate",
            json!({"path": notebook, "cell": 0, "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_move",
        server.call(
            "cell_move",
            json!({"path": notebook, "from": 1, "to": 2, "revision": rev}),
        ),
    );
    let rev = envelope(
        "cell_delete",
        server.call(
            "cell_delete",
            json!({"path": notebook, "cells": [2], "revision": rev}),
        ),
    );

    // A JSON delete supplies the restore payload; the restore answer itself
    // is markdown and must carry the envelope.
    let (err, text, deleted) = server.call(
        "cell_delete",
        json!({"path": notebook, "cells": [0], "revision": rev, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = deleted["deleted"][0].clone();
    let rev = deleted["revision"].as_str().must().to_string();
    let _ = envelope(
        "cell_restore",
        server.call(
            "cell_restore",
            json!({"path": notebook, "cell": payload, "revision": rev}),
        ),
    );

    let _ = envelope(
        "notebook_convert dry run",
        server.call(
            "notebook_convert",
            json!({"from_path": notebook, "path": dry_target, "dry_run": true}),
        ),
    );
    let rev = envelope(
        "notebook_convert write",
        server.call(
            "notebook_convert",
            json!({"from_path": notebook, "path": target}),
        ),
    );
    let _ = envelope(
        "ruff_format",
        server.call("ruff_format", json!({"path": notebook, "revision": rev})),
    );

    let rev = envelope(
        "py_write",
        server.call("py_write", json!({"path": python, "content": "x = 1\n"})),
    );
    let _ = envelope(
        "py_edit",
        server.call(
            "py_edit",
            json!({"path": python, "old_string": "x = 1", "new_string": "x = 2",
                   "revision": rev}),
        ),
    );
    let _ = envelope(
        "file_copy",
        server.call("file_copy", json!({"source": python, "dest": copied})),
    );
    let _ = envelope(
        "file_move",
        server.call("file_move", json!({"source": copied, "dest": moved})),
    );
    let _ = envelope(
        "file_delete",
        server.call("file_delete", json!({"path": moved})),
    );
}
