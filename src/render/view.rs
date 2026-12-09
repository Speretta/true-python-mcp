//! Notebook and cell rendering to markdown and JSON.

use std::fmt::Write as _;

use serde_json::{Value, json};
use similar::{ChangeTag, TextDiff};

use crate::notebook::{AnyNotebook, Cell, Notebook, SourceText};

use super::output::{self, summarize, write_outputs};
use super::preview::{OUTLINE_FIRST_LINE_BYTES, PREVIEW_LINE_BYTES, preview_line};
use super::{Detail, Window, WithOutputs, inline_reference, inline_value};

const BRIEF_SOURCE_LINES: usize = 40;
/// Rough markdown overhead per cell (header line, source fences, output
/// summary line), used as a buffer capacity hint.
const PER_CELL_MARKDOWN_OVERHEAD: usize = 96;

/// Which truncation advice a brief cell view carries when the source is cut
/// at [`BRIEF_SOURCE_LINES`]. `Detail` points at a `detail` argument the
/// caller has; `Payload` is for `cell_delete`, where the cell is gone and
/// the restore payload above is the complete copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceHint {
    Detail,
    Payload,
}

pub fn notebook_markdown(
    path: &str,
    revision: &str,
    notebook: &AnyNotebook,
    detail: Detail,
    with_outputs: WithOutputs,
    window: Window,
    output_limit: Option<usize>,
) -> String {
    let cells = notebook.cells();
    let mut out = String::with_capacity(markdown_capacity(cells, window));
    let _ = writeln!(out, "notebook: {path}");
    write_document_title(&mut out, cells);
    let _ = write!(
        out,
        "revision: {revision}\ncells: {} ({}) · {}\n",
        cells.len(),
        cell_type_census(cells),
        notebook.format_label()
    );
    if matches!(detail, Detail::Outline) {
        out.push_str(
            "outline: first source line per cell; bodies omitted; use notebook_search for content anywhere\n",
        );
    }
    if window.is_past_the_end(cells.len()) {
        out.push_str("\n(no cells in range)");
        return out;
    }
    for (index, cell) in window.cells(cells) {
        out.push('\n');
        match detail {
            Detail::Outline => write_cell_outline(&mut out, index, cell),
            _ => write_cell_markdown(
                &mut out,
                index,
                cell,
                detail,
                with_outputs,
                output_limit,
                SourceHint::Detail,
            ),
        }
    }
    out
}

/// The document title: the first markdown cell whose first non-empty line is
/// an ATX H1 (`# ` after at most three leading spaces). Returns the 0-based
/// cell index and the text after the leading `#`, first line only. A Python
/// comment inside a code cell is not a title, and no H1 means no title:
/// callers omit the header line rather than inventing one.
pub(crate) fn document_title(cells: &[Cell]) -> Option<(usize, String)> {
    cells.iter().enumerate().find_map(|(index, cell)| {
        if !cell.is_markdown() {
            return None;
        }
        let source = cell.source_text();
        let first = crate::fs::logical_lines(&source)
            .into_iter()
            .find(|line| !line.trim().is_empty())?;
        let indented = first.trim_start_matches(' ');
        if first.len() - indented.len() > 3 {
            return None;
        }
        let text = indented.strip_prefix("# ")?.trim();
        (!text.is_empty()).then(|| (index, text.to_string()))
    })
}

/// Append the `title:` header line when the notebook has a document title.
fn write_document_title(out: &mut String, cells: &[Cell]) {
    if let Some((index, title)) = document_title(cells) {
        let _ = writeln!(out, "title: {} (cell {index})", inline_value(&title));
    }
}

/// Capacity hint for a rendered notebook: the windowed cells' source bytes
/// (the dominant term) plus a per-cell allowance for headers and fences.
/// Only a hint: full detail numbers every line and can render output
/// payloads, neither of which is cheap to predict, so the buffer may grow.
fn markdown_capacity(cells: &[Cell], window: Window) -> usize {
    window
        .cells(cells)
        .map(|(_, cell)| source_byte_len(cell) + PER_CELL_MARKDOWN_OVERHEAD)
        .sum()
}

/// Length of the cell source in bytes, without materializing the text.
fn source_byte_len(cell: &Cell) -> usize {
    match &cell.source {
        SourceText::Str(text) => text.len(),
        SourceText::Lines { lines, .. } => lines.iter().map(String::len).sum(),
    }
}

pub(super) fn cell_type_census(cells: &[Cell]) -> String {
    let code = cells.iter().filter(|cell| cell.is_code()).count();
    let markdown = cells.iter().filter(|cell| cell.is_markdown()).count();
    let other = cells.len() - code - markdown;
    let mut parts = vec![format!("{code} code"), format!("{markdown} markdown")];
    if other > 0 {
        parts.push(format!("{other} other"));
    }
    parts.join(", ")
}

