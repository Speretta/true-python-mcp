//! A run guard joined to the class header by a backslash continuation is an
//! indented statement of the class body, not a new top-level region.
//!
//! Nightly run 44289547150 (seed 6313509789249438072) edited a cell of
//! `toplevel.py` to an unterminated string; the recovery scanner then split
//! the untouched class cell at the column-0 `if __name__` and every read after
//! the edit showed the cell truncated to `class SubClass(...):\n \`.
//! `marimo_edits_never_corrupt_untouched_cells` caught it. Both boundary
//! paths now decide in logical lines, so the continuation keeps the guard in
//! the cell.

use tpmcp::notebook::{AnyNotebook, Notebook, open};
use tpmcp_test_support::{Must, MustErr, fail, marimo_fixture};

const GUARD_CELL: &str = "@app.class_definition\nclass SubClass(ExampleClass):\n \\\nif __name__ == \"__main__\":\n    app.run()";

/// The nightly seed's exact input: `toplevel.py` with the class body replaced
/// by a lone backslash continuation, which joins the run guard into the class
/// body (the logical line starts at indentation one).
fn nightly_seed() -> String {
    let fixture = marimo_fixture("toplevel.py");
    let seed = fixture.replacen(
        "class SubClass(ExampleClass):\n    ...\n\n\nif __name__",
        "class SubClass(ExampleClass):\n \\\nif __name__",
        1,
    );
    assert_ne!(seed, fixture, "the fixture's class tail changed");
    seed
}

fn sources(notebook: &impl Notebook) -> Vec<String> {
    notebook
        .cells()
        .iter()
        .map(|cell| cell.source_text().into_owned())
        .collect()
}

#[test]
fn the_nightly_seed_keeps_the_untouched_class_cell() {
    let text = nightly_seed();
    let AnyNotebook::Marimo(mut notebook) = open(&text).must() else {
        fail("the seed must parse as marimo");
    };
    assert!(!notebook.is_recovery_view(), "the seed parses whole");
    assert_eq!(notebook.serialize(), text, "the seed round-trips");
    let before = sources(&notebook);
    assert_eq!(before.len(), 14);
    assert_eq!(before[13], GUARD_CELL);

    // The seed's edit: cell 10 becomes an unterminated string, so the next
    // read has to fall back to the recovery scanner.
    notebook.set_source(10, "\"").must();
    let serialized = notebook.serialize();
    let AnyNotebook::Marimo(reopened) = open(&serialized).must() else {
        fail("the edited seed must still parse as marimo");
    };
    assert!(
        reopened.is_recovery_view(),
        "the unterminated string forces the line fallback"
    );
    let after = sources(&reopened);
    assert_eq!(after.len(), before.len(), "no cell may appear or vanish");
    for (index, (old, new)) in before.iter().zip(&after).enumerate() {
        if index != 10 {
            assert_eq!(new, old, "cell {index} was not edited but changed");
        }
    }
}

