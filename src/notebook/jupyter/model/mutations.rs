//! Jupyter cell mutations and the disclosure of what a type conversion
//! cannot carry.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{JupyterNotebook, is_valid_cell_id, new_cell_id, require};
use crate::error::Error;
use crate::notebook::{
    Cell, DuplicateOutcome, Notebook, RestoreOutcome, SourceText, check_index, check_insert_index,
};

impl JupyterNotebook {
    pub fn set_metadata(
        &mut self,
        index: usize,
        metadata: Map<String, Value>,
    ) -> Result<Value, Error> {
        check_index(self.cells.len(), index)?;
        let previous = self.cells[index]
            .extra
            .insert("metadata".into(), Value::Object(metadata));
        Ok(previous.unwrap_or_else(|| Value::Object(Map::new())))
    }

    /// [`Notebook::set_type`] with a disclosure of what the conversion could
    /// not carry. Code to markdown/raw drops `outputs` and
    /// `execution_count`; markdown/raw to code drops `attachments` because a
    /// code cell does not allow that field in the nbformat schema.
    pub fn set_type_with_drop(&mut self, index: usize, cell_type: &str) -> Result<TypeDrop, Error> {
        check_index(self.cells.len(), index)?;
        let cell = &self.cells[index];
        let was_code = cell.is_code();
        let outputs = cell.outputs().len();
        // A null count means the cell never ran; dropping it loses no fact.
        let ran = cell.execution_count().is_some();
        let had_attachments = cell.extra.contains_key("attachments");
        self.set_type(index, cell_type)?;
        let now_code = self.cells[index].is_code();
        let leaving_code = was_code && !now_code;
        Ok(TypeDrop {
            outputs: if leaving_code { outputs } else { 0 },
            execution_count: leaving_code && ran,
            attachments: usize::from(!was_code && now_code && had_attachments),
        })
    }

    /// Restore a cell deleted by `cell_delete` from its payload. Every field
    /// the cell type allows is kept verbatim; a field it cannot store is
    /// listed in the outcome instead of being injected into an invalid cell.
    /// The deleted id is reused when it is still free (nbformat 4.5+); an
    /// id already taken by another cell, an unusable id, or a file without
    /// ids gets a fresh one.
    pub fn restore_cell(
        &mut self,
        index: usize,
        cell_type: &str,
        source: &str,
        extra: BTreeMap<String, Value>,
    ) -> Result<RestoreOutcome, Error> {
        check_insert_index(self.cells.len(), index)?;
        if !matches!(cell_type, "code" | "markdown" | "raw") {
            return Err(Error::invalid_input(format!(
                "cannot restore a {cell_type} cell: Jupyter cells are code, markdown or raw"
            )));
        }
        let mut dropped_fields = Vec::new();
        let mut keep = BTreeMap::new();
        let mut payload_id = None;
        for (key, value) in extra {
            match key.as_str() {
                "id" => {
                    if self.nbformat_minor() >= 5 && value.as_str().is_some_and(is_valid_cell_id) {
                        payload_id = value.as_str().map(str::to_string);
                    } else {
                        dropped_fields.push(key);
                    }
                }
                "metadata" => {
                    require(&key, value.is_object(), "an object")?;
                    keep.insert(key, value);
                }
                // nbformat allows attachments on markdown and raw cells;
                // only a code cell must not carry them.
                "attachments" if cell_type != "code" => {
                    require(&key, value.is_object(), "an object")?;
                    keep.insert(key, value);
                }
                "outputs" if cell_type == "code" => {
                    require(&key, value.is_array(), "an array")?;
                    keep.insert(key, value);
                }
                "execution_count" if cell_type == "code" => {
                    require(
                        &key,
                        value.is_null() || value.is_u64(),
                        "an integer or null",
                    )?;
                    keep.insert(key, value);
                }
                _ => dropped_fields.push(key),
            }
        }
        // The defaults nbformat requires: a code cell always carries
        // `outputs` and `execution_count`, every cell a metadata object.
        keep.entry("metadata".into())
            .or_insert_with(|| Value::Object(Map::new()));
        if cell_type == "code" {
            keep.entry("outputs".into())
                .or_insert_with(|| Value::Array(Vec::new()));
            keep.entry("execution_count".into()).or_insert(Value::Null);
        }
        let mut id = None;
        let mut id_reused = false;
        if self.nbformat_minor() >= 5 {
            let chosen = match payload_id {
                Some(id) if !self.cells.iter().any(|cell| cell.id() == Some(id.as_str())) => {
                    id_reused = true;
                    id
                }
                _ => self.fresh_cell_id(),
            };
            keep.insert("id".into(), Value::String(chosen.clone()));
            id = Some(chosen);
        }
        self.cells.insert(
            index,
            Cell {
                cell_type: cell_type.to_string(),
                source: SourceText::from_lines(SourceText::split_canonical(source)),
                extra: keep,
            },
        );
        Ok(RestoreOutcome {
            id,
            id_reused,
            dropped_fields,
        })
    }

    /// Copy one cell immediately after itself: source, metadata and
    /// attachments always, outputs and execution count only when asked. The
    /// copy never reuses the original id; a file without ids mints none.
    pub fn duplicate_cell(
        &mut self,
        index: usize,
        with_outputs: bool,
    ) -> Result<DuplicateOutcome, Error> {
        check_index(self.cells.len(), index)?;
        let mut cell = self.cells[index].clone();
        if self.nbformat_minor() >= 5 {
            let id = self.fresh_cell_id();
            cell.extra.insert("id".into(), Value::String(id));
        } else {
            cell.extra.remove("id");
        }
        if cell.is_code() && !with_outputs {
            cell.extra
                .insert("outputs".into(), Value::Array(Vec::new()));
            cell.extra.insert("execution_count".into(), Value::Null);
        }
        let id = cell.id().map(str::to_string);
        self.cells.insert(index + 1, cell);
        Ok(DuplicateOutcome {
            index: index + 1,
            id,
        })
    }

    /// An id not used by any cell in this notebook.
    fn fresh_cell_id(&self) -> String {
        let mut candidate = new_cell_id();
        while self
            .cells
            .iter()
            .any(|cell| cell.id() == Some(candidate.as_str()))
        {
            candidate = new_cell_id();
        }
        candidate
    }
}

/// Refuse a payload field whose value does not have the JSON kind nbformat
/// requires, naming the field and the expected kind.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TypeDrop {
    /// Stored outputs removed by code -> markdown/raw.
    pub outputs: usize,
    /// The cell had run and its execution count was removed by
    /// code -> markdown/raw. Reported separately from `outputs`: a cell can
    /// have run with no stored outputs, and the count is still a fact the
    /// conversion loses.
    pub execution_count: bool,
    /// Attachments removed by markdown/raw -> code (never more than one
    /// field, but a count keeps the answer shaped like `outputs`).
    pub attachments: usize,
}

impl TypeDrop {
    pub fn is_empty(&self) -> bool {
        self.outputs == 0 && !self.execution_count && self.attachments == 0
    }
}
