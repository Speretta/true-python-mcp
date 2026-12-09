//! Structural cell tool arguments: insert, delete, move, duplicate and update.
//! Split out of `args.rs` to keep each file under the house line cap.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::resolve::CellRef;
use crate::render::Format;
use crate::tools::notebook::NewCell;
use crate::tools::{
    CellType, IndexSchema, JsonNullableObjectSchema, OneOrMany, OneOrManySchema, SignedIndexSchema,
    deserialize_opt_index, deserialize_opt_json_or_string_null_as_none,
    deserialize_opt_one_or_many, deserialize_opt_signed_index,
};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellInsertArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// 0-based insertion position; default: append. Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub index: Option<usize>,
    /// Cells to insert in order; one item or an array; a single item is treated as one element. Mutually exclusive with the single-cell form.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<NewCell>")]
    pub cells: Option<OneOrMany<NewCell>>,
    /// Type of the new cell. Mutually exclusive with cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Initial source (may be empty). Mutually exclusive with source_file.
    #[serde(default)]
    pub source: Option<String>,
    /// Read the initial source from this file instead; mutually exclusive with source.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// Jupyter cell id for the single-cell form (nbformat 4.5+): 1-64 ASCII
    /// letters, digits, `-` or `_`; must be unique. Not with `cells`; put
    /// `id` in each cell object instead. Rejected on a marimo notebook.
    #[serde(default)]
    pub id: Option<String>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default; "md" is an alias) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellDeleteArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Cells to delete; one item or an array; a single item is treated as one element. Mutually exclusive with source_contains.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// FULL-source substring (Markdown and strings included); deletes every matching cell; not exact equality. Mutually exclusive with cells; dry_run=true previews.
    #[serde(default)]
    pub source_contains: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// confirm=true for source_contains.
    #[serde(default)]
    pub confirm: bool,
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
    /// Move this block in its current order; one item or an array; a single item is treated as one element. Not with `from`.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// 0-based after removing the moved cells; negative from the end.
    /// Integer or decimal string. Mutually exclusive with the anchors.
    #[serde(default, deserialize_with = "deserialize_opt_signed_index")]
    #[schemars(with = "Option<SignedIndexSchema>")]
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
#[serde(deny_unknown_fields)]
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
    /// Which cells to update; one item or an array; a single item is treated as one element. Omit to target every code cell.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// New cell type for the targeted cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Complete new metadata object; the previous value is returned. Omit the
    /// field or pass null to leave metadata unchanged. Jupyter only.
    #[serde(
        default,
        deserialize_with = "deserialize_opt_json_or_string_null_as_none"
    )]
    #[schemars(with = "JsonNullableObjectSchema")]
    pub metadata: Option<Map<String, Value>>,
    /// Clear the outputs of the targeted cells. Jupyter only.
    #[serde(default)]
    pub clear_outputs: bool,
    /// New marimo cell name (`def name(...)`); "" clears it to `def _()`.
    /// Needs exactly one cell in `cells`. Stored NFKC-normalized (the form
    /// Python reports); the answer names any change. Jupyter has ids, not names.
    #[serde(default)]
    pub name: Option<String>,
    /// New Jupyter cell id (nbformat 4.5+): 1-64 ASCII letters, digits, `-`
    /// or `_`; must be unique. Needs exactly one cell in `cells`; every other
    /// field is preserved. Rejected on a marimo notebook (use `name`).
    #[serde(default)]
    pub id: Option<String>,
    /// Allow a markdown/raw to code conversion that drops attachments.
    #[serde(default)]
    pub drop_attachments: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default; "md" is an alias) or "json".
    #[serde(default)]
    pub format: Format,
}
