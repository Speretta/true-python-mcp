//! Reactive-graph validation for marimo notebooks.
//!
//! Mirrors what the marimo runtime checks when a notebook loads
//! (`marimo/_lint/validate_graph.py` + the dataflow graph): a name defined by
//! more than one cell, dependency cycles, a setup cell that depends on other
//! cells, and unparsable regions. On top of that we report drift that marimo's
//! own save would silently regenerate (stale `return` tuples and stale
//! signature parameters) as informational findings, because an LLM editing
//! cells should know the file no longer matches what marimo would write.
//!
//! SQL cells (`mo.sql(...)`) are excluded from graph analysis: their defs and
//! refs come from SQL parsing, which V1 does not implement.

pub(super) mod header;

use std::collections::BTreeMap;

use super::graph::Graph;
use super::{Kind, MarimoNotebook};
use crate::notebook::{Finding, Severity};

const MARIMO_EXTRA_BUILTINS: &[&str] = &[
    "__builtin__",
    "__file__",
    "__builtins__",
    "__class__",
    "__name__",
    "__doc__",
    "__package__",
    "__loader__",
    "__spec__",
    "__debug__",
    "__build_class__",
    "__import__",
    "_IncompleteInputError",
];

/// BUILTINS as marimo sees them: the interpreter's builtins plus the module
/// dunders and special names in `builtins.__dict__` (marimo/_ast/variables.py).
///
/// ASSUMPTION (honest): marimo's real set is the `builtins.__dict__` of the
/// interpreter that *runs* marimo, which we cannot read without one. We
/// approximate it with ruff's CPython builtins pinned to Python 3.13
/// ([`MARIMO_BUILTIN_MINOR_VERSION`]), independent of the environment `ty_check`
/// discovers. The stale-signature finding names this when it shapes a result.
pub(super) fn is_marimo_builtin(name: &str) -> bool {
    ruff_python_stdlib::builtins::is_python_builtin(name, MARIMO_BUILTIN_MINOR_VERSION, false)
        || MARIMO_EXTRA_BUILTINS.contains(&name)
}

/// The CPython minor version whose builtin set [`is_marimo_builtin`] assumes —
/// the newest the linked ruff knows, not the discovered environment's.
const MARIMO_BUILTIN_MINOR_VERSION: u8 = 13;

/// Validate the notebook. Deterministic order: syntax, multiple definitions,
/// duplicate cell names, cycles, setup root, a missing `mo` definition, then
/// informational drift by cell.
pub(super) fn check(notebook: &MarimoNotebook) -> Vec<Finding> {
    let mut graph = Graph::build(notebook, notebook.graph_summary());
    let mut findings = std::mem::take(&mut graph.syntax_findings);
    findings.extend(graph.multiple_definition_findings());
    findings.extend(duplicate_name_findings(notebook));
    findings.extend(graph.cycle_findings());
    findings.extend(graph.setup_root_findings());
    findings.extend(missing_mo_findings(notebook));
    findings.extend(wrapper_findings(notebook));
    findings.extend(markdown_findings(notebook));
    findings.extend(graph.drift_findings(notebook));
    findings
}

/// Two cells carrying one name. marimo itself accepts the file (the names
/// only label per-cell functions), but a name is a cell's stable reference:
/// with two cells under it, every tool that addresses the cell by name
/// answers "ambiguous", so the duplicate is reported as a warning, not an
/// error. `_` and `__` are marimo's anonymous slots (parse stores neither as
/// a name), so they can never collide here.
fn duplicate_name_findings(notebook: &MarimoNotebook) -> Vec<Finding> {
    let mut holders: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, cell) in notebook.cells.iter().enumerate() {
        if let Some(name) = cell.marimo_name() {
            holders.entry(name).or_default().push(index);
        }
    }
    holders
        .into_iter()
        .filter(|(_, cells)| cells.len() > 1)
        .map(|(name, cells)| {
            Finding::new(
                Severity::Warning,
                Some(cells[0]),
                "duplicate-cell-name",
                format!(
                    "cells {} share the name `{name}`: addressing by that name is ambiguous, so \
                     every call that names it fails. Rename one cell with cell_update.name",
                    header::cells_list(&cells)
                ),
            )
        })
        .collect()
}

