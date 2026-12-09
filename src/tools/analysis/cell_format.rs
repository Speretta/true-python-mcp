//! Per-cell formatting reports for `ruff_format`.

use rmcp::model::CallToolResult;
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{Notebook, format_from_extension};
use crate::render;
use crate::render::Format;
use crate::ruff;
use crate::tools::cell::CellRef;
use crate::tools::respond_with_core;

// ---- per-cell formatting ----

/// What happened to one selected cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CellFormatStatus {
    /// A code cell whose formatted source is byte-identical.
    Unchanged,
    /// A code cell that was rewritten (or would be, on a dry run).
    Changed,
    /// A markdown or raw cell: never a Python format target.
    SkippedNonCode,
}

/// One selected cell's formatting result.
pub(super) struct CellFormatReport {
    index: usize,
    cell_type: String,
    status: CellFormatStatus,
    /// Unified diff for a changed code cell on a dry run; `None` otherwise.
    diff: Option<String>,
}

/// `ruff_format` with a `cells` filter: format each selected code cell's
/// source in isolation, write the changed sources back through the notebook
/// serializer, and leave every other cell identical on a canonical layout.
/// Markdown and raw cells are not Python sources and are skipped, never
/// passed to the formatter: formatting a markdown cell that happens to be
/// valid Python would rewrite prose. Whole-notebook formatting re-serializes
/// the notebook through ruff and is not a per-cell fixed point; this path is
/// what a checker that validates cells as standalone files needs.
pub(super) fn format_selected_cells(
    path: &std::path::Path,
    cells: &[CellRef],
    check: bool,
    revision: Option<&str>,
    format: Format,
) -> Result<CallToolResult, Error> {
    if format_from_extension(path) != Some(crate::notebook::Format::Jupyter) {
        return Err(Error::invalid_input(
            "cells applies only to Jupyter notebooks (.ipynb); format a .py file as a whole",
        ));
    }
    let run = |snapshot: fs::Snapshot| -> Result<(Vec<CellFormatReport>, String), Error> {
        if cells.is_empty() {
            return Err(Error::invalid_input("cells must not be empty"));
        }
        let mut notebook = crate::notebook::open(&snapshot.content)
            .map_err(|message| Error::parse(path, message))?;
        let indices = crate::tools::cell::resolve_indices(notebook.cells(), cells)?;
        let mut reports = Vec::with_capacity(indices.len());
        let mut changed_sources = Vec::new();
        for index in indices {
            // Only code cells are Python sources. A markdown or raw cell may
            // contain text that parses as Python (a prose line such as
            // `model.fit(X, y)`); handing it to the formatter would rewrite
            // the cell and corrupt the document.
            let cell = &notebook.cells()[index];
            let cell_type = cell.cell_type.clone();
            if !cell.is_code() {
                reports.push(CellFormatReport {
                    index,
                    cell_type,
                    status: CellFormatStatus::SkippedNonCode,
                    diff: None,
                });
                continue;
            }
            let source = cell.source_text().to_string();
            let formatted = ruff::format_cell(path, &source)?;
            if formatted == source {
                reports.push(CellFormatReport {
                    index,
                    cell_type,
                    status: CellFormatStatus::Unchanged,
                    diff: None,
                });
            } else {
                reports.push(CellFormatReport {
                    index,
                    cell_type,
                    status: CellFormatStatus::Changed,
                    diff: check.then(|| render::unified_diff(&source, &formatted)),
                });
                changed_sources.push((index, formatted));
            }
        }
        if check {
            return Ok((reports, snapshot.revision));
        }
        // A no-op in-place call must not rewrite the file: serializing a
        // non-canonical notebook would normalize bytes no selected cell
        // touched, contrary to the canonical-layout promise. With no code
        // cell selected there is likewise nothing to write.
        if changed_sources.is_empty() {
            return Ok((reports, snapshot.revision));
        }
        for (index, source) in &changed_sources {
            notebook.set_source(*index, source)?;
        }
        let new_revision = fs::write(path, &notebook.serialize())?;
        Ok((reports, new_revision))
    };
    let (reports, revision) = if check {
        run(fs::read(path)?)?
    } else {
        let revision = revision.ok_or_else(|| {
            Error::invalid_input(
                "ruff_format (in-place) requires `revision`; use check=true for a dry run",
            )
        })?;
        fs::with_file_lock(path, || {
            let snapshot = fs::read_verified(path, revision)?;
            run(snapshot)
        })?
    };
    Ok(respond_with_core(
        format,
        || cells_format_markdown(path, &reports, &revision, check),
        || cells_format_json(path, &reports, &revision, check),
        || {
            json!({
                "ok": true,
                "summary": format!("ruff format cells: {}", cells_status(&reports, check)),
                "path": path.display().to_string(),
                "revision": revision,
            })
        },
    ))
}

