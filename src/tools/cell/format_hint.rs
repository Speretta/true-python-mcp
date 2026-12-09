//! The per-write ruff-format hint.
//!
//! `cell_edit` and `cell_set_source` accept any literal source. A caller that
//! hand-writes a whole cell often leaves it short of the project's ruff-format
//! fixed point, and the notebook's style report only surfaces that if the
//! caller remembers to run `notebook_check`. The write answer therefore says
//! so once, naming the cell and the two commands that fix it.
//!
//! The check is advisory: a formatter failure, a non-Jupyter notebook, or a
//! non-code cell yields no note and never fails the write.

use std::path::Path;

use crate::notebook::{Format, format_from_extension};
use crate::ruff;

/// A code cell whose stored source ruff would reformat.
pub(super) struct FormatHint {
    pub cell: usize,
}

/// Check one written code cell against the project formatter. Only Jupyter
/// code cells are checked: `ruff_format cells=[N]` accepts exactly that
/// domain, and a marimo block goes through its own serializer instead.
pub(super) fn check(path: &Path, cell: usize, cell_type: &str, source: &str) -> Option<FormatHint> {
    if cell_type != "code" || format_from_extension(path) != Some(Format::Jupyter) {
        return None;
    }
    let formatted = ruff::format_cell(path, source).ok()?;
    (formatted != source).then_some(FormatHint { cell })
}

impl FormatHint {
    /// The markdown note appended to the write answer.
    pub(super) fn markdown(&self) -> String {
        format!(
            "format note: cell {} is not a ruff format fixed point; run notebook_check to see \
             the diff, or ruff_format with cells=[{}] to fix it",
            self.cell, self.cell
        )
    }

    /// The JSON object attached to the write answer.
    pub(super) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "cell": self.cell,
            "ruff_format_fixed_point": false,
            "suggestion": format!("notebook_check or ruff_format with cells=[{}]", self.cell),
        })
    }
}

/// The aggregate hint for one batch: every changed code cell ruff would
/// reformat, named in one note instead of one note per entry.
pub(super) struct BatchHint {
    pub cells: Vec<usize>,
}

/// Check the changed code cells of a batch. The caller passes at most one
/// entry per cell, so a cell edited several times is checked once.
pub(super) fn check_many(path: &Path, cells: &[(usize, String, String)]) -> Option<BatchHint> {
    let failing: Vec<usize> = cells
        .iter()
        .filter(|(index, cell_type, source)| check(path, *index, cell_type, source).is_some())
        .map(|(index, _, _)| *index)
        .collect();
    (!failing.is_empty()).then_some(BatchHint { cells: failing })
}

impl BatchHint {
    /// The markdown note appended to the batch answer.
    pub(super) fn markdown(&self) -> String {
        let list = self.cell_list();
        if let [cell] = self.cells.as_slice() {
            return format!(
                "format note: cell {cell} is not a ruff format fixed point; run notebook_check \
                 to see the diff, or ruff_format with cells=[{cell}] to fix it"
            );
        }
        format!(
            "format note: cells {list} are not a ruff format fixed point; run notebook_check to \
             see the diffs, or ruff_format with cells=[{list}] to fix them"
        )
    }

    /// The JSON object attached to the batch answer.
    pub(super) fn json(&self) -> serde_json::Value {
        let list = self.cell_list();
        serde_json::json!({
            "cells": self.cells,
            "ruff_format_fixed_point": false,
            "suggestion": format!("notebook_check or ruff_format with cells=[{list}]"),
        })
    }

    fn cell_list(&self) -> String {
        self.cells
            .iter()
            .map(|cell| cell.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
