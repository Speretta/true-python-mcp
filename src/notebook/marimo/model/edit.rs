//! marimo cell mutations: metadata, duplication and restore.

use serde_json::{Map, Value};

use super::super::create::{new_app_cell, reject_block_wrapper};
use super::{Kind, MarimoNotebook};
use crate::error::Error;
use crate::notebook::{DuplicateOutcome, RestoreOutcome, check_index, check_insert_index};

impl MarimoNotebook {
    pub fn set_metadata(
        &mut self,
        _index: usize,
        _metadata: Map<String, Value>,
    ) -> Result<Value, Error> {
        Err(Error::invalid_input(
            "marimo cell configuration lives in code (the @app.cell decorator arguments), \
             not in a metadata object; cell_set_metadata supports Jupyter notebooks only",
        ))
    }

    /// Duplicate one app cell immediately after itself. The copy is rebuilt
    /// from the source and keeps the original's header (its `def name(...)`
    /// wrapper, with parameters the copy's refs still justify) and the return
    /// the source carries: a return-only cell is nothing but that header and
    /// its return, so dropping either would duplicate an empty cell. A
    /// setup/function/class block is refused: duplicating its body would
    /// change what it is.
    pub(crate) fn duplicate_cell(
        &mut self,
        index: usize,
        with_outputs: bool,
    ) -> Result<DuplicateOutcome, Error> {
        check_index(self.cells.len(), index)?;
        if with_outputs {
            return Err(Error::invalid_input(
                "marimo notebooks store no outputs; with_outputs applies to Jupyter only",
            ));
        }
        if !matches!(self.metas[index].kind, Kind::AppCell) {
            return Err(Error::invalid_input(format!(
                "cell {index} is a marimo {} block; only an app cell can be duplicated",
                self.metas[index].kind.label()
            )));
        }
        let source = self.cells[index].source_text().to_string();
        let name = self.cells[index].marimo_name().map(str::to_string);
        let (cell, meta) = if self.cells[index].is_markdown() {
            self.new_markdown_cell(&source, name.as_deref())
        } else {
            new_app_cell(&source, name.as_deref())
        };
        let at = index + 1;
        self.insert_cell(at, cell, meta);
        self.canonicalize_after_edit(at, None);
        Ok(DuplicateOutcome {
            index: at,
            id: None,
        })
    }

    /// Restore a cell deleted by `cell_delete`. marimo has no ids, metadata
    /// objects or outputs: an app code or markdown cell is rebuilt from the
    /// payload's source, and a named cell keeps its `def name()` wrapper.
    /// A name already used by another cell is refused, because two
    /// `def name()` cells are a marimo multiple-definitions error; a setup,
    /// function, class, unparsable or broken block is refused because
    /// rebuilding its body would silently change its kind.
    pub(crate) fn restore_cell(
        &mut self,
        index: usize,
        cell_type: &str,
        source: &str,
        extra: std::collections::BTreeMap<String, Value>,
    ) -> Result<RestoreOutcome, Error> {
        if !matches!(cell_type, "code" | "markdown") {
            return Err(Error::invalid_input(format!(
                "marimo notebooks do not support {cell_type} cells"
            )));
        }
        let kind = extra
            .get("marimo")
            .and_then(|marimo| marimo.get("kind"))
            .and_then(Value::as_str);
        if let Some(kind) = kind
            && kind != "cell"
        {
            return Err(Error::invalid_input(format!(
                "the deleted cell was a marimo {kind} block; cell_restore rebuilds app code and \
                 markdown cells only, so a {kind} block cannot be put back faithfully. Re-create \
                 it from the original source"
            )));
        }
        // The cell name is part of the app cell's identity: the payload of a
        // named cell carries it, and dropping it would rename the rebuilt
        // `def foo():` to `def _():`. Preserve it, or refuse a name that
        // cannot form a valid Python definition.
        let name = extra
            .get("marimo")
            .and_then(|marimo| marimo.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // `is_identifier` is lexical; a keyword (`def class():`) is still
        // not a valid definition, so parse the synthetic header too.
        if let Some(name) = &name
            && (!ruff_python_stdlib::identifiers::is_identifier(name)
                || ruff_python_parser::parse_module(&format!("def {name}(): pass\n")).is_err())
        {
            return Err(Error::invalid_input(format!(
                "the deleted cell's name {name:?} is not a valid Python function name; refusing \
                 to rebuild a cell with that name"
            )));
        }
        // marimo has no ids: a cell's `def name()` is its identity. A second
        // cell with the same name is a graph error (multiple-definitions), so
        // refuse instead of writing a notebook marimo will not run as-is.
        if let Some(name) = &name
            && self
                .cells
                .iter()
                .any(|cell| cell.marimo_name() == Some(name.as_str()))
        {
            return Err(Error::invalid_input(format!(
                "a marimo cell named {name:?} already exists; restoring this payload would \
                 create a second `def {name}()` and marimo would report multiple-definitions. \
                 Rename or remove the existing cell, or adjust the payload's name, then restore"
            )));
        }
        check_insert_index(self.cells.len(), index)?;
        let (cell, meta) = if cell_type == "markdown" {
            self.new_markdown_cell(source, name.as_deref())
        } else {
            reject_block_wrapper(source)?;
            new_app_cell(source, name.as_deref())
        };
        self.insert_cell(index, cell, meta);
        self.canonicalize_after_edit(index, None);
        Ok(RestoreOutcome {
            dropped_fields: extra.into_keys().filter(|key| key != "marimo").collect(),
            ..RestoreOutcome::default()
        })
    }

    /// marimo stores no outputs: the note a search with an output scope
    /// reports instead of a clean "nothing failed" or "no output matches".
    pub fn outputs_absent_note(&self) -> Option<String> {
        Some(
            "marimo files store no outputs: output-scope matching and only_failed \
             have nothing to look at here"
                .to_string(),
        )
    }
}
