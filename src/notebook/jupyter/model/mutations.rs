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

    /// Assign a caller-chosen Jupyter cell id. nbformat 4.5 defines an id as
    /// 1-64 characters from `[A-Za-z0-9_-]`; the validator is byte-wise (no
    /// regex) and uniqueness is checked against every other cell. Only the
    /// `id` field changes, so outputs, metadata and execution_count stay
    /// exactly as they were.
    pub fn set_cell_id(&mut self, index: usize, id: &str) -> Result<Option<String>, Error> {
        check_index(self.cells.len(), index)?;
        if self.nbformat_minor() < 5 {
            return Err(Error::invalid_input(format!(
                "cell ids require nbformat 4.5 or newer; this notebook is nbformat 4.{}",
                self.nbformat_minor()
            )));
        }
        if !is_valid_cell_id(id) {
            return Err(Error::invalid_input(format!(
                "cell id {id:?} is not valid: an id is 1-64 characters from ASCII letters, \
                 digits, '-' and '_'"
            )));
        }
        if let Some(owner) = self.cells.iter().position(|cell| cell.id() == Some(id))
            && owner != index
        {
            return Err(Error::invalid_input(format!(
                "cell id {id:?} is already used by cell {owner}; ids must be unique"
            )));
        }
        let previous = self.cells[index]
            .extra
            .insert("id".into(), Value::String(id.to_string()));
        Ok(previous.and_then(|value| value.as_str().map(str::to_string)))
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
    /// The deleted id is reused when it is still free (nbformat 4.5+).
    ///
    /// A repeat restore is a no-op: the payload's own cell when the id is
    /// free, or, when the id is taken by a DIFFERENT cell, an identical cell
    /// already in the notebook (the copy the first restore inserted). The
    /// outcome reports `already_present` and nothing is inserted, so the same
    /// entry cannot be duplicated twice. A payload with no usable id (a file
    /// without ids, or an id-less entry) has nothing a repeat can match: the
    /// restore inserts and sets `idempotent: false`, and the tool discloses
    /// that a retry duplicates.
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
        let mut taken_id = None;
        // A usable payload id is the only identity a repeat can match; the
        // tool reports that a retried restore duplicates when there is none.
        let idempotent = payload_id.is_some();
        if self.nbformat_minor() >= 5 {
            // A second restore of the same entry must not add a copy. Compare
            // against the cell this payload WOULD store (`keep` carries the
            // payload's own defaults: metadata/outputs/execution_count).
            if let Some(payload) = &payload_id {
                let owner = self
                    .cells
                    .iter()
                    .position(|cell| cell.id() == Some(payload.as_str()));
                let existing = match owner {
                    // The id still belongs to the payload's cell.
                    Some(index) if same_content(&self.cells[index], cell_type, source, &keep) => {
                        Some(index)
                    }
                    // The id belongs to a DIFFERENT cell: a repeat of the
                    // payload lands on the copy an earlier restore inserted
                    // under a fresh id, so match that copy by its content.
                    Some(_) => self
                        .cells
                        .iter()
                        .position(|cell| same_content(cell, cell_type, source, &keep)),
                    None => None,
                };
                if let Some(existing) = existing {
                    let stored_id = self.cells[existing].id().map(str::to_string);
                    return Ok(RestoreOutcome {
                        id_reused: stored_id.as_deref() == Some(payload.as_str()),
                        id: stored_id,
                        dropped_fields,
                        already_present: true,
                        existing_index: Some(existing),
                        taken_id: (self.cells[existing].id() != Some(payload.as_str()))
                            .then(|| payload.clone()),
                        idempotent: true,
                    });
                }
                if owner.is_some() {
                    taken_id = Some(payload.clone());
                }
            }
            let chosen = match &payload_id {
                Some(payload) if taken_id.is_none() => {
                    id_reused = true;
                    payload.clone()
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
            already_present: false,
            existing_index: None,
            taken_id,
            idempotent,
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

/// Whether `existing` stores exactly the cell a restore payload describes:
/// the same type, the same source text and the same extras. `content` is the
/// stored form without its `id`, and the existing side ignores `id` too,
/// because the copy an earlier restore inserted carries a fresh one. The
/// comparison is on the stored form, not the JSON representation: a notebook
/// may hold the source as one string while a restored cell holds canonical
/// lines, and an nbformat default the existing cell omits (`metadata`,
/// `outputs`, `execution_count`) counts as equal. Any other difference means
/// the cell is a different one.
fn same_content(
    existing: &Cell,
    cell_type: &str,
    source: &str,
    content: &BTreeMap<String, Value>,
) -> bool {
    if existing.cell_type != cell_type || existing.source_text().as_ref() != source {
        return false;
    }
    for (key, value) in content {
        match existing.extra.get(key) {
            Some(stored) if stored == value => {}
            None if is_default_field(key, value) => {}
            _ => return false,
        }
    }
    existing
        .extra
        .keys()
        .filter(|key| key.as_str() != "id")
        .all(|key| content.contains_key(key))
}

/// An nbformat default a valid notebook always carries but a hand-written
/// file may omit. Treating the omission as equal keeps the idempotency check
/// on the cell's meaning, not on which defaults the writer inserted.
fn is_default_field(key: &str, value: &Value) -> bool {
    match key {
        "metadata" => value.as_object().is_some_and(Map::is_empty),
        "outputs" => value.as_array().is_some_and(Vec::is_empty),
        "execution_count" => value.is_null(),
        _ => false,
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
