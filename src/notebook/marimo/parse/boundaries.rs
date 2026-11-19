//! Cell and run-guard boundaries for the marimo recovery scanner.
//!
//! Boundaries are read off the token stream, mirroring marimo's
//! `_ast/scanner.py`: whitespace between tokens is irrelevant (so `@ app.cell`
//! is the same boundary as `@app.cell`), and a `@app.cell` inside a string or
//! comment belongs to that token, never to a new region. The lexer keeps going
//! through characters it cannot tokenize (`TokenKind::Unknown`), exactly the
//! degraded input the scanner exists for. A lexer that stops before the end
//! (an unterminated string, say) falls back to a line scan that accepts the
//! same inter-token whitespace.
//!
//! Both paths decide boundaries in LOGICAL lines, not physical ones: a
//! boundary spelling at physical column 0 is not a top-level statement when a
//! backslash continuation joins it to an indented logical line. A file such as
//! `class C:\n \\\nif __name__ == "__main__":` puts the guard INSIDE the
//! class body (Python reads that logical line at indentation one), and
//! splitting there would truncate the class cell of every view that has to
//! fall back to the scanner (nightly seed 6313509789249438072). A line scan
//! cannot resolve every Python joining rule, so it errs toward joining: an
//! under-split region is still walked statement by statement and keeps its
//! bytes; an over-split one invents a cell boundary.
//!
//! One coherence rule of our own: a boundary preceded by dangling column-0
//! decorator lines moves back to the start of that run, because the
//! decorators belong to the definition starting the next region and
//! `classify` reads the whole stack. The adjustment never depends on whether
//! the following region parses, so an edit that breaks one cell cannot flip
//! its neighbors.

use ruff_python_ast::token::{TokenFlags, TokenKind};
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;

use self::line_scan::{line_marks, trailing_continuation_start};
use super::document::line_start;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Cell,
    Literal,
}

/// Split the source into contiguous regions at cell/guard boundaries.
pub(crate) fn split_regions(src: &str) -> Vec<(usize, usize, Region)> {
    let marks = token_marks(src).unwrap_or_else(|| line_marks(src));
    let marks = rejoin_split_decorator_stacks(&marks, src);
    let mut regions = Vec::new();
    let mut cursor = 0usize;
    for (index, &(start, region)) in marks.iter().enumerate() {
        if start > cursor {
            regions.push((cursor, start, Region::Literal));
        }
        let end = marks.get(index + 1).map_or(src.len(), |&(next, _)| next);
        regions.push((start, end, region));
        cursor = end;
    }
    if cursor < src.len() {
        regions.push((cursor, src.len(), Region::Literal));
    }
    regions
}

/// Decorator stacks split across a region boundary: a trailing run of
/// column-0 decorator lines (comment and blank lines transparent) at the end
/// of one region grammatically belongs to the def or class that starts the
/// next region. The structured parser reads the whole stack as ONE statement
/// and `classify` looks at every decorator in it, so the scanner must see the
/// same bytes in one region. Move the boundary back to the start of the run.
///
/// The shift is unconditional (no parse gate): whether the FOLLOWING region
/// parses must not change the segmentation of the previous one, or an edit
/// that breaks one cell would flip its neighbors between parsed and broken
/// (tests/property.rs, property 3).
fn rejoin_split_decorator_stacks(marks: &[(usize, Region)], src: &str) -> Vec<(usize, Region)> {
    let mut adjusted: Vec<(usize, Region)> = Vec::with_capacity(marks.len());
    for (position, &(start, region)) in marks.iter().enumerate() {
        // The region before mark 0 is the leading literal (offset 0); its
        // dangling decorators belong to the first cell block just the same,
        // and without the shift the literal would end on a bare decorator;
        // unparseable, so its header markers would go unrecorded.
        let region_start = position
            .checked_sub(1)
            .map_or(0, |previous| marks[previous].0);
        let shifted =
            layout_back_start(&src[region_start..start]).map(|offset| region_start + offset);
        adjusted.push((shifted.unwrap_or(start), region));
    }
    adjusted
}

/// Move a boundary back over the bytes of the next logical line: dangling
/// decorator stacks, and the trailing run of backslash-only lines that
/// continues them. The two runs can meet (a root backslash before a decorated
/// stack), so repeat until the start stops moving; each step moves it strictly
/// earlier.
fn layout_back_start(text: &str) -> Option<usize> {
    let mut shift = None;
    loop {
        let window = &text[..shift.unwrap_or(text.len())];
        let next = dangling_decorator_start(window).or_else(|| trailing_continuation_start(window));
        match next {
            Some(at) => shift = Some(at),
            None => return shift,
        }
    }
}

