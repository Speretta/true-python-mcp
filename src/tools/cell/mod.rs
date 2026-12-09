//! Cell-level editing tools. Every tool runs under the per-path lock and
//! returns the new revision so edits can be chained without re-reading.
//! A single `cell_edit` may rebase a stale revision onto the current file
//! when the cell is addressed by a stable id/name and the text anchor still
//! matches; every other tool requires the exact revision. The batch forms
//! (`cell_edit.edits`, `cell_set_source.updates`) also require the current
//! revision: they never rebase, and `on_error` decides what a failure writes.
//!
//! Cells are addressed by index (negative counts from the end) or by a stable
//! reference (the Jupyter id or the marimo cell name) through
//! `request`. Insert and delete take several cells at once: the references
//! of one call all resolve against the notebook as it was before the call.
//! Batch-shaped fields accept one item or an array (the shared `OneOrMany`).

use rmcp::handler::server::router::tool::ToolRouter;

use crate::server::Tpmcp;

mod batch;
mod delete;
mod edit;
mod edit_batch;
mod edit_single;
mod format_hint;
mod references;
mod request;
mod restore;
mod restore_initial;
mod source_batch;
mod structure;

pub use request::{
    CellDeleteArgs, CellDuplicateArgs, CellEditArgs, CellEditEntry, CellInsertArgs, CellMoveArgs,
    CellRef, CellRestoreArgs, CellSetSourceArgs, CellSourceUpdate, CellUpdateArgs, DeletedCell,
};
pub(crate) use request::{resolve_index, resolve_indices};

impl Tpmcp {
    /// The combined router for every cell tool, in declaration order.
    pub fn cell_router() -> ToolRouter<Self> {
        Tpmcp::cell_edit_router()
            + Tpmcp::cell_insert_router()
            + Tpmcp::cell_delete_router()
            + Tpmcp::cell_restore_router()
            + Tpmcp::cell_move_router()
            + Tpmcp::cell_update_router()
    }
}

fn preview_line(line: Option<&str>) -> Option<String> {
    const MAX_CHARS: usize = 120;
    let line = line?;
    Some(if line.chars().count() > MAX_CHARS {
        let cut: String = line.chars().take(MAX_CHARS).collect();
        format!("{cut}...")
    } else {
        line.to_string()
    })
}
