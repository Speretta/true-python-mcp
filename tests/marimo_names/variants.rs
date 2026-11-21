//! Name requests across cell formats and shapes: Jupyter ids, the `mo`
//! scaffold shift, NFKC spellings, a name no-op beside a conversion, and an
//! inline def body.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, marimo, read_revision, rename, write};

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
