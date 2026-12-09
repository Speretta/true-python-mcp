//! Argument structs for the notebook-level tools, re-exported unchanged by
//! [`super`] so the tool surface is identical. Split out of `notebook.rs` to
//! keep each file under the 500-line house limit.

use std::path::PathBuf;

use serde::Deserialize;

use crate::notebook::Format as NotebookFormat;
use crate::render::{Detail, Format, WithOutputs};
use crate::tools::{
    CellType, IndexSchema, JsonArraySchema, JsonShape, OneOrManyItem, deserialize_opt_index,
    deserialize_opt_json_or_string, excerpt,
};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookReadArgs {
    /// Path to the notebook file (.ipynb or marimo .py).
    pub path: PathBuf,
    /// "brief" (default) truncates; "full" numbers source lines and renders
    /// outputs fully; "outline" lists cells; "diff" compares sources with a
    /// baseline (see `base`).
    #[serde(default)]
    pub detail: Detail,
    /// Baseline for detail=diff: "initial" (default), "last_read", or a
    /// retained read revision.
    pub base: Option<String>,
    /// "none", "summary" (default) or "full" output rendering.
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
    /// Cap per output payload in full mode, in bytes (default 4000). Integer
    /// or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub output_limit: Option<usize>,
    /// Validation to attach: "none" (default), "check", or "check+lint".
    /// Findings carry 0-based cell indexes; a ruff failure is reported, not
    /// fatal.
    #[serde(default)]
    pub diagnostics: DiagnosticsLevel,
    /// "markdown" (default) or "json".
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
    /// Case-insensitive substring; required unless only_failed is set.
    #[serde(default)]
    pub query: Option<String>,
    /// "source" (default), "output" (Jupyter only), or "both".
    #[serde(default)]
    pub search_scope: SearchScope,
    /// Only cells that failed when the notebook ran (stored error outputs).
    #[serde(default)]
    pub only_failed: bool,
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
    /// "markdown" (default) or "json".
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
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookCreateArgs {
    /// Path of the notebook to create; must not exist yet. The extension picks
    /// .ipynb Jupyter or .py marimo. A .md target is a conversion: use
    /// notebook_convert.
    pub path: PathBuf,
    /// Initial cells: an array of objects, each
    /// `{"cell_type": ..., "source": ...}`.
    #[serde(default, deserialize_with = "deserialize_opt_json_or_string")]
    #[schemars(with = "JsonArraySchema<NewCell>")]
    pub cells: Option<Vec<NewCell>>,
    /// Override the format inferred from the extension: "jupyter" or "marimo".
    #[serde(default)]
    pub notebook_format: Option<NotebookFormat>,
    /// PEP 723 dependencies for a fresh marimo notebook (e.g. "numpy").
    #[serde(default)]
    pub dependencies: Option<Vec<String>>,
    /// PEP 723 requires-python for a fresh marimo notebook (e.g. ">=3.12").
    #[serde(default)]
    pub requires_python: Option<String>,
    /// "markdown" (default) or "json".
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

/// `cells` accepts a JSON array of cell objects or a string containing that
/// array. A wrong element shape gets the accepted object form instead of
/// serde's untagged/`Vec` message.
impl JsonShape for Vec<NewCell> {
    const FIELD: &'static str = "cells";
    const EXPECTED: &'static str = "a JSON array of cell objects like {\"cell_type\": \
        \"code\", \"source\": \"x = 1\\n\"}";
    const EXAMPLE: &'static str = "[{\"cell_type\": \"code\", \"source\": \"x = 1\\n\"}]";

    fn parse(value: serde_json::Value) -> Result<Self, String> {
        let serde_json::Value::Array(items) = value else {
            return Err(format!(
                "got {}, which is not a JSON array",
                excerpt(&value)
            ));
        };
        let mut cells = Vec::with_capacity(items.len());
        for (position, item) in items.into_iter().enumerate() {
            if !matches!(item, serde_json::Value::Object(_)) {
                return Err(format!(
                    "array item {position} is {}, but each item must be an object with \
                     cell_type and source",
                    excerpt(&item)
                ));
            }
            match serde_json::from_value::<NewCell>(item) {
                Ok(cell) => cells.push(cell),
                Err(error) => {
                    return Err(format!(
                        "array item {position} is not a cell object ({error}); use \
                         {{\"cell_type\": \"code\", \"source\": \"x = 1\\n\"}}"
                    ));
                }
            }
        }
        Ok(cells)
    }
}
