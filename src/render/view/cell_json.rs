//! The JSON cell view: one cell object, the brief source preview, and the
//! explicit full-output cap. Split from `view.rs` so the rendering file stays
//! under the house line limit with headroom.
//!
//! `Detail::Full` never caps the source. `output_limit` caps only full output
//! payloads, in JSON as well as markdown; `None` returns the stored bytes.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

use crate::notebook::{AnyNotebook, Cell, Notebook};

use super::super::output::{cap_payload, summarize};
use super::super::preview::{PREVIEW_LINE_BYTES, preview_line};
use super::super::{Detail, Window, WithOutputs};

/// The JSON representation of the notebook for `format=json` results.
pub fn notebook_json(
    path: &str,
    revision: &str,
    notebook: &AnyNotebook,
    detail: Detail,
    with_outputs: WithOutputs,
    window: Window,
    output_limit: Option<usize>,
) -> Value {
    let cells: Vec<Value> = window
        .cells(notebook.cells())
        .map(|(index, cell)| match detail {
            Detail::Outline => super::outline_cell_json(index, cell),
            _ => cell_json(index, cell, with_outputs, detail, output_limit),
        })
        .collect();
    let mut value = json!({
        "path": path,
        "revision": revision,
        "format": notebook.format_label(),
        "cell_count": notebook.cells().len(),
        "range": [window.start, window.end],
        "cells": cells,
    });
    if let Some((index, title)) = super::document_title(notebook.cells()) {
        value["title"] = json!(title);
        value["title_cell"] = json!(index);
    }
    value
}

fn cell_json(
    index: usize,
    cell: &Cell,
    with_outputs: WithOutputs,
    detail: Detail,
    output_limit: Option<usize>,
) -> Value {
    // Bind the concatenated source once: both `line_count` and `"source"` derive from it.
    let source = cell.source_text();
    let line_count = super::logical_line_count(&source);
    // Brief is a preview in JSON too; full never caps. `Owned` is the precise
    // cut signal: a marker can coincidentally restore the original length.
    let preview =
        matches!(detail, Detail::Brief).then(|| preview_line(&source, PREVIEW_LINE_BYTES));
    let truncated = preview
        .as_ref()
        .is_some_and(|preview| matches!(preview, Cow::Owned(_)));
    let mut value = json!({
        "index": index,
        "cell_type": cell.cell_type,
        "id": cell.id(),
        "name": cell.marimo_name(),
        "execution_count": cell.raw_execution_count(),
        "line_count": line_count,
        "source_bytes": source.len(),
        "ends_with_newline": source.ends_with('\n'),
        "eol": eol_label(&source),
        "source": preview.as_deref().unwrap_or(&source),
    });
    if truncated {
        value["source_truncated"] = json!(true);
    }
    // Outputs render for code cells only; `None` never reaches the JSON.
    let cell_outputs = || cell.outputs().to_vec();
    match with_outputs {
        WithOutputs::Summary if cell.is_code() => {
            value["outputs"] = Value::String(summarize(&cell_outputs()));
        }
        WithOutputs::Full if cell.is_code() => {
            let mut outputs = cell_outputs();
            if let Some(limit) = output_limit {
                outputs = outputs
                    .into_iter()
                    .map(|output| cap_output(output, limit))
                    .collect();
            }
            value["outputs"] = Value::Array(outputs);
        }
        _ => {}
    }
    value
}

/// Cap the text payloads of one output object. The raw JSON keeps its shape
/// when no cap applies; an explicit cap replaces the oversized text field
/// with the same marker markdown uses and adds `truncated: true`. Binary
/// payloads stay described by their existing size field.
fn cap_output(output: Value, limit: usize) -> Value {
    let Value::Object(mut object) = output else {
        return output;
    };
    let truncated = match object.get("output_type").and_then(Value::as_str) {
        Some("stream") => cap_string_or_lines(&mut object, "text", limit),
        Some("error") => cap_text_array(&mut object, "traceback", limit),
        _ => cap_data_text(&mut object, limit),
    };
    if truncated {
        object.insert("truncated".into(), Value::Bool(true));
    }
    Value::Object(object)
}

fn cap_string_or_lines(object: &mut Map<String, Value>, key: &str, limit: usize) -> bool {
    let Some(value) = object.get(key) else {
        return false;
    };
    let (capped, truncated) = cap_payload(&normalize_text(value), limit);
    if truncated {
        object.insert(key.to_string(), Value::String(capped));
    }
    truncated
}

fn cap_text_array(object: &mut Map<String, Value>, key: &str, limit: usize) -> bool {
    let Some(value) = object.get(key) else {
        return false;
    };
    let (capped, truncated) = cap_payload(&normalize_text(value), limit);
    if truncated {
        object.insert(key.to_string(), Value::Array(vec![Value::String(capped)]));
    }
    truncated
}

fn cap_data_text(object: &mut Map<String, Value>, limit: usize) -> bool {
    let Some(Value::Object(data)) = object.get_mut("data") else {
        return false;
    };
    let Some(value) = data.get("text/plain") else {
        return false;
    };
    let (capped, truncated) = cap_payload(&normalize_text(value), limit);
    if truncated {
        data.insert("text/plain".into(), Value::String(capped));
    }
    truncated
}

/// nbformat text fields are a string or an array of strings; concatenate the
/// same way the markdown renderer does.
fn normalize_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(lines) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .concat(),
        _ => String::new(),
    }
}

/// The source's line-ending shape: `none`, `crlf`, `lf`, or `mixed`, so a
/// caller can branch without re-deriving it from the bytes.
fn eol_label(text: &str) -> &'static str {
    let newlines = text.bytes().filter(|byte| *byte == b'\n').count();
    if newlines == 0 {
        return "none";
    }
    let crlf = text
        .as_bytes()
        .windows(2)
        .filter(|pair| *pair == b"\r\n")
        .count();
    if crlf == newlines {
        "crlf"
    } else if crlf == 0 {
        "lf"
    } else {
        "mixed"
    }
}