/// The offset of the first line of the dangling decorator run at the end of
/// `text`: trailing column-0 `@` lines, skipping the layout lines Python
/// ignores inside a decorator stack (blank, comment-only at any indentation,
/// and backslash-only), stopping at the first content line. `None` if not a
/// run.
fn dangling_decorator_start(text: &str) -> Option<usize> {
    let content_end = text.trim_end_matches(['\n', '\r', ' ', '\t']).len();
    let mut found = None;
    for (line_start, line) in lines_with_offsets(&text[..content_end]).into_iter().rev() {
        if line.starts_with('@') {
            found = Some(line_start);
        } else if !is_decorator_layout(line) {
            break;
        }
    }
    found
}

/// Whether `line` produces no tokens inside a decorator stack: blank, a
/// comment at any indentation, or an explicit continuation with nothing to
/// continue (a lone backslash, as in a decorated stack split over lines).
fn is_decorator_layout(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "\\"
}

/// The lines of `text` (terminators stripped) paired with their byte offsets.
fn lines_with_offsets(text: &str) -> Vec<(usize, &str)> {
    py_lines(text)
        .map(|(offset, line)| (offset, line.trim_end_matches(['\n', '\r'])))
        .collect()
}

/// The lines of `text` on Python's full set of line terminators (`\n`, `\r\n`,
/// bare `\r`), each still carrying its terminator, paired with byte offsets.
/// `str::split_inclusive('\n')` alone hides a column-0 boundary behind a bare
/// `\r`, which Python's lexer still ends a line at, and a hidden `@app.cell`
/// boundary merges two cells into one region.
fn py_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = text;
    let mut offset = 0usize;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = line_len(rest);
        let (line, tail) = rest.split_at(end);
        rest = tail;
        let start = offset;
        offset += end;
        Some((start, line))
    })
}

/// The byte length of `text`'s first line, terminator included.
fn line_len(text: &str) -> usize {
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'\n' => return index + 1,
            b'\r' => {
                return if text.as_bytes().get(index + 1) == Some(&b'\n') {
                    index + 2
                } else {
                    index + 1
                };
            }
            _ => {}
        }
    }
    text.len()
}

/// Boundary state over the token stream, mirroring marimo's `_BoundaryDetector`
/// (`marimo/_ast/scanner.py`). Each state expects the next token of one
/// spelling (`@ app . cell`, `with app . setup`, `app . _unparsable_cell`,
/// `if __name__ ==`); any other token resets to `Idle`, so a coincidence of
/// tokens cannot fake a boundary.
#[derive(Clone, Copy)]
enum TokenState {
    Idle,
    At,
    AtApp,
    AtAppDot,
    With,
    WithApp,
    WithAppDot,
    AppDirect,
    AppDirectDot,
    If,
    IfName,
}

