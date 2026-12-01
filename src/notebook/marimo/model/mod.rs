//! The marimo document model: segments, cell metadata and the notebook's
//! read-side operations.

use std::borrow::Cow;

use crate::notebook::Cell;

mod edit;
mod notebook;

pub(crate) use edit::name_hazard;

use super::create;
use super::parse;
use super::parse::{indent, markdown, trailing_return};
use super::scope;

pub struct MarimoNotebook {
    pub(super) cells: Vec<Cell>,
    pub(super) metas: Vec<CellMeta>,
    pub(super) segments: Vec<Segment>,
    pub(super) version: Option<String>,
    /// Whether the parse fell back to the line-based recovery scanner (the
    /// file has a tokenizer-level syntax error). See
    /// [`Self::is_recovery_view`].
    pub(super) recovery_view: bool,
}

pub(super) enum Segment {
    Lit(String),
    Cell,
}

pub(super) enum Kind {
    AppCell,
    Setup,
    Function,
    Class,
    Unparsable,
    /// A cell region that failed to parse (whole-file syntax error). Shown
    /// read-only so the rest of the notebook stays editable.
    Broken,
}

impl Kind {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::AppCell => "cell",
            Self::Setup => "setup",
            Self::Function => "function",
            Self::Class => "class",
            Self::Unparsable => "unparsable",
            Self::Broken => "broken",
        }
    }

    pub(super) fn editable(&self) -> bool {
        matches!(self, Self::AppCell | Self::Setup)
    }
}

pub(super) struct CellMeta {
    pub(super) kind: Kind,
    /// Verbatim block bytes; used while the cell is unedited.
    pub(super) block: String,
    /// Decorator + signature lines, preserved when regenerating an edit.
    pub(super) header: String,
    /// Observed body indent, used to re-indent an edited body.
    pub(super) indent: String,
    /// Per-line record of the body's original shape: `false` for lines that
    /// lacked the fixed indent in the file (column-0 multiline-string
    /// interiors, stray comments), written back verbatim so string values
    /// survive edits. `None` when every line carried the indent (the common
    /// case, and cells tpmcp creates). Unused for markdown cells (re-wrapped
    /// wholesale) and read-only blocks (replayed verbatim).
    pub(super) indent_memory: Option<Vec<bool>>,
    /// Trailing `return` statement (marimo regenerates it), preserved verbatim.
    pub(super) return_suffix: Option<String>,
    /// Set for markdown cells (`mo.md` wrapper); the source is then the
    /// extracted markdown text and edits re-wrap it.
    pub(super) md: Option<MdInfo>,
    pub(super) edited: bool,
}

/// How a markdown cell wraps its content in `mo.md(...)`.
pub(super) struct MdInfo {
    /// String prefix tag preserved across edits (`r`, `f`, `rf`, ...).
    pub(super) tag: String,
    /// Comment lines between the signature and the `mo.md(` call.
    pub(super) comments: String,
}

/// Whether a body contains no statement: blank and comment lines only. The
/// predicate behind marimo's `pass` fallback for a statement-less setup body
/// (codegen.py `has_only_comments`).
fn statementless(body: &str) -> bool {
    body.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    })
}

impl MarimoNotebook {
    pub(crate) fn parse(src: &str) -> Result<Self, String> {
        parse::parse(src)
    }

    /// Whether this notebook's cell view comes from the line-based recovery
    /// scanner instead of the whole-file parse. A recovery view exists only
    /// for files with a tokenizer-level syntax error (an unterminated string
    /// say), where cell boundaries are the line-based guess; once a later
    /// save makes the file tokenize again the view becomes the structured
    /// one and can legitimately change, exactly like marimo's own
    /// `scanner.py` (tokenized boundaries when tokenization succeeds,
    /// line-based fallback when it fails).
    pub fn is_recovery_view(&self) -> bool {
        self.recovery_view
    }

