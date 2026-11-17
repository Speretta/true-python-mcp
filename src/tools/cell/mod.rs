//! Cell-level editing tools. Every tool runs under the per-path lock and
//! returns the new revision so edits can be chained without re-reading.
//! `cell_edit` may rebase a stale revision onto the current file when the
//! cell is addressed by a stable id/name and the text anchor still matches;
//! every other tool requires the exact revision.
//!
//! Cells are addressed by index (negative counts from the end) or by a stable
//! reference (the Jupyter id or the marimo cell name) through
//! `request`. Insert and delete take several cells at once: the references
//! of one call all resolve against the notebook as it was before the call.

use rmcp::handler::server::router::tool::ToolRouter;

use serde_json::Value;

use crate::notebook::Cell;
use crate::server::Tpmcp;

mod edit;
mod request;
mod restore;
mod structure;

pub(crate) use request::resolve_indices;
pub use request::{
    CellDeleteArgs, CellDuplicateArgs, CellEditArgs, CellInsertArgs, CellMoveArgs, CellRef,
    CellRestoreArgs, CellSetSourceArgs, CellUpdateArgs, DeletedCell,
};

impl Tpmcp {
    /// The combined router for every cell tool, in declaration order.
    pub fn cell_router() -> ToolRouter<Self> {
        Tpmcp::cell_edit_router()
            + Tpmcp::cell_insert_router()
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

/// One metadata line for the markdown delete answer. Small objects are shown
/// whole; a large one is summarized by its keys, and the JSON answer is the
/// place to get the full value.
fn metadata_line(cell: &Cell) -> Option<String> {
    const MAX_CHARS: usize = 300;
    let metadata = cell.extra.get("metadata")?;
    let Value::Object(map) = metadata else {
        return Some(format!("metadata: {metadata}"));
    };
    let text = metadata.to_string();
    if text.len() <= MAX_CHARS {
        return Some(format!("metadata: {text}"));
    }
    let keys: Vec<&str> = map.keys().map(String::as_str).collect();
    Some(format!(
        "metadata: {} key(s) [{}]; use format=json for the full object",
        keys.len(),
        keys.join(", ")
    ))
}
