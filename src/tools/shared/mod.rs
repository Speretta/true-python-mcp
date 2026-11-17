//! Shared plumbing for the tool modules: argument types, the edit core and
//! the notebook read/respond helpers.

mod args;
mod edit;
mod io;

pub use args::CellType;
pub use edit::{EditMode, EditOptions, apply_edit};
pub use io::{
    blocking, check_cell_index, mutation_result, read_notebook, resolve_text_or_file, respond,
    with_notebook,
};