    /// Segment positions of each cell marker, in order (index i ↔ cells[i]).
    fn cell_positions(&self) -> Vec<usize> {
        self.segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| matches!(segment, Segment::Cell))
            .map(|(position, _)| position)
            .collect()
    }

    /// The bytes cell `index` contributes to the serialization: an unedited
    /// cell borrows its captured block (no copy; serialize writes it into
    /// the output once); an edited cell regenerates just its body.
    fn cell_bytes(&self, index: usize) -> Cow<'_, str> {
        let meta = &self.metas[index];
        if !meta.edited {
            return Cow::Borrowed(&meta.block);
        }
        let source = self.cells[index].source.text();
        let body = match &meta.md {
            Some(md) => {
                format!(
                    "{}{}",
                    md.comments,
                    markdown::wrap_call(&source, &meta.indent, &md.tag)
                )
            }
            None => indent::indent_lines(&source, &meta.indent, meta.indent_memory.as_deref()),
        };
        let block = match meta.kind {
            Kind::AppCell => {
                // A source that ends in its own `return` (a return-only cell's
                // whole source, or a caller-typed trailing return) IS the
                // body: emitting the tracked suffix as well would write a
                // second, dead `return` and let the stale one win. A markdown
                // cell's source is text, never Python, so it is never split.
                let split = if meta.md.is_none() {
                    trailing_return(&source)
                } else {
                    None
                };
                let (body, suffix) = match split {
                    Some(trailing) => {
                        let memory = meta.indent_memory.as_deref();
                        let body = indent::indent_lines(
                            trailing.body,
                            &meta.indent,
                            memory.and_then(|memory| memory.get(..trailing.line)),
                        );
                        (body, create::indent_of_statement(meta, &trailing))
                    }
                    None => (
                        body,
                        // why: marimo regenerates the `return` line on save
                        // and emits it even for a cell with no defs
                        // (codegen.py replaces the `(...)` placeholder with
                        // nothing). A captured block without one would
                        // serialize a blank body as a bodyless `def _():`, an
                        // IndentationError marimo cannot open.
                        meta.return_suffix
                            .clone()
                            .unwrap_or_else(|| create::return_statement(&meta.indent, &[], false)),
                    ),
                };
                format!("{}{}{}", meta.header, body, suffix)
            }
            Kind::Setup => {
                // why: a body without a statement is an IndentationError.
                // marimo appends `pass` to a statement-less body (codegen.py
                // `has_only_comments`) and drops an empty setup section
                // outright; tpmcp keeps the cell, so its body becomes marimo's
                // own `pass` shape.
                if statementless(&source) {
                    format!(
                        "{}{}{}",
                        meta.header,
                        body,
                        indent::indent_lines("pass", &meta.indent, None)
                    )
                } else {
                    format!("{}{}", meta.header, body)
                }
            }
            _ => meta.block.clone(),
        };
        // The segment gap supplies the separator newlines. An edited block
        // whose suffix is empty (marimo 0.26.0 strips the bare return) ends
        // in the body's structural newline; trim it or the gap gains one
        // blank line.
        let mut block = block;
        if block.ends_with('\n') {
            block.pop();
        }
        Cow::Owned(block)
    }

    fn insert_cell(&mut self, index: usize, cell: Cell, meta: CellMeta) {
        let positions = self.cell_positions();
        let at = if index < positions.len() {
            positions[index]
        } else if let Some(&last) = positions.last() {
            last + 1
        } else {
            self.segments
                .iter()
                .position(
                    |segment| matches!(segment, Segment::Lit(text) if text.contains("marimo.App")),
                )
                .map_or(self.segments.len(), |position| position + 1)
        };
        let appending = index >= positions.len();
        let new_segments = if appending {
            // The gap in front of the new cell depends on what precedes the
            // insertion point: a literal ending in a newline (the header of a
            // created file) only needs "\n\n" for marimo's two blank lines;
            // a cell block does not end in a newline, so the standard gap is
            // the full "\n\n\n".
            let gap = match self.segments.get(at.checked_sub(1).unwrap_or(at)) {
                Some(Segment::Lit(text)) if text.ends_with('\n') => "\n\n",
                _ => "\n\n\n",
            };
            vec![Segment::Lit(gap.to_string()), Segment::Cell]
        } else {
            vec![Segment::Cell, Segment::Lit("\n\n\n".to_string())]
        };
        self.segments.splice(at..at, new_segments);
        if positions.is_empty()
            && let Some(Segment::Lit(gap)) = self.segments.get_mut(at + 2)
            && gap == "\n\n"
        {
            // First cell into a cell-less file: the empty-file gap now sits
            // behind a cell block and becomes the standard pre-guard gap.
            *gap = "\n\n\n".to_string();
        }
        self.cells.insert(index, cell);
        self.metas.insert(index, meta);
    }

    fn remove_cell(&mut self, index: usize) -> (Cell, CellMeta) {
        let positions = self.cell_positions();
        let at = positions[index];
        let start = if at > 0 && matches!(self.segments[at - 1], Segment::Lit(_)) {
            at - 1
        } else {
            at
        };
        self.segments.drain(start..at + 1);
        (self.cells.remove(index), self.metas.remove(index))
    }

    /// Whether any cell binds `name` at its top level: a setup block makes it
    /// global, a plain app cell feeds it through the graph. Markdown cells
    /// (whose source is markdown text, not Python) and unparsable or broken
    /// regions cannot be analyzed and never count as definers.
    pub(super) fn defines(&self, name: &str) -> bool {
        self.cells
            .iter()
            .zip(&self.metas)
            .filter(|(_, meta)| {
                meta.md.is_none()
                    && matches!(
                        meta.kind,
                        Kind::AppCell | Kind::Setup | Kind::Function | Kind::Class
                    )
            })
            .any(|(cell, _)| {
                scope::analyze(&cell.source.text()).is_some_and(|info| info.defs.contains(name))
            })
    }

    /// Whether any cell is a markdown cell (a `mo.md(...)` wrapper).
    pub(super) fn has_markdown_cell(&self) -> bool {
        self.cells.iter().any(Cell::is_markdown)
    }

    /// Whether a setup cell binds `name` at its top level (so every cell can
    /// use it without a signature parameter).
    pub(super) fn setup_defines(&self, name: &str) -> bool {
        self.cells
            .iter()
            .zip(&self.metas)
            .filter(|(_, meta)| matches!(meta.kind, Kind::Setup))
            .any(|(cell, _)| {
                scope::analyze(&cell.source.text()).is_some_and(|info| info.defs.contains(name))
            })
    }
}
