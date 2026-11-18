//! Rendering of notebook content for LLM consumption.
//!
//! Markdown (the default) is token-efficient: indexed cell headers, fenced
//! sources and output summaries. JSON carries the same information as
//! structured content. Both modes always include the file revision so the
//! model can chain mutations without re-reading.

// Rendered views are built by writing directly into their destination
// buffer. `fmt::Write for String` is infallible: it grows the string and
// never returns `Err` (allocation failure aborts). This crate denies
// panicking wrappers, so every `write!` result below is discarded with
// `let _ =`.
use serde::Deserialize;

use std::borrow::Cow;

use crate::notebook::Cell;

pub mod diagnostics;
pub mod search;

mod output;

pub use diagnostics::{Lint, diagnostic_line, diagnostics_markdown, finding_line};

/// Maximum characters of a notebook-derived value shown inline in a markdown
/// header or summary; longer values are cut and marked with `...`.
const INLINE_VALUE_CHARS: usize = 80;

/// A one-line, fence-safe form of a notebook-derived value for a markdown
/// header or output summary. Backticks, control characters (including CR and
/// LF) and the Unicode line separators become spaces, and the result is
/// capped, so a value stored in a file can never open or close a fence or
/// push the rest of the line out of view. Ordinary values pass through
/// unchanged.
pub(crate) fn inline_value(value: &str) -> Cow<'_, str> {
    let mut count = 0;
    let mut unsafe_seen = false;
    for ch in value.chars() {
        count += 1;
        unsafe_seen |= is_inline_unsafe(ch);
    }
    if !unsafe_seen && count <= INLINE_VALUE_CHARS {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len().min(INLINE_VALUE_CHARS * 4));
    for (position, ch) in value.chars().enumerate() {
        if position == INLINE_VALUE_CHARS {
            out.push_str("...");
            break;
        }
        out.push(if is_inline_unsafe(ch) { ' ' } else { ch });
    }
    Cow::Owned(out)
}

/// True for a character that can end the current line or start/close a
/// backtick fence inside it.
fn is_inline_unsafe(ch: char) -> bool {
    ch == '`' || ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
}

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum Format {
    #[default]
    Markdown,
    Json,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Detail {
    #[default]
    Brief,
    Full,
    Outline,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WithOutputs {
    None,
    #[default]
    Summary,
    Full,
}

/// A cell window requested by the caller.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub start: usize,
    pub end: usize,
}

impl Window {
    /// Resolve `start`/`limit` arguments against the cell count.
    pub fn resolve(cell_count: usize, start: Option<usize>, limit: Option<usize>) -> Self {
        let start = start.unwrap_or(0).min(cell_count);
        let end = match limit {
            Some(limit) => start.saturating_add(limit).min(cell_count),
            None => cell_count,
        };
        Self { start, end }
    }

    /// True when the window is empty and starts at or beyond the last cell.
    pub fn is_past_the_end(&self, cell_count: usize) -> bool {
        self.start >= self.end && self.start >= cell_count
    }

    /// The windowed cells paired with their absolute notebook indexes.
    pub fn cells<'a>(&self, cells: &'a [Cell]) -> impl Iterator<Item = (usize, &'a Cell)> {
        cells.iter().enumerate().take(self.end).skip(self.start)
    }
}

mod view;

// A machine payload embedded in a markdown answer must close its own fence,
// never the content's: the shortest fence is computed from the payload.
pub use view::{cell_markdown, markdown_export, notebook_json, notebook_markdown, unified_diff};
pub(crate) use view::{cell_markdown_for_delete, code_fence};
