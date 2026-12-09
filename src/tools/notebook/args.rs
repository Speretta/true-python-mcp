//! Argument structs for the notebook-level tools, re-exported unchanged by
//! [`super`] so the tool surface is identical. Split out of `notebook.rs` to
//! keep each file under the 500-line house limit.

use std::path::PathBuf;

use serde::Deserialize;

use crate::notebook::Format as NotebookFormat;
use crate::render::{Detail, Format, WithOutputs};
use crate::tools::cell::CellRef;
use crate::tools::{
    CellType, IndexSchema, OneOrMany, OneOrManyItem, OneOrManySchema, deserialize_opt_index,
    deserialize_opt_one_or_many, excerpt,
};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookReadArgs {
    /// Path to the notebook file (.ipynb or marimo .py).
    pub path: PathBuf,
    /// "brief" (default) previews in markdown up to 40 source lines, each
    /// capped at 4,000 bytes; JSON brief caps its one `source` string at
    /// 4,000 bytes and sets `source_truncated` when cut. "full" numbers
    /// every source line and renders the whole source; "outline" lists cells
    /// by first line; "diff" compares sources with a baseline (see `base`).
    #[serde(default)]
    pub detail: Detail,
    /// Baseline for detail=diff: "initial" (default), "last_read", or a
    /// retained read revision.
    pub base: Option<String>,
    /// "none", "summary" (default) or "full" output rendering. "full" has no
    /// hidden cap; `output_limit` is the explicit one.
    #[serde(default)]
    pub with_outputs: WithOutputs,
    /// First cell index (0-based, default 0). Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub start: Option<usize>,
    /// Maximum cells to render (default: all). Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub limit: Option<usize>,
    /// Cap per output payload in full mode, in bytes, for markdown and JSON.
    /// Omit for the whole payload; the source is controlled by `detail`, not
    /// this field. Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub output_limit: Option<usize>,
    /// Validation to attach: "none" (default), "check", or "check+lint".
    /// Findings carry 0-based cell indexes; a ruff failure is reported, not
    /// fatal.
    #[serde(default)]
    pub diagnostics: DiagnosticsLevel,
    /// "markdown" (default; "md" is an alias) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SearchScope {
    #[default]
    Source,
    Output,
    Both,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NotebookSearchArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Case-insensitive substring. Optional when only_failed or cell is set.
    #[serde(default)]
    pub query: Option<String>,
    /// "source" (default), "output" (Jupyter only), or "both".
    #[serde(default)]
    pub search_scope: SearchScope,
    /// Only cells that failed when the notebook ran (stored error outputs).
    #[serde(default)]
    pub only_failed: bool,
    /// Restrict the search to this cell (0-based index, Jupyter id or marimo
    /// name). With no query and no only_failed, returns the cell itself as
    /// the one hit so an agent can locate it by id or name.
    #[serde(default)]
    pub cell: Option<CellRef>,
    /// Only cells of this type.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// First matching cell (0-based over the matches). Integer or decimal
    /// string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub start: Option<usize>,
    /// Maximum matching cells to return (default: all). Integer or decimal
    /// string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub limit: Option<usize>,
    /// "markdown" (default; "md" is an alias) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
pub enum DiagnosticsLevel {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "check")]
    Check,
    #[serde(rename = "check+lint")]
    CheckLint,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewCell {
    /// Type of the cell to create.
    pub cell_type: CellType,
    /// Initial cell source (may be empty).
    #[serde(default)]
    pub source: String,
    /// Read the initial source from this file instead.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// Jupyter cell id to assign (nbformat 4.5+): 1-64 ASCII letters, digits,
    /// `-` or `_`; must be unique. Rejected on a marimo notebook.
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookCreateArgs {
    /// Path of the notebook to create; must not exist yet. The extension picks
    /// .ipynb Jupyter or .py marimo. A .md target is a conversion: use
    /// notebook_convert.
    pub path: PathBuf,
    /// Initial cells: one object or an array; a single item is treated as one element; each is `{cell_type, source, id?}` (id assigns a Jupyter cell id).
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<NewCell>")]
    pub cells: Option<OneOrMany<NewCell>>,
    /// Override the format inferred from the extension: "jupyter" or "marimo".
    #[serde(default)]
    pub notebook_format: Option<NotebookFormat>,
    /// PEP 723 dependencies for a fresh marimo notebook (e.g. "numpy").
    #[serde(default)]
    pub dependencies: Option<Vec<String>>,
    /// PEP 723 requires-python for a fresh marimo notebook (e.g. ">=3.12").
    #[serde(default)]
    pub requires_python: Option<String>,
    /// "markdown" (default; "md" is an alias) or "json".
    #[serde(default)]
    pub format: Format,
}

/// One cell object for `cell_insert.cells`: a single object or one element
/// of the array form.
impl OneOrManyItem for NewCell {
    const FIELD: &'static str = "cells";
    const ITEM: &'static str = "an object with cell_type and source";
    const EXAMPLE: &'static str = "{\"cell_type\": \"code\", \"source\": \"x = 1\\n\"} or \
        [{\"cell_type\": \"code\", \"source\": \"x = 1\\n\"}]";

    fn parse_item(value: serde_json::Value) -> Result<Self, String> {
        if !matches!(value, serde_json::Value::Object(_)) {
            return Err(format!(
                "got {}, but each item must be an object with cell_type and source",
                excerpt(&value)
            ));
        }
        serde_json::from_value(value).map_err(|error| {
            format!("not a cell object ({error}); use {{\"cell_type\": \"code\", \"source\": \"x = 1\\n\"}}")
        })
    }
}
