//! A marimo cell whose whole body is its trailing `return` (a "stale return"
//! file: marimo's own IR reports the cell as empty). tpmcp must show the
//! expression, and must not destroy it on edit, duplicate, delete or restore.
//!
//! The read representation is the folded source: the cell's editable source
//! IS its `return <expr>` statement, so markdown and JSON show the same line
//! and `cell_set_source` / `cell_edit` address it directly.

use tpmcp::notebook::{Notebook, open};
use tpmcp_test_support::{Must, Server, fail, temp_dir};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

/// Cell 0 is the return-only cell under test; cell 1 is the regression
/// guard: a real body followed by a `return`.
const SRC: &str = r#"import marimo

__generated_with = "0.25.2"
app = marimo.App()


@app.cell
def sales_table(rows):
    return [row["total"] for row in rows]


@app.cell
def doubled(rows):
    totals = [row["total"] * 2 for row in rows]
    return (totals,)


if __name__ == "__main__":
    app.run()
"#;

const RETURN_ONLY: &str = "return [row[\"total\"] for row in rows]";
const REAL_BODY: &str = "totals = [row[\"total\"] * 2 for row in rows]";

fn write_fixture(tag: &str) -> std::path::PathBuf {
    let path = temp_dir(tag).join("app.py");
    std::fs::write(&path, SRC).must();
    path
}

/// The lines of the block that starts at the cell's `def` line: everything up
/// to the next `@app.` decorator or the run guard, without trailing blank
/// lines.
fn cell_block<'a>(source: &'a str, def_line: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim_start() == def_line)
        .unwrap_or_else(|| fail(format!("no {def_line:?} in:\n{source}")));
    let block: Vec<&str> = lines[start..]
        .iter()
        .copied()
        .take_while(|line| !line.starts_with("@app.") && !line.starts_with("if __name__"))
        .collect();
    let keep = block.iter().rposition(|line| !line.is_empty()).unwrap_or(0) + 1;
    block[..keep].to_vec()
}

/// Compile a serialized notebook with the system `python3`. Skips when
/// python3 is absent, like the ground-truth helpers.
fn assert_compiles(tag: &str, source: &str) {
    let dir = temp_dir(&format!("marimo-return-only-compile-{tag}"));
    let path = dir.join("edited.py");
    std::fs::write(&path, source).must();
    let output = std::process::Command::new("python3")
        .args([
            "-c",
            "import sys; compile(open(sys.argv[1], encoding='utf-8').read(), sys.argv[1], 'exec')",
            path.to_str().must(),
        ])
        .output();
    match output {
        Ok(output) => assert!(
            output.status.success(),
            "python3 rejected the edited file: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("note: skipping python3 compile check (python3 absent)");
        }
        Err(error) => fail(format!("spawn python3: {error}")),
    }
}

/// Symptom 1: `notebook_read` showed the cell source as `''`. The return-only
/// body is now the source, identically in markdown and JSON, and an unedited
/// file still serializes byte-for-byte.
#[test]
fn read_shows_a_return_only_body_in_markdown_and_json() {
    let notebook = open(SRC).must();
    assert_eq!(notebook.cells()[0].source_text(), RETURN_ONLY);
    // Requirement 5: no loss on no-op. An unedited file is byte-identical.
    assert_eq!(notebook.serialize(), SRC);

    let path = write_fixture("marimo-return-only-read");
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source"], RETURN_ONLY, "{sc}");
    assert_eq!(sc["cells"][0]["line_count"], 1, "{sc}");
    // The real-body cell is unchanged: its return stays the generated suffix.
    assert_eq!(sc["cells"][1]["source"], REAL_BODY, "{sc}");

    let (err, text, _) = server.call("notebook_read", json!({"path": path, "detail": "full"}));
    assert!(!err, "{text}");
    assert!(
        text.contains(&format!("   1 | {RETURN_ONLY}")),
        "markdown read must show the return line with its number: {text}"
    );
    // The brief view shows the same content, unnumbered.
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    assert!(text.contains(RETURN_ONLY), "{text}");
    // Reading never rewrites: the file still carries the original bytes.
    assert_eq!(std::fs::read_to_string(&path).must(), SRC);
}

