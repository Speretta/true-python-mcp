//! marimo notebooks (`.py`).
//!
//! The file is modeled as a sequence of [`Segment`]s: verbatim literals and
//! cells. An unedited cell serializes from its captured [`CellMeta::block`],
//! so parse→serialize is byte-identical to the original. Editing a cell
//! regenerates just its body (re-indented) between the preserved header and
//! trailing `return`, then refreshes the `return` and, when the parameter
//! names changed, the signature the way marimo's serializer would write them
//! (see `create::canonicalize_edited_cells`). A header whose names already
//! match is left untouched so its layout survives; `notebook_check` reports
//! an order-only signature mismatch. A cell whose body is only the return
//! keeps that return in its editable source (marimo's own IR reports it as
//! empty), and the write path splits it again so a body that parses keeps
//! exactly one return (a body that does not parse is replayed verbatim,
//! since the split needs the parser).
//!
//! The root wires the parts: the model (cells and metadata), the parse
//! pipeline, the graph checks, creation/conversion, lint and scope analysis.

mod check;
mod convert;
mod create;
mod graph;
mod lint;
mod model;
pub(super) mod parse;
mod scope;

pub(crate) use convert::jupyter_source;
pub use create::MARIMO_VERSION;
pub(crate) use lint::{LintPolicy, Verdict};
pub use model::MarimoNotebook;
pub(crate) use model::name_hazard;
use model::{CellMeta, Kind, MdInfo, Segment};
