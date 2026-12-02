//! Session snapshots: `notebook_read(detail=diff)` against the first read,
//! the last read, and a recorded revision.

use serde_json::json;
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn create_notebook(server: &mut Server, path: &std::path::Path) -> String {
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "x = 1\n"},
            {"cell_type": "markdown", "source": "# title\n"},
            {"cell_type": "code", "source": "y = 2\n"}
        ]}),
    );
    assert!(!err, "{text}");
    revision_of(&text)
}

#[test]
fn diff_reports_changes_against_the_first_and_last_read() {
    let dir = temp_dir("session-diff");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let mut revision = create_notebook(&mut server, &path);

    // The first read records the baseline; the JSON view now exposes the
    // exact source shape per cell.
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][0]["source_bytes"], 6, "{text}");
    assert_eq!(read["cells"][0]["ends_with_newline"], true, "{text}");
    assert_eq!(read["cells"][0]["eol"], "lf", "{text}");
    let initial_revision = read["revision"].as_str().must().to_string();

    // Change cell 0.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 10\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    revision = sc["revision"].as_str().must().to_string();

    let (err, text, diff) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "initial", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(diff["base"], "initial", "{text}");
    assert_eq!(diff["base_revision"], initial_revision.as_str(), "{text}");
    assert_eq!(diff["matched_by"], "id", "{text}");
    assert_eq!(diff["changed_count"], 1, "{text}");
    assert_eq!(diff["changed"][0]["cell"], 0, "{text}");
    assert!(
        diff["changed"][0]["diff"]
            .as_str()
            .must()
            .contains("+x = 10"),
        "{text}"
    );

    // Change cell 2; base=last_read is the state recorded by the diff read.
    let (err, text, _sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 2, "source": "y = 20\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let (err, text, last) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "last_read", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(last["changed_count"], 1, "{text}");
    assert_eq!(last["changed"][0]["cell"], 2, "{text}");

    // A revision base resolves the recorded snapshot with that revision.
    let (err, text, base) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": initial_revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(base["changed_count"], 2, "{text}");
}

#[test]
fn an_intermediate_read_revision_is_refused() {
    let dir = temp_dir("session-diff-intermediate");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path);
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    // rev2: recorded as the last read.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 2\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let intermediate = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    // rev3: the last read now; rev2 is no longer retained.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 3\n",
               "revision": intermediate, "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": intermediate, "format": "json"}),
    );
    assert!(err, "an intermediate revision must be refused: {text}");
    assert!(
        text.contains("initial or most recent read revision"),
        "{text}"
    );
    assert!(
        text.contains("intermediate revisions are not retained"),
        "{text}"
    );

    // The current revision is still a valid empty baseline.
    let (err, text, empty) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(empty["changed_count"], 0, "{text}");
}

#[test]
fn an_id_less_diff_reports_index_matching() {
    let dir = temp_dir("session-diff-noids");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {"cell_type": "code", "metadata": {}, "outputs": [], "source": ["x = 1\n"]},
                {"cell_type": "code", "metadata": {}, "outputs": [], "source": ["y = 2\n"]}
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 4
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 10\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let (err, text, diff) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "initial", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(diff["matched_by"], "index", "{text}");
}

#[test]
fn diff_without_a_recorded_baseline_is_an_error() {
    let dir = temp_dir("session-diff-missing");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path);
    // notebook_create does not record a read baseline.
    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "initial"}),
    );
    assert!(err, "diff without a read must be refused: {text}");
    assert!(text.contains("needs a snapshot"), "{text}");

    // The revision just returned by the create is a valid baseline: it names
    // the bytes on disk, so the diff is empty.
    let (err, text, empty) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(empty["changed_count"], 0, "{text}");
}

#[test]
fn diff_rejects_paging_and_diagnostics() {
    let dir = temp_dir("session-diff-args");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let _revision = create_notebook(&mut server, &path);
    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "start": 0}),
    );
    assert!(err, "detail=diff does not page: {text}");
    assert!(text.contains("does not page"), "{text}");
    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "diagnostics": "check"}),
    );
    assert!(err, "detail=diff does not run diagnostics: {text}");
}

#[test]
fn markdown_diff_names_changed_added_and_removed_cells() {
    let dir = temp_dir("session-diff-markdown");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let revision = create_notebook(&mut server, &path);
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    // Change one cell and add one cell.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 10\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_insert",
        json!({"path": path, "index": 3, "cell_type": "code", "source": "z = 3\n",
               "revision": revision}),
    );
    assert!(!err, "{text}");

    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "initial"}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("notebook diff"), "{text}");
    assert!(text.contains("revision: b3:"), "{text}");
    assert!(!text.contains("matching: index"), "{text}");
    assert!(text.contains("### [0] changed"), "{text}");
    assert!(text.contains("### [3] added"), "{text}");
    assert!(text.contains("changed 1, added 1, removed 0"), "{text}");
}
