//! marimo edit fidelity: column-0 string interiors survive a rewrite, a
//! PEP 723 header round-trips through edits, and the scanner keeps the
//! header in recovery mode. Sibling of tests/marimo.rs.

use tpmcp_test_support::{Must, ground_truth_python, marimo_fixture, run_python, synthetic_marimo};

use tpmcp::notebook::{Notebook, open};

/// Python `repr()` of a string, limited to what the fixture sources contain
/// (single-quoted form; they contain no `'`, no `\` and no control chars
/// beyond newlines).
fn python_repr(text: &str) -> String {
    assert!(
        !text.contains('\'') && !text.contains('\\'),
        "python_repr only covers quote/backslash-free text"
    );
    format!("'{}'", text.replace('\n', "\\n"))
}

/// Editing a cell whose body contains column-0 triple-quoted string lines
/// must not re-indent the string CONTENT on write-back: that silently changes
/// the string's value, and the tool's diff (computed on the dedented logical
/// source) hides it. Ground truth: marimo 0.25.1's own loader (`fixed_dedent`)
/// leaves under-indented string interiors untouched, and our written file
/// must load in marimo with exactly the intended change.
#[test]
fn marimo_edit_preserves_column_zero_string_lines() {
    let src = marimo_fixture("col0_string.py");
    let mut notebook = open(&src).must();

    // Parse exposes the string interiors exactly as marimo's loader sees
    // them: col-0 content stays col-0, a uniformly indented block dedents.
    let cell0_before = "sql = \"\"\"\nSELECT 1\n\"\"\"\nprint(sql)";
    let cell1 = "note = \"\"\"\n    kept\n\"\"\"\nprint(note)";
    assert_eq!(notebook.cells()[0].source_text(), cell0_before);
    assert_eq!(notebook.cells()[1].source_text(), cell1);

    // Edit one token inside the column-0 string.
    let edited = notebook.cells()[0]
        .source_text()
        .replacen("SELECT 1", "SELECT 2", 1);
    notebook.set_source(0, &edited).must();

    // Re-setting cell 1's source to itself must not move a single byte: the
    // regenerated block replays the recorded per-line indent origins.
    let unchanged = notebook.cells()[1].source_text().into_owned();
    notebook.set_source(1, &unchanged).must();
    let serialized = notebook.serialize();

    // The whole file changed in exactly the one intended line.
    assert_eq!(
        src.lines().count(),
        serialized.lines().count(),
        "{serialized}"
    );
    let changed: Vec<(&str, &str)> = src
        .lines()
        .zip(serialized.lines())
        .filter(|(before, after)| before != after)
        .collect();
    assert_eq!(changed, vec![("SELECT 1", "SELECT 2")], "{serialized}");
    assert!(open(&serialized).is_ok());

    // Ground truth: marimo 0.25.1 loads both files; its exposed cell codes
    // match ours before and after the edit, and only the intended edit shows.
    let Some(py) = ground_truth_python() else {
        return;
    };
    const CODES: &str = r#"
import sys
from pathlib import Path
from marimo._ast.load import get_notebook_status
from marimo._ast.parse import parse_notebook

path = Path(sys.argv[1])
print("status", get_notebook_status(str(path)).status)
nb = parse_notebook(path.read_text(), str(path))
for cell in nb.cells:
    print(repr(cell.code))
"#;
    let dir = std::env::temp_dir().join(format!("tpmcp-col0-{}", std::process::id()));
    std::fs::create_dir_all(&dir).must();
    let original_path = dir.join("original.py");
    let edited_path = dir.join("edited.py");
    std::fs::write(&original_path, &src).must();
    std::fs::write(&edited_path, &serialized).must();

    let marimo_codes = |path: &std::path::Path| -> Vec<String> {
        let report = run_python(&py, CODES, &[path.to_str().must()]);
        let mut lines: Vec<String> = report.lines().map(str::to_string).collect();
        assert_eq!(lines.remove(0), "status valid", "{report}");
        lines
    };
    assert_eq!(
        marimo_codes(&original_path),
        vec![python_repr(cell0_before), python_repr(cell1)]
    );
    assert_eq!(
        marimo_codes(&edited_path),
        vec![
            python_repr(&notebook.cells()[0].source_text()),
            python_repr(cell1)
        ]
    );
}

/// The PEP 723 header tpmcp emits (single-line `dependencies`) round-trips
/// byte-exact through parse→serialize, and editing a cell leaves the header
/// untouched.
#[test]
fn pep723_header_roundtrips_and_survives_edits() {
    let header =
        "# /// script\n# requires-python = \">=3.12\"\n# dependencies = [\"marimo\"]\n# ///\n\n";
    let src = format!("{header}{}", synthetic_marimo(&["x = 1"]));

    let mut notebook = open(&src).must();
    assert_eq!(notebook.serialize(), src, "byte-exact round-trip");

    notebook.set_source(0, "x = 42").must();
    let serialized = notebook.serialize();
    assert!(
        serialized.starts_with(header),
        "the PEP 723 header survives an edit: {serialized}"
    );
    assert!(serialized.contains("    x = 42\n"), "{serialized}");
    assert!(!serialized.contains("x = 1"));
    assert!(open(&serialized).is_ok());
}

/// A file with a PEP 723 header and a broken cell degrades into the scanner;
/// the header stays a verbatim literal and the file round-trips byte-exact.
#[test]
fn pep723_header_survives_scan_mode() {
    let header =
        "# /// script\n# requires-python = \">=3.12\"\n# dependencies = [\"marimo\"]\n# ///\n\n";
    let src = format!("{header}{}", marimo_fixture("broken.py"));

    let mut notebook = open(&src).must_msg("scanner opens a file with a syntax error");
    assert_eq!(
        notebook.serialize(),
        src,
        "byte-exact round-trip in scan mode"
    );

    // The intact cell is editable while the header and broken cell stay put.
    notebook.set_source(0, "x = 100").must();
    let serialized = notebook.serialize();
    assert!(
        serialized.starts_with(header),
        "the PEP 723 header survives a scan-mode edit: {serialized}"
    );
    assert!(serialized.contains("    x = 100\n"), "{serialized}");
    assert!(
        serialized.contains("this is not valid python"),
        "broken cell preserved"
    );
}
