//! The signature-rebuild fidelity cases: defaults, return annotations and
//! parameter kinds survive a header rebuild, and a body-only edit keeps the
//! caller's layout.

use tpmcp::notebook::{Notebook, open};
use tpmcp_test_support::Must;

use super::{assert_clean_and_compiles, assert_compiles, single_cell_file};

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
