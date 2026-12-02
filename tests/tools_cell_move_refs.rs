//! `cell_move` names the definitions it moved away from their outside uses.
//!
//! A Jupyter notebook executes top to bottom, so moving a definition without
//! the cell that uses it silently changes what a fresh run does. The move
//! answer must name the moved block and the outside reference site.

use serde_json::json;
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn create(path: &std::path::Path, sources: &[&str]) -> String {
    let mut server = Server::start(BIN, &[]);
    let cells: Vec<serde_json::Value> = sources
        .iter()
        .map(|source| json!({"cell_type": "code", "source": source}))
        .collect();
    let (err, text, _) = server.call("notebook_create", json!({"path": path, "cells": cells}));
    assert!(!err, "{text}");
    revision_of(&text)
}

#[test]
fn a_move_that_separates_a_definition_from_its_call_warns() {
    let dir = temp_dir("move-refs-warn");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let mut revision = create(
        &path,
        &[
            "def rollback_steps():\n    return 1\n",
            "x = 1\n",
            "y = 2\n",
            "result = rollback_steps()\n",
            "print(result)\n",
        ],
    );
    // Move the definition after x/y: the call cell stays at the end.
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outside_references"]["sites"][0]["cell"], 3, "{text}");
    assert_eq!(
        sc["outside_references"]["sites"][0]["name"], "rollback_steps",
        "{text}"
    );
    assert_eq!(sc["outside_references"]["sites"][0]["line"], 1, "{text}");
    revision = sc["revision"].as_str().must().to_string();

    // The markdown answer carries the same note.
    let (err, text, _) = server.call(
        "cell_move",
        json!({"path": path, "from": 2, "to": 0, "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("outside reference"), "{text}");
    assert!(text.contains("rollback_steps"), "{text}");
}

#[test]
fn a_block_move_that_keeps_the_call_is_quiet() {
    let dir = temp_dir("move-refs-quiet");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(
        &path,
        &[
            "def rollback_steps():\n    return 1\n",
            "result = rollback_steps()\n",
            "x = 1\n",
            "y = 2\n",
        ],
    );
    let (err, text, sc) = server.call(
        "cell_move",
        json!({
            "path": path, "cells": [0, 1], "to": 2, "revision": revision, "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert!(
        sc.get("outside_references").is_none(),
        "definition and call moved together: {text}"
    );
}

#[test]
fn a_parameter_annotation_counts_as_an_outside_reference() {
    let dir = temp_dir("move-refs-annotation");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(
        &path,
        &[
            "class Config:\n    pass\n",
            "def load(config: Config) -> None:\n    return None\n",
            "x = 1\n",
        ],
    );
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outside_references"]["sites"][0]["cell"], 0, "{text}");
    assert_eq!(
        sc["outside_references"]["sites"][0]["name"], "Config",
        "{text}"
    );
}

#[test]
fn an_augmented_assignment_target_is_an_outside_reference() {
    let dir = temp_dir("move-refs-augassign");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(&path, &["count = 0\n", "count += 1\n", "x = 1\n"]);
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outside_references"]["sites"][0]["cell"], 0, "{text}");
    assert_eq!(
        sc["outside_references"]["sites"][0]["name"], "count",
        "{text}"
    );
}

#[test]
fn a_deleted_binding_is_an_outside_reference() {
    let dir = temp_dir("move-refs-del");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(&path, &["value = 1\n", "del value\n", "x = 1\n"]);
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outside_references"]["sites"][0]["cell"], 0, "{text}");
    assert_eq!(
        sc["outside_references"]["sites"][0]["name"], "value",
        "{text}"
    );
}

/// Known heuristic limit: the scan records module-level bindings and Name
/// loads but does not model function parameter scope, so a parameter that
/// shadows a moved name still warns. Pinned so a future scope-aware scan
/// changes this deliberately.
#[test]
fn a_function_parameter_shadow_still_warns() {
    let dir = temp_dir("move-refs-shadow");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(
        &path,
        &[
            "value = 1\n",
            "def use(value):\n    return value + 1\n",
            "x = 1\n",
        ],
    );
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["outside_references"]["sites"][0]["cell"], 0, "{text}");
    assert_eq!(
        sc["outside_references"]["sites"][0]["name"], "value",
        "{text}"
    );
}

#[test]
fn a_no_op_move_is_quiet() {
    let dir = temp_dir("move-refs-noop");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create(
        &path,
        &[
            "def rollback_steps():\n    return 1\n",
            "result = rollback_steps()\n",
        ],
    );
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc.get("outside_references").is_none(), "{text}");
}
