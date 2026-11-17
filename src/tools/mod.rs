//! Shared plumbing for tool implementations.
//!
//! Tools are methods on [`crate::server::Tpmcp`], grouped per domain; each
//! module exposes a `#[tool_router]`-generated router that `server.rs`
//! combines. Mutating tools follow one cycle: lock the path, verify the
//! caller's revision, mutate the parsed document, write it back byte-exact,
//! return the new revision.
//!
//! This root only declares the tool domains and re-exports the shared layer.

pub mod analysis;
pub mod cell;
pub mod docs;
pub mod files;
pub mod notebook;
pub mod ty;

mod shared;

pub use shared::{
    CellType, EditMode, EditOptions, apply_edit, blocking, check_cell_index, mutation_result,
    read_notebook, resolve_text_or_file, respond, with_notebook,
};