#[test]
fn a_token_syntax_error_keeps_the_guard_in_the_class_cell() {
    // `if True` without a colon is a parser error, not a tokenizer error, so
    // boundaries come off the token stream. The triple-quoted string carries
    // a column-0 `@app.cell`: only the token path can keep it inside the
    // string, so its arrival in cell 0 proves the token path ran here.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    doc = """
@app.cell
"""
    return


@app.cell
def _():
    if True
        value = 1
    return


@app.class_definition
class SubClass(ExampleClass):
 \
if __name__ == "__main__":
    app.run()
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken fixture must parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(notebook.serialize(), src, "recovery must keep every byte");
    let cells = sources(&notebook);
    assert_eq!(cells.len(), 3);
    assert!(cells[0].starts_with("doc = \"\"\""), "{:?}", cells[0]);
    assert!(cells[0].contains("@app.cell\n\"\"\""), "{:?}", cells[0]);
    assert!(cells[1].contains("if True"), "{:?}", cells[1]);
    assert_eq!(cells[2], GUARD_CELL);
}

#[test]
fn a_trailing_comment_backslash_keeps_the_next_cell() {
    // The backslash is comment text, not a Python continuation: the next
    // decorator still opens the unterminated-string cell. Without the split
    // the broken region swallows that cell, so two cells is the contract.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    ok = 1
    return (ok,)


value = 2  # note \
@app.cell
def _():
    broken = "
    return
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken cell must still parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(notebook.serialize(), src, "recovery must keep every byte");
    let cells = sources(&notebook);
    assert_eq!(
        cells.len(),
        2,
        "the comment backslash must not hide the cell"
    );
    assert_eq!(cells[0], "ok = 1");
    assert!(cells[1].contains("broken = \""), "{:?}", cells[1]);
}

#[test]
fn a_real_continuation_joins_the_next_cell_in_the_recovery_view() {
    // Product behavior: an explicit continuation (no comment, no string)
    // joins the next physical line, so the following `@app.cell` is not a
    // boundary. The recovery view keeps every byte and under-splits: the
    // joined cell's code lives in the previous region instead of a new cell.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    broken = "
    return


@app.cell
def _():
    value = 1 \
@app.cell
def _():
    other = 2
    return (other,)
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken cell must still parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(
        notebook.serialize(),
        src,
        "a joined region keeps every byte"
    );
    let cells = sources(&notebook);
    assert_eq!(cells.len(), 2, "the continued decorator is not a boundary");
    assert_eq!(cells[1], "value = 1 \\\n@app.cell");
    assert!(notebook.serialize().contains("other = 2"));
}

#[test]
fn a_closed_triple_string_comment_backslash_keeps_the_next_cell() {
    // The triple-quoted string closes on this line, so `# note \` is a real
    // comment and its backslash joins nothing. The broken string forces the
    // line scan, and the next cell must survive the broken region.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    broken = "
    return


x = """a " b"""  # note \
@app.cell
def _():
    ok = 1
    return (ok,)
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken cell must still parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(notebook.serialize(), src, "recovery must keep every byte");
    let cells = sources(&notebook);
    assert_eq!(cells.len(), 2, "the closed triple string starts a comment");
    assert_eq!(cells[1], "ok = 1");
}

#[test]
fn an_open_triple_string_does_not_make_a_cell() {
    // The triple-quoted string is still open, so `# b\` is string content and
    // the backslash continues the string. The column-0 `@app.cell` on the next
    // line is inside that string and must not become a fake boundary.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    broken = "
    return


doc = """a " # b\
@app.cell
"""
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken cell must still parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(notebook.serialize(), src, "recovery must keep every byte");
    assert_eq!(
        sources(&notebook).len(),
        1,
        "the string-embedded decorator is not a cell"
    );
}

#[test]
fn an_unparseable_joined_region_stays_one_broken_cell() {
    // The real continuation joins `@app.cell` into `x = @app.cell`, which does
    // not parse: the whole merged region becomes one broken cell, and every
    // byte survives.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    broken = "
    return


@app.cell
def _():
    x = \
@app.cell
def _():
    other = 2
    return (other,)
"#;
    let AnyNotebook::Marimo(notebook) = open(src).must() else {
        fail("the broken cell must still parse as marimo");
    };
    assert!(notebook.is_recovery_view());
    assert_eq!(notebook.serialize(), src, "a broken join keeps every byte");
    let cells = sources(&notebook);
    assert_eq!(cells.len(), 2, "the continued decorator is not a boundary");
    assert!(cells[1].starts_with("@app.cell"), "{:?}", cells[1]);
    assert!(cells[1].contains("x = \\\n@app.cell"), "{:?}", cells[1]);
}

