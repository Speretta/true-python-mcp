//! marimo cell naming over the wire: `cell_update` names and renames one app
//! cell, the rename touches only the `def` line, the outline carries the name,
//! and `notebook_check` warns about a duplicate. Sibling of
//! tests/tools_cells_restore_markdown.rs.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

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

/// N6: Jupyter has ids, not names. The refusal says so instead of writing a
/// Jupyter cell with a property the format cannot carry.
#[test]
fn jupyter_rejects_a_name() {
    let dir = temp_dir("marimo-name-jupyter");
    let path = write(
        &dir,
        "nb.ipynb",
        &serde_json::to_string(&json!({
            "cells": [{
                "cell_type": "code", "id": "a", "metadata": {}, "outputs": [],
                "execution_count": null, "source": ["x = 1\n"]
            }],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    );
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read(&path).must();

    let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), "sales");
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("Jupyter cells have ids, not names"), "{text}");
    assert_eq!(std::fs::read(&path).must(), before);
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

/// N10: `notebook_check` warns about two cells sharing a name, and stops
/// warning once one is renamed. `_` and `__` are anonymous slots, not names:
/// neither can collide.
#[test]
fn check_warns_about_a_duplicate_cell_name() {
    let dir = temp_dir("marimo-name-duplicate");
    let content = marimo(&[
        "@app.cell\ndef alpha():\n    x = 1\n    return (x,)",
        "@app.cell\ndef alpha():\n    y = 2\n    return (y,)",
        "@app.cell\ndef __():\n    z = 3\n    return (z,)",
        "@app.cell\ndef __():\n    w = 4\n    return (w,)",
    ]);
    let path = write(&dir, "duplicate.py", &content);
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["error_count"], 0, "{sc}");
    assert_eq!(sc["warning_count"], 1, "{sc}");
    let duplicate = sc["findings"]
        .as_array()
        .must()
        .iter()
        .find(|finding| finding["code"] == "duplicate-cell-name")
        .must_msg("a duplicate-cell-name finding");
    assert_eq!(duplicate["severity"], "warning", "{duplicate}");
    assert_eq!(duplicate["cell"], 0, "{duplicate}");
    assert!(
        duplicate["message"].as_str().must().contains("cells 0, 1"),
        "{duplicate}"
    );

    // Renaming one copy clears the warning.
    let revision = read_revision(&mut server, &path);
    let (err, text, _) = rename(&mut server, &path, &revision, json!(1), "beta");
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["warning_count"], 0, "{sc}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"duplicate-cell-name"), "{codes:?}");
}

/// N11: duplicating a named cell keeps the name (losing it silently would be
/// worse), so the two cells share it. The answer says so and names
/// `cell_update.name`; the checker reports the same fact; addressing by the
/// shared name fails as ambiguous until the copy is renamed.
#[test]
fn duplicating_a_named_cell_warns_about_the_shared_name() {
    let dir = temp_dir("marimo-name-duplicate-copy");
    let content = marimo(&["@app.cell\ndef sales_table():\n    print(\"hi\")"]);
    let path = write(&dir, "dup.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert_eq!(sc["name"], "sales_table", "{sc}");
    let warning = sc["warning"].as_str().must();
    assert!(warning.contains("share the name"), "{warning}");
    assert!(
        warning.contains("addressing by that name is ambiguous"),
        "{warning}"
    );
    assert!(
        warning.contains("cell_update.name"),
        "the warning names the fix: {warning}"
    );
    let revision = sc["revision"].as_str().must().to_string();

    // The checker reports the same fact, in the same words. The copy defines
    // no name of its own, so the only finding is the name warning: marimo
    // loads this file.
    let (err, text, check) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(check["error_count"], 0, "{check}");
    assert_eq!(check["warning_count"], 1, "{check}");
    let duplicate = check["findings"]
        .as_array()
        .must()
        .iter()
        .find(|finding| finding["code"] == "duplicate-cell-name")
        .must_msg("a duplicate-cell-name warning");
    assert_eq!(duplicate["severity"], "warning", "{duplicate}");
    let message = duplicate["message"].as_str().must();
    assert!(message.contains("share the name"), "{message}");
    assert!(
        message.contains("addressing by that name is ambiguous"),
        "{message}"
    );
    assert!(message.contains("cell_update.name"), "{message}");

    // Addressing by the shared name is now ambiguous.
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "sales_table", "old_string": "print(\"hi\")",
               "new_string": "print(\"bye\")", "revision": revision}),
    );
    assert!(err, "{text}");
    assert!(text.contains("ambiguous"), "{text}");
    assert!(text.contains("2 cells match"), "{text}");

    // Renaming the copy through cell_update.name resolves it.
    let (err, text, sc) = rename(&mut server, &path, &revision, json!(1), "sales_table_copy");
    assert!(!err, "{text}");
    assert_eq!(sc["previous_name"], "sales_table", "{sc}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "sales_table_copy", "old_string": "print(\"hi\")",
               "new_string": "print(\"bye\")", "revision": revision, "format": "json"}),
    );
    assert!(!err, "the renamed copy is addressable: {text}");
    assert_eq!(sc["cell"], 1, "{sc}");
}