/// Symptom 2: `cell_set_source` used to write the new body above the old
/// return, leaving two returns (the second dead) and a stale value. The edit
/// now keeps exactly one return, and the file compiles.
#[test]
fn set_source_rewrites_the_return_shape_and_the_file_compiles() {
    let path = write_fixture("marimo-return-only-set-source");
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_owned();

    // The caller rewrites the expression the read showed, keeping its return.
    let edited = "return [row[\"total\"] * 3 for row in rows]";
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": edited, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], edited, "{sc}");
    assert_eq!(sc["line_count"], 1, "{sc}");

    let written = std::fs::read_to_string(&path).must();
    assert_eq!(
        cell_block(&written, "def sales_table(rows):"),
        vec![
            "def sales_table(rows):",
            "    return [row[\"total\"] * 3 for row in rows]",
        ],
        "exactly one return, and it is the new expression:\n{written}"
    );
    assert_compiles("set-source-expression", &written);

    // A caller who writes a plain body (no defs, no return) gets marimo
    // 0.26.0's shape: the bare return is stripped, and the file must not keep
    // returning the old value.
    let revision = sc["revision"].as_str().must().to_owned();
    let plain = "[row[\"total\"] for row in rows]";
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": plain, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], plain, "{sc}");
    let written = std::fs::read_to_string(&path).must();
    assert_eq!(
        cell_block(&written, "def sales_table(rows):"),
        vec![
            "def sales_table(rows):",
            "    [row[\"total\"] for row in rows]",
        ],
        "marimo 0.26.0 strips the bare return; the old expression must not survive:\n{written}"
    );
    // One occurrence in this cell, one in the untouched real-body cell.
    assert_eq!(written.matches("row[\"total\"]").count(), 2, "{written}");
    assert_compiles("set-source-body", &written);
}

/// Symptom 3: `cell_duplicate` produced `def _(): return`, losing the
/// parameter list and the expression. The copy keeps the header and the
/// return.
#[test]
fn duplicate_keeps_the_header_parameters_and_return_expression() {
    let path = write_fixture("marimo-return-only-duplicate");
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, sc) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 0, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell"], 1, "{sc}");
    assert!(sc["id"].is_null(), "marimo has no ids: {sc}");

    let written = std::fs::read_to_string(&path).must();
    let defs: Vec<&str> = written
        .lines()
        .filter(|line| line.trim_start().starts_with("def sales_table"))
        .collect();
    assert_eq!(
        defs,
        vec!["def sales_table(rows):", "def sales_table(rows):"],
        "the copy keeps the name and parameters:\n{written}"
    );
    assert_eq!(
        written.matches(RETURN_ONLY).count(),
        2,
        "the copy keeps the return expression:\n{written}"
    );
    // The copy is the whole cell, not an empty `def _(): return`.
    let copy_start = written
        .match_indices("def sales_table(rows):")
        .nth(1)
        .map(|(offset, _)| offset)
        .must();
    assert_eq!(
        cell_block(&written[copy_start..], "def sales_table(rows):"),
        vec![
            "def sales_table(rows):",
            "    return [row[\"total\"] for row in rows]",
        ],
        "{written}"
    );
    assert_compiles("duplicate", &written);
}

/// Symptom 4: `cell_delete` + `cell_restore` produced `def sales_table():
/// return`, losing the parameters and the expression. The restore payload is
/// unchanged (source plus `extra.marimo.name`, no schema change) and restore
/// reproduces the original file byte-for-byte.
#[test]
fn delete_payload_and_restore_keep_name_parameters_and_expression() {
    let path = write_fixture("marimo-return-only-restore");
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [0], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload: Value = sc["deleted"][0].clone();
    assert_eq!(payload["cell_type"], "code", "{sc}");
    assert_eq!(payload["source"], RETURN_ONLY, "{sc}");
    assert_eq!(payload["extra"]["marimo"]["kind"], "cell", "{sc}");
    assert_eq!(
        payload["extra"]["marimo"]["name"], "sales_table",
        "the name travels in the existing extra map: {sc}"
    );
    // The payload keeps its four fields: no schema change.
    let mut fields: Vec<&str> = payload
        .as_object()
        .must()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        vec!["cell_type", "extra", "index", "source"],
        "{sc}"
    );

    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, _) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let restored = std::fs::read_to_string(&path).must();
    assert_eq!(restored, SRC, "restore reproduces the original file");
    assert!(!restored.contains("def sales_table():\n"), "{restored}");
    assert_compiles("restore", &restored);
}

