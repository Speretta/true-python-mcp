//! Argument structs for the cell-level editing tools, re-exported unchanged by
//! [`super`] so the tool surface is identical. Split out of `cell/mod.rs` to
//! keep each file under the 500-line house limit.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::resolve::CellRef;
use crate::render::Format;
use crate::tools::CellType;
use crate::tools::notebook::NewCell;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellEditArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cell: 2 (0-based index; negative from the end), "d07cd600"
    /// (Jupyter id), or a marimo name; "2" is an index when no id or name matches.
    pub cell: CellRef,
    /// Exact text to find inside the cell source; unique unless replace_all.
    #[schemars(length(min = 1))]
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// Replace every occurrence instead of requiring uniqueness.
    #[serde(default)]
    pub replace_all: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellSetSourceArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cell: 2 (0-based index; negative from the end), "d07cd600"
    /// (Jupyter id), or a marimo name; "2" is an index when no id or name matches.
    pub cell: CellRef,
    /// New source: the whole cell, or the replacement for start_line..=end_line.
    /// Mutually exclusive with source_file.
    #[serde(default)]
    pub source: Option<String>,
    /// Read the new source from this file instead; mutually exclusive with source.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// First 1-based line to replace; requires end_line. Omit both for the
    /// whole cell.
    #[serde(default)]
    pub start_line: Option<usize>,
    /// Last 1-based line to replace (inclusive); requires start_line.
    #[serde(default)]
    pub end_line: Option<usize>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellInsertArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// 0-based position for the new cells; defaults to appending at the end.
    #[serde(default)]
    pub index: Option<usize>,
    /// Cells to insert, in order. Mutually exclusive with the single-cell form.
    #[serde(default)]
    pub cells: Option<Vec<NewCell>>,
    /// Type of the new cell. Mutually exclusive with cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Initial source (may be empty). Mutually exclusive with source_file.
    #[serde(default)]
    pub source: Option<String>,
    /// Read the initial source from this file instead; mutually exclusive with source.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellDeleteArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Cells to delete. All references resolve against the notebook before
    /// the call; listing the same cell twice is an error.
    pub cells: Vec<CellRef>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

/// One deleted-cell payload.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DeletedCell {
    /// Index the cell had when it was deleted (0-based).
    #[serde(default)]
    pub index: usize,
    /// The cell's type.
    pub cell_type: CellType,
    /// The cell's full source text.
    pub source: String,
    /// Format extras: Jupyter id/metadata/outputs/execution_count/attachments;
    /// marimo kind/name.
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellRestoreArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// One entry of the `deleted` array from cell_delete, unchanged.
    pub cell: DeletedCell,
    /// 0-based insertion index; default: the recorded index, clamped.
    #[serde(default)]
    pub index: Option<usize>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellMoveArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Move this one cell. Mutually exclusive with `cells`.
    #[serde(default)]
    pub from: Option<CellRef>,
    /// Move this block together in its current order. Mutually exclusive with `from`.
    #[serde(default)]
    pub cells: Option<Vec<CellRef>>,
    /// 0-based destination, interpreted AFTER removing the moved cells; negative
    /// counts from the end. Mutually exclusive with after_id and before_id.
    #[serde(default)]
    pub to: Option<isize>,
    /// Insert after this cell (resolved before the move). Mutually exclusive
    /// with `to` and `before_id`.
    #[serde(default)]
    pub after_id: Option<CellRef>,
    /// Insert before this cell (resolved before the move). Mutually exclusive
    /// with `to` and `after_id`.
    #[serde(default)]
    pub before_id: Option<CellRef>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellDuplicateArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cell: 2 (0-based index; negative from the end), "d07cd600"
    /// (Jupyter id), or a marimo name; "2" is an index when no id or name matches.
    pub cell: CellRef,
    /// Also copy stored outputs and the execution count (Jupyter only).
    #[serde(default)]
    pub with_outputs: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

// Unknown fields are rejected on purpose: a typo like "cell" for "cells"
// must not silently mean "every code cell".
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellUpdateArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cells to update. Omit to target every code cell.
    #[serde(default)]
    pub cells: Option<Vec<CellRef>>,
    /// New cell type for the targeted cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Complete new metadata object; the previous value is returned. Jupyter only.
    #[serde(default)]
    pub metadata: Option<Map<String, Value>>,
    /// Clear the outputs of the targeted cells. Jupyter only.
    #[serde(default)]
    pub clear_outputs: bool,
    /// Allow a markdown/raw to code conversion that drops attachments.
    #[serde(default)]
    pub drop_attachments: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}
