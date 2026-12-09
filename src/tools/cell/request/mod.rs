//! Cell request types: tool arguments and stable cell references.

mod args;
mod batch_args;
mod resolve;
mod structure_args;

pub use args::{CellEditArgs, CellRestoreArgs, CellSetSourceArgs, DeletedCell};
pub use batch_args::{CellEditEntry, CellSourceUpdate};
pub use resolve::CellRef;
pub(crate) use resolve::is_stable_ref;
pub(crate) use resolve::resolve_index;
pub(crate) use resolve::resolve_indices;
pub use structure_args::{
    CellDeleteArgs, CellDuplicateArgs, CellInsertArgs, CellMoveArgs, CellUpdateArgs,
};
