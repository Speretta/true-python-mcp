//! marimo cell naming over the wire: `cell_update` names and renames one app
//! cell, the rename touches only the `def` line, the outline carries the name,
//! and `notebook_check` warns about a duplicate. Sibling of
//! tests/tools_cells_restore_markdown.rs.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[path = "marimo_names/duplicates.rs"]
mod duplicates;
#[path = "marimo_names/restore.rs"]
mod restore;
#[path = "marimo_names/variants.rs"]
mod variants;

/// The marimo file scaffold: `HEADER`, the blocks, then `GUARD`.
const HEADER: &str = "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n";
const GUARD: &str = "\n\nif __name__ == \"__main__\":\n    app.run()\n";

/// A marimo notebook whose cells are exactly `blocks`.
fn marimo(blocks: &[&str]) -> String {
    let mut text = HEADER.to_string();
    for block in blocks {
        text.push_str("\n\n");
        text.push_str(block);
    }
    text.push_str(GUARD);
    text
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).must();
    path
}

/// The revision `notebook_read` reports for `path`.
fn read_revision(server: &mut Server, path: &Path) -> String {
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    sc["revision"].as_str().must().to_string()
}

/// A rename request for one cell, as JSON.
fn rename(
    server: &mut Server,
    path: &Path,
    revision: &str,
    cell: Value,
    name: &str,
) -> (bool, String, Value) {
    server.call(
        "cell_update",
        json!({"path": path, "cells": [cell], "name": name, "revision": revision,
               "format": "json"}),
    )
}

/// A cell block with every header feature a rename must not disturb:
/// decorator arguments, `async`, positional-only (`/`), keyword-only (`*`)
/// and variadic (`**options`) markers, parameter annotations and defaults,
/// and a return annotation.
const ASYNC_HEADER: &str = "async def sales_table(sales: list[dict], /, *, limit: int = 10, \
                            **options) -> tuple[int, str]:";
const ASYNC_CELL: &str = concat!(
    "@app.cell(hide_code=False, column=1)\n",
    "async def sales_table(sales: list[dict], /, *, limit: int = 10, **options) -> tuple[int, str]:\n",
    "    total = len(sales)\n",
    "    return (total, \"ok\")",
);

/// The changed lines between two files, as `(before, after)` pairs. The line
/// count must not change: a rename may not add or drop lines.
fn line_changes(before: &str, after: &str) -> Vec<(String, String)> {
    let before: Vec<&str> = before.lines().collect();
    let after: Vec<&str> = after.lines().collect();
    assert_eq!(
        before.len(),
        after.len(),
        "the line count changed:\n{after:#?}"
    );
    before
        .iter()
        .zip(&after)
        .filter(|(old, new)| old != new)
        .map(|(old, new)| ((*old).to_string(), (*new).to_string()))
        .collect()
}

/// N1: a code cell and a markdown cell rename. Only the `def` line differs:
/// the decorator arguments, `async`, every parameter's text (markers,
/// annotations, defaults) and the return annotation survive byte-for-byte,
/// and a non-canonical `mo.md(...)` body is not normalized. The answer names
/// the old and new name and echoes the new header; the outline shows the name
/// without a second full read, and the new name addresses the cell.
#[test]
fn rename_changes_only_the_def_line_and_the_outline_shows_it() {
    let dir = temp_dir("marimo-rename");
    let original = marimo(&[
        ASYNC_CELL,
        "@app.cell(hide_code=True)\ndef _(mo):\n    mo.md(\"# Sales\")",
        "@app.cell\ndef _(total):\n    print(total)",
    ]);
    let path = write(&dir, "sales.py", &original);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), "sales_table_2025");
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 0, "{sc}");
    assert_eq!(sc["previous_name"], "sales_table", "{sc}");
    assert_eq!(sc["name"], "sales_table_2025", "{sc}");
    assert_eq!(sc["renamed"], true, "{sc}");
    assert!(
        sc["header"]
            .as_str()
            .must()
            .contains("async def sales_table_2025("),
        "{sc}"
    );
    assert!(
        sc["summary"]
            .as_str()
            .must()
            .contains("renamed cell 0 (0-based): sales_table -> sales_table_2025"),
        "{sc}"
    );

    let renamed = std::fs::read_to_string(&path).must();
    assert_eq!(
        line_changes(&original, &renamed),
        vec![(
            ASYNC_HEADER.to_string(),
            ASYNC_HEADER.replace("sales_table(", "sales_table_2025("),
        )],
        "only the def line may change:\n{renamed}"
    );
    assert!(
        renamed.contains("@app.cell(hide_code=False, column=1)"),
        "the decorator arguments survive: {renamed}"
    );

    // The markdown cell renames too. Its wrapper is deliberately not the
    // canonical `r"""` shape: the body must not be regenerated.
    let revision = sc["revision"].as_str().must().to_string();
    let before_markdown = renamed;
    let (err, text, sc) = rename(&mut server, &path, &revision, json!(1), "intro");
    assert!(!err, "{text}");
    assert_eq!(sc["previous_name"], json!(null), "{sc}");
    assert_eq!(sc["name"], "intro", "{sc}");
    assert!(
        sc["header"].as_str().must().contains("def intro(mo):"),
        "{sc}"
    );
    let renamed = std::fs::read_to_string(&path).must();
    assert_eq!(
        line_changes(&before_markdown, &renamed),
        vec![("def _(mo):".to_string(), "def intro(mo):".to_string())],
        "only the markdown def line may change:\n{renamed}"
    );
    assert!(
        renamed.contains("mo.md(\"# Sales\")"),
        "the markdown body is untouched: {renamed}"
    );

    // The outline carries both names: verifying a rename needs no full read.
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "outline", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["name"], "sales_table_2025", "{sc}");
    assert_eq!(sc["cells"][1]["name"], "intro", "{sc}");
    let (err, text, _) = server.call("notebook_read", json!({"path": path, "detail": "outline"}));
    assert!(!err, "{text}");
    assert!(text.contains("name sales_table_2025"), "{text}");
    assert!(text.contains("name intro"), "{text}");

    // The new name is a stable reference: a surgical edit addresses it.
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "sales_table_2025", "old_string": "len(sales)",
               "new_string": "len(sales) + 0", "revision": revision, "format": "json"}),
    );
    assert!(!err, "the renamed cell must be addressable by name: {text}");
    assert_eq!(sc["cell"], 0, "{sc}");

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"duplicate-cell-name"), "{codes:?}");
}

