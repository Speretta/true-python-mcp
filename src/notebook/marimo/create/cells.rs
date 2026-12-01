//! The app-cell body shapes: the generated `@app.cell` header, the trailing
//! `return` and signature canonicalization after an edit, and the refusal of a
//! pasted whole block.

use ruff_python_ast::Stmt;
use ruff_python_parser::parse_module;
use ruff_text_size::Ranged;

use super::super::{
    CellMeta, Kind, MarimoNotebook, check::header::parse_params, parse::TrailingReturn,
    parse::guarded_drop, parse::indent, parse::trailing_return, scope,
};
use super::header::rebuild_header;
use crate::error::Error;
use crate::notebook::Cell;
use serde_json::Value;

impl MarimoNotebook {
    /// Rewrite every edited app cell's trailing `return` and signature the way
    /// marimo's serializer writes them: `return` names exactly the cell's
    /// defs that some cell refs (sorted), and the signature takes exactly the
    /// refs that are not allowed (own defs, setup defs, toplevel names,
    /// unshadowed builtins), sorted, the same expectations check.rs reports
    /// drift against, so an edited cell whose body carries no return of its
    /// own never carries a stale-return finding, and a changed parameter name
    /// refreshes the signature. The signature is rebuilt surgically (see
    /// [`rebuild_header`]): decorator arguments, `async`, the def name, the
    /// return annotation, every retained parameter's annotation and default,
    /// and its parameter kind (positional-only, keyword-only, `*args`,
    /// `**kwargs`) survive the edit.
    /// When the parsed parameter names already match the expected multiset,
    /// the header is left byte-identical, so comments, a trailing comma and a
    /// multi-line layout survive a body-only edit; an already-stale name order
    /// stays for check.rs to report, because rebuilding would discard that
    /// layout. When a name changes, the list is re-emitted canonically and
    /// that trivia is dropped (see [`rebuild_header`]). A source that ends in
    /// its own top-level `return` is preserved verbatim (that is the file's
    /// return; rewriting it would discard the caller's expression), so the
    /// tracked suffix mirrors it.
    /// Parsed-but-unedited cells serialize from their captured bytes and are
    /// never touched, so roundtrips stay byte-exact.
    /// Very long name lists keep the one-line shape (marimo wraps them into
    /// multiline tuples and rewraps ours on its next save).
    pub(crate) fn canonicalize_edited_cells(&mut self) {
        let summary = self.graph_summary();
        for index in 0..self.metas.len() {
            let meta = &self.metas[index];
            let editable = meta.edited && meta.md.is_none() && matches!(meta.kind, Kind::AppCell);
            if !editable {
                continue;
            }
            let Some(info) = summary.infos[index].as_ref() else {
                continue;
            };
            if info.is_sql {
                continue; // marimo keeps SQL cells' defs out of the return
            }
            let exported = summary.returned(info);
            let params = summary.params(info);
            let source = self.cells[index].source_text();
            let suffix = match trailing_return(&source) {
                Some(trailing) => indent_of_statement(meta, &trailing),
                None => {
                    let blank_line = meta
                        .return_suffix
                        .as_deref()
                        .is_some_and(|suffix| suffix.starts_with('\n'));
                    if exported.is_empty() && can_strip_bare_return(&source) {
                        String::new()
                    } else {
                        return_statement(&meta.indent, &exported, blank_line)
                    }
                }
            };
            // A named app cell (`def foo():`) keeps its name through an edit
            // or a restore; only an anonymous cell uses marimo's `_` slot.
            let header = (!same_parameter_names(&meta.header, &params))
                .then(|| rebuild_header(&meta.header, &params));
            let meta = &mut self.metas[index];
            meta.return_suffix = Some(suffix);
            if let Some(header) = header {
                meta.header = header;
            }
        }
    }