/// Render one cell as markdown: header, fenced source, outputs.
pub fn cell_markdown(
    index: usize,
    cell: &Cell,
    detail: Detail,
    with_outputs: WithOutputs,
    output_limit: Option<usize>,
) -> String {
    let mut out = String::with_capacity(source_byte_len(cell) + PER_CELL_MARKDOWN_OVERHEAD);
    write_cell_markdown(
        &mut out,
        index,
        cell,
        detail,
        with_outputs,
        output_limit,
        SourceHint::Detail,
    );
    out
}

/// The delete answer's human view: brief source and outputs summary, with a
/// truncation hint that points at the restore payload instead of the
/// `detail` argument `cell_delete` does not have. The payload block is the
/// complete copy, so the source is never rendered in full here.
pub(crate) fn cell_markdown_for_delete(index: usize, cell: &Cell) -> String {
    let mut out = String::with_capacity(source_byte_len(cell) + PER_CELL_MARKDOWN_OVERHEAD);
    write_cell_markdown(
        &mut out,
        index,
        cell,
        Detail::Brief,
        WithOutputs::Summary,
        None,
        SourceHint::Payload,
    );
    out
}

/// Append one cell's markdown rendering to `out`; [`cell_markdown`] is the
/// owned-string form for rendering a single cell.
fn write_cell_markdown(
    out: &mut String,
    index: usize,
    cell: &Cell,
    detail: Detail,
    with_outputs: WithOutputs,
    output_limit: Option<usize>,
    hint: SourceHint,
) {
    let _ = write!(out, "### [{index}] {}", inline_value(&cell.cell_type));
    if let Some(kind) = cell.block_label() {
        let _ = write!(out, " ({})", inline_value(kind));
    }
    if let Some(count) = cell.execution_count() {
        let _ = write!(out, " · exec {count}");
    }
    let source = cell.source_text();
    let lines = crate::fs::logical_lines(&source);
    let _ = write!(out, " · {} lines", lines.len());
    if let Some(id) = cell.id() {
        let _ = write!(out, " · id {}", inline_reference(id));
    }
    if let Some(name) = cell.marimo_name() {
        let _ = write!(out, " · name {}", inline_reference(name));
    }
    out.push('\n');
    write_source_block(out, &cell.cell_type, &source, &lines, detail, hint);
    write_outputs(out, cell, detail, with_outputs, output_limit);
}

/// One outline row: index, type, name, line count and a capped first source
/// line; an explicit marker says how many body lines are hidden.
fn write_cell_outline(out: &mut String, index: usize, cell: &Cell) {
    let source = cell.source_text();
    let line_count = logical_line_count(&source);
    // Cap before sanitizing: the marker must survive the inline clean-up.
    let first = outline_first_line_preview(&source);
    let _ = write!(out, "### [{index}] {}", inline_value(&cell.cell_type));
    if let Some(kind) = cell.block_label() {
        let _ = write!(out, " ({})", inline_value(kind));
    }
    if let Some(name) = cell.marimo_name() {
        let _ = write!(out, " · name {}", inline_reference(name));
    }
    let _ = write!(out, " · {line_count} lines · {}", inline_reference(&first));
    let hidden = line_count.saturating_sub(1);
    if hidden > 0 {
        let noun = if hidden == 1 { "line" } else { "lines" };
        let _ = write!(out, " … (+{hidden} {noun})");
    }
    out.push('\n');
}

/// The outline's first line: the navigation cap plus the truncation marker.
fn outline_first_line_preview(source: &str) -> std::borrow::Cow<'_, str> {
    let first = crate::fs::logical_lines(source)
        .first()
        .map(|line| line.trim())
        .unwrap_or("");
    preview_line(first, OUTLINE_FIRST_LINE_BYTES)
}

/// The trimmed first source line, capped for the JSON view without a marker.
fn outline_first_line(source: &str) -> &str {
    let first = crate::fs::logical_lines(source)
        .first()
        .map(|line| line.trim())
        .unwrap_or("");
    &first[..first.floor_char_boundary(OUTLINE_FIRST_LINE_BYTES)]
}

/// Append the fenced source block of a cell; full detail numbers each line
/// (the numbers `cell_set_source` line ranges refer to), brief shows the
/// first [`BRIEF_SOURCE_LINES`] lines raw. The fence outgrows any backtick
/// run in the source, so a cell that itself contains a fence cannot close
/// the block early. A truncated brief view carries `hint`: `Detail` keeps the
/// `detail=full` advice inside the fence, `Payload` omits it there and says
/// outside the fence that the restore payload above is the complete copy.
fn write_source_block(
    out: &mut String,
    cell_type: &str,
    source: &str,
    lines: &[&str],
    detail: Detail,
    hint: SourceHint,
) {
    let language = match cell_type {
        "code" => "python",
        "markdown" => "markdown",
        _ => "text",
    };
    let fence = code_fence(source);
    let _ = writeln!(out, "{fence}{language}");
    let shown = match detail {
        Detail::Full => lines.len(),
        Detail::Brief | Detail::Outline | Detail::Diff => lines.len().min(BRIEF_SOURCE_LINES),
    };
    for (number, line) in lines.iter().take(shown).enumerate() {
        match detail {
            Detail::Full => {
                let _ = writeln!(out, "{:>4} | {line}", number + 1);
            }
            Detail::Brief | Detail::Outline => {
                let _ = writeln!(out, "{}", preview_line(line, PREVIEW_LINE_BYTES));
            }
            Detail::Diff => {
                let _ = writeln!(out, "{line}");
            }
        }
    }
    let truncated = shown < lines.len();
    if truncated && hint == SourceHint::Detail {
        let _ = writeln!(
            out,
            "... {} more lines (use detail=full)",
            lines.len() - shown
        );
    }
    out.push_str(&fence);
    out.push('\n');
    if truncated && hint == SourceHint::Payload {
        let _ = writeln!(
            out,
            "human view truncated: showing the first {shown} of {} source lines; the restore payload above holds the full cell",
            lines.len()
        );
    }
}

