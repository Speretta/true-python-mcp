//! The marimo markdown-cell contract: raw Markdown in, one wrapper out.
//! A pasted constant `mo.md("...")` is unwrapped, an interpolated wrapper is
//! refused with the route that works, and `notebook_check` names a file that
//! would render a wrapper or a placeholder literally.

use tpmcp_test_support::{Must, Server, ground_truth_python, run_python, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[path = "marimo_markdown_contract/full_range.rs"]
mod full_range;

use serde_json::json;

fn marimo_file(markdown_body: &str) -> String {
    format!(
        "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n@app.cell\ndef _():\n    import marimo as mo\n\n    return (mo,)\n\n\n@app.cell(hide_code=True)\ndef _(mo):\n    mo.md(r\"\"\"\n{markdown_body}\n    \"\"\")\n    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n"
    )
}

#[test]
fn create_unwraps_a_constant_markdown_wrapper() {
    let dir = temp_dir("marimo-markdown-unwrap");
    let path = dir.join("summary.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [
                {"cell_type": "markdown", "source": "mo.md(\"# Sales summary\")"},
                {"cell_type": "code", "source": "rows = [1, 2, 3]\ntotal = sum(rows)\n"},
                {"cell_type": "markdown", "source": "mo.md(\"Total: 6\")"}
            ],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 3, "{sc}");

    let written = std::fs::read_to_string(&path).must();
    assert_eq!(
        written.matches("mo.md(").count(),
        2,
        "one wrapper per markdown cell, never a nested wrapper:\n{written}"
    );
    assert!(!written.contains("mo.md(r\"\"\"\n    mo.md("), "{written}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let sources: Vec<&str> = sc["cells"]
        .as_array()
        .must()
        .iter()
        .map(|cell| cell["source"].as_str().must())
        .collect();
    assert!(sources.contains(&"# Sales summary"), "{sources:?}");
    assert!(sources.contains(&"Total: 6"), "{sources:?}");
}

#[test]
fn create_refuses_an_interpolated_markdown_wrapper_with_the_working_route() {
    let dir = temp_dir("marimo-markdown-refuse");
    let path = dir.join("summary.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [
                {"cell_type": "code", "source": "total = 6\n"},
                {"cell_type": "markdown", "source": "mo.md(f\"Total: {total}\")"}
            ],
            "format": "json"
        }),
    );
    assert!(err, "{text}");
    assert!(text.contains("raw Markdown"), "{text}");
    assert!(text.contains("code cell"), "{text}");
    assert!(!path.exists(), "a refused create must not leave a file");
}

#[test]
fn notebook_check_flags_double_wrap_and_literal_placeholders() {
    let dir = temp_dir("marimo-markdown-check");
    let doubled = dir.join("doubled.py");
    std::fs::write(&doubled, marimo_file("    mo.md(f\"Total: {total}\")")).must();
    let placeholder = dir.join("placeholder.py");
    std::fs::write(&placeholder, marimo_file("    Total: {total}")).must();

    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_check", json!({"path": doubled, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"double-wrapped-markdown"), "{codes:?}");

    let (err, text, sc) = server.call(
        "notebook_check",
        json!({"path": placeholder, "format": "json"}),
    );
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"literal-placeholder"), "{codes:?}");
    let findings = sc["findings"].as_array().must();
    let placeholder_finding = findings
        .iter()
        .find(|finding| finding["code"] == "literal-placeholder")
        .must();
    assert_eq!(placeholder_finding["severity"], "warning", "{sc}");
    let message = placeholder_finding["message"].as_str().must();
    assert!(!message.contains("  "), "garbled whitespace: {message}");
}