/// N2: an empty name clears the cell back to `def _()`; the answer reports
/// `name: null`, and the markdown answer spells the move `sales -> _`.
#[test]
fn clearing_a_name_writes_the_anonymous_def_and_reports_null() {
    let dir = temp_dir("marimo-clear-name");
    let path = write(
        &dir,
        "named.py",
        &marimo(&["@app.cell\ndef sales():\n    total = 1\n    return (total,)"]),
    );
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "name": "", "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("renamed cell 0 (0-based): sales -> _"),
        "{text}"
    );
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(sc["cells"][0]["name"].is_null(), "{sc}");
    let content = std::fs::read_to_string(&path).must();
    assert!(content.contains("def _():"), "{content}");
    assert!(!content.contains("def sales():"), "{content}");
}

/// N3: asking for the name a cell already has is a no-op: the bytes, the
/// revision and the mtime survive, and the answer says nothing was written.
/// Clearing an already-anonymous cell is the same no-op.
#[test]
fn the_same_name_is_a_no_op_without_a_write() {
    let dir = temp_dir("marimo-name-noop");
    let path = write(
        &dir,
        "named.py",
        &marimo(&[
            "@app.cell\ndef sales():\n    total = 1\n    return (total,)",
            "@app.cell\ndef _(total):\n    print(total)",
        ]),
    );
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read(&path).must();
    let modified_before = std::fs::metadata(&path).must().modified().must();

    let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), "sales");
    assert!(!err, "{text}");
    assert_eq!(sc["renamed"], false, "{sc}");
    assert_eq!(
        sc["revision"], revision,
        "the no-op keeps the revision: {sc}"
    );
    assert!(
        sc["summary"]
            .as_str()
            .must()
            .contains("is already named sales; nothing was written"),
        "{sc}"
    );
    assert_eq!(
        std::fs::read(&path).must(),
        before,
        "the file must not change"
    );
    assert_eq!(
        std::fs::metadata(&path).must().modified().must(),
        modified_before,
        "the no-op must not touch the file"
    );

    // Clearing an anonymous cell: nothing to clear.
    let (err, text, sc) = rename(&mut server, &path, &revision, json!(1), "");
    assert!(!err, "{text}");
    assert_eq!(sc["renamed"], false, "{sc}");
    assert_eq!(sc["revision"], revision, "{sc}");
    assert!(
        sc["summary"]
            .as_str()
            .must()
            .contains("is already anonymous; nothing was written"),
        "{sc}"
    );
}