/// Cell/guard boundary offsets read off the token stream, or `None` when the
/// stream is not trustworthy (an unclosed string, an unrecognized character,
/// or a lexer that stopped before the end); the caller then line-scans.
fn token_marks(src: &str) -> Option<Vec<(usize, Region)>> {
    let mut lexer = lex(src, Mode::Module);
    let mut marks: Vec<(usize, Region)> = Vec::new();
    let mut state = TokenState::Idle;
    let mut start = 0usize;
    let mut consumed = 0usize;
    let mut origin = LineOrigin::new();
    loop {
        let kind = lexer.next_token();
        if kind == TokenKind::EndOfFile {
            break;
        }
        // An unterminated string is reported as a string token carrying
        // UNCLOSED_STRING, and it swallows the rest of the file, so the token
        // stream cannot be trusted past it. The line scan is marimo's own
        // fallback for the same input.
        if lexer.current_flags().contains(TokenFlags::UNCLOSED_STRING) {
            return None;
        }
        // An unrecognized character is reported as Unknown; the rest of the
        // stream may still be readable, but the line scan is the conservative
        // choice and marimo's fallback for a tokenizer that does not accept it.
        if kind == TokenKind::Unknown {
            return None;
        }
        let range = lexer.current_range();
        let tok_start = range.start().to_usize();
        let tok_end = range.end().to_usize();
        consumed = consumed.max(tok_end);
        let text = src.get(tok_start..tok_end).unwrap_or("");
        let statement_start = origin.opens_statement(src, tok_start);
        state = match state {
            TokenState::Idle => {
                if statement_start && kind == TokenKind::At {
                    start = tok_start;
                    TokenState::At
                } else if statement_start && kind == TokenKind::With {
                    start = tok_start;
                    TokenState::With
                } else if statement_start && kind == TokenKind::If {
                    start = tok_start;
                    TokenState::If
                } else if statement_start && kind == TokenKind::Identifier && text == "app" {
                    start = tok_start;
                    TokenState::AppDirect
                } else {
                    TokenState::Idle
                }
            }
            TokenState::At if kind == TokenKind::Identifier && text == "app" => TokenState::AtApp,
            TokenState::AtApp if kind == TokenKind::Dot => TokenState::AtAppDot,
            TokenState::AtAppDot => {
                if kind == TokenKind::Identifier
                    && matches!(text, "cell" | "function" | "class_definition")
                {
                    marks.push((start, Region::Cell));
                }
                TokenState::Idle
            }
            TokenState::With if kind == TokenKind::Identifier && text == "app" => {
                TokenState::WithApp
            }
            TokenState::WithApp if kind == TokenKind::Dot => TokenState::WithAppDot,
            TokenState::WithAppDot => {
                if kind == TokenKind::Identifier && text == "setup" {
                    marks.push((start, Region::Cell));
                }
                TokenState::Idle
            }
            TokenState::AppDirect if kind == TokenKind::Dot => TokenState::AppDirectDot,
            TokenState::AppDirectDot => {
                if kind == TokenKind::Identifier && text == "_unparsable_cell" {
                    marks.push((start, Region::Cell));
                }
                TokenState::Idle
            }
            TokenState::If if kind == TokenKind::Identifier && text == "__name__" => {
                TokenState::IfName
            }
            TokenState::IfName => {
                if kind == TokenKind::EqEqual {
                    marks.push((start, Region::Literal));
                }
                TokenState::Idle
            }
            _ => TokenState::Idle,
        };
        origin.observe(kind, tok_end);
    }
    // The lexer must also have consumed every non-whitespace byte; a stop
    // somewhere other than the end (not one of the cases above) leaves the
    // marks incomplete, so the caller line-scans.
    let tail = src.get(consumed.min(src.len())..).unwrap_or("");
    if !tail.trim().is_empty() {
        return None;
    }
    Some(marks)
}

/// Where the current logical line began and whether a significant token has
/// appeared on it: a statement can start only at a logical line start.
struct LineOrigin {
    /// Offset just past the last logical newline (0 before the first line).
    start: usize,
    /// No significant token since that newline.
    first: bool,
}

impl LineOrigin {
    fn new() -> Self {
        Self {
            start: 0,
            first: true,
        }
    }

    /// Record one token. A `Newline` starts a new logical line; a
    /// `NonLogicalNewline` (blank line, comment, bracket interior) moves past
    /// that line's layout but keeps whatever the significant-token flag says.
    fn observe(&mut self, kind: TokenKind, tok_end: usize) {
        match kind {
            TokenKind::Newline => {
                self.start = tok_end;
                self.first = true;
            }
            TokenKind::NonLogicalNewline => self.start = tok_end,
            TokenKind::Indent | TokenKind::Dedent | TokenKind::Comment => {}
            _ => self.first = false,
        }
    }

    /// Whether `tok_start` opens a top-level statement: the first token of a
    /// logical line at root indentation.
    fn opens_statement(&self, src: &str, tok_start: usize) -> bool {
        self.first
            && tok_start == line_start(src, tok_start)
            && indentation_is_root(src.get(self.start..tok_start).unwrap_or(""))
    }
}

/// Whether the layout bytes before the first token of a logical line leave it
/// at root indentation. Mirrors CPython's tokenizer: spaces and tabs count, a
/// form feed resets, and a backslash ending a physical line continues to the
/// next one. The prefix starts after the last physical line that opened a
/// logical line, so a blank or comment-only line never contributes its own
/// spaces, and the continuation line's whitespace cannot indent a line whose
/// backslash already sits after indentation.
fn indentation_is_root(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    let mut index = 0usize;
    let mut root = true;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b' ' | b'\t' => {
                root = false;
                index += 1;
            }
            b'\x0C' => {
                root = true;
                index += 1;
            }
            b'\\' => {
                if !root {
                    return false;
                }
                index += match (bytes.get(index + 1), bytes.get(index + 2)) {
                    (Some(b'\n'), _) => 2,
                    (Some(b'\r'), Some(b'\n')) => 3,
                    (Some(b'\r'), _) => 2,
                    _ => return root,
                };
            }
            _ => return root,
        }
    }
    root
}

mod line_scan;

#[cfg(test)]
mod tests;