/// Flag a cell body that still carries a marimo block wrapper. The insert
/// tools now refuse such a body, but a hand-written or externally pasted
/// file can contain one: the inner `@app.cell` is a decorator applied inside
/// a running cell (dead code), and the inner `def` never runs.
fn wrapper_findings(notebook: &MarimoNotebook) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (index, cell) in notebook.cells.iter().enumerate() {
        // Only an app cell's body is generated from a bare body. A function,
        // class, setup, unparsable or broken block stores its whole block as
        // the source, so its leading decorator is the block itself, not a
        // nested wrapper.
        if cell.is_markdown() || !matches!(notebook.metas[index].kind, Kind::AppCell) {
            continue;
        }
        let source = cell.source_text();
        let first = source
            .lines()
            .map(str::trim_start)
            .find(|line| !line.trim().is_empty())
            .unwrap_or("");
        if first.starts_with("@app.") || first.starts_with("with app.setup") {
            findings.push(Finding::error(
                Some(index),
                "nested-block-wrapper",
                format!(
                    "cell {index}: the body starts with the marimo block wrapper `{first}` inside \
                     the generated `@app.cell`; the inner definition is dead code and never runs. \
                     Keep the cell body only."
                ),
            ));
        } else if first.starts_with("def _(") || first.starts_with("async def _(") {
            findings.push(Finding::new(
                Severity::Warning,
                Some(index),
                "dead-inner-def",
                format!(
                    "cell {index}: the body starts with `{first}`, the marimo wrapper signature; \
                     the content inside it is a dead inner function that never runs. Keep the \
                     cell body only."
                ),
            ));
        }
    }
    findings
}

/// Markdown cells are static text wrapped once in `mo.md(...)`. A source
/// that still carries `mo.md(` renders the wrapper literally, and a `{name}`
/// placeholder renders literally too because the wrapper is a raw string.
/// Both are accepted by the parser, so `notebook_check` names them.
fn markdown_findings(notebook: &MarimoNotebook) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (index, cell) in notebook.cells.iter().enumerate() {
        if !cell.is_markdown() {
            continue;
        }
        let source = cell.source_text();
        if source.trim_start().starts_with("mo.md(") {
            // The base tool accepted this file, so this is advisory: a
            // hand-written code sample is valid text. It becomes a real
            // rendering bug only when the wrapper was meant to be a call.
            findings.push(Finding::new(
                Severity::Warning,
                Some(index),
                "double-wrapped-markdown",
                format!(
                    "cell {index}: the markdown source starts with `mo.md(`, so the file may render a wrapper literally. Pass raw Markdown; for an interpolated value use a code cell whose source is `mo.md(f\"...\")`."
                ),
            ));
            continue;
        }
        if let Some(placeholder) = literal_placeholder(&source) {
            findings.push(Finding::new(
                Severity::Warning,
                Some(index),
                "literal-placeholder",
                format!(
                    "cell {index}: the markdown source contains the literal placeholder `{placeholder}`. Markdown cells are static text; the placeholder renders as written. For a computed value use a code cell whose source is `mo.md(f\"...\")`."
                ),
            ));
        }
    }
    findings
}

/// The first `{name}` or `{{name}}` placeholder in static Markdown.
fn literal_placeholder(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for (start, byte) in bytes.iter().enumerate() {
        if *byte != b'{' {
            continue;
        }
        let doubled = bytes.get(start + 1) == Some(&b'{');
        let mut cursor = start + 1 + usize::from(doubled);
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let name_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'.'))
        {
            cursor += 1;
        }
        if cursor == name_start {
            continue;
        }
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let closing = if doubled { 2 } else { 1 };
        let mut end = cursor;
        for _ in 0..closing {
            if bytes.get(end) != Some(&b'}') {
                end = cursor;
                break;
            }
            end += 1;
        }
        if end > cursor {
            return Some(text[start..end].to_string());
        }
    }
    None
}

/// A markdown cell's wrapper calls `mo.md(...)`; when no cell defines `mo`,
/// marimo raises a NameError at runtime even though the file parses and
/// compiles. Guards on the same predicate `ensure_mo_definition` uses, so a
/// notebook this flags is exactly the one the auto-fix would repair.
fn missing_mo_findings(notebook: &MarimoNotebook) -> Vec<Finding> {
    if !(notebook.has_markdown_cell() && !notebook.defines("mo")) {
        return Vec::new();
    }
    let cell = notebook.cells.iter().position(|cell| cell.is_markdown());
    vec![Finding::error(
        cell,
        "missing-mo",
        "markdown cells reference `mo` but no cell defines it \
         (missing `import marimo as mo`)"
            .to_string(),
    )]
}

#[cfg(test)]
mod tests;
