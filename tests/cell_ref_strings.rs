//! Numeric strings as cell references: fresh marimo cells have no id or name,
//! so a quoted index is the only reference a caller can make. An explicit
//! id or name still wins when the notebook has one.

use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

fn revision(sc: &Value) -> String {
    sc["revision"].as_str().must().to_owned()
}

#[test]
fn marimo_cell_tools_accept_a_numeric_string_index() {
    let dir = temp_dir("cell-ref-string-marimo");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [
                {"cell_type": "code", "source": "value = 1\n"},
                {"cell_type": "code", "source": "other = 2\n"},
                {"cell_type": "code", "source": "last = 3\n"}
            ],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let current = revision(&sc);
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({
            "path": path,
            "cell": "1",
            "source": "other = 20\n",
            "revision": current,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "other = 20", "{sc}");

    let current = revision(&sc);
    let (err, text, _) = server.call(
        "cell_delete",
        json!({"path": path, "cells": ["2"], "revision": current, "format": "json"}),
    );
    assert!(!err, "{text}");
}

#[test]
fn an_explicit_cell_id_named_like_a_number_wins() {
    let dir = temp_dir("cell-ref-id-wins");
    let path = dir.join("book.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {"cell_type": "code", "id": "1", "metadata": {}, "outputs": [],
                 "execution_count": null, "source": ["first = 1\n"]},
                {"cell_type": "code", "id": "other", "metadata": {}, "outputs": [],
                 "execution_count": null, "source": ["second = 2\n"]}
            ],
            "metadata": {},
            "nbformat": 4,
            "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let current = revision(&sc);
    let (err, text, _) = server.call(
        "cell_edit",
        json!({
            "path": path,
            "cell": "1",
            "old_string": "first = 1",
            "new_string": "first = 10",
            "revision": current,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source"], "first = 10\n", "{sc}");
    assert_eq!(sc["cells"][1]["source"], "second = 2\n", "{sc}");
}