/// N12: a conversion to markdown inserts the `mo` scaffold at index 0; a name
/// requested in the same call follows the converted cell, not its old index.
#[test]
fn a_rename_in_the_same_call_follows_the_mo_scaffold() {
    let dir = temp_dir("marimo-name-scaffold");
    let path = write(
        &dir,
        "scaffold.py",
        &marimo(&["@app.cell\ndef _():\n    x = 1"]),
    );
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown", "name": "prose",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["cell"], 1,
        "the converted cell moved behind the scaffold: {sc}"
    );
    assert_eq!(sc["previous_name"], json!(null), "{sc}");
    assert_eq!(sc["name"], "prose", "{sc}");
    assert_eq!(sc["updated"][0]["index"], 1, "{sc}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("import marimo as mo"),
        "{sc}"
    );

    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"].as_array().must().len(), 2, "{read}");
    assert_eq!(read["cells"][0]["cell_type"], "code", "{read}");
    assert!(read["cells"][0]["name"].is_null(), "{read}");
    assert_eq!(read["cells"][1]["cell_type"], "markdown", "{read}");
    assert_eq!(read["cells"][1]["name"], "prose", "{read}");
    let content = std::fs::read_to_string(&path).must();
    assert!(content.contains("def prose(mo):"), "{content}");
}

/// N13 (F1): Python normalizes identifiers to NFKC. A full-width spelling of
/// a reserved name is that name, a full-width duplicate collides with the
/// existing cell, and a compatibility spelling of a free name is stored in
/// the form the file reports, with the rewrite disclosed.
#[test]
fn names_are_validated_in_the_parser_normal_form() {
    let dir = temp_dir("marimo-name-nfkc");
    let content = marimo(&[
        "@app.cell\ndef sales():\n    total = 1\n    return (total,)",
        "@app.cell\ndef _(total):\n    print(total)",
    ]);
    let path = write(&dir, "nfkc.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    // Full-width "app" is the reserved name `app`, not a new name.
    let (err, text, sc) = rename(&mut server, &path, &revision, json!(1), "ａｐｐ");
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("reserved in a marimo module"), "{text}");

    // Full-width "sales" is the existing name `sales`.
    let (err, text, _) = rename(&mut server, &path, &revision, json!(1), "ｓａｌｅｓ");
    assert!(err, "{text}");
    assert!(text.contains("already uses the name \"sales\""), "{text}");

    // A free compatibility spelling is stored normalized and disclosed in
    // the markdown answer and on re-read.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "name": "ｓａｌｅｓ２", "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("_ -> sales2"), "{text}");
    assert!(
        text.contains("requested name \"ｓａｌｅｓ２\" was normalized to \"sales2\""),
        "{text}"
    );
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][1]["name"], "sales2", "{read}");
    let written = std::fs::read_to_string(&path).must();
    assert!(written.contains("def sales2("), "{written}");
    assert!(!written.contains("ｓａｌｅｓ２"), "{written}");

    // The JSON answer carries the requested spelling beside the stored one.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), "ｒｅｐｏｒｔ");
    assert!(!err, "{text}");
    assert_eq!(sc["name"], "report", "{sc}");
    assert_eq!(sc["requested_name"], "ｒｅｐｏｒｔ", "{sc}");
    assert!(
        sc["summary"].as_str().must().contains("sales -> report"),
        "{sc}"
    );
}

