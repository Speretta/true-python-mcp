//! Cell request types: tool arguments and stable cell references.

mod args;
mod batch_args;
mod resolve;

pub use args::{
    CellDeleteArgs, CellDuplicateArgs, CellEditArgs, CellInsertArgs, CellMoveArgs, CellRestoreArgs,
    CellSetSourceArgs, CellUpdateArgs, DeletedCell,
};
pub use batch_args::{CellEditEntry, CellSourceUpdate};
pub use resolve::CellRef;
pub(crate) use resolve::is_stable_ref;
pub(crate) use resolve::resolve_index;
pub(crate) use resolve::resolve_indices;
