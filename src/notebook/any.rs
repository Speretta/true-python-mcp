//! Statically dispatched notebook document.
//!
//! `open` detects the format at runtime, so the tool layer needs one owned
//! type for "a notebook of some format". Instead of `Box<dyn Notebook>` this
//! is a closed enum with match delegation: no heap indirection, no vtable,
//! every call inlinable, and (the point of the closed set) adding a format
//! is compiler-enforced: a new variant turns every `match` here into a
//! compile error until it is handled. (The openness of `dyn` was illusory
//! anyway: `open`/`create`/`Format` hardcode the supported formats, so an
//! external impl could never be injected. A real plugin system would add an
//! `External(Box<dyn Notebook>)` variant plus a registration API.)

use serde_json::{Map, Value};

use super::{
    Cell, DuplicateOutcome, Finding, JupyterNotebook, MarimoNotebook, Notebook, RenameOutcome,
    RestoreOutcome, TypeDrop,
};
use crate::error::Error;

/// A parsed notebook of any supported format.
pub enum AnyNotebook {
    Jupyter(JupyterNotebook),
    Marimo(MarimoNotebook),
}

impl Notebook for AnyNotebook {
    fn format_label(&self) -> String {
        match self {
            Self::Jupyter(notebook) => notebook.format_label(),
            Self::Marimo(notebook) => notebook.format_label(),
        }
    }

    fn cells(&self) -> &[Cell] {
        match self {
            Self::Jupyter(notebook) => notebook.cells(),
            Self::Marimo(notebook) => notebook.cells(),
        }
    }

    fn set_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_source(index, text),
            Self::Marimo(notebook) => notebook.set_source(index, text),
        }
    }

    fn set_new_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_new_source(index, text),
            Self::Marimo(notebook) => notebook.set_new_source(index, text),
        }
    }

    fn insert(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.insert(index, cell_type, source),
            Self::Marimo(notebook) => notebook.insert(index, cell_type, source),
        }
    }

    fn insert_new(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.insert_new(index, cell_type, source),
            Self::Marimo(notebook) => notebook.insert_new(index, cell_type, source),
        }
    }

    fn delete(&mut self, index: usize) -> Result<Cell, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.delete(index),
            Self::Marimo(notebook) => notebook.delete(index),
        }
    }

    fn move_cell(&mut self, from: usize, to: usize) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.move_cell(from, to),
            Self::Marimo(notebook) => notebook.move_cell(from, to),
        }
    }

    fn move_cells(&mut self, indices: &[usize], dest: usize) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.move_cells(indices, dest),
            Self::Marimo(notebook) => notebook.move_cells(indices, dest),
        }
    }

    fn set_type(&mut self, index: usize, cell_type: &str) -> Result<(), Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_type(index, cell_type),
            Self::Marimo(notebook) => notebook.set_type(index, cell_type),
        }
    }

    fn clear_outputs(&mut self, index: Option<usize>) -> Result<Vec<usize>, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.clear_outputs(index),
            Self::Marimo(notebook) => notebook.clear_outputs(index),
        }
    }

    fn serialize(&self) -> String {
        match self {
            Self::Jupyter(notebook) => notebook.serialize(),
            Self::Marimo(notebook) => notebook.serialize(),
        }
    }

    fn check(&self) -> Vec<Finding> {
        match self {
            Self::Jupyter(notebook) => notebook.check(),
            Self::Marimo(notebook) => notebook.check(),
        }
    }
}