/// N14 (F2): a satisfied name request is not a write, but a property in the
/// same call can still write. The summary reports what changed instead of
/// "nothing was written", and a name no-op is disclosed separately.
#[test]
fn a_no_op_name_does_not_hide_a_conversion_that_wrote() {
    let dir = temp_dir("marimo-name-combined");

    // Same name plus a conversion: the conversion writes.
    let content = marimo(&["@app.cell\ndef sales():\n    total = 1\n    return (total,)"]);
    let path = write(&dir, "same.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown", "name": "sales",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["renamed"], false, "{sc}");
    assert_eq!(sc["name"], "sales", "{sc}");
    assert_ne!(sc["revision"], revision, "the conversion wrote: {sc}");
    assert_eq!(
        sc["summary"], "updated 1 cell(s)",
        "the summary follows the conversion, not the name no-op: {sc}"
    );
    let written = std::fs::read_to_string(&path).must();
    assert!(written.contains("def sales(mo):"), "{written}");
    assert!(written.contains("mo.md("), "{written}");

    // Clearing plus a conversion: the rename writes together with it.
    let content = marimo(&["@app.cell\ndef sales():\n    total = 1\n    return (total,)"]);
    let path = write(&dir, "clear.py", &content);
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown", "name": "",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["renamed"], true, "{sc}");
    assert!(
        sc["summary"]
            .as_str()
            .must()
            .contains("sales -> _; updated 1 cell(s)"),
        "{sc}"
    );

    // Clearing an already-anonymous cell plus a conversion: only the
    // conversion changed, and the markdown answer says the name was already
    // anonymous without claiming nothing was written.
    let content = marimo(&["@app.cell\ndef _():\n    total = 1\n    return (total,)"]);
    let path = write(&dir, "anonymous.py", &content);
    let revision = read_revision(&mut server, &path);
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown", "name": "",
               "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("updated 1 cell(s)"), "{text}");
    assert!(!text.contains("nothing was written"), "{text}");
    assert!(
        text.contains("name unchanged: cell 1 (0-based) was already anonymous"),
        "{text}"
    );
}

/// N15 (F3): a payload from the previous version still restores. `_`/`__` are
/// the anonymous slot and are dropped; reserved and dunder names were legal in
/// an old payload and are written back; a compatibility spelling is normalized
/// and disclosed. The refusal only applies to a name the caller chooses now.
#[test]
fn legacy_restore_names_are_not_refused() {
    let dir = temp_dir("marimo-legacy-name");
    let path = write(&dir, "legacy.py", &marimo(&[]));
    let mut server = Server::start(BIN, &[]);

    let payload = |name: &str| {
        json!({
            "index": 0,
            "cell_type": "code",
            "source": "x = 1",
            "extra": {"marimo": {"kind": "cell", "name": name}},
        })
    };

    // A legacy `def __()` cell restored from its payload: the anonymous slot
    // is dropped and said so; the file carries marimo's current `def _()`.
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("__"), "revision": revision, "format": "json"}),
    );
    assert!(
        !err,
        "the only copy of a legacy anonymous cell must restore: {text}"
    );
    assert!(
        sc["name_note"].as_str().must().contains("anonymous slot"),
        "{sc}"
    );
    assert_eq!(sc["idempotent"], false, "{sc}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(read["cells"][0]["name"].is_null(), "{read}");
    assert!(
        std::fs::read_to_string(&path).must().contains("def _():"),
        "{read}"
    );

    // A reserved module name and a dunder name were legal in an old payload:
    // both restore instead of being refused as a new choice.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("app"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "a reserved payload name must restore: {text}");
    let app = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][app]["name"], "app", "{read}");
    let app_warning = sc["name_warning"].as_str().must();
    assert!(app_warning.contains("marimo module binding"), "{sc}");
    assert!(app_warning.contains("shadows"), "{sc}");
    assert!(app_warning.contains("cell_update.name"), "{sc}");
    assert!(
        std::fs::read_to_string(&path).must().contains("def app():"),
        "{read}"
    );

    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("__foo"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "a dunder payload name must restore: {text}");
    let dunder = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][dunder]["name"], "__foo", "{read}");

    // A compatibility spelling restores normalized, and the answer says so.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("ｓａｌｅｓ"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["name_note"]
            .as_str()
            .must()
            .contains("was normalized to \"sales\""),
        "{sc}"
    );
    let sales = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][sales]["name"], "sales", "{read}");
    assert!(
        std::fs::read_to_string(&path)
            .must()
            .contains("def sales():"),
        "{read}"
    );

    // A compatibility spelling whose NFKC form is a keyword (Python stores
    // `class`) restores with its spelling in the header, because the
    // normalized spelling would not parse. A read reports the NFKC name.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("ｃｌａｓｓ"), "revision": revision,
               "format": "json"}),
    );
    assert!(
        !err,
        "a payload whose NFKC form is a keyword must restore: {text}"
    );
    assert!(
        sc["name_note"]
            .as_str()
            .must()
            .contains("was normalized to \"class\""),
        "{sc}"
    );
    let keyword_warning = sc["name_warning"].as_str().must();
    assert!(keyword_warning.contains("Python keyword"), "{sc}");
    assert!(
        keyword_warning.contains("cell_duplicate drops the name"),
        "{sc}"
    );
    let keyword = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][keyword]["name"], "class", "{read}");
    assert!(
        std::fs::read_to_string(&path)
            .must()
            .contains("def ｃｌａｓｓ("),
        "{read}"
    );
}