#[test]
fn an_indented_comment_inside_a_decorator_stack_keeps_the_notebook() {
    // Python ignores an indented comment between decorators, so `@a` and
    // `@app.cell` decorate one cell. After the edit the file falls back to the
    // scanner; the boundary must move back over `@a`, or the header literal is
    // unparseable and the file is no longer recognized as marimo.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@a
 #    return


@app.cell
def _():
    note = """
        kept
    """
    print(note)
    return


if __name__ == "__main__":
    app.run()
"#;
    let AnyNotebook::Marimo(mut notebook) = open(src).must() else {
        fail("the decorated cell must parse as marimo");
    };
    assert!(!notebook.is_recovery_view());
    notebook.set_source(0, "\"").must();
    let serialized = notebook.serialize();
    let AnyNotebook::Marimo(reopened) = open(&serialized).must() else {
        fail("the edited decorated cell must still parse as marimo");
    };
    assert!(reopened.is_recovery_view());
    assert_eq!(
        reopened.serialize(),
        serialized,
        "recovery must keep every byte"
    );
}

#[test]
fn a_backslash_only_line_does_not_hide_a_decorator_stack() {
    // A lone backslash between decorators contributes no tokens, so `@app.c`
    // and `@app.cell` still decorate one statement. The structured view calls
    // that literal (the first decorator matches), and the recovery view must
    // keep the same cell count after an edit elsewhere.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def _():
    x = 1
    return (x,)


@app.c
\


@app.cell
def _(x):
    y = x + 1
    return (y,)


if __name__ == "__main__":
    app.run()
"#;
    let AnyNotebook::Marimo(mut notebook) = open(src).must() else {
        fail("the decorated file must parse as marimo");
    };
    assert!(!notebook.is_recovery_view());
    assert_eq!(notebook.cells().len(), 1);
    notebook.set_source(0, "\"").must();
    let serialized = notebook.serialize();
    let AnyNotebook::Marimo(reopened) = open(&serialized).must() else {
        fail("the edited file must still parse as marimo");
    };
    assert!(reopened.is_recovery_view());
    assert_eq!(
        reopened.cells().len(),
        1,
        "the decorated literal is not a cell"
    );
    assert_eq!(
        reopened.serialize(),
        serialized,
        "recovery must keep every byte"
    );
}

#[test]
fn a_root_continuation_stays_with_the_next_cell() {
    // The lone backslash joins the next decorator line, so it is layout of
    // that statement. Moving the boundary back to the backslash keeps the
    // previous cell parseable; without it, cell 1 becomes a broken block.
    let src = r#"import marimo

__generated_with = "0.25.1"
app = marimo.App()


@app.cell
def one():
    a
\
@app.cell
def two():
    b
    return (b,)


@app.cell
def three():
    c
    return (c,)


if __name__ == "__main__":
    app.run()
"#;
    let AnyNotebook::Marimo(mut notebook) = open(src).must() else {
        fail("the decorated file must parse as marimo");
    };
    assert!(!notebook.is_recovery_view());
    notebook.set_source(2, "\"").must();
    let serialized = notebook.serialize();
    let AnyNotebook::Marimo(reopened) = open(&serialized).must() else {
        fail("the edited file must still parse as marimo");
    };
    assert!(reopened.is_recovery_view());
    let cells = sources(&reopened);
    assert_eq!(cells.len(), 3, "the cell count must survive the edit");
    assert_eq!(cells[0], "a", "the root continuation is not part of cell 0");
    assert_eq!(cells[1], "b");
    assert_eq!(
        reopened.serialize(),
        serialized,
        "recovery must keep every byte"
    );
}

#[test]
fn a_refused_edit_leaves_the_seed_untouched() {
    let text = nightly_seed();
    let AnyNotebook::Marimo(mut notebook) = open(&text).must() else {
        fail("the seed must parse as marimo");
    };
    // A class cell is read-only; the refusal must not move a byte.
    notebook
        .set_source(13, "class Other:\n    pass")
        .must_err_msg("a class cell is read-only");
    assert_eq!(notebook.serialize(), text);
}