impl AnyNotebook {
    /// Replace one cell's metadata object, returning the previous value
    /// (an empty object when the cell had none).
    ///
    /// Jupyter-only by contract: marimo cell configuration lives in code
    /// (the `@app.cell` decorator arguments), so the marimo arm refuses
    /// with an explanation. Deliberately an inherent method on the enum,
    /// not a [`Notebook`] trait method: a trait method would force every
    /// format to carry an impl that can only refuse, and a trait default
    /// would silently swallow the Jupyter case at the dispatch site. Each
    /// arm delegates to its format module, so the refusal wording is the
    /// format's own.
    pub fn set_metadata(
        &mut self,
        index: usize,
        metadata: Map<String, Value>,
    ) -> Result<Value, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_metadata(index, metadata),
            Self::Marimo(notebook) => notebook.set_metadata(index, metadata),
        }
    }

    /// The note a search with an output scope carries when the format
    /// stores no outputs at all; `None` for formats with outputs.
    pub fn outputs_absent_note(&self) -> Option<String> {
        match self {
            Self::Jupyter(_) => None,
            Self::Marimo(notebook) => notebook.outputs_absent_note(),
        }
    }

    /// The after-mutation hook: run the format's fixups for the mutation
    /// that touched the cell at `index` and return their disclosures.
    /// marimo makes sure the file defines `mo` when the mutation introduced
    /// a markdown cell (the same scaffold marimo's own converter adds) and
    /// reports the scaffold cell it inserted; Jupyter has no fixups.
    /// Deliberately an inherent method on the enum for the same reasons as
    /// [`Self::set_metadata`].
    pub fn finalize_mutation(&mut self, index: usize) -> Result<Vec<String>, Error> {
        match self {
            Self::Jupyter(_) => Ok(Vec::new()),
            Self::Marimo(notebook) => notebook.finalize_mutation(index),
        }
    }

    /// Change one cell's type and return what the conversion dropped (stored
    /// outputs and execution count when leaving code, attachments when
    /// entering code). Deliberately inherent on the enum for the same reasons
    /// as [`Self::set_metadata`]: the formats know what their schema allows,
    /// and the tool layer needs the disclosure the plain trait method cannot
    /// carry.
    pub fn convert_type(&mut self, index: usize, cell_type: &str) -> Result<TypeDrop, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_type_with_drop(index, cell_type),
            Self::Marimo(notebook) => {
                notebook.set_type(index, cell_type)?;
                Ok(TypeDrop::default())
            }
        }
    }

    /// Copy one cell to the position right after it. The copy always gets a
    /// new identity (a fresh Jupyter id; a marimo cell regenerated from its
    /// source); source, metadata and attachments come along, and stored
    /// outputs plus the execution count only when `with_outputs` is set, so
    /// a duplicate starts unexecuted by default. Returns the new cell's
    /// index and, for a file with ids, its id.
    pub fn duplicate_cell(
        &mut self,
        index: usize,
        with_outputs: bool,
    ) -> Result<DuplicateOutcome, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.duplicate_cell(index, with_outputs),
            Self::Marimo(notebook) => notebook.duplicate_cell(index, with_outputs),
        }
    }

    /// Rename one cell. A marimo app cell carries its name in the `def` line
    /// and in its `marimo.name` extra; an empty `name` clears it back to
    /// `def _()`. Jupyter has ids and no names: its cells are not wrapped in a
    /// definition, so the Jupyter arm refuses with an explanation. Deliberately
    /// inherent on the enum for the same reasons as [`Self::set_metadata`]:
    /// only one format can carry a name, and the refusal wording belongs to
    /// that format.
    pub fn rename_cell(&mut self, index: usize, name: &str) -> Result<RenameOutcome, Error> {
        match self {
            Self::Jupyter(_) => Err(Error::invalid_input(
                "Jupyter cells have ids, not names: no `def` wrapper exists to rename. Address \
                 the cell by its id (or index); names apply to marimo notebooks only",
            )),
            Self::Marimo(notebook) => notebook.rename_cell(index, name),
        }
    }

    /// Rename one cell's Jupyter id. Only one format has ids, so the marimo
    /// arm refuses with a pointer at `name`; both are stable references that
    /// survive reordering. Deliberately inherent on the enum for the same
    /// reasons as [`Self::set_metadata`].
    pub fn set_cell_id(&mut self, index: usize, id: &str) -> Result<Option<String>, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.set_cell_id(index, id),
            Self::Marimo(_) => Err(Error::invalid_input(
                "cell ids are Jupyter-only: a marimo cell's stable reference is its name. Use \
                 cell_update.name instead",
            )),
        }
    }

    /// Restore a cell deleted by `cell_delete` from its full payload: the
    /// source plus the format extras (id, metadata, outputs, execution_count,
    /// attachments). Jupyter keeps every field the cell type allows and reuses
    /// the deleted id when it is still free; a payload already present (under
    /// that id, or, when the id is taken, as an identical cell) is a no-op: no
    /// insert, no write. marimo rebuilds an app code or markdown cell from the
    /// source, keeps the cell name, treats an identical cell under that name
    /// as the same no-op, and refuses a block kind whose full text the payload
    /// does not carry. The outcome names what the target could not keep,
    /// whether the restore was already applied, and whether a repeat could be
    /// matched at all (`idempotent`). Deliberately inherent on the enum for the
    /// same reasons as [`Self::set_metadata`].
    pub fn restore_cell(
        &mut self,
        index: usize,
        cell_type: &str,
        source: &str,
        extra: std::collections::BTreeMap<String, Value>,
    ) -> Result<RestoreOutcome, Error> {
        match self {
            Self::Jupyter(notebook) => notebook.restore_cell(index, cell_type, source, extra),
            Self::Marimo(notebook) => notebook.restore_cell(index, cell_type, source, extra),
        }
    }
}