/// N16 (F6): a cell whose body starts on the `def` line has no renameable
/// header; the refusal names that and writes nothing.
#[test]
fn an_inline_def_body_cannot_be_renamed() {
    let dir = temp_dir("marimo-inline-def");
    let content = marimo(&["@app.cell\ndef _(): return (x,)"]);
    let path = write(&dir, "inline.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let (err, text, sc) = rename(&mut server, &path, &revision, json!(0), "renamed");
    assert!(err, "{text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(
        text.contains("header is not a function definition"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).must(),
        content,
        "the refusal must not write"
    );
}

/// N17: a legacy name a copy cannot carry is dropped on the copy instead of
/// writing `def app()` (which shadows the app) or `def class()` (which cannot
/// parse); the answer names the drop and the source keeps its name.
#[test]
fn duplicating_a_hazardous_name_keeps_the_copy_anonymous() {
    let dir = temp_dir("marimo-name-copy-drop");

    // A reserved module binding.
    let content = marimo(&["@app.cell\ndef app():\n    x = 1\n    return (x,)"]);
    let path = write(&dir, "reserved.py", &content);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc["name"].is_null(), "{sc}");
    assert_eq!(sc["name_dropped"], "app", "{sc}");
    let warning = sc["warning"].as_str().must();
    assert!(warning.contains("cannot keep the name `app`"), "{warning}");
    assert!(warning.contains("anonymous"), "{warning}");
    assert!(warning.contains("cell_update.name"), "{warning}");
    let written = std::fs::read_to_string(&path).must();
    assert_eq!(
        written.matches("def app():").count(),
        1,
        "the copy must not write a second def app(): {written}"
    );
    assert!(written.contains("def _():"), "{written}");

    // A restored compatibility spelling whose normalized form is a keyword.
    let content = marimo(&["@app.cell\ndef ｃｌａｓｓ():\n    x = 1\n    return (x,)"]);
    let path = write(&dir, "keyword.py", &content);
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc["name"].is_null(), "{sc}");
    assert_eq!(sc["name_dropped"], "class", "{sc}");
    let warning = sc["warning"].as_str().must();
    assert!(
        warning.contains("cannot keep the name `class`"),
        "{warning}"
    );
    let written = std::fs::read_to_string(&path).must();
    assert!(
        !written.contains("def class():"),
        "the copy must never write an unparseable def class(): {written}"
    );
    assert_eq!(written.matches("def ｃｌａｓｓ(").count(), 1, "{written}");
    assert!(written.contains("def _():"), "{written}");
}
