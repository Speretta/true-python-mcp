//! Byte caps for preview renderings (brief source lines and outline rows).
//!
//! A single-line cell can be hundreds of kilobytes (an embedded base64
//! payload is the common case). The brief and outline views exist to let a
//! caller navigate, so each rendered line gets a byte cap and an explicit
//! marker naming the full view. `Detail::Full` never uses this module: full
//! means full.

use std::borrow::Cow;

/// Per-line preview cap in bytes. Truncation backs off to a char boundary.
pub(super) const PREVIEW_LINE_BYTES: usize = 4_000;

/// The outline's first-line cap. The outline is a navigation row, so it stays
/// much smaller than a brief source line.
pub(super) const OUTLINE_FIRST_LINE_BYTES: usize = 80;

/// The marker appended to a truncated preview line: the fact, the size, and
/// the exact argument that widens the view.
fn marker(total: usize) -> String {
    format!("… truncated ({total} bytes; use detail=\"full\")")
}

/// `line` unchanged when it fits, or its char-boundary prefix plus the
/// truncation marker. The marker names the original byte length, not the
/// shown length, so a caller can decide whether to ask for `detail="full"`.
pub(super) fn preview_line(line: &str, cap: usize) -> Cow<'_, str> {
    if line.len() <= cap {
        return Cow::Borrowed(line);
    }
    let end = line.floor_char_boundary(cap);
    Cow::Owned(format!("{}{}", &line[..end], marker(line.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_lines_are_borrowed_unchanged() {
        let line = "x = 1";
        assert!(matches!(preview_line(line, 40), Cow::Borrowed(text) if text == line));
    }

    #[test]
    fn long_lines_are_cut_at_a_char_boundary_with_the_marker() {
        let line = format!("{}{}", "a".repeat(30), "é".repeat(10));
        let preview = preview_line(&line, 35);
        assert!(preview.starts_with(&"a".repeat(30)), "{preview}");
        assert!(preview.ends_with("… truncated (50 bytes; use detail=\"full\")"));
        // The first byte of the two-byte character was not split.
        assert!(preview.contains('é'), "{preview}");
        assert!(!preview.contains('\u{fffd}'), "{preview}");
    }
}
