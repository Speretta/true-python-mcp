//! The isolated ruff integration: lint, fix and format.
//!
//! `check` runs the linter (optionally applying safe fixes) on a file or a
//! notebook; `format` covers whole-file and per-cell formatting. Both paths
//! keep ruff settings resolution and notebook handling in this module, so the
//! tool layer never touches ruff types directly.

mod check;
mod diagnostics;
mod format;
mod settings;

pub use check::{CheckOutcome, SafeFixes, check};
pub use diagnostics::{Diagnostic, Fix, LineCol};
pub use format::{FormatOutcome, FormatWrite, format_cell, format_file};