/// The top-level status of a per-cell run. `skipped_non_code` means only
/// non-code cells were selected, so nothing was formatted and nothing was
/// written.
pub(super) fn cells_status(reports: &[CellFormatReport], check: bool) -> &'static str {
    let changed = reports
        .iter()
        .any(|report| report.status == CellFormatStatus::Changed);
    if !changed {
        if reports
            .iter()
            .all(|report| report.status == CellFormatStatus::SkippedNonCode)
        {
            "skipped_non_code"
        } else {
            "unchanged"
        }
    } else if check {
        "would_reformat"
    } else {
        "formatted"
    }
}

pub(super) fn cell_status_label(status: CellFormatStatus, check: bool) -> &'static str {
    match status {
        CellFormatStatus::Unchanged => "unchanged",
        CellFormatStatus::Changed if check => "would_reformat",
        CellFormatStatus::Changed => "formatted",
        CellFormatStatus::SkippedNonCode => "skipped_non_code",
    }
}

/// The skipped non-code cells as `(index, cell_type)` pairs.
pub(super) fn skipped_cells(reports: &[CellFormatReport]) -> Vec<(usize, &str)> {
    reports
        .iter()
        .filter(|report| report.status == CellFormatStatus::SkippedNonCode)
        .map(|report| (report.index, report.cell_type.as_str()))
        .collect()
}

pub(super) fn cells_format_markdown(
    path: &std::path::Path,
    reports: &[CellFormatReport],
    revision: &str,
    check: bool,
) -> String {
    let changed = reports
        .iter()
        .filter(|report| report.status == CellFormatStatus::Changed)
        .count();
    let status = cells_status(reports, check);
    let mut out = format!(
        "ruff format cells: {}\n{status}\nrevision: {revision}\n",
        path.display()
    );
    if changed == 0 && !reports.is_empty() {
        out.push_str("no code cell to format: nothing was written\n");
    }
    for report in reports {
        if report.status == CellFormatStatus::Changed {
            out.push_str(&format!(
                "\ncell {}: {}",
                report.index,
                cell_status_label(report.status, check)
            ));
            if let Some(diff) = &report.diff {
                out.push_str(&format!("\n```diff\n{diff}```"));
            }
            out.push('\n');
        }
    }
    let skipped = skipped_cells(reports);
    if !skipped.is_empty() {
        let named: Vec<String> = skipped
            .iter()
            .map(|(index, cell_type)| format!("{index} ({cell_type})"))
            .collect();
        out.push_str(&format!(
            "\nskipped non-code cell(s), never formatted as Python: {}\n",
            named.join(", ")
        ));
    }
    out
}

pub(super) fn cells_format_json(
    path: &std::path::Path,
    reports: &[CellFormatReport],
    revision: &str,
    check: bool,
) -> serde_json::Value {
    let changed = reports
        .iter()
        .filter(|report| report.status == CellFormatStatus::Changed)
        .count();
    let status = cells_status(reports, check);
    let cells: Vec<serde_json::Value> = reports
        .iter()
        .map(|report| {
            json!({
                "index": report.index,
                "cell_type": report.cell_type,
                "status": cell_status_label(report.status, check),
                "diff": report.diff,
            })
        })
        .collect();
    let skipped: Vec<serde_json::Value> = skipped_cells(reports)
        .into_iter()
        .map(|(index, cell_type)| json!({"index": index, "cell_type": cell_type}))
        .collect();
    json!({
        "path": path.display().to_string(),
        "status": status,
        "revision": revision,
        "changed": changed > 0,
        "changed_count": changed,
        "skipped_non_code_cells": skipped,
        "cells": cells,
    })
}

// ---- rendering ----
