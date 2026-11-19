//! Unit tests for the marimo recovery boundary scan.

use super::line_scan::{boundary, line_continues, line_marks};
use super::{
    Region, dangling_decorator_start, indentation_is_root, rejoin_split_decorator_stacks,
    token_marks,
};
use tpmcp_test_support::Must;

#[test]
fn boundary_accepts_the_whitespace_python_allows() {
    for line in ["@app.cell", "@ app.cell", "@app . cell", "@app.cell()"] {
        assert!(
            matches!(boundary(line), Some(Region::Cell)),
            "{line} must be a cell boundary"
        );
    }
    for line in ["with app.setup:", "with  app.setup:"] {
        assert!(
            matches!(boundary(line), Some(Region::Cell)),
            "{line} must be a cell boundary"
        );
    }
    assert!(matches!(
        boundary("if  __name__ == \"__main__\":"),
        Some(Region::Literal)
    ));
    assert!(boundary("within = 1").is_none());
    assert!(boundary("@app.cellx").is_none());
}

#[test]
fn token_marks_ignore_a_boundary_inside_a_string() {
    let src = "abc = \"\"\"\n@app.cell\n\"\"\"\n@app.cell\ndef _():\n    pass\nwith app.setup:\n    pass\n";
    let marks = token_marks(src).must_msg("the fixture lexes cleanly");
    assert_eq!(marks.len(), 2);
}

/// A guard joined to the class header by a backslash continuation is an
/// indented statement of the class body, not a new top-level region; both
/// boundary paths must keep it in the class region.
#[test]
fn a_continuation_guard_stays_inside_the_class_region() {
    let src = "@app.class_definition\nclass SubClass(ExampleClass):\n \\\nif __name__ == \"__main__\":\n    app.run()\n";
    assert_eq!(
        token_marks(src).must_msg("the fixture lexes cleanly"),
        vec![(0, Region::Cell)]
    );
    assert_eq!(line_marks(src), vec![(0, Region::Cell)]);
}

/// A backslash inside a comment is not a continuation, and an indented
/// comment line contributes no indentation: both paths keep the decorator
/// on the next line as a boundary.
#[test]
fn a_comment_line_does_not_hide_the_next_decorator() {
    let src = "# note \\\n  # indented\n@app.cell\ndef _():\n    pass\n";
    let at = src
        .find("@app.cell")
        .must_msg("the fixture has the decorator");
    assert_eq!(
        token_marks(src).must_msg("the fixture lexes cleanly"),
        vec![(at, Region::Cell)]
    );
    assert_eq!(line_marks(src), vec![(at, Region::Cell)]);
}

/// A backslash inside a trailing comment is comment text, not an explicit
/// continuation, so the decorator on the next line stays a boundary.
#[test]
fn a_trailing_comment_backslash_is_not_a_continuation() {
    assert!(!line_continues("value = 1  # note \\\n"));
    assert!(!line_continues("# note \\\n"));
    assert!(!line_continues("x = \"a\"  # b \\\n"));
    assert!(line_continues("    value = 1 \\\n"));
    assert!(line_continues("x = \"a#b\" \\\n"));
    let src = "value = 1  # note \\\n@app.cell\ndef _():\n    pass\n";
    let at = src
        .find("@app.cell")
        .must_msg("the fixture has the decorator");
    assert_eq!(line_marks(src), vec![(at, Region::Cell)]);
}

/// Python ignores blank and comment-only lines between decorators at any
/// indentation, so the dangling run still starts at the first decorator and
/// the boundary moves back over the whole stack.
#[test]
fn a_decorator_run_crosses_an_indented_comment() {
    assert_eq!(dangling_decorator_start("@a\n #    return\n\n\n"), Some(0));
    assert_eq!(dangling_decorator_start("@a\n \n\n"), Some(0));
    assert_eq!(dangling_decorator_start("@a\n\\\n\n\n"), Some(0));
    assert_eq!(dangling_decorator_start("value = 1\n@a\n"), Some(10));
    assert_eq!(dangling_decorator_start("value = 1\n\\\n@a\n"), Some(12));
}

/// A lone backslash at root indentation leaves the logical line at root, so
/// the next physical line still opens a statement; the same backslash after
/// indentation makes that line a continuation of an indented statement.
#[test]
fn a_root_backslash_keeps_the_next_line_at_statement_start() {
    let root = "\\\n@app.cell\ndef _():\n    pass\n";
    assert_eq!(
        line_marks(root),
        vec![(2, Region::Cell)],
        "a root backslash does not hide the next statement"
    );
    assert_eq!(
        token_marks(root).must_msg("the fixture lexes cleanly"),
        vec![(2, Region::Cell)]
    );
    assert!(line_marks(" \\\n@app.cell\ndef _():\n    pass\n").is_empty());
}

/// A root backslash belongs to the next logical line, so the boundary moves
/// back to it and the previous cell does not end on a dangling continuation.
#[test]
fn a_root_continuation_moves_to_the_next_region() {
    let src = "@app.cell\ndef _(mo):\n    a\n\\\n@app.cell\ndef _():\n    pass\n";
    let marks = line_marks(src);
    assert_eq!(marks.len(), 2);
    let continuation = src
        .find("\\\n@app.cell")
        .must_msg("the fixture has the continuation");
    assert_eq!(
        rejoin_split_decorator_stacks(&marks, src),
        vec![(0, Region::Cell), (continuation, Region::Cell)]
    );
}

/// A triple-quoted string opened and closed on one physical line is a single
/// literal: the `#` after it starts a comment, so the comment's backslash does
/// not join the next line.
#[test]
fn a_closed_triple_string_hides_no_comment() {
    assert!(!line_continues("x = \"\"\"a \" b\"\"\"  # note \\\n"));
    assert!(!line_continues("x = '''a ' b'''  # note \\\n"));
}

/// A triple-quoted string still open at the end of the physical line owns the
/// `#` and the backslash, so the string continues onto the next line.
#[test]
fn an_open_triple_string_owns_its_comment_marker() {
    assert!(line_continues("x = \"\"\"a \" # b\\\n"));
    assert!(line_continues("x = '''a ' # b\\\n"));
}

/// A real backslash continuation joins the next physical line, and the
/// line scan deliberately does not mark a boundary spelling there.
#[test]
fn a_real_continuation_joins_the_next_physical_line() {
    let src = "x = 1 \\\n@app.cell\ndef _():\n    pass\n";
    assert!(line_marks(src).is_empty());
}

#[test]
fn indentation_is_root_only_before_a_root_logical_line() {
    assert!(indentation_is_root(""));
    assert!(indentation_is_root("\\\n"));
    assert!(indentation_is_root("\x0C"));
    assert!(!indentation_is_root(" \\\n"));
    assert!(!indentation_is_root("    "));
}
