//! End-to-end restore payload tests over the MCP stdio protocol: markdown
//! restore indexes, named marimo app cells, attachments, metadata views and
//! the refusal of a taken cell name. Sibling of tests/tools_cells.rs.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// N1: a named marimo app cell comes back with its name and `def foo()`
/// wrapper, so references that use the cell name are not broken. The check
/// runs before and after: both are clean, and the after-check has no
/// stale-signature.
#[test]
fn marimo_restore_keeps_a_named_app_cell() {
    let dir = temp_dir("marimo-named-restore");
    let path = dir.join("named.py");
    let original = "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef foo():\n    x = 1\n    return (x,)\n\n\n@app.cell\ndef _(x):\n    y = x + 1\n    return (y,)\n\n\n@app.cell\ndef _(y):\n    print(y)\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n";
    std::fs::write(&path, original).must();
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["findings"].as_array().must().len(), 0, "{sc}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["name"], "foo", "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(payload["extra"]["marimo"]["name"], "foo", "{sc}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["dropped_fields"], json!([]), "{sc}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["name"], "foo", "{sc}");
    assert_eq!(sc["cells"][0]["source"], "x = 1", "{sc}");
    let restored = std::fs::read_to_string(&path).must();
    assert!(restored.contains("def foo():"), "{restored}");
    assert!(!restored.contains("def _():\n    x = 1"), "{restored}");

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"stale-signature"), "{codes:?}");
    assert_eq!(sc["error_count"], 0, "{sc}");
}

/// N6: a raw Jupyter cell can carry attachments; restoring it keeps them
/// instead of reporting a dropped field.
#[test]
fn cell_restore_keeps_raw_cell_attachments() {
    let dir = temp_dir("raw-attachments");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "raw", "id": "raw1", "metadata": {},
                    "attachments": {"image.png": {"image/png": "AAAA"}},
                    "source": ["note"]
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

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(
        payload["extra"]["attachments"]["image.png"]["image/png"], "AAAA",
        "{sc}"
    );
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["dropped_fields"], json!([]), "{sc}");

    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).must()).must();
    assert_eq!(
        raw["cells"][0]["attachments"]["image.png"]["image/png"], "AAAA",
        "{raw}"
    );
}

/// N3: the default markdown delete answer carries a metadata line and an
/// outputs summary; the JSON answer remains the full restore payload.
#[test]
fn cell_delete_markdown_shows_metadata_and_outputs() {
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
    assert!(text.contains("outputs(1): stream(stdout)"), "{text}");
    assert!(text.contains("metadata: {\"tags\":[\"keep\"]}"), "{text}");
    assert!(text.contains("print(\"hi\")"), "{text}");
    assert!(text.contains("exec 2"), "{text}");
}

/// N9: restoring the same named marimo payload twice must not create two
/// `def foo()` cells. The second restore is the no-op its own earlier copy
/// deserves: it reports already_present without writing, and the notebook has
/// no multiple-definitions finding. A payload with the same name and a
/// different body is still refused.
#[test]
fn marimo_restore_treats_its_own_copy_as_already_present() {
    let dir = temp_dir("marimo-name-taken");
    let path = dir.join("named.py");
    let original = "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef foo():\n    x = 1\n    return (x,)\n\n\n@app.cell\ndef _(x):\n    y = x + 1\n    return (y,)\n\n\n@app.cell\ndef _(y):\n    print(y)\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n";
    std::fs::write(&path, original).must();
    let mut server = Server::start(BIN, &[]);

    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    let revision = sc["revision"].as_str().must().to_string();

    // The first restore is the N1 case: the name and wrapper come back.
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["dropped_fields"], json!([]), "{sc}");
    assert_eq!(sc["already_present"], false, "{sc}");
    let first_revision = sc["revision"].as_str().must().to_string();
    let after_first = std::fs::read(&path).must();

    // The same payload again is the cell that is already there, not a second
    // def foo(): the no-op names the index and keeps the revision.
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": first_revision, "format": "json"}),
    );
    assert!(!err, "its own copy must be a no-op: {text}");
    assert_eq!(sc["already_present"], true, "{sc}");
    assert_eq!(sc["cell"], 0, "{sc}");
    assert_eq!(
        sc["revision"], first_revision,
        "the no-op must not change the revision"
    );
    assert!(
        sc["summary"].as_str().must().contains("is already present"),
        "{sc}"
    );
    assert_eq!(
        std::fs::read(&path).must(),
        after_first,
        "the no-op must not write"
    );
    let restored = std::fs::read_to_string(&path).must();
    assert_eq!(
        restored.matches("def foo():").count(),
        1,
        "only one named cell is written: {restored}"
    );

    // A different body under the same name is still a second `def foo()`.
    let mut renamed = payload;
    renamed["source"] = json!("x = 2");
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": renamed, "revision": first_revision, "format": "json"}),
    );
    assert!(err, "a taken marimo cell name must refuse: {text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("already exists"), "{text}");
    assert!(
        text.contains("ambiguous"),
        "the refusal names the real consequence, ambiguous addressing: {text}"
    );
    assert_eq!(
        std::fs::read(&path).must(),
        after_first,
        "the file must not change"
    );

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"multiple-definitions"), "{codes:?}");
    assert_eq!(sc["error_count"], 0, "{sc}");
}
