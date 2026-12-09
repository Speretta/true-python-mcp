//! The batch entry shapes for `cell_edit.edits` and `cell_set_source.updates`,
//! split out to keep the argument file under the house line cap.

use std::path::PathBuf;

use serde::Deserialize;

use crate::tools::{NonEmptyTextSchema, OneOrManyItem};

use super::resolve::CellRef;

/// One entry of the `cell_edit.edits` batch form; entries apply in order.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellEditEntry {
    pub cell: CellRef,
    #[schemars(with = "NonEmptyTextSchema")]
    pub old_string: String,
    pub new_string: String,
    #[serde(default)]
    pub replace_all: bool,
}

impl OneOrManyItem for CellEditEntry {
    const FIELD: &'static str = "edits";
    const ITEM: &'static str = "an edit object with cell, old_string and new_string";
    const SINGLE_TYPE: &'static str = "object";
    const EXAMPLE: &'static str =
        "{\"cell\": 2, \"old_string\": \"x = 1\", \"new_string\": \"x = 2\"} or [that object]";
}

/// One entry of the `cell_set_source.updates` batch form; whole cells only.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellSourceUpdate {
    pub cell: CellRef,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_file: Option<PathBuf>,
}

impl OneOrManyItem for CellSourceUpdate {
    const FIELD: &'static str = "updates";
    const ITEM: &'static str = "an update object with cell and source or source_file";
    const SINGLE_TYPE: &'static str = "object";
    const EXAMPLE: &'static str = "{\"cell\": 2, \"source\": \"# Title\"} or [that object]";
}