/// N4: a name another cell already carries is refused, whichever kind holds
/// it, and the file is untouched.
#[test]
fn a_taken_name_is_refused() {
    let dir = temp_dir("marimo-name-taken");
    let content = marimo(&[
        "@app.cell\ndef alpha():\n    x = 1\n    return (x,)",
        "@app.cell\ndef beta():\n    y = 2\n    return (y,)",
        "@app.function\ndef helper(value):\n    return value",
    ]);
    let path = write(&dir, "taken.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    for holder in ["alpha", "helper"] {
        let (err, text, sc) = rename(&mut server, &path, &revision, json!(1), holder);
        assert!(err, "a taken name must refuse: {text}");
        assert_eq!(sc["error"], "invalid_input", "{sc}");
        assert!(
            text.contains("already uses the name") && text.contains(holder),
            "{text}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&path).must(),
        content,
        "a refusal must not write"
    );
}

/// N5: every rule of the name grammar is enforced before the file is touched:
/// Python keywords (and the constants), the anonymous `_`/`__`, a dunder
/// prefix, the module's own bindings, and non-identifiers.
#[test]
fn invalid_names_are_refused() {
    let dir = temp_dir("marimo-name-invalid");
    let content = marimo(&["@app.cell\ndef sales():\n    total = 1\n    return (total,)"]);
    let path = write(&dir, "invalid.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    for name in [
        "class",
        "None",
        "True",
        "False",
        "_",
        "__",
        "__meta",
        "__dunder__",
        "app",
        "marimo",
        "setup",
        "1bad",
        "has space",
    ] {
        let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), name);
        assert!(err, "{name:?} must be refused: {text}");
        assert_eq!(sc["error"], "invalid_input", "{name:?}: {sc}");
    }
    // F5: the dunder refusal states tpmcp's own rule, not a marimo claim:
    // `__meta` is a normal, addressable name in a hand-written file.
    let (err, text, _) = rename(&mut server, &path, &revision, json!(0), "__meta");
    assert!(err, "{text}");
    assert!(text.contains("this call accepts no dunder name"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&path).must(),
        content,
        "refusals must not write"
    );
}

/// N7: only an app cell can be named. A setup, function, class or broken
/// block keeps its shape, because renaming it would change what it is.
#[test]
fn block_kinds_cannot_be_named() {
    let dir = temp_dir("marimo-name-kinds");
    let content = marimo(&[
        "with app.setup:\n    import math",
        "@app.cell\ndef _():\n    x = 1\n    return (x,)",
        "@app.function\ndef helper(value):\n    return value",
        "@app.class_definition\nclass Thing:\n    pass",
    ]);
    let path = write(&dir, "kinds.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    for (cell, kind) in [(0, "setup"), (2, "function"), (3, "class")] {
        let (err, text, sc) = rename(&mut server, &path, &revision, json!(cell), "renamed");
        assert!(err, "a {kind} block must refuse: {text}");
        assert_eq!(sc["error"], "invalid_input", "{sc}");
        assert!(
            text.contains(&format!("marimo {kind} block")),
            "the refusal names the kind: {text}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&path).must(),
        content,
        "refusals must not write"
    );

    // A broken block (whole-file syntax error) is read-only too.
    let broken = write(
        &dir,
        "broken.py",
        &std::fs::read_to_string("tests/data/marimo/broken.py").must(),
    );
    let broken_revision = read_revision(&mut server, &broken);
    let (err, text, _) = rename(&mut server, &broken, &broken_revision, json!(1), "renamed");
    assert!(err, "{text}");
    assert!(text.contains("marimo broken block"), "{text}");
}

/// N8: a name is one cell's identity. `cells` omitted (every code cell) and a
/// multi-cell list are both refused before the file is read for mutation.
#[test]
fn name_requires_exactly_one_target() {
    let dir = temp_dir("marimo-name-arity");
    let content = marimo(&[
        "@app.cell\ndef alpha():\n    x = 1\n    return (x,)",
        "@app.cell\ndef beta():\n    y = 2\n    return (y,)",
    ]);
    let path = write(&dir, "arity.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "name": "renamed", "revision": revision, "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("exactly one reference"), "{text}");

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0, 1], "name": "renamed", "revision": revision,
               "format": "json"}),
    );
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("exactly one reference"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), content);
}

/// N9: a rename is a full-revision write like every other tool: an older
/// revision conflicts and writes nothing (no rebase, because an anchor cannot
/// prove which cell the caller meant).
#[test]
fn a_stale_revision_conflicts() {
    let dir = temp_dir("marimo-name-stale");
    let path = write(
        &dir,
        "stale.py",
        &marimo(&["@app.cell\ndef sales():\n    total = 1\n    return (total,)"]),
    );
    let mut server = Server::start(BIN, &[]);
    let stale = read_revision(&mut server, &path);
    let (err, text, sc) = rename(&mut server, &path, &stale, json!(0), "sales_2025");
    assert!(!err, "{text}");
    let current = sc["revision"].as_str().must().to_string();
    assert_ne!(current, stale, "{sc}");
    let after = std::fs::read(&path).must();

    let (err, text, sc) = rename(&mut server, &path, &stale, json!(0), "sales_2026");
    assert!(err, "{text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(std::fs::read(&path).must(), after, "nothing was written");
}