/// Unified diff between two source texts, used by `cell_edit`.
pub fn unified_diff(old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    // Every line of each side is emitted at most once (equal lines exactly
    // once), so the two input lengths are a good capacity bound.
    let mut out = String::with_capacity(old.len() + new.len());
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
            ChangeTag::Equal => ' ',
        };
        out.push(sign);
        out.push_str(change.value());
        if !change.value().ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// The JSON representation of the notebook for `format=json` results.
pub fn notebook_json(
    path: &str,
    revision: &str,
    notebook: &AnyNotebook,
    detail: Detail,
    with_outputs: WithOutputs,
    window: Window,
) -> Value {
    let cells: Vec<Value> = window
        .cells(notebook.cells())
        .map(|(index, cell)| match detail {
            Detail::Outline => outline_cell_json(index, cell),
            _ => cell_json(index, cell, with_outputs, detail),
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
    if let Some((index, title)) = document_title(notebook.cells()) {
        value["title"] = json!(title);
        value["title_cell"] = json!(index);
    }
    value
}

fn outline_cell_json(index: usize, cell: &Cell) -> Value {
    let source = cell.source_text();
    json!({
        "index": index,
        "cell_type": cell.cell_type,
        "kind": cell.block_label(),
        "name": cell.marimo_name(),
        "line_count": logical_line_count(&source),
        "first_line": outline_first_line(&source),
    })
}

/// Export a notebook as a standalone markdown document: markdown cells
/// verbatim, other cells fenced, outputs blockquoted. Binary outputs and
/// Jupyter attachments are not exported; each is reported in the returned
/// warnings, so a conversion never loses content silently.
pub fn markdown_export(notebook: &AnyNotebook) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut warnings = Vec::new();
    for (index, cell) in notebook.cells().iter().enumerate() {
        let source = cell.source_text();
        warn_attachments(index, cell, &mut warnings);
        if cell.is_markdown() {
            let _ = writeln!(out, "{}\n", source.trim_end());
            continue;
        }
        let language = if cell.is_code() { "python" } else { "text" };
        let fence = code_fence(&source);
        let _ = writeln!(out, "{fence}{language}\n{}\n{fence}", source.trim_end());
        output::export_outputs(&mut out, index, cell, &mut warnings);
    }
    (out, warnings)
}

/// The shortest backtick fence `source` cannot close from the inside: at
/// least three backticks, one more than the longest backtick run in the
/// source (CommonMark's rule for fenced blocks).
pub(crate) fn code_fence(source: &str) -> String {
    let longest_run = source
        .split(|character: char| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    "`".repeat((longest_run + 1).max(3))
}

/// Jupyter attachments (images embedded in cell metadata) have no place in a
/// standalone markdown document; report them so the export never loses
/// content silently. Direct `extra` read: no typed accessor exists for
/// attachments.
fn warn_attachments(index: usize, cell: &Cell, warnings: &mut Vec<String>) {
    let Some(attachments) = cell
        .extra
        .get("attachments")
        .and_then(|value| value.as_object())
    else {
        return;
    };
    if attachments.is_empty() {
        return;
    }
    let names: Vec<String> = attachments
        .keys()
        .map(|name| inline_value(name).into_owned())
        .collect();
    warnings.push(format!(
        "cell {index}: attachments not exported ({})",
        names.join(", ")
    ));
}

fn cell_json(index: usize, cell: &Cell, with_outputs: WithOutputs, detail: Detail) -> Value {
    // Bind the concatenated source once: both `line_count` and `"source"` derive from it.
    let source = cell.source_text();
    let line_count = logical_line_count(&source);
    // Brief is a preview in JSON too; full never caps.
    let preview =
        matches!(detail, Detail::Brief).then(|| preview_line(&source, PREVIEW_LINE_BYTES));
    let truncated = preview
        .as_ref()
        .is_some_and(|preview| preview.len() != source.len());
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
            value["outputs"] = Value::Array(cell_outputs());
        }
        _ => {}
    }
    value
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

/// Number of lines [`crate::fs::logical_lines`] would yield, in one byte
/// scan and without allocating the line slice.
fn logical_line_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let terminators = text.bytes().filter(|byte| *byte == b'\n').count();
    terminators + usize::from(!text.ends_with('\n'))
}

#[cfg(test)]
mod tests;
