//! `cell_edit` automatic rebase: a stale revision is applied onto the current
//! file when the cell is addressed by a stable id/name and `old_string` still
//! matches; every unsafe case is refused with both revision and anchor facts.

use std::path::Path;

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn create_notebook(server: &mut Server, path: &Path, sources: &[&str]) -> String {
    let cells: Vec<Value> = sources
        .iter()
        .map(|source| json!({"cell_type": "code", "source": source}))
        .collect();
    let (err, text, _) = server.call("notebook_create", json!({"path": path, "cells": cells}));
    assert!(!err, "{text}");
    revision_of(&text)
}

/// The cell's Jupyter id from the file on disk (nbformat 4.5+).
fn cell_id(path: &Path, index: usize) -> String {
    let raw = std::fs::read_to_string(path).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    parsed["cells"][index]["id"].as_str().must().to_string()
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).must()
}

fn write_cell(server: &mut Server, path: &Path, cell: Value, old: &str, new: &str, revision: &str) {
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": cell, "old_string": old, "new_string": new,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
}

/// A second writer edits another cell; the stale edit by id still lands on its
/// cell and the user's change survives.
#[test]
fn stale_revision_rebases_by_id_and_keeps_the_other_edit() {
    let dir = temp_dir("rebase-id");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    let id = cell_id(&path, 0);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 1, "old_string": "y = 2", "new_string": "y = 3",
               "revision": base, "format": "json"}),
    );
    assert!(!err, "{text}");
    let current = sc["revision"].as_str().must().to_string();
    assert_ne!(current, base, "the other edit must change the revision");

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(!err, "a stale edit by id must rebase: {text}");
    assert_eq!(sc["rebased"], true, "{sc}");
    assert_eq!(sc["already_applied"], false, "{sc}");
    assert_eq!(sc["anchor_status"], "matched", "{sc}");
    assert_eq!(sc["cell"], 0, "{sc}");
    assert_eq!(sc["base_revision"].as_str().must(), base);
    assert_eq!(sc["previous_revision"].as_str().must(), current);
    assert_ne!(sc["revision"].as_str().must(), current, "{sc}");

    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("x = 2"), "the rebased edit must land: {raw}");
    assert!(
        raw.contains("y = 3") && !raw.contains("y = 2"),
        "the concurrent user edit must survive: {raw}"
    );
}

/// A stale revision with an index is refused: the index may now point at a
/// different cell, and the message says the edit was not applied.
#[test]
fn stale_revision_with_an_index_is_refused() {
    let dir = temp_dir("rebase-index");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let current = tpmcp::fs::read(&path).must().revision;
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "a stale index must be refused: {text}");
    assert_eq!(sc["error"], "rebase_needs_stable_ref", "{sc}");
    assert_eq!(sc["rebase_refused"], "index_ref", "{sc}");
    assert_eq!(sc["expected_revision"].as_str().must(), base);
    assert_eq!(sc["current_revision"].as_str().must(), current);
    assert!(
        text.contains("rebase needs a stable cell reference"),
        "{text}"
    );
    assert!(text.contains("the file changed since your read"), "{text}");
    assert!(text.contains("cell 0 is an index"), "{text}");
    assert!(
        text.contains("Your old_string still matches, so the edit was not applied"),
        "{text}"
    );
    assert!(
        text.contains(
            "if the notebook has no cell ids, re-read and retry with the current revision"
        ),
        "{text}"
    );
    assert!(
        text.contains("A single call that is not racing another writer may still use an index"),
        "{text}"
    );
    assert_eq!(bytes(&path), before, "a refused edit writes nothing");
}

/// A fresh revision with a repeated anchor is the ordinary ambiguity error,
/// now typed so a caller can branch on it.
#[test]
fn fresh_revision_with_an_ambiguous_anchor_is_typed() {
    let dir = temp_dir("rebase-ambiguous");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\nx = 1\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "anchor_ambiguous", "{sc}");
    assert_eq!(sc["anchor_status"], "ambiguous", "{sc}");
    assert_eq!(sc["occurrences"], 2, "{sc}");
    assert_eq!(sc["expected_revision"].as_str().must(), base);
    assert_eq!(sc["current_revision"].as_str().must(), base);
    assert!(
        text.contains("old_string occurs 2 times in cell 0"),
        "{text}"
    );
    assert!(
        text.contains("add more context or set replace_all=true"),
        "{text}"
    );
    assert_eq!(bytes(&path), before);
}

