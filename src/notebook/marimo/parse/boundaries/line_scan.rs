//! Physical-line boundary fallback for a source the lexer refused.
//!
//! A boundary spelling is a cell or guard only when it opens a logical line at
//! root indentation. Physical lines are joined by explicit backslashes, and a
//! line that carries no token (blank, comment-only, or a lone backslash) keeps
//! a root logical line waiting for its first token, so the next line can open
//! a statement. A backslash inside a comment is comment text and joins
//! nothing; single- and triple-quoted strings opened on the line are tracked
//! as units, escapes included. Once a logical line has a token, its
//! continuation lines are not statement starts.
//!
//! Joining is deliberate product behavior: an explicit continuation makes the
//! next line part of the same logical line, so a boundary spelling there is
//! not a cell. The bytes are preserved. If the merged region still parses, it
//! is walked statement by statement and the joined cell can appear inside the
//! previous region; if the merged region is unparseable, it becomes one broken
//! cell that keeps every byte. Either way a recovery view under-splits at such
//! a line instead of losing it.

use super::{Region, py_lines};

/// Boundary offsets from the line scan: the fallback for a lexer that stopped
/// early. Uses the same cell/guard spellings as the token scan.
pub(super) fn line_marks(src: &str) -> Vec<(usize, Region)> {
    let mut marks = Vec::new();
    let mut logical = LogicalLine::new();
    for (offset, line) in py_lines(src) {
        if logical.at_statement_start()
            && let Some(region) = boundary(line)
        {
            marks.push((offset, region));
        }
        logical.observe(line);
    }
    marks
}

/// The offset of the trailing run of backslash-only lines that continues the
/// boundary line. A line whose only token is a continuation is layout of the
/// next logical line, so it belongs with the next region; leaving it in the
/// previous region would end that region on a dangling continuation.
pub(super) fn trailing_continuation_start(text: &str) -> Option<usize> {
    let mut start = None;
    for (line_start, line) in super::lines_with_offsets(text).into_iter().rev() {
        if line_continues(line) && is_layout_line(line) {
            start = Some(line_start);
        } else {
            break;
        }
    }
    start
}

/// The logical line being read: whether no token-bearing physical line has
/// appeared yet, and whether its layout so far is at root indentation. A
/// boundary spelling opens a statement only while both hold.
struct LogicalLine {
    layout_only: bool,
    root: bool,
}

impl LogicalLine {
    fn new() -> Self {
        Self {
            layout_only: true,
            root: true,
        }
    }

    fn at_statement_start(&self) -> bool {
        self.layout_only && self.root
    }

    /// Advance over one physical line. A line that does not continue ends the
    /// logical line; a layout line keeps it waiting for its first token, and
    /// leading whitespace on that line makes it indented.
    fn observe(&mut self, line: &str) {
        let body = line.trim_end_matches(['\n', '\r']);
        if self.layout_only {
            if is_layout_line(body) {
                if body.starts_with([' ', '\t']) {
                    self.root = false;
                }
            } else {
                self.layout_only = false;
            }
        }
        if !line_continues(body) {
            *self = Self::new();
        }
    }
}

/// Whether `line` carries no token before an unquoted `#`, ignoring a trailing
/// backslash: blank, comment-only and backslash-only lines.
fn is_layout_line(line: &str) -> bool {
    let code = comment_start(line).map_or(line, |at| &line[..at]);
    code.trim().trim_end_matches('\\').trim_end().is_empty()
}

/// Whether `line` ends in an explicit line continuation. A trailing
/// backslash inside a comment is comment text and does not join the next
/// physical line; one inside a string literal does join the string's
/// continuation, which keeps the next line in the same logical line just the
/// same.
pub(super) fn line_continues(line: &str) -> bool {
    let body = line.trim_end_matches(['\n', '\r']);
    body.ends_with('\\') && comment_start(body).is_none()
}

/// A string literal open on the current physical line: its quote byte and
/// whether it is a triple-quoted form (`'''` or `"""`).
#[derive(Clone, Copy)]
struct OpenQuote {
    byte: u8,
    triple: bool,
}

/// The byte index of the first `#` that starts a comment, ignoring a `#`
/// inside a string literal. Single- and triple-quoted strings opened on this
/// physical line are tracked as units, escapes included. A triple-quoted
/// string that began on an earlier line is not tracked, so a `#` inside it can
/// be read as a comment; the next line is then tested for a boundary instead
/// of being joined, the same multi-line-string limit the line scan already has.
fn comment_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    let mut quote: Option<OpenQuote> = None;
    while let Some(&byte) = bytes.get(index) {
        match quote {
            Some(_) if byte == b'\\' => index += 2,
            Some(open) if open.triple => {
                let closes = byte == open.byte
                    && bytes.get(index + 1) == Some(&open.byte)
                    && bytes.get(index + 2) == Some(&open.byte);
                if closes {
                    quote = None;
                    index += 3;
                } else {
                    index += 1;
                }
            }
            Some(open) if byte == open.byte => {
                quote = None;
                index += 1;
            }
            Some(_) => index += 1,
            None if byte == b'#' => return Some(index),
            None if byte == b'\'' || byte == b'"' => {
                let triple =
                    bytes.get(index + 1) == Some(&byte) && bytes.get(index + 2) == Some(&byte);
                quote = Some(OpenQuote { byte, triple });
                index += if triple { 3 } else { 1 };
            }
            None => index += 1,
        }
    }
    None
}

/// Column-0 boundary detection for the line fallback (the token scan handles
/// the normal case); accepts the whitespace Python allows between tokens.
pub(super) fn boundary(line: &str) -> Option<Region> {
    if let Some(rest) = line.strip_prefix('@') {
        return match app_access(rest) {
            Some("cell" | "function" | "class_definition") => Some(Region::Cell),
            _ => None,
        };
    }
    if let Some(rest) = keyword_rest(line, "with") {
        return match app_access(rest) {
            Some("setup") => Some(Region::Cell),
            _ => None,
        };
    }
    if let Some(rest) = keyword_rest(line, "if") {
        let after_name = rest.trim_start().strip_prefix("__name__");
        return after_name
            .is_some_and(|tail| tail.trim_start().starts_with("=="))
            .then_some(Region::Literal);
    }
    match app_access(line) {
        Some("_unparsable_cell") => Some(Region::Cell),
        _ => None,
    }
}

/// The remainder after `keyword` when it opens the line as a word, so a longer
/// name such as `within` does not match `with`.
fn keyword_rest<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    (rest.starts_with(' ') || rest.starts_with('\t')).then_some(rest)
}

/// `app` + optional whitespace + `.` + optional whitespace + a name, returning
/// the name. The structured parser matches the same spellings through the AST.
fn app_access(rest: &str) -> Option<&str> {
    let rest = rest.trim_start().strip_prefix("app")?;
    let rest = rest.trim_start().strip_prefix('.')?;
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    (end > 0).then_some(&rest[..end])
}