    /// Canonicalize after an app-cell body edit, skipping the full recompute
    /// when the edit did not change what the cell defines, references, or
    /// whether its source carries the trailing `return`: the only inputs the
    /// return/signature pass reads, so an unchanged footprint means no cell
    /// can drift. `before` is the cell's source before the edit (pass `None`
    /// for an insert, which always recomputes).
    pub(crate) fn canonicalize_after_edit(&mut self, index: usize, before: Option<&str>) {
        // Only a Python app cell has a generated return; a markdown source is
        // text and a setup body has no return line.
        let app_cell =
            self.metas[index].md.is_none() && matches!(self.metas[index].kind, Kind::AppCell);
        let after_source = self.cells[index].source_text();
        let after_trailing = if app_cell {
            trailing_return(&after_source)
        } else {
            None
        };
        // A source that ends in its own return is what the write path emits;
        // mirror it into the tracked suffix first so the shortcut below and
        // the drift checker see the return the file will actually carry.
        if let Some(trailing) = &after_trailing {
            let suffix = indent_of_statement(&self.metas[index], trailing);
            self.metas[index].return_suffix = Some(suffix);
        }
        if let Some(before) = before {
            let before_analysis = scope::analyze(before);
            let after_analysis = scope::analyze(&after_source);
            // Losing or gaining a source-carried return changes the emitted
            // block even when defs and refs stay put: the cell's value type
            // changes with it, so the tracked suffix must be recomputed
            // instead of surviving as a stale expression.
            let same_return =
                !app_cell || trailing_return(before).is_some() == after_trailing.is_some();
            if same_return && same_footprint(before_analysis.as_ref(), after_analysis.as_ref()) {
                return;
            }
        }
        self.canonicalize_edited_cells();
    }
}

/// The tracked `return` suffix for a source that carries its own return: the
/// statement re-indented, with the recorded per-line indent origins so a
/// column-0 multiline-string interior inside the expression keeps its bytes.
/// The trailing newline is dropped: a cell block ends at its last token (the
/// gap to the next block is a literal segment), the shape [`return_statement`]
/// emits.
pub(in crate::notebook::marimo) fn indent_of_statement(
    meta: &CellMeta,
    trailing: &TrailingReturn<'_>,
) -> String {
    let memory = meta.indent_memory.as_deref();
    let mut suffix = indent::indent_lines(
        trailing.statement,
        &meta.indent,
        memory.and_then(|memory| memory.get(trailing.line..)),
    );
    let trimmed = suffix.trim_end_matches('\n').len();
    suffix.truncate(trimmed);
    suffix
}

/// Whether two scope analyses expose the same graph footprint — the defs,
/// refs, and SQL-ness the return/signature pass reads. An equal footprint
/// means canonicalization would rewrite nothing.
fn same_footprint(a: Option<&scope::CellInfo>, b: Option<&scope::CellInfo>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.defs == b.defs && a.refs == b.refs && a.is_sql == b.is_sql,
        _ => false,
    }
}

/// Whether the header's parsed parameter names already match `params` as a
/// multiset. Order does not matter: an edit that changes only the body's
/// definitions leaves a hand-written signature alone, comments and layout
/// included, even when its names are not in marimo's sorted order; the drift
/// check reports that ordering separately.
fn same_parameter_names(header: &str, params: &[&str]) -> bool {
    let mut stored = parse_params(header);
    let mut wanted = params.to_vec();
    stored.sort_unstable();
    wanted.sort_unstable();
    stored.len() == wanted.len() && stored.iter().map(String::as_str).eq(wanted.iter().copied())
}

/// Refuse a body that already carries a marimo block wrapper. Inserting it
/// inside the generated `@app.cell` would nest a second decorator and its
/// `def` would be dead code: the model that pastes a whole cell block means
/// the body, so say that instead of writing a broken cell.
pub(in crate::notebook::marimo) fn reject_block_wrapper(source: &str) -> Result<(), Error> {
    let first = source
        .lines()
        .map(str::trim_start)
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    const WRAPPERS: [&str; 4] = [
        "@app.cell",
        "@app.function",
        "@app.class_definition",
        "with app.setup",
    ];
    if WRAPPERS.iter().any(|wrapper| first.starts_with(wrapper)) {
        return Err(Error::invalid_input(
            "the source already starts with a marimo block wrapper (@app.cell, @app.function, \
             @app.class_definition or `with app.setup:`): pass the cell body only, without the \
             decorator or def line; tpmcp adds the block header itself",
        ));
    }
    Ok(())
}

