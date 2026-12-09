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
mod preview;

pub use diagnostics::{Lint, diagnostic_line, diagnostics_markdown, finding_line};

/// Maximum characters of a prose or label value shown inline in a markdown
/// header or summary; longer values are cut and marked with `...`.
const INLINE_VALUE_CHARS: usize = 80;

/// A fence-safe inline reference: replaces backticks, control characters
/// (including CR and LF) and the Unicode line separators with spaces. It
/// never truncates, because an id or marimo name is an address: a caller
/// copies it back into `cell_delete`, `cell_update` or a navigation call,
/// and a cut reference would not resolve. Use [`inline_value`] for prose.
pub(crate) fn inline_reference(value: &str) -> Cow<'_, str> {
    sanitize_inline(value)
}

/// A fence-safe inline form for prose and labels: the same character
/// replacement as [`inline_reference`] plus an [`INLINE_VALUE_CHARS`] cap
/// with `...`, so one file value cannot push the rest of the line out of
/// view. Not for ids or marimo names; use [`inline_reference`] there.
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

/// Replace every character that can end the current line or start or close
/// a backtick fence inside it.
fn sanitize_inline(value: &str) -> Cow<'_, str> {
    if !value.chars().any(is_inline_unsafe) {
        return Cow::Borrowed(value);
    }
    Cow::Owned(
        value
            .chars()
            .map(|ch| if is_inline_unsafe(ch) { ' ' } else { ch })
            .collect(),
    )
}

/// True for a character that can end the current line or start/close a
/// backtick fence inside it.
fn is_inline_unsafe(ch: char) -> bool {
    ch == '`' || ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Markdown text. `md` is an accepted alias.
    #[default]
    #[serde(alias = "md")]
    Markdown,
    Json,
}

impl schemars::JsonSchema for Format {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Format".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "enum": ["markdown", "md", "json"],
            "default": "markdown",
            "description": "\"markdown\" (default; \"md\" is an alias) returns human-readable text; \"json\" returns the structured payload. Mutating tools also carry a revision in structuredContent when they answer in markdown."
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Detail {
    #[default]
    Brief,
    Full,
    Outline,
    Diff,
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

#[cfg(test)]
mod tests {
    use super::{inline_reference, inline_value};

    #[test]
    fn inline_reference_sanitizes_but_never_truncates() {
        let long = "a".repeat(120);
        let reference = inline_reference(&long);
        assert_eq!(&*reference, long.as_str());
        let forged = "x`y\nz\u{2028}w";
        let sanitized = inline_reference(forged);
        assert_eq!(&*sanitized, "x y z w");
    }

    #[test]
    fn inline_value_caps_prose_but_keeps_short_values() {
        let long = "a".repeat(120);
        let capped = inline_value(&long);
        assert_eq!(capped.chars().count(), 83);
        assert!(capped.ends_with("..."));
        let short = inline_value("code");
        assert_eq!(&*short, "code");
    }
}
