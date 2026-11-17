//! Rendering support for the Jupyter format: the concatenated engine view
//! and the output projection.

mod engine;
mod outputs;

pub(crate) use engine::{CellMap, concatenated_source};
pub(crate) use outputs::{MimePart, OutputView};
