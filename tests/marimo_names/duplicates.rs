//! What duplication does with a cell name: the checker's duplicate-name
//! warning, the shared name a copy keeps, and the hazardous-name drop.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, marimo, read_revision, rename, write};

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
