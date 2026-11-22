//! Report-only per-cell style diagnostics for `notebook_check`.
//!
//! The source of truth is the existing ruff formatter integration: a code
//! cell is reported when `ruff format` would change it, with the exact
//! unified diff. Nothing is written and no cell is rejected here; the
//! notebook checker remains the judge.

use std::path::Path;

use crate::notebook::{AnyNotebook, Notebook};
use crate::render;

/// One cell that is not a ruff format fixed point.
pub(super) struct StyleIssue {
    pub(super) cell: usize,
    pub(super) diff: String,
}

/// One cell whose style could not be checked. The reason is reported instead
/// of guessing that the cell is clean.
pub(super) struct StyleUnavailable {
    pub(super) cell: usize,
    pub(super) message: String,
}

/// The per-cell style section of a notebook check.
pub(super) struct StyleReport {
    pub(super) checked: usize,
    pub(super) issues: Vec<StyleIssue>,
    pub(super) unavailable: Vec<StyleUnavailable>,
}

impl StyleReport {
    /// Check every code cell in isolation, through the nearest project ruff
    /// configuration. Markdown and raw cells are never Python style targets.
    pub(super) fn check(path: &Path, notebook: &AnyNotebook) -> Self {
        let mut report = Self {
            checked: 0,
            issues: Vec::new(),
            unavailable: Vec::new(),
        };
        for (index, cell) in notebook.cells().iter().enumerate() {
            if !cell.is_code() {
                continue;
            }
            report.checked += 1;
            let source = cell.source_text();
            match crate::ruff::format_cell(path, &source) {
                Ok(formatted) if formatted == source => {}
                Ok(formatted) => report.issues.push(StyleIssue {
                    cell: index,
                    diff: render::unified_diff(&source, &formatted),
                }),
                Err(error) => report.unavailable.push(StyleUnavailable {
                    cell: index,
                    message: error.to_string(),
                }),
            }
        }
        report
    }

    /// The section status: `checked`, `partial`, `unavailable`, or
    /// `no_code_cells`.
    pub(super) fn status(&self) -> &'static str {
        if self.checked == 0 {
            "no_code_cells"
        } else if self.unavailable.is_empty() {
            "checked"
        } else if self.unavailable.len() == self.checked {
            "unavailable"
        } else {
            "partial"
        }
    }
}
