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

pub(crate) use shared::with_notebook_if_changed;
pub use shared::{
    Anchor, BatchMode, CellType, EditMode, EditOptions, OnError, OnStale, OneOrMany, apply_edit,
    blocking, check_cell_index, check_edit_request, classify_anchor, mutation_result,
    read_notebook, replace_anchor, resolve_text_or_file, respond, with_notebook,
};
pub(crate) use shared::{
    IndexSchema, JsonArraySchema, JsonNullableObjectSchema, JsonShape, NonEmptyTextSchema,
    OnErrorSchema, OneOrManyItem, OneOrManySchema, SignedIndexSchema, Snapshots, deserialize_index,
    deserialize_opt_index, deserialize_opt_json_or_string,
    deserialize_opt_json_or_string_null_as_none, deserialize_opt_one_or_many,
    deserialize_opt_signed_index, excerpt, resolve_batch,
};