/// Probe C: a fresh revision with `old_string` absent but `new_string`
/// already present for an unrelated reason is a real miss, not a repeat.
#[test]
fn fresh_revision_with_a_present_new_string_is_not_already_applied() {
    let dir = temp_dir("rebase-fresh-present");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\nprint('keep')\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "nope",
               "new_string": "print('keep')", "revision": base, "format": "json"}),
    );
    assert!(err, "a fresh missing anchor must not be masked: {text}");
    assert_eq!(sc["error"], "anchor_not_found", "{sc}");
    assert_eq!(sc["anchor_status"], "not_found", "{sc}");
    assert!(sc.get("already_applied").is_none(), "{sc}");
    assert_eq!(bytes(&path), before);
}

/// A fresh revision with a missing anchor is the typed anchor error, not a
/// revision problem: the message says the file still matches.
#[test]
fn fresh_revision_with_a_missing_anchor_is_typed() {
    let dir = temp_dir("rebase-fresh-missing");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n"]);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "nope", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "anchor_not_found", "{sc}");
    assert_eq!(sc["anchor_status"], "not_found", "{sc}");
    assert!(text.contains("old_string not found in cell 0"), "{text}");
    assert!(
        text.contains("the file is still at the revision you supplied"),
        "{text}"
    );
    assert_eq!(bytes(&path), before);
}

/// A stale revision with the anchor gone reports the anchor and both
/// revisions: the caller sees why the text, not the revision, is the problem.
#[test]
fn stale_revision_with_a_missing_anchor_reports_both_facts() {
    let dir = temp_dir("rebase-missing-anchor");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    let id = cell_id(&path, 0);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let current = tpmcp::fs::read(&path).must().revision;
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 99", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "a missing anchor must be refused: {text}");
    assert_eq!(sc["error"], "anchor_not_found", "{sc}");
    assert_eq!(sc["anchor_status"], "not_found", "{sc}");
    assert_eq!(sc["expected_revision"].as_str().must(), base);
    assert_eq!(sc["current_revision"].as_str().must(), current);
    assert!(text.contains("old_string not found in cell 0"), "{text}");
    assert!(text.contains("the file changed since your read"), "{text}");
    assert!(
        text.contains(&base),
        "the expected revision is named: {text}"
    );
    assert!(
        text.contains(&current),
        "the current revision is named: {text}"
    );
    assert_eq!(bytes(&path), before, "a refused edit writes nothing");
}

/// The user changed the same text; the stale edit must not overwrite it.
#[test]
fn user_change_to_the_same_text_is_refused() {
    let dir = temp_dir("rebase-same-text");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n"]);
    let id = cell_id(&path, 0);
    write_cell(&mut server, &path, json!(0), "x = 1", "x = 9", &base);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "the user's edit must win: {text}");
    assert_eq!(sc["error"], "anchor_not_found", "{sc}");
    assert_eq!(bytes(&path), before);
    assert!(std::fs::read_to_string(&path).must().contains("x = 9"));
}

/// `replace_all` with a stale revision is refused even when the anchor
/// matches and the ref is stable: the match count may have changed.
#[test]
fn replace_all_with_a_stale_revision_is_refused() {
    let dir = temp_dir("rebase-replace-all");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\nx = 1\n", "y = 2\n"]);
    let id = cell_id(&path, 0);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 1", "new_string": "x = 2",
               "replace_all": true, "revision": base, "format": "json"}),
    );
    assert!(err, "a stale replace_all must be refused: {text}");
    assert_eq!(sc["error"], "rebase_unsafe_replace_all", "{sc}");
    assert_eq!(sc["rebase_refused"], "replace_all", "{sc}");
    assert!(
        text.contains("rebase cannot apply replace_all: the file changed since your read"),
        "{text}"
    );
    assert!(text.contains("Retry with a unique old_string"), "{text}");
    assert_eq!(bytes(&path), before, "a refused edit writes nothing");
}

/// Repeating an application is not a conflict: the old text is gone and the
/// new text is already present, so the answer is `already_applied` and no
/// write happens.
#[test]
fn repeating_an_applied_edit_reports_already_applied() {
    let dir = temp_dir("rebase-already-applied");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n"]);
    write_cell(&mut server, &path, json!(0), "x = 1", "x = 2", &base);
    let current = tpmcp::fs::read(&path).must().revision;
    let before = bytes(&path);

    // The same call again, with the now-stale base and an index ref: neither
    // the stale revision nor the positional ref matters when nothing is
    // written.
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(!err, "a repeat must not conflict: {text}");
    assert_eq!(sc["already_applied"], true, "{sc}");
    assert_eq!(sc["rebased"], false, "{sc}");
    assert_eq!(sc["revision"].as_str().must(), current, "no revision bump");
    assert_eq!(bytes(&path), before, "no write, not even a no-op one");
    assert_eq!(
        std::fs::read_to_string(&path)
            .must()
            .matches("x = 2")
            .count(),
        1,
        "exactly one application"
    );
}

