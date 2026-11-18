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
#[derive(Debug, schemars::JsonSchema)]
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

// The strict mirror [`DeletedCell`] deserializes through. Unknown top-level
// fields are refused because a `notebook_read` cell object has almost the
// same shape: its `id`, `metadata`, `outputs`, `execution_count` and
// `attachments` sit at the top level instead of inside `extra`, and
// accepting it silently restored a cell with those fields empty.
//
// `deny_unknown_fields` MUST sit on this mirror, not on `DeletedCell`: the
// schemars derive on the schema-bearing type would translate the attribute
// into `additionalProperties: false`, changing the advertised tool surface
// bytes that `the tool-surface golden` pins. The runtime
// behaviour is identical.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictDeletedCell {
    #[serde(default)]
    index: usize,
    cell_type: CellType,
    source: String,
    #[serde(default)]
    extra: BTreeMap<String, Value>,
}

impl<'de> Deserialize<'de> for DeletedCell {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let strict = StrictDeletedCell::deserialize(deserializer)?;
        Ok(Self {
            index: strict.index,
            cell_type: strict.cell_type,
            source: strict.source,
            extra: strict.extra,
        })
    }
}

impl DeletedCell {
    /// The placeholder used when a rejected payload could not be parsed. The
    /// recorded error is returned before the file is opened, so the fields are
    /// never read.
    fn rejected() -> Self {
        Self {
            index: 0,
            cell_type: CellType::Code,
            source: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// The typed form of the arguments; the custom [`Deserialize`] below fills
/// `payload_error` instead of turning a bad `cell` object into an opaque serde
/// failure, so the tool answers with `invalid_input` and a message naming the
/// offending fields.
#[derive(Debug, schemars::JsonSchema)]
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
    /// A `cell` payload rejected before the call: the handler returns it as
    /// `invalid_input` and never touches the file. Schema-invisible, so the
    /// advertised tool surface is unchanged.
    #[schemars(skip)]
    payload_error: Option<String>,
}

impl CellRestoreArgs {
    /// The payload rejection recorded during deserialization, if any.
    pub(crate) fn payload_error(&self) -> Option<&str> {
        self.payload_error.as_deref()
    }
}

#[derive(Deserialize)]
struct CellRestoreArgsRaw {
    path: PathBuf,
    cell: Value,
    #[serde(default)]
    index: Option<usize>,
    revision: String,
    #[serde(default)]
    format: Format,
}

impl<'de> Deserialize<'de> for CellRestoreArgs {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = CellRestoreArgsRaw::deserialize(deserializer)?;
        // Collect the unexpected names before the payload is consumed: the
        // error message names every one, and serde's own message stops at the
        // first.
        let unexpected = unexpected_payload_fields(&raw.cell);
        let (cell, payload_error) = match serde_json::from_value::<DeletedCell>(raw.cell) {
            Ok(cell) => (cell, None),
            Err(error) => (
                DeletedCell::rejected(),
                Some(cell_payload_error(&unexpected, &error)),
            ),
        };
        Ok(Self {
            path: raw.path,
            cell,
            index: raw.index,
            revision: raw.revision,
            format: raw.format,
            payload_error,
        })
    }
}

/// The top-level field names of a `cell` object that a `cell_delete` entry
/// does not have. Empty for a non-object payload.
fn unexpected_payload_fields(value: &Value) -> Vec<String> {
    const KNOWN: [&str; 4] = ["index", "cell_type", "source", "extra"];
    match value {
        Value::Object(map) => map
            .keys()
            .filter(|key| !KNOWN.contains(&key.as_str()))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// The message for a `cell` object that is not a `cell_delete` entry. The
/// unexpected field names were collected from the object itself so the answer
/// names every one (serde's own message stops at the first) and points at the
/// tool that produces the right payload.
fn cell_payload_error(unexpected: &[String], error: &serde_json::Error) -> String {
    let fix = "Pass one entry of the `deleted` array returned by cell_delete with \
               format=\"json\" (or its fenced payload block) as `cell`, unchanged and \
               including its `extra` object; nothing was written";
    if unexpected.is_empty() {
        return format!("the `cell` payload is not a cell_delete entry ({error}). {fix}");
    }
    let names = unexpected
        .iter()
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "the `cell` payload has unknown field(s), unexpected for a cell_delete entry: {names}. \
         A cell_delete entry carries id, metadata, outputs, execution_count and attachments \
         inside `extra`; a notebook_read cell object exposes id, execution_count, outputs, \
         line_count and name at the top level. {fix}"
    )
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
