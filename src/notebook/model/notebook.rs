//! The format-neutral mutation and validation contract, plus the shared
//! bounds checks that keep every format's error wording identical.

use crate::error::Error;

use super::cell::Cell;
use super::finding::Finding;

/// A parsed notebook document. All mutations go through these operations so
/// each format keeps its byte-exactness guarantees; mutation failures are
/// [`Error::InvalidInput`] carrying the user-facing message.
pub trait Notebook {
    /// Short display label, e.g. `nbformat 4.5`.
    fn format_label(&self) -> String;

    fn cells(&self) -> &[Cell];

    fn set_source(&mut self, index: usize, text: &str) -> Result<(), Error>;

    /// Set a source supplied by the caller as a new cell body. Formats that
    /// wrap markdown may normalize a pasted wrapper here; edits, duplicates,
    /// restores, and conversions use [`Notebook::set_source`], which preserves
    /// the stored text byte-for-byte.
    fn set_new_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        self.set_source(index, text)
    }

    fn insert(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error>;

    /// Insert a cell body supplied by the caller. The default is [`Notebook::insert`];
    /// marimo normalizes a pasted markdown wrapper only on this path.
    fn insert_new(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        self.insert(index, cell_type, source)
    }

    fn delete(&mut self, index: usize) -> Result<Cell, Error>;

    /// Move a cell; `to` is interpreted after removal.
    fn move_cell(&mut self, from: usize, to: usize) -> Result<(), Error>;

    /// Move several cells together, preserving their relative order. The
    /// indexes are sorted and distinct (the caller resolves them against the
    /// pre-move notebook) and `dest` is the insertion index interpreted after
    /// the whole block is removed, so a block can move down without an
    /// off-by-one per cell.
    fn move_cells(&mut self, indices: &[usize], dest: usize) -> Result<(), Error>;

    fn set_type(&mut self, index: usize, cell_type: &str) -> Result<(), Error>;

    /// Clear outputs of one cell or (with `None`) every code cell;
    /// returns the indexes of the cleared cells.
    fn clear_outputs(&mut self, index: Option<usize>) -> Result<Vec<usize>, Error>;

    /// Byte-exact serialization: regions no operation touched reproduce the
    /// original bytes.
    fn serialize(&self) -> String;

    /// Validate the document: schema shape (Jupyter) or reactive-graph
    /// semantics (marimo). Findings are ordered by kind, then cell.
    fn check(&self) -> Vec<Finding> {
        Vec::new()
    }
}

pub fn check_index(len: usize, index: usize) -> Result<(), Error> {
    if index >= len {
        return Err(Error::invalid_input(format!(
            "cell index {index} out of bounds: notebook has {len} cells (0-based)"
        )));
    }
    Ok(())
}

/// Bounds check shared by [`Notebook::insert`] in every format: `index` may
/// name the one-past-the-end slot an append uses. One wording for one
/// situation (house rule 7).
pub(crate) fn check_insert_index(len: usize, index: usize) -> Result<(), Error> {
    if index > len {
        return Err(Error::invalid_input(format!(
            "insert index {index} out of bounds: notebook has {len} cells"
        )));
    }
    Ok(())
}

/// Bounds check shared by [`Notebook::move_cell`] in every format: `to` is
/// interpreted after the removal, so its valid range is `0..len` of the
/// pre-move notebook, which the message reports.
pub(crate) fn check_move_index(len: usize, to: usize) -> Result<(), Error> {
    if to >= len {
        return Err(Error::invalid_input(format!(
            "destination index {to} out of bounds: notebook has {len} cells"
        )));
    }
    Ok(())
}
