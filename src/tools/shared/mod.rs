//! Shared plumbing for the tool modules: argument types, the edit core and
//! the notebook read/respond helpers.

mod args;
mod edit;
mod io;
mod on_error;
mod one_or_many;
mod shape;
mod snapshots;

pub use args::CellType;
pub(crate) use args::{
    IndexSchema, NonEmptyTextSchema, SignedIndexSchema, deserialize_index, deserialize_opt_index,
    deserialize_opt_signed_index,
};
pub use edit::{
    Anchor, EditMode, EditOptions, OnStale, apply_edit, check_edit_request, classify_anchor,
    replace_anchor,
};
pub(crate) use io::with_notebook_if_changed;
pub use io::{
    blocking, check_cell_index, mutation_result, read_notebook, resolve_text_or_file, respond,
    with_notebook,
};
pub(crate) use on_error::OnErrorSchema;
pub use on_error::{BatchMode, OnError, resolve_batch};
pub use one_or_many::OneOrMany;
pub(crate) use one_or_many::{OneOrManyItem, OneOrManySchema, deserialize_opt_one_or_many};
pub(crate) use shape::{
    JsonArraySchema, JsonNullableObjectSchema, JsonShape, deserialize_opt_json_or_string,
    deserialize_opt_json_or_string_null_as_none, excerpt,
};
pub(crate) use snapshots::Snapshots;
