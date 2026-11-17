//! Shared proptest generators for the property suites.

use std::collections::BTreeMap;

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use serde_json::{Map, Value, json};
use tpmcp::notebook::{JupyterNotebook, Notebook};

/// Cases per property: the five properties run in well under a second
/// total at this size, so the budget is generous.
pub const CASES: u32 = 256;

/// The cases config. Failing seeds persist to
/// `tests/property.proptest-regressions` (the nightly bot commits them), and
/// naming the resolution rule directly keeps the CI log honest: the default
/// `SourceParallel` reaches the same file only through its `lib.rs`/`main.rs`
/// fallback and warns on every run as if persistence had failed.
pub fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        failure_persistence: Some(Box::new(FileFailurePersistence::WithSource(
            "proptest-regressions",
        ))),
        ..ProptestConfig::with_cases(cases)
    }
}

/// Characters that stress JSON escaping, EOL handling and UTF-8 boundaries.
const TRICKY_CHARS: [char; 15] = [
    'a', 'B', ' ', '\n', '\r', '\t', '"', '\\', '\u{0}', 'é', '😀', '\u{2028}', '%', '#', ':',
];

pub fn arb_text(max_chars: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(TRICKY_CHARS.to_vec()), 0..max_chars)
        .prop_map(|characters| characters.into_iter().collect())
}

/// Arbitrary f64s.
///
/// serde_json's `float_roundtrip` feature (Cargo.toml) makes the parser
/// read every spelling — zmij's, which matches Python's `repr` — back
/// exactly. Without it, ~30% of full-precision values parse 1 ULP off and
/// canonical output drifts one ULP per write, silently breaking the
/// normalize-once-then-stable contract. The parse→canonicalize idempotence
/// property below — together with the checked-in regression seed
/// `-8.087848827836297e-215` — fails immediately if the feature is ever
/// removed, so no generator filter is needed anymore.
pub fn arb_exact_float() -> impl Strategy<Value = f64> {
    any::<f64>()
}

/// Arbitrary JSON value trees (bounded depth) for metadata and passthrough
/// fields. Non-finite floats cannot exist in `Value` (they map to null).
pub fn arb_json_value(depth: u32) -> BoxedStrategy<Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        arb_exact_float().prop_map(Value::from),
        arb_text(12).prop_map(Value::String),
    ];
    if depth == 0 {
        return leaf.boxed();
    }
    let inner = depth - 1;
    prop_oneof![
        3 => leaf,
        1 => prop::collection::vec(arb_json_value(inner), 0..3).prop_map(Value::Array),
        1 => prop::collection::vec((arb_text(8), arb_json_value(inner)), 0..3)
            .prop_map(|entries| Value::Object(entries.into_iter().collect())),
    ]
    .boxed()
}

/// One Jupyter cell object: usually well-formed, sometimes adversarial
/// (unknown types, wrong field types, exotic execution counts).
pub fn arb_cell() -> impl Strategy<Value = Value> {
    let cell_type = prop_oneof![
        3 => Just(json!("code")),
        1 => Just(json!("markdown")),
        1 => Just(json!("raw")),
        1 => arb_text(6).prop_map(Value::String),
        1 => Just(json!(7)),
    ];
    let source = prop_oneof![
        3 => arb_text(60).prop_map(Value::String),
        2 => prop::collection::vec(arb_text(20).prop_map(Value::String), 0..4)
            .prop_map(Value::Array),
        1 => Just(Value::Null),
        1 => Just(json!(3.5)),
    ];
    let execution_count = prop_oneof![
        Just(Value::Null),
        (0..1000u64).prop_map(Value::from),
        Just(json!(3.0)),
        Just(json!(-1)),
        Just(json!(1.8446744073709552e19)),
        Just(json!("3")),
    ];
    (
        cell_type,
        source,
        execution_count,
        arb_json_value(2),
        prop::bool::ANY,
        prop::bool::ANY,
        arb_json_value(1),
    )
        .prop_map(
            |(cell_type, source, execution_count, metadata, with_id, with_outputs, surprise)| {
                let mut cell = Map::new();
                cell.insert("cell_type".into(), cell_type);
                cell.insert("source".into(), source);
                cell.insert("metadata".into(), metadata);
                cell.insert("execution_count".into(), execution_count);
                if with_id {
                    cell.insert("id".into(), json!("ab12cd34"));
                }
                if with_outputs {
                    cell.insert("outputs".into(), json!([]));
                }
                cell.insert("surprise".into(), surprise);
                Value::Object(cell)
            },
        )
}

