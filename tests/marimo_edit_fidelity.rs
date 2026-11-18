//! marimo edit fidelity: column-0 string interiors survive a rewrite, a
//! PEP 723 header round-trips through edits, the scanner keeps the header in
//! recovery mode, and a signature rebuild keeps defaults, annotations and
//! parameter kinds intact. Sibling of tests/marimo.rs.

use tpmcp_test_support::{
    Must, fail, ground_truth_python, marimo_fixture, run_python, synthetic_marimo, temp_dir,
};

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

/// Compile a serialized notebook with the system `python3`. `compile()`
/// catches the header/body mismatch this file guards against: a body that
/// keeps `await` after the header lost its `async` parses but fails here.
/// Skips when python3 is absent, like the ground-truth helpers.
fn assert_compiles(tag: &str, source: &str) {
    let dir = temp_dir(&format!("marimo-header-compile-{tag}"));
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

/// An edit that changes the free-variable set rebuilds only the parameter
/// list: the decorator lines (arguments included), the def name, and every
/// retained parameter's annotation and default survive; the new name joins
/// bare and the dropped one leaves.
#[test]
fn footprint_change_preserves_decorators_annotations_and_defaults() {
    let src = concat!(
        "import marimo\n",
        "\n",
        "__generated_with = \"0.25.2\"\n",
        "app = marimo.App()\n",
        "\n",
        "\n",
        "@trace\n",
        "@app.cell(column=1, disabled=True)\n",
        "def total(x: int, gone, y: str = \"a\"):\n",
        "    z = x + 1\n",
        "    return\n",
        "\n",
        "\n",
        "if __name__ == \"__main__\":\n",
        "    app.run()\n",
    );
    let mut notebook = open(src).must();
    notebook.set_source(0, "z = x + len(y) + w").must();
    let serialized = notebook.serialize();
    assert!(
        serialized.contains(concat!(
            "@trace\n",
            "@app.cell(column=1, disabled=True)\n",
            "def total(w, x: int, y: str = \"a\"):\n",
        )),
        "the header keeps decorators, name, annotations and defaults, adds the new \
         parameter bare and drops the unused one: {serialized}"
    );
    assert!(
        !serialized.contains("gone"),
        "the dropped parameter disappears: {serialized}"
    );
    assert!(open(&serialized).is_ok(), "{serialized}");
}

/// The same surgery keeps `async def`: a `def` header would leave `await` in
/// the body, which parses but does not compile.
#[test]
fn footprint_change_preserves_async_and_the_file_compiles() {
    let src = concat!(
        "import marimo\n",
        "\n",
        "__generated_with = \"0.25.2\"\n",
        "app = marimo.App()\n",
        "\n",
        "\n",
        "@app.cell\n",
        "async def _(fetch):\n",
        "    value = await fetch()\n",
        "    return\n",
        "\n",
        "\n",
        "if __name__ == \"__main__\":\n",
        "    app.run()\n",
    );
    let mut notebook = open(src).must();
    notebook
        .set_source(0, "value = await fetch() + extra")
        .must();
    let serialized = notebook.serialize();
    assert!(
        serialized.contains("async def _(extra, fetch):\n"),
        "the async keyword and the sorted parameter list survive: {serialized}"
    );
    assert!(open(&serialized).is_ok(), "{serialized}");
    assert_compiles("async", &serialized);
}

/// An edit with the same defs and refs never reaches the header pass: the
/// file changes in exactly the edited bytes.
#[test]
fn no_footprint_change_edit_is_byte_identical() {
    let src = synthetic_marimo(&["x = 1"]);
    let mut notebook = open(&src).must();
    notebook.set_source(0, "x = 2").must();
    assert_eq!(notebook.serialize(), src.replace("x = 1", "x = 2"));
}

/// When the sorted list would put a new bare parameter after a retained
/// default, Python's own rule wins: the annotation stays and the default is
/// dropped, so the file still compiles.
#[test]
fn new_parameter_after_a_default_keeps_the_file_valid() {
    let src = concat!(
        "import marimo\n",
        "\n",
        "__generated_with = \"0.25.2\"\n",
        "app = marimo.App()\n",
        "\n",
        "\n",
        "@app.cell\n",
        "def _(a: int = 1):\n",
        "    b = a + 1\n",
        "    return\n",
        "\n",
        "\n",
        "if __name__ == \"__main__\":\n",
        "    app.run()\n",
    );
    let mut notebook = open(src).must();
    notebook.set_source(0, "b = a + z").must();
    let serialized = notebook.serialize();
    assert!(
        serialized.contains("def _(a: int, z):\n"),
        "the default is dropped before the new bare parameter: {serialized}"
    );
    assert_compiles("default-order", &serialized);
}

/// The reviewer's regression matrix: the default-dropping loop used to run
/// over the sorted name order while the list is emitted grouped by kind, so a
/// positional-only default stayed while a new positional name that sorts
/// before it was emitted bare (`def _(z=1, /, b)`). Python rejects a bare
/// positional parameter after a defaulted one, marimo loaded the cell as
/// unparsable, and `notebook_check` reported a syntax error tpmcp itself could
/// not repair. Every produced header must compile with `python3`, re-open
/// through `open()` byte-exact, and carry no `syntax-error` finding.
#[test]
fn positional_defaults_before_upstream_names_stay_valid() {
    let cases = [
        (
            "pos-only-default",
            "@app.cell\ndef _(z=1, /):\n",
            "y = z + 1",
            "y = z + b",
            "def _(z, /, b):\n",
        ),
        (
            "pos-only-default-upstream",
            "@app.cell\ndef _(a=1, /):\n",
            "y = a + 1",
            "y = a + A",
            "def _(a, /, A):\n",
        ),
        (
            "multiple-defaults",
            "@app.cell\ndef _(a=1, /, b=1):\n",
            "y = a + b",
            "y = a + b + A",
            "def _(a, /, A, b=1):\n",
        ),
        (
            "mixed-sections",
            "@app.cell\ndef _(z=1, /, a=2):\n",
            "y = a + z",
            "y = a + z + A",
            "def _(z, /, A, a=2):\n",
        ),
        (
            "pos-only-bare-before-pos-or-kw-default",
            "@app.cell\ndef _(b, /, a=1):\n",
            "y = a + b",
            "y = a + b + z",
            "def _(b, /, a, z):\n",
        ),
        (
            "varargs",
            "@app.cell\ndef _(a=1, /, *args):\n",
            "y = a + args[0]",
            "y = a + args[0] + Z",
            "def _(a, /, Z, *args):\n",
        ),
        (
            "kwargs",
            "@app.cell\ndef _(a=1, /, **kwargs):\n",
            "y = a + kwargs.get(\"k\", 0)",
            "y = a + kwargs.get(\"k\", 0) + A",
            "def _(a, /, A, **kwargs):\n",
        ),
        (
            "keyword-only-default",
            "@app.cell\ndef _(*, a: int = 1):\n",
            "y = a + 1",
            "y = a + extra",
            "def _(*, a: int = 1, extra):\n",
        ),
        (
            "keyword-only-side",
            "@app.cell\ndef _(a=1, *, b=2):\n",
            "y = a + b",
            "y = a + b + A",
            "def _(A, a=1, *, b=2):\n",
        ),
    ];
    for (tag, header, before, after, expected) in cases {
        let src = single_cell_file(header, before);
        let mut notebook = open(&src).must();
        notebook.set_source(0, after).must();
        let serialized = notebook.serialize();
        assert!(
            serialized.contains(expected),
            "{tag}: expected {expected:?} in {serialized}"
        );
        // Any header the rebuild produces must survive `open()` byte-exact:
        // a header tpmcp cannot re-read is a header it cannot repair.
        let reopened = open(&serialized).must();
        assert_eq!(
            reopened.serialize(),
            serialized,
            "{tag}: the rebuilt header does not round-trip through open()"
        );
        assert!(
            !reopened
                .check()
                .iter()
                .any(|finding| finding.code == "syntax-error"),
            "{tag}: notebook_check reports a syntax error\n{serialized}"
        );
        assert_compiles(tag, &serialized);
    }
}

/// A minimal marimo file around one app cell. `header` is the decorator and
/// def lines (ending in `:\n`); `body` is the dedented cell body.
fn single_cell_file(header: &str, body: &str) -> String {
    let mut source =
        format!("import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\n{header}");
    for line in body.lines() {
        source.push_str("    ");
        source.push_str(line);
        source.push('\n');
    }
    source.push_str("    return\n\n\nif __name__ == \"__main__\":\n    app.run()\n");
    source
}

/// The serialized notebook has no findings at all (in particular no
/// stale-signature), re-opens, and compiles with `python3`.
fn assert_clean_and_compiles(tag: &str, serialized: &str) {
    let reopened = open(serialized).must();
    let findings = reopened.check();
    assert!(
        findings.is_empty(),
        "{tag}: expected no findings, got {findings:?}\n{serialized}"
    );
    assert_compiles(tag, serialized);
}

/// A default holding a comma or a lambda, a parenthesised return annotation,
/// and a multi-line default all parse to the bound name alone. The previous
/// textual parse split them into extra names and reported a false
/// stale-signature after any edit rebuilt the header.
#[test]
fn signature_rebuild_parses_defaults_and_return_annotations() {
    let cases = [
        (
            "string-default",
            "@app.cell\ndef _(x: str = \"a,b\"):\n",
            "y = x.upper()",
            "y = x.upper() + a",
            "def _(a, x: str = \"a,b\"):\n",
        ),
        (
            "lambda-default",
            "@app.cell\ndef _(callback=lambda a, b: a):\n",
            "y = callback(1)",
            "y = callback(1) + aa",
            "def _(aa, callback=lambda a, b: a):\n",
        ),
        (
            "return-annotation",
            "@app.cell\ndef _(x) -> (int, str):\n",
            "y = str(x)",
            "y = str(x) + a",
            "def _(a, x) -> (int, str):\n",
        ),
        (
            "multiline-default",
            concat!(
                "@app.cell\n",
                "def _(\n",
                "    x: str = (\n",
                "        \"a, b\"\n",
                "    ),\n",
                "):\n",
            ),
            "y = x.upper()",
            "y = x.upper() + a",
            concat!("def _(a, x: str = (\n", "        \"a, b\"\n", "    )):\n",),
        ),
    ];
    for (tag, header, before, after, expected) in cases {
        let src = single_cell_file(header, before);
        let mut notebook = open(&src).must();
        notebook.set_source(0, after).must();
        let serialized = notebook.serialize();
        assert!(
            serialized.contains(expected),
            "{tag}: expected {expected:?} in {serialized}"
        );
        assert_clean_and_compiles(tag, &serialized);
    }
}

/// A rebuilt signature keeps the parameter kind and its marker. Dropping the
/// marker changes what the body means (`args[0]` on a scalar) or what callers
/// may pass, and the keyword-only default must survive even before a bare
/// keyword-only name, which Python allows.
#[test]
fn signature_rebuild_keeps_parameter_kinds() {
    let cases = [
        (
            "varargs",
            "@app.cell\ndef _(*args):\n",
            "first = args[0]",
            "first = args[0] + extra",
            "def _(*args, extra):\n",
        ),
        (
            "kwargs",
            "@app.cell\ndef _(**kwargs):\n",
            "first = kwargs.get(\"a\")",
            "first = kwargs.get(\"a\") + extra",
            "def _(extra, **kwargs):\n",
        ),
        (
            "positional-only",
            "@app.cell\ndef _(a, /, b):\n",
            "total = a + b",
            "total = a + b + extra",
            "def _(a, /, b, extra):\n",
        ),
        (
            "keyword-only",
            "@app.cell\ndef _(*, a: int = 1):\n",
            "total = a + 1",
            "total = a + 1 + extra",
            "def _(*, a: int = 1, extra):\n",
        ),
        (
            "keyword-only-default-before-bare",
            "@app.cell\ndef _(*, a: int = 1, b):\n",
            "total = a + b",
            "total = a + b + extra",
            "def _(*, a: int = 1, b, extra):\n",
        ),
    ];
    for (tag, header, before, after, expected) in cases {
        let src = single_cell_file(header, before);
        let mut notebook = open(&src).must();
        notebook.set_source(0, after).must();
        let serialized = notebook.serialize();
        assert!(
            serialized.contains(expected),
            "{tag}: expected {expected:?} in {serialized}"
        );
        assert_clean_and_compiles(tag, &serialized);
    }
}

/// An edit that only adds a local definition changes no parameter name, so
/// the header is not rebuilt: its comments, trailing comma and multi-line
/// layout stay byte-identical.
#[test]
fn body_only_edit_keeps_parameter_layout_and_comments() {
    let header = concat!(
        "@app.cell\n",
        "def _(\n",
        "    x,  # the input\n",
        "    y,  # the offset\n",
        "):\n",
    );
    let src = single_cell_file(header, "total = x + y");
    let mut notebook = open(&src).must();
    notebook
        .set_source(0, "total = x + y\nz = total + 1")
        .must();
    let serialized = notebook.serialize();
    assert!(
        serialized.contains(header),
        "the header keeps its bytes: {serialized}"
    );
    assert_clean_and_compiles("trivia", &serialized);
}
