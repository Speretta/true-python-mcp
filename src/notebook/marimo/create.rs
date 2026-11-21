//! Construction of new marimo cells and files: the empty-file scaffold,
//! the app/markdown cell shapes tpmcp generates, the markdown-header surgery
//! behind `set_type`, and the `mo` definition markdown cells need to run.
//!
//! Everything here writes NEW blocks (created files, inserted or converted
//! cells); parsed files serialize from their captured bytes and never pass
//! through this module.

mod cells;
mod header;
mod markdown;
mod scaffold;

pub use scaffold::MARIMO_VERSION;

pub(super) use cells::{indent_of_statement, new_app_cell, reject_block_wrapper, return_statement};
pub(super) use markdown::{normalize_markdown_source, strip_hide_code, to_markdown_header};
pub(super) use scaffold::MO_IMPORT;