/// Regression guard: a cell with a real body followed by a return keeps its
/// body-only source, and an edit with the same graph footprint changes
/// exactly the edited line, not the return.
#[test]
fn a_real_body_followed_by_a_return_is_unaffected() {
    let notebook = open(SRC).must();
    assert_eq!(notebook.cells()[1].source_text(), REAL_BODY);

    let path = write_fixture("marimo-return-only-regression");
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_owned();
    let edited = "totals = [row[\"total\"] * 4 for row in rows]";
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 1, "source": edited, "revision": revision,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    let written = std::fs::read_to_string(&path).must();
    let changed: Vec<(&str, &str)> = SRC
        .lines()
        .zip(written.lines())
        .filter(|(before, after)| before != after)
        .collect();
    assert_eq!(
        changed,
        vec![(
            "    totals = [row[\"total\"] * 2 for row in rows]",
            "    totals = [row[\"total\"] * 4 for row in rows]",
        )],
        "the return line and the line count are untouched:\n{written}"
    );
    assert_eq!(SRC.lines().count(), written.lines().count(), "{written}");
    assert!(written.contains("    return (totals,)"), "{written}");
    // The return-only neighbour is untouched.
    assert_eq!(written.matches(RETURN_ONLY).count(), 1, "{written}");
    assert_compiles("regression", &written);
}

/// The surgical edit path addresses the folded return line like any other
/// source line: replacing the expression leaves exactly one return.
#[test]
fn cell_edit_reaches_the_return_expression() {
    let path = write_fixture("marimo-return-only-cell-edit");
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "row[\"total\"]",
               "new_string": "row[\"amount\"]", "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let diff = sc["diff"].as_str().must();
    assert!(diff.contains("-return [row[\"total\"]"), "{diff}");
    assert!(diff.contains("+return [row[\"amount\"]"), "{diff}");
    let written = std::fs::read_to_string(&path).must();
    assert_eq!(
        cell_block(&written, "def sales_table(rows):"),
        vec![
            "def sales_table(rows):",
            "    return [row[\"amount\"] for row in rows]",
        ],
        "{written}"
    );
    assert_compiles("cell-edit", &written);
}

/// Converting the file to Jupyter must not paste a module-level `return`
/// (invalid at Jupyter's top level) into the target: the return's value
/// expression is what the marimo cell computes, so that is what converts.
#[test]
fn conversion_to_jupyter_keeps_the_value_expression() {
    let dir = temp_dir("marimo-return-only-convert");
    let path = dir.join("app.py");
    let target = dir.join("app.ipynb");
    std::fs::write(&path, SRC).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": path, "format": "json"}),
    );
    assert!(!err, "{text}");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&target).must()).must();
    let sources: Vec<String> = raw["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| {
            cell["source"]
                .as_array()
                .must()
                .iter()
                .map(|line| line.as_str().must().to_string())
                .collect::<String>()
        })
        .collect();
    assert_eq!(
        sources[0], "[row[\"total\"] for row in rows]",
        "the value expression converts, not a module-level return: {raw}"
    );
    assert!(
        !sources.iter().any(|source| source.contains("return [")),
        "{raw}"
    );
}

/// A markdown cell's source is text, not Python: text that happens to end in
/// a `return` keeps its `mo.md(...)` wrapper through an edit.
#[test]
fn markdown_text_ending_in_return_stays_markdown() {
    let dir = temp_dir("marimo-return-only-markdown");
    let path = dir.join("app.py");
    let src = concat!(
        "import marimo\n",
        "\n",
        "__generated_with = \"0.25.2\"\n",
        "app = marimo.App()\n",
        "\n",
        "\n",
        "@app.cell\n",
        "def _():\n",
        "    import marimo as mo\n",
        "\n",
        "    return (mo,)\n",
        "\n",
        "\n",
        "@app.cell(hide_code=True)\n",
        "def _(mo):\n",
        "    mo.md(r\"\"\"\n",
        "    return 42\n",
        "    \"\"\")\n",
        "    return\n",
        "\n",
        "\n",
        "if __name__ == \"__main__\":\n",
        "    app.run()\n",
    );
    std::fs::write(&path, src).must();
    let mut server = Server::start(BIN, &[]);
    let (_, _, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert_eq!(sc["cells"][1]["cell_type"], "markdown", "{sc}");
    assert_eq!(sc["cells"][1]["source"], "return 42", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 1, "source": "return 43", "revision": revision}),
    );
    assert!(!err, "{text}");
    let written = std::fs::read_to_string(&path).must();
    assert_eq!(written.matches("mo.md(r\"\"\"").count(), 1, "{written}");
    assert!(written.contains("    return 43\n"), "{written}");
    assert!(
        !written.contains("\ndef _(mo):\n    return 43"),
        "the text must stay wrapped, not become code: {written}"
    );
}
