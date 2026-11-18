//! The format-neutral document model: cells, sources, findings, formats and
//! the [`Notebook`] contract.

mod cell;
mod finding;
mod format;
mod notebook;

pub use cell::{Cell, SourceText};
pub use finding::{Finding, Severity};
pub use format::{Format, format_from_extension};
pub use notebook::{Notebook, check_index};
pub(crate) use notebook::{check_insert_index, check_move_index};

/// The result of duplicating a cell: where the copy landed and the fresh
/// identity it got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateOutcome {
    /// 0-based index of the inserted copy.
    pub index: usize,
    /// The copy's id; `None` for a file without ids and for marimo.
    pub id: Option<String>,
}

/// The result of restoring a deleted cell: the identity the inserted cell
/// ended up with and every payload field the target could not keep.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// The Jupyter id of the restored cell; `None` for a file without ids
    /// (nbformat < 4.5) and for marimo.
    pub id: Option<String>,
    /// Whether the deleted cell's own id was reused. False when a fresh id
    /// was minted because the old one was taken or unusable, and false when
    /// the file has no ids at all.
    pub id_reused: bool,
    /// Payload fields the format cannot store on this cell type. They were
    /// dropped, never silently.
    pub dropped_fields: Vec<String>,
    /// The payload cell was already present under the payload's id, so the
    /// restore was a no-op: nothing was inserted, nothing was written, and
    /// the revision did not change.
    pub already_present: bool,
    /// 0-based index of the cell that already matches the payload, when
    /// `already_present`.
    pub existing_index: Option<usize>,
    /// The payload's id already belongs to a cell with different contents, so
    /// the restored cell was inserted as a copy under a fresh id.
    pub taken_id: Option<String>,
}
