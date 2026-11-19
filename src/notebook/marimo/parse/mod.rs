//! The marimo source pipeline: structured parsing, the recovery scanner,
//! indentation and markdown-cell wrappers.
//!
//! [`parse`] owns the whole-file parse, [`scan`] the region-by-region fallback
//! for files with a syntax error and [`boundaries`] the offsets it splits on,
//! [`indent`] the body re-indent on edit, and [`markdown`] the `mo.md(...)`
//! wrapper.

pub(crate) mod indent;
pub(crate) mod markdown;

mod boundaries;
mod document;
mod scan;

pub use document::is_marimo;
pub(crate) use document::{TrailingReturn, guarded_drop, parse, trailing_return};