#[test]
fn set_source_unwraps_a_constant_and_refuses_an_interpolated_wrapper() {
    let dir = temp_dir("marimo-markdown-set-source");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [{"cell_type": "markdown", "source": "Start"}],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({
            "path": path,
            "cell": 1,
            "source": "mo.md(\"Updated\")",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let written = std::fs::read_to_string(&path).must();
    assert_eq!(written.matches("mo.md(").count(), 1, "{written}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({
            "path": path,
            "cell": 1,
            "source": "mo.md(f\"Total: {total}\")",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(err, "{text}");
    assert!(text.contains("raw Markdown"), "{text}");
    assert!(text.contains("code cell"), "{text}");
}

/// The easy-create shape, checked by the real marimo parser when the shared
/// venv exists: the created markdown cells extract as text, never as a nested
/// wrapper. The required gate is
/// `TPMCP_GROUND_TRUTH_PYTHON=$(command -v python3) TPMCP_REQUIRE_GROUND_TRUTH=1 cargo nextest run --test marimo_markdown_contract`.
#[test]
fn the_easy_create_shape_markdown_is_valid_marimo() {
    let Some(python) = ground_truth_python() else {
        return;
    };
    if std::env::var("TPMCP_REQUIRE_GROUND_TRUTH").as_deref() == Ok("1") {
        let probe = std::process::Command::new(&python)
            .args(["-c", "import marimo"])
            .output()
            .must();
        assert!(
            probe.status.success(),
            "{python} cannot import marimo: {}",
            String::from_utf8_lossy(&probe.stderr)
        );
    }
    let dir = temp_dir("marimo-easy-create-shape");
    let path = dir.join("summary.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [
                {"cell_type": "markdown", "source": "# Sales summary"},
                {"cell_type": "code", "source": "rows = [1, 2, 3]\ntotal = sum(rows)\n"},
                {"cell_type": "markdown", "source": "Total: 6"}
            ],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    const INSPECT: &str = r#"
import sys
from pathlib import Path
from marimo._ast.parse import parse_notebook
from marimo._ast.compiler import compile_cell
from marimo._ast.load import get_notebook_status

path = Path(sys.argv[1])
print("status", get_notebook_status(str(path)).status)
notebook = parse_notebook(path.read_text(), str(path))
for index, cell in enumerate(notebook.cells):
    implementation = compile_cell(cell.code, str(index))
    print("md", repr(implementation.markdown))
"#;
    let report = run_python(&python, INSPECT, &[path.to_str().must()]);
    assert!(report.contains("status valid"), "{report}");
    assert!(report.contains("Sales summary"), "{report}");
    assert!(report.contains("Total: 6"), "{report}");
    assert!(
        !report.contains("mo.md(\\\"Total"),
        "nested wrapper: {report}"
    );
}

/// The read contract: a markdown cell shows its raw Markdown text, and a code
/// cell shows its code, including a visible `mo.md(f"...")` call.
#[test]
fn notebook_read_shows_raw_markdown_and_code_source() {
    let dir = temp_dir("marimo-markdown-read");
    let path = dir.join("app.py");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({
            "path": path,
            "cells": [
                {"cell_type": "markdown", "source": "# Title"},
                {"cell_type": "code", "source": "total = 6\n"},
                {"cell_type": "code", "source": "mo.md(f\"Total: {total}\")"}
            ],
            "format": "json"
        }),
    );
    assert!(!err, "{text}");

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let cells = sc["cells"].as_array().must();
    let sources: Vec<&str> = cells
        .iter()
        .map(|cell| cell["source"].as_str().must())
        .collect();
    assert!(sources.contains(&"# Title"), "{sources:?}");
    assert!(sources.contains(&"total = 6"), "{sources:?}");
    assert!(
        sources.contains(&"mo.md(f\"Total: {total}\")"),
        "{sources:?}"
    );
    let markdown = cells
        .iter()
        .find(|cell| cell["cell_type"] == "markdown")
        .must();
    assert_eq!(markdown["source"], "# Title", "{sc}");

    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    assert!(text.contains("```markdown\n# Title"), "{text}");
    assert_eq!(
        text.matches("mo.md(").count(),
        1,
        "only the code cell shows a wrapper: {text}"
    );
}

/// F1: a hand-written markdown cell whose literal text starts with
/// `mo.md("hi")` is valid content. Editing, duplicating, and restoring it
/// preserve that text; only a caller-supplied new body is normalized.
#[test]
fn literal_wrapper_markdown_survives_edit_duplicate_and_restore() {
    let dir = temp_dir("marimo-literal-wrapper");
    let path = dir.join("literal.py");
    std::fs::write(&path, marimo_file("    mo.md(\"hi\")")).must();
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "mo.md(\"hi\")", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({
            "path": path,
            "cell": 1,
            "old_string": "hi",
            "new_string": "bye",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let diff = sc["diff"].as_str().must();
    assert!(diff.contains("+mo.md(\"bye\")"), "{diff}");
    assert!(!diff.contains("+bye\n"), "{diff}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "mo.md(\"bye\")", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, _) = server.call(
        "cell_duplicate",
        json!({"path": path, "cell": 1, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "mo.md(\"bye\")", "{sc}");
    assert_eq!(sc["cells"][2]["source"], "mo.md(\"bye\")", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": [1], "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["deleted"][0].clone();
    assert_eq!(payload["source"], "mo.md(\"bye\")", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();
    let (err, text, _) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "mo.md(\"bye\")", "{sc}");
}

/// F2: `cell_set_source` normalizes a caller-supplied wrapper, and every
/// response field describes the stored source, not the request.
#[test]
fn set_source_response_and_edit_diff_describe_the_stored_source() {
    let dir = temp_dir("marimo-stored-source-response");
    let path = dir.join("app.py");
    std::fs::write(&path, marimo_file("    Start")).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({
            "path": path,
            "cell": 1,
            "source": "mo.md(\"hi\")",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["source"], "hi", "{sc}");
    assert_eq!(sc["first_line"], "hi", "{sc}");
    assert_eq!(sc["last_line"], "hi", "{sc}");
    assert_eq!(sc["new_bytes"], 2, "{sc}");
    assert_eq!(sc["line_count"], 1, "{sc}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "hi", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({
            "path": path,
            "cell": 1,
            "old_string": "hi",
            "new_string": "hello",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let diff = sc["diff"].as_str().must();
    assert!(diff.contains("-hi"), "{diff}");
    assert!(diff.contains("+hello"), "{diff}");
    assert!(!diff.contains("mo.md"), "{diff}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][1]["source"], "hello", "{sc}");
    let revision = sc["revision"].as_str().must().to_owned();

    let (err, text, _) = server.call(
        "cell_insert",
        json!({
            "path": path,
            "index": 2,
            "cell_type": "markdown",
            "source": "mo.md(\"inserted\")",
            "revision": revision,
            "format": "json"
        }),
    );
    assert!(!err, "{text}");
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][2]["source"], "inserted", "{sc}");
}

#[test]
fn a_literal_wrapper_markdown_file_is_a_warning_not_an_error() {
    let dir = temp_dir("marimo-literal-wrapper-check");
    let path = dir.join("literal.py");
    std::fs::write(&path, marimo_file("    mo.md(\"hi\")")).must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["error_count"], 0, "{sc}");
    let finding = sc["findings"]
        .as_array()
        .must()
        .iter()
        .find(|finding| finding["code"] == "double-wrapped-markdown")
        .must();
    assert_eq!(finding["severity"], "warning", "{sc}");
    let message = finding["message"].as_str().must();
    assert!(!message.contains("  "), "garbled whitespace: {message}");
}