/// A whole .ipynb document as text: usually structurally valid, sometimes
/// with version fields nbformat rejects.
pub fn arb_notebook_text() -> impl Strategy<Value = String> {
    let nbformat = prop_oneof![
        4 => Just(json!(4)),
        1 => Just(json!("4")),
        1 => Just(json!(4.0)),
        1 => Just(json!(5)),
    ];
    let minor = prop_oneof![
        2 => Just(json!(5)),
        1 => Just(json!(4)),
        1 => Just(json!(5.0)),
        1 => Just(Value::Null),
    ];
    (
        prop::collection::vec(arb_cell(), 0..5),
        arb_json_value(1),
        nbformat,
        minor,
    )
        .prop_map(|(cells, metadata, nbformat, minor)| {
            json!({
                "cells": cells,
                "metadata": metadata,
                "nbformat": nbformat,
                "nbformat_minor": minor,
            })
            .to_string()
        })
}

/// Real fixture text with a random insertion replacing a random span at
/// char-boundary-safe offsets: realistic keyword content, adversarial shape.
pub fn arb_fixture_mutation() -> impl Strategy<Value = String> {
    let fixtures = vec![
        include_str!("../data/vscode_sample.ipynb"),
        include_str!("../data/nbformat_rich.ipynb"),
        include_str!("../data/noncanonical.ipynb"),
        include_str!("../data/exotic_numbers.ipynb"),
        include_str!("../data/schema_issues.ipynb"),
        include_str!("../data/crlf_structured.ipynb"),
        include_str!("../data/marimo/emoji.py"),
        include_str!("../data/marimo/col0_string.py"),
        include_str!("../data/marimo/broken.py"),
        include_str!("../data/marimo/toplevel.py"),
        include_str!("../data/marimo/tutorials/intro.py"),
        include_str!("../data/marimo/tutorials/dataflow.py"),
    ];
    (
        prop::sample::select(fixtures),
        arb_text(12),
        any::<usize>(),
        0..64usize,
    )
        .prop_map(|(fixture, insertion, at, span)| {
            let start = fixture.floor_char_boundary(at % (fixture.len() + 1));
            let end = fixture.floor_char_boundary((start + span).min(fixture.len()));
            format!("{}{}{}", &fixture[..start], insertion, &fixture[end..])
        })
}

/// A synthetic marimo scaffold with arbitrary cell bodies, optionally a
/// canonical markdown cell and a syntactically broken cell (which forces
/// the scanner-fallback path).
pub fn arb_synthetic_marimo() -> impl Strategy<Value = String> {
    (
        prop::collection::vec(arb_text(40), 1..4),
        prop::bool::ANY,
        prop::bool::ANY,
    )
        .prop_map(|(bodies, with_markdown, with_broken)| {
            let mut file =
                String::from("import marimo\n\n__generated_with = \"0.25.1\"\napp = marimo.App()\n");
            if with_markdown {
                file.push_str("\n\n\n@app.cell(hide_code=True)\ndef _(mo):\n    mo.md(r\"\"\"hello\"\"\")\n    return");
            }
            for body in &bodies {
                file.push_str("\n\n\n@app.cell\ndef _():\n");
                for line in body.split('\n') {
                    if line.is_empty() {
                        file.push('\n');
                    } else {
                        file.push_str("    ");
                        file.push_str(line);
                        file.push('\n');
                    }
                }
                file.push_str("    return");
            }
            if with_broken {
                file.push_str("\n\n\n@app.cell\ndef _(:\n    x = 1");
            }
            file.push_str("\n\n\nif __name__ == \"__main__\":\n    app.run()\n");
            file
        })
}

/// marimo-shaped input: synthetic scaffolds, verbatim fixtures, mutated
/// fixtures, and arbitrary text (usually unrecognized — the properties
/// filter on the marimo arm).
pub fn arb_marimo_text() -> impl Strategy<Value = String> {
    let fixtures = vec![
        include_str!("../data/marimo/emoji.py"),
        include_str!("../data/marimo/generate.py"),
        include_str!("../data/marimo/empty.py"),
        include_str!("../data/marimo/no_cells.py"),
        include_str!("../data/marimo/graph_cycle.py"),
        include_str!("../data/marimo/tutorials/markdown.py"),
        include_str!("../data/marimo/tutorials/sql.py"),
    ];
    prop_oneof![
        3 => arb_synthetic_marimo(),
        2 => prop::sample::select(fixtures).prop_map(str::to_string),
        2 => arb_fixture_mutation(),
        1 => arb_text(300),
    ]
}

/// A notebook cell's full JSON identity: its type, its source text, and every
/// extra field (outputs, execution_count, metadata, id) — whole-cell equality
/// for the edit property. Nothing outside `cell_type`/`source` may move when
/// another cell is edited.
pub fn jupyter_fingerprint(
    notebook: &JupyterNotebook,
) -> Vec<(String, String, BTreeMap<String, Value>)> {
    notebook
        .cells()
        .iter()
        .map(|cell| {
            (
                cell.cell_type.clone(),
                cell.source.text().into_owned(),
                cell.extra.clone(),
            )
        })
        .collect()
}

/// Arbitrary raw input: lossy-decoded random bytes and adversarial text.
pub fn arb_raw_text() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..2048)
            .prop_map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
        arb_text(2048),
    ]
}
