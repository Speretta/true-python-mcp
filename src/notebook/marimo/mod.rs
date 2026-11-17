//! marimo notebooks (`.py`).
//!
//! The file is modeled as a sequence of [`Segment`]s: verbatim literals and
//! cells. An unedited cell serializes from its captured [`CellMeta::block`],
//! so parse→serialize is byte-identical to the original. Editing a cell
//! regenerates just its body (re-indented) between the preserved header and
//! trailing `return`, then canonicalizes the `return` and signature the way
//! marimo's serializer would write them (see `create::canonicalize_edited_cells`),
//! so an edited cell never carries a stale return or signature.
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

pub use create::MARIMO_VERSION;
pub(crate) use lint::{LintPolicy, Verdict};
pub use model::MarimoNotebook;
use model::{CellMeta, Kind, MdInfo, Segment};
