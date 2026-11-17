//! Direct branch coverage of `tpmcp::tools::apply_edit`, the shared mutation
//! helper behind `cell_edit` and `py_edit`. Each branch is exercised with a
//! plain string, mirroring how tests/analysis.rs and tests/ty.rs call the
//! library directly.

use tpmcp_test_support::{Must, MustErr};

use tpmcp::tools::{EditMode, EditOptions, apply_edit};

fn options(context: &str, replace_all: bool) -> EditOptions<'_> {
    EditOptions {
        replace_all,
        context,
        mode: EditMode::File,
    }
}

#[test]
fn exact_match_replaces_once() {
    assert_eq!(
        apply_edit("hello world", "world", "there", options("file", false)).must(),
        "hello there"
    );
}

#[test]
fn identical_strings_are_rejected() {
    let error = apply_edit("x = 1", "x = 1", "x = 1", options("file", false)).must_err();
    assert_eq!(error.kind(), "invalid_input");
    assert!(
        error
            .to_string()
            .contains("old_string and new_string are identical"),
        "{error}"
    );
}

#[test]
fn not_found_is_an_error() {
    let error = apply_edit("hello", "xyz", "abc", options("file", false)).must_err();
    assert_eq!(error.kind(), "invalid_input");
    assert!(
        error.to_string().contains("old_string not found in file"),
        "{error}"
    );
}

#[test]
fn non_unique_without_replace_all_is_an_error() {
    let error = apply_edit("a a a", "a", "b", options("file", false)).must_err();
    assert_eq!(error.kind(), "invalid_input");
    assert!(error.to_string().contains("occurs 3 times"), "{error}");
    assert!(error.to_string().contains("replace_all=true"), "{error}");
}

#[test]
fn replace_all_replaces_every_occurrence() {
    assert_eq!(
        apply_edit("a a a", "a", "b", options("file", true)).must(),
        "b b b"
    );
}

/// An empty `old_string` matches every character boundary; with
/// `replace_all` it used to insert the replacement between every character
/// (`ab` became `xaxbx`). It is now a caller error.
#[test]
fn empty_old_string_is_rejected_before_any_replacement() {
    let error = apply_edit("ab", "", "x", options("test", true)).must_err();
    assert_eq!(error.kind(), "invalid_input");
    assert!(error.to_string().contains("old_string must not be empty"));
    assert!(error.to_string().contains("cell_set_source"));
    // The same guard applies without replace_all.
    assert!(apply_edit("ab", "", "x", options("test", false)).is_err());
}

/// The edit tools' schemas require a non-empty `old_string`, so a host that
/// validates arguments against them rejects the corruption path before the
/// call reaches `apply_edit`.
#[test]
fn edit_schemas_require_a_non_empty_old_string() {
    let file = serde_json::to_value(schemars::schema_for!(tpmcp::tools::files::PyEditArgs))
        .must_msg("schema serializes");
    assert_eq!(file["properties"]["old_string"]["minLength"], 1, "{file}");
    let cell = serde_json::to_value(schemars::schema_for!(tpmcp::tools::cell::CellEditArgs))
        .must_msg("schema serializes");
    assert_eq!(cell["properties"]["old_string"]["minLength"], 1, "{cell}");
}
