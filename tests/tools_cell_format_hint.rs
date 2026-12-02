//! The per-write ruff-format hint: a code write that is not a formatter fixed
//! point names the cell and the commands that fix it; a formatted write and a
//! markdown write carry no note.

use serde_json::json;
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[test]
fn an_unformatted_code_write_names_the_cell() {
    let dir = temp_dir("format-hint");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1+1\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["format_hint"]["cell"], 0, "{text}");
    assert_eq!(
        sc["format_hint"]["ruff_format_fixed_point"], false,
        "{text}"
    );

    // The same write in markdown carries the note as prose.
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1+2\n", "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("format note"), "{text}");
    assert!(text.contains("cells=[0]"), "{text}");
}

#[test]
fn a_cell_edit_that_leaves_unformatted_code_gets_the_note() {
    let dir = temp_dir("format-hint-edit");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 1+1",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["format_hint"]["cell"], 0, "{text}");
    assert_eq!(
        sc["format_hint"]["ruff_format_fixed_point"], false,
        "{text}"
    );
}

#[test]
fn an_unchanged_write_has_no_format_note() {
    let dir = temp_dir("format-hint-unchanged");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    // First write changes the source and is not a formatter fixed point.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1+1\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["format_hint"]["cell"], 0, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    // Repeating the same source changes nothing: no hint, same revision.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1+1\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc.get("format_hint").is_none(), "{text}");
    assert_eq!(sc["revision"], revision.as_str(), "{text}");

    // Markdown parity: the unchanged write carries no note either.
    let (err, text, _) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1+1\n", "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(!text.contains("format note"), "{text}");
}

#[test]
fn a_formatted_write_and_a_markdown_write_are_quiet() {
    let dir = temp_dir("format-hint-quiet");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "x = 1\n"},
            {"cell_type": "markdown", "source": "# title\n"}
        ]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    // `x = 1 + 1` is already the ruff fixed point.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 1 + 1\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc.get("format_hint").is_none(), "{text}");

    // A markdown cell is never a Python format target.
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 1, "source": "# title\n\nprose\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc.get("format_hint").is_none(), "{text}");
}
