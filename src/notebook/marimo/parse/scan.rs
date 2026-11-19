//! Recovery parser for marimo files with a syntax error.
//!
//! When the whole file fails to parse, split it into regions at the cell
//! boundaries marimo itself uses (`@app.cell`, `with app.setup`,
//! `app._unparsable_cell`, `if __name__ ==`) and parse each region on its own.
//! Regions that parse are walked statement-by-statement by the SAME walker
//! the structured parser uses, so both parsers make identical decisions for
//! identical bytes; regions that do not become read-only "broken" cells, so
//! one bad cell never locks the whole notebook.
//!
//! [`super::boundaries`] owns the offsets, off the token stream (a
//! `@app.cell` inside a string or comment belongs to that token) or, for a
//! lexer that stopped early, off a logical-line scan. Both decide boundaries
//! in logical lines, so a backslash continuation can never split a cell. A
//! parsed region keeps every non-cell statement as a literal segment, exactly
//! like the whole-file parse does.
//!
//! A file only degrades into this scanner when some region is unparseable,
//! so any divergence from the structured parser would silently change the
//! cells no edit touched (property 3 in tests/property.rs pins this).

use ruff_python_parser::parse_module;

use super::super::{CellMeta, Kind, MarimoNotebook};
use super::boundaries::{Region, split_regions};
use super::document::{Builder, guarded_drop, marimo_extra, walk_statements};
use crate::notebook::Cell;

pub(crate) fn scan(src: &str) -> Result<MarimoNotebook, String> {
    let mut builder = Builder::default();
    builder.mark_recovery();

    for (start, end, region) in split_regions(src) {
        let text = &src[start..end];
        match region {
            Region::Literal => push_literal_region(&mut builder, text),
            Region::Cell => match parse_module(text) {
                Ok(parsed) => {
                    walk_statements(&mut builder, text, &parsed);
                    guarded_drop(parsed, text.len());
                }
                Err(_) => {
                    let (cell, meta, trailing) = broken_cell(text);
                    builder.push_cell(cell, meta);
                    if !trailing.is_empty() {
                        builder.push_literal(trailing);
                    }
                }
            },
        }
    }
    builder.finish()
}

/// Push a region as a literal: its statements are inspected for header and
/// version tracking when it parses, and its bytes are kept verbatim either
/// way.
fn push_literal_region(builder: &mut Builder, text: &str) {
    if let Ok(parsed) = parse_module(text) {
        for stmt in parsed.syntax().body.iter() {
            builder.inspect_literal(stmt);
        }
        guarded_drop(parsed, text.len());
    }
    builder.push_literal(text.to_string());
}

/// A region that failed to parse: kept verbatim (byte-exact) and shown
/// read-only so the LLM can see the broken code. The trailing whitespace up
/// to the next region boundary becomes its own literal segment, so broken
/// cells honor the file-wide invariant that cell blocks never end in a
/// newline and separators live between segments; deleting or inserting
/// cells around a broken one must not fuse its neighbors.
fn broken_cell(text: &str) -> (Cell, CellMeta, String) {
    let content_end = text.trim_end_matches(['\n', '\r', ' ', '\t']).len();
    let (block, trailing) = text.split_at(content_end);
    (
        Cell {
            extra: marimo_extra("broken", None),
            ..Cell::from_text("code", block)
        },
        CellMeta {
            kind: Kind::Broken,
            block: block.to_string(),
            header: String::new(),
            indent: String::new(),
            indent_memory: None,
            return_suffix: None,
            md: None,
            edited: false,
        },
        trailing.to_string(),
    )
}