/// A new code cell: the plain `@app.cell` shape marimo writes for a body
/// without references of its own; marimo regenerates the signature and the
/// return on its next save.
pub(in crate::notebook::marimo) fn new_app_cell(
    source: &str,
    name: Option<&str>,
) -> (Cell, CellMeta) {
    let indent = "    ".to_string();
    let return_suffix = Some(format!(
        "{}{indent}return",
        if blank_before_return(source) {
            "\n"
        } else {
            ""
        }
    ));
    let def_name = name.unwrap_or("_");
    (
        marimo_cell("code", source, name),
        CellMeta {
            kind: Kind::AppCell,
            block: String::new(),
            header: format!("@app.cell\ndef {def_name}():\n"),
            indent,
            indent_memory: None,
            return_suffix,
            md: None,
            edited: true,
        },
    )
}

/// A cell whose `extra.marimo` vocabulary matches a parsed app cell: the kind
/// is always `cell`, and a named cell carries its name so `cell_delete`
/// returns it and `marimo_name()` can address it before a re-parse.
pub(super) fn marimo_cell(cell_type: &str, source: &str, name: Option<&str>) -> Cell {
    let mut cell = Cell::from_text(cell_type, source);
    let mut marimo = serde_json::Map::new();
    marimo.insert("kind".into(), Value::String("cell".to_string()));
    if let Some(name) = name {
        marimo.insert("name".into(), Value::String(name.to_string()));
    }
    cell.extra.insert("marimo".into(), Value::Object(marimo));
    cell
}

/// Whether marimo's serializer separates the trailing `return` with a blank
/// line: its `_needs_trailing_blank_line` puts one after a final import,
/// function or class definition, and only when that statement is truly the
/// last content (no trailing comment lines).
fn blank_before_return(source: &str) -> bool {
    let Ok(parsed) = parse_module(source) else {
        return false;
    };
    let needs_blank = match parsed.syntax().body.last() {
        Some(
            stmt @ (Stmt::Import(_)
            | Stmt::ImportFrom(_)
            | Stmt::FunctionDef(_)
            | Stmt::ClassDef(_)),
        ) => {
            let code_lines = source.trim_end().matches('\n').count() + 1;
            let statement_end = stmt.range().end().to_usize();
            source[..statement_end].matches('\n').count() + 1 == code_lines
        }
        _ => false,
    };
    guarded_drop(parsed, source.len());
    needs_blank
}

/// marimo 0.26.0's `_can_strip_bare_return`: a generated bare `return` is
/// omitted when the body is non-empty, has no explicit trailing newline, and
/// is not a single function or class definition. An empty or whitespace-only
/// body keeps `return` (a bodyless `def` would be an IndentationError), and
/// the single-definition case stays for marimo's toplevel reclassification.
fn can_strip_bare_return(source: &str) -> bool {
    let Ok(parsed) = parse_module(source) else {
        return false;
    };
    let body = &parsed.syntax().body;
    // The cell body carries one structural trailing newline (the serializer's
    // line framing); only a further blank line is the user's explicit `\n`.
    let code = source.strip_suffix('\n').unwrap_or(source);
    let strip = !body.is_empty()
        && code.trim_end_matches([' ', '\t']) == code.trim_end_matches([' ', '\t', '\r', '\n'])
        && !(body.len() == 1 && matches!(body[0], Stmt::FunctionDef(_) | Stmt::ClassDef(_)));
    guarded_drop(parsed, source.len());
    strip
}

/// marimo's `return` shape (`format_tuple_elements` with a naked empty and
/// single-name forms): bare, `(name,)` for one, paren-less for several.
pub(in crate::notebook::marimo) fn return_statement(
    indent: &str,
    names: &[&str],
    blank_line: bool,
) -> String {
    let prefix = if blank_line { "\n" } else { "" };
    match names {
        [] => format!("{prefix}{indent}return"),
        [one] => format!("{prefix}{indent}return ({one},)"),
        many => format!("{prefix}{indent}return {}", many.join(", ")),
    }
}