/// `cell_set_source` keeps the exact-revision contract: no rebase.
#[test]
fn cell_set_source_has_no_rebase() {
    let dir = temp_dir("rebase-set-source");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 9\n", "revision": base,
               "format": "json"}),
    );
    assert!(err, "cell_set_source must refuse a stale revision: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert!(text.contains("revision conflict"), "{text}");
    assert_eq!(bytes(&path), before);
}

/// A move changes the target's index; resolving by id still lands the stale
/// edit on the moved cell, not on whatever now occupies its old index.
#[test]
fn stale_revision_rebases_a_moved_cell_by_id() {
    let dir = temp_dir("rebase-moved");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let base = create_notebook(&mut server, &path, &["a = 1\n", "b = 2\n", "c = 3\n"]);
    let id = cell_id(&path, 0);
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "from": 0, "to": 2, "revision": base, "format": "json"}),
    );
    assert!(!err, "{text}");
    let current = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "a = 1", "new_string": "a = 10",
               "revision": base, "format": "json"}),
    );
    assert!(!err, "the stale edit must follow the id: {text}");
    assert_eq!(sc["rebased"], true, "{sc}");
    assert_eq!(sc["cell"], 2, "the cell now lives at index 2: {sc}");
    assert_eq!(sc["previous_revision"].as_str().must(), current);
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("a = 10"), "{raw}");
    assert!(
        raw.contains("b = 2") && raw.contains("c = 3"),
        "the other cells are untouched: {raw}"
    );
}

/// The stable reference is not Jupyter-only: a marimo cell name rebases the
/// same way after an unrelated edit.
#[test]
fn stale_revision_rebases_a_marimo_cell_by_name() {
    let dir = temp_dir("rebase-marimo-name");
    let path = dir.join("app.py");
    std::fs::copy("tests/data/marimo/toplevel.py", &path).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let base = sc["revision"].as_str().must().to_string();

    // Another writer edits an unnamed cell by index at the current revision.
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 1, "old_string": "shadow = 1",
               "new_string": "shadow = 2", "revision": base, "format": "json"}),
    );
    assert!(!err, "{text}");
    let current = sc["revision"].as_str().must().to_string();

    // The stale edit addresses the named cell; the name survives the first
    // edit, and the rebase lands on the body it still names.
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "cell_with_ref_and_def", "old_string": "maybe = 1",
               "new_string": "maybe = 2", "revision": base, "format": "json"}),
    );
    assert!(!err, "a stale edit by marimo name must rebase: {text}");
    assert_eq!(sc["rebased"], true, "{sc}");
    assert_eq!(sc["previous_revision"].as_str().must(), current);
    let raw = std::fs::read_to_string(&path).must();
    assert!(raw.contains("shadow = 2"), "the first edit survives: {raw}");
    assert!(
        raw.contains("maybe = 2"),
        "the named cell was edited: {raw}"
    );
    assert!(raw.contains("def cell_with_ref_and_def()"), "{raw}");
}

/// The hidden strict mode refuses every stale edit, like the other tools.
#[test]
fn on_stale_conflict_flag_refuses_the_rebase() {
    let dir = temp_dir("rebase-strict-flag");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &["--on-stale=conflict"]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    let id = cell_id(&path, 0);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "on_stale=conflict must refuse: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(sc["rebase_refused"], "disabled", "{sc}");
    assert!(text.contains("the file changed since your read"), "{text}");
    assert!(text.contains("old_string still matches"), "{text}");
    assert!(!text.contains("revision conflict"), "{text}");
    assert_eq!(bytes(&path), before);
}

/// `TPMCP_ON_STALE=conflict` sets the same strict mode without the flag.
#[test]
fn on_stale_conflict_env_refuses_the_rebase() {
    let dir = temp_dir("rebase-strict-env");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start_with_env(BIN, &[], &[("TPMCP_ON_STALE", "conflict")]);
    let base = create_notebook(&mut server, &path, &["x = 1\n", "y = 2\n"]);
    let id = cell_id(&path, 0);
    write_cell(&mut server, &path, json!(1), "y = 2", "y = 3", &base);
    let before = bytes(&path);

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "x = 1", "new_string": "x = 2",
               "revision": base, "format": "json"}),
    );
    assert!(err, "TPMCP_ON_STALE=conflict must refuse: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(sc["rebase_refused"], "disabled", "{sc}");
    assert_eq!(bytes(&path), before);
}
