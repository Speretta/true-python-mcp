//! Unit tests for validation helpers (builtin set, return/signature parsing).

use super::header::{HeaderSignature, parse_params, parse_return, split_top_level};
use super::is_marimo_builtin;
use tpmcp_test_support::Must;

/// Our builtin set must match marimo's BUILTINS (dumped from the real
/// marimo package) so signature regeneration checks agree.
#[test]
fn builtins_match_marimo() {
    let dump = include_str!("../../../../tests/data/marimo_builtins.json");
    let names: Vec<&str> = serde_json::from_str(dump).must_msg("valid json");
    assert!(names.len() > 100);
    for name in names {
        assert!(is_marimo_builtin(name), "{name} should be a builtin");
    }
    for name in ["numpy", "mo", "x", "print_"] {
        assert!(!is_marimo_builtin(name), "{name} is not a builtin");
    }
}

/// The builtin set is pinned to Python 3.13, not the latest Python: 3.13's
/// `PythonFinalizationError` is a builtin while 3.15's `sentinel` is not. This
/// pins the assumption so a bump is a deliberate change, not an accident.
#[test]
fn builtins_are_pinned_to_python_313() {
    assert!(is_marimo_builtin("PythonFinalizationError"));
    assert!(!is_marimo_builtin("sentinel"));
}

#[test]
fn return_suffix_parsing() {
    assert_eq!(parse_return("    return"), Vec::<String>::new());
    assert_eq!(parse_return("    return (mo,)"), vec!["mo"]);
    assert_eq!(parse_return("    return (a, b)"), vec!["a", "b"]);
    assert_eq!(parse_return("    return x"), vec!["x"]);
}

#[test]
fn signature_parsing() {
    assert_eq!(parse_params("@app.cell\ndef _(mo):\n"), vec!["mo"]);
    assert_eq!(parse_params("@app.cell\ndef _():\n"), Vec::<String>::new());
    assert_eq!(
        parse_params("@app.cell\ndef _(a, b: int, c: tuple[int, str]):\n"),
        vec!["a", "b", "c"]
    );
    assert_eq!(
        parse_params("@app.cell\ndef _(a, b: int = 2, c=3):\n"),
        vec!["a", "b", "c"]
    );
    assert_eq!(parse_params("@app.cell\nasync def _(x):\n"), vec!["x"]);
}

/// A default may hold a comma (a string, a lambda, a multi-line expression),
/// and a return annotation may hold parentheses: neither belongs to the bound
/// names. The old textual parse split all of them and produced false
/// stale-signature findings.
#[test]
fn signature_parsing_ignores_commas_in_defaults_and_annotations() {
    assert_eq!(
        parse_params("@app.cell\ndef _(x: str = \"a,b\"):\n"),
        vec!["x"]
    );
    assert_eq!(
        parse_params("@app.cell\ndef _(callback=lambda a, b: a):\n"),
        vec!["callback"]
    );
    assert_eq!(
        parse_params("@app.cell\ndef _(x) -> (int, str):\n"),
        vec!["x"]
    );
    assert_eq!(
        parse_params(concat!(
            "@app.cell\n",
            "def _(\n",
            "    x: str = (\n",
            "        \"a, b\"\n",
            "    ),\n",
            "):\n",
        )),
        vec!["x"]
    );
}

/// Variadic names are bound names: `*args` and `**kwargs` compare against
/// marimo's plain refs, not against a string still carrying the marker.
#[test]
fn signature_parsing_reports_variadic_names() {
    assert_eq!(
        parse_params("@app.cell\ndef _(a, /, b, *args, c, **kwargs):\n"),
        vec!["a", "b", "args", "c", "kwargs"]
    );
}

#[test]
fn splitting_respects_brackets() {
    assert_eq!(
        split_top_level("a, f(b, c), [d, e]"),
        vec!["a", " f(b, c)", " [d, e]"]
    );
}

/// A rename splices the `def` name only: the decorator lines (arguments
/// included), `async`, every parameter's text and the return annotation are
/// byte-identical, and a header that is not a function definition is left
/// alone (`None`) instead of being regenerated.
#[test]
fn renaming_a_def_keeps_the_rest_of_the_header() {
    let header = concat!(
        "@app.cell(hide_code=False, column=1)\n",
        "async def sales_table(a: int, /, *, b: str = \"x,y\", **kw) -> tuple[int, str]:\n",
    );
    let renamed = HeaderSignature::rename_def(header, "sales_table_2025").must();
    assert_eq!(renamed, header.replace("sales_table(", "sales_table_2025("));

    let markdown = "@app.cell(hide_code=True)\ndef _(mo):\n";
    assert_eq!(
        HeaderSignature::rename_def(markdown, "intro").must(),
        "@app.cell(hide_code=True)\ndef intro(mo):\n"
    );
    assert_eq!(HeaderSignature::rename_def(markdown, "_").must(), markdown);

    assert!(HeaderSignature::rename_def("@trace\ndef _(*):\n", "x").is_none());
    assert!(HeaderSignature::rename_def("@app.cell\n", "x").is_none());
}
