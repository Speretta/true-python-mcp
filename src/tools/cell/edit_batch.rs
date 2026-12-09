//! The in-memory apply pass for `cell_edit.edits`.
//!
//! Each entry classifies and replaces its anchor against the cell source as
//! it is at that point in the batch, so several entries may target the same
//! cell and later anchors see earlier edits. The anchor logic is the shared
//! [`classify_anchor`]/[`replace_anchor`] pair, not a copy.

use std::path::Path;

use serde_json::Map;

use crate::error::Error;
use crate::notebook::{AnyNotebook, Notebook};
use crate::render;
use crate::tools::{
    Anchor, BatchMode, EditMode, check_edit_request, classify_anchor, replace_anchor,
};

use super::CellEditEntry;
use super::batch::{self, AppliedEntry, BatchApply, FailedEntry};
use super::request::resolve_index;

/// Apply every entry the mode allows. Nothing is written here; the caller
/// decides whether the in-memory result lands on disk.
pub(super) fn apply(
    path: &Path,
    notebook: &mut AnyNotebook,
    edits: &[CellEditEntry],
    mode: BatchMode,
) -> BatchApply {
    let mut valid = Vec::new();
    let mut failed = Vec::new();
    let mut not_attempted = Vec::new();
    let mut changed = Vec::new();
    for (index, entry) in edits.iter().enumerate() {
        let resolved = resolve_index(notebook.cells(), &entry.cell);
        let cell = resolved
            .as_ref()
            .ok()
            .copied()
            .or_else(|| batch::raw_cell(&entry.cell));
        let result = resolved.and_then(|cell| apply_one(path, notebook, index, cell, entry));
        match result {
            Ok((cell, diff)) => {
                valid.push(AppliedEntry {
                    index,
                    cell: Some(cell),
                    diff,
                    extra: Map::new(),
                });
                changed.push(cell);
            }
            Err(error) => {
                failed.push(FailedEntry {
                    index,
                    cell,
                    kind: error.kind(),
                    message: error.to_string(),
                });
                if mode != BatchMode::Continue {
                    not_attempted.extend((index + 1)..edits.len());
                    break;
                }
            }
        }
    }
    BatchApply {
        valid,
        failed,
        not_attempted,
        changed,
    }
}

/// Apply one entry to the evolving notebook and return the resolved cell and
/// its entry diff.
fn apply_one(
    path: &Path,
    notebook: &mut AnyNotebook,
    entry_index: usize,
    index: usize,
    entry: &CellEditEntry,
) -> Result<(usize, String), Error> {
    let context = format!("cell {index}");
    check_edit_request(&entry.old_string, &entry.new_string, &context)?;
    let source = notebook.cells()[index].source_text().into_owned();
    match classify_anchor(
        &source,
        &entry.old_string,
        entry.replace_all,
        EditMode::CellBody,
    ) {
        Anchor::Matched => {}
        Anchor::NotFound { detail } => {
            let label = if entry_index == 0 {
                "in-memory target:"
            } else {
                "in-memory target after earlier entries:"
            };
            return Err(Error::BatchAnchorNotFound {
                path: path.to_path_buf(),
                entry: entry_index,
                cell: index,
                detail: detail.replacen("target content:", label, 1),
            });
        }
        Anchor::Ambiguous { occurrences } => {
            return Err(Error::BatchAnchorAmbiguous {
                path: path.to_path_buf(),
                entry: entry_index,
                cell: index,
                occurrences,
            });
        }
    }
    let updated = replace_anchor(
        &source,
        &entry.old_string,
        &entry.new_string,
        entry.replace_all,
    );
    notebook.set_source(index, &updated)?;
    let stored = notebook.cells()[index].source_text().into_owned();
    let diff = render::unified_diff(&source, &stored);
    Ok((index, diff))
}
