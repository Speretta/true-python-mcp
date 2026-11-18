//! Parsing marimo `.py` notebooks into byte-exact segments.
//!
//! A marimo file is ordinary Python: a header (`import marimo`,
//! `__generated_with`, `app = marimo.App(...)`), a sequence of cell blocks
//! (`@app.cell def _(): ...`), and a run guard. We walk the top-level AST and
//! slice the source into literal segments (everything verbatim) and cell
//! segments. An unedited cell serializes from its captured block bytes, so a
//! parsed-then-serialized file is byte-identical to the original.

use ruff_python_ast::{Decorator, Expr, ModModule, Stmt, StmtFunctionDef};
use ruff_python_parser::{Parsed, parse_module};
use ruff_text_size::Ranged;

use super::super::{CellMeta, Kind, MarimoNotebook, MdInfo, Segment};
use crate::notebook::Cell;

/// Cheap marker check mirroring marimo's own detection: both `import marimo`
/// and `marimo.App` must appear. Structural validation happens in `parse`.
pub fn is_marimo(content: &str) -> bool {
    content.contains("import marimo") && content.contains("marimo.App")
}

/// Parse a marimo file. Falls back to a line-based scanner when the file has a
/// syntax error, so a single broken cell does not make the whole notebook
/// uneditable (matching `marimo edit --watch`).
pub fn parse(src: &str) -> Result<MarimoNotebook, String> {
    match parse_module(src) {
        Ok(parsed) => {
            let result = parse_structured(src, &parsed);
            guarded_drop(parsed, src.len());
            result
        }
        Err(_) => super::scan::scan(src),
    }
}

/// Drop a parsed tree without risking the worker stack: ruff's AST `Drop`
/// glue recurses per node (a 200k-term expression is ~200k nested drop
/// frames), and ruff guards only its own parser recursion, never the drop.
/// Sizing and growth live in [`crate::stack::guarded`], shared with the ruff
/// lint/format path.
pub(crate) fn guarded_drop<T>(parsed: Parsed<T>, source_len: usize) {
    crate::stack::guarded(source_len, move || drop(parsed));
}

fn parse_structured(src: &str, parsed: &Parsed<ModModule>) -> Result<MarimoNotebook, String> {
    let mut builder = Builder::default();
    walk_statements(&mut builder, src, parsed);
    builder.finish()
}

/// The shared statement walk: every top-level statement becomes a cell (when
/// it classifies as a cell block) or a literal segment, and the bytes
/// between statements are kept verbatim. [`parse_structured`] runs it over
/// the whole file; the scanner fallback runs it over each region that parses
/// on its own, so both parsers make identical decisions for identical bytes.
/// A file degrading into the scanner must not change the cells an edit did
/// not touch (tests/property.rs, property 3).
pub(crate) fn walk_statements(builder: &mut Builder, src: &str, parsed: &Parsed<ModModule>) {
    let mut pos = 0usize;

    for stmt in parsed.syntax().body.iter() {
        let start = stmt.range().start().to_usize();
        let end = stmt.range().end().to_usize();
        if start > pos {
            builder.push_literal(src[pos..start].to_string());
        }
        match classify(stmt) {
            Top::AppCell(func) => {
                let (cell, meta) = app_cell(src, func, start, end);
                builder.push_cell(cell, meta);
            }
            Top::Setup => {
                let (cell, meta) = setup_cell(src, stmt, start, end);
                builder.push_cell(cell, meta);
            }
            Top::ReadOnly => {
                let (cell, meta) = read_only_cell(src, stmt, start, end);
                builder.push_cell(cell, meta);
            }
            Top::Literal => {
                builder.inspect_literal(stmt);
                builder.push_literal(src[start..end].to_string());
            }
        }
        pos = end;
    }
    if pos < src.len() {
        builder.push_literal(src[pos..].to_string());
    }
}

/// The accumulator both marimo walkers fill (the structured parse and the
/// scanner fallback: literal/cell segments, the parsed cells with their
/// metas, and the header markers seen so far.
#[derive(Default)]
pub(crate) struct Builder {
    segments: Vec<Segment>,
    cells: Vec<Cell>,
    metas: Vec<CellMeta>,
    version: Option<String>,
    seen_import: bool,
    seen_app: bool,
    recovery_view: bool,
}

impl Builder {
    pub(crate) fn push_cell(&mut self, cell: Cell, meta: CellMeta) {
        self.cells.push(cell);
        self.metas.push(meta);
        self.segments.push(Segment::Cell);
    }

    pub(crate) fn push_literal(&mut self, text: String) {
        self.segments.push(Segment::Lit(text));
    }

    /// Record the marimo header markers (`import marimo`, `app =
    /// marimo.App(...)`, `__generated_with`) of one literal statement.
    pub(crate) fn inspect_literal(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Import(import) => {
                if import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == "marimo")
                {
                    self.seen_import = true;
                }
            }
            Stmt::Assign(assign) => {
                if let Some(Expr::Name(target)) = assign.targets.first() {
                    match target.id.as_str() {
                        "app" => {
                            if let Expr::Call(call) = &*assign.value
                                && let Expr::Attribute(attr) = &*call.func
                                && attr.attr.id.as_str() == "App"
                            {
                                self.seen_app = true;
                            }
                        }
                        "__generated_with" => {
                            if let Expr::StringLiteral(literal) = &*assign.value {
                                self.version = Some(literal.value.to_str().to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// Shared finalization: validate the marimo markers and assemble.
    /// Record that these cells come from the line-based recovery scanner,
    /// not the whole-file parse (see [`MarimoNotebook::is_recovery_view`]).
    pub(crate) fn mark_recovery(&mut self) {
        self.recovery_view = true;
    }

    pub(crate) fn finish(self) -> Result<MarimoNotebook, String> {
        if !self.seen_import || !self.seen_app {
            return Err(
                "not a marimo notebook: expected `import marimo` and `app = marimo.App(...)`"
                    .to_string(),
            );
        }
        Ok(MarimoNotebook {
            cells: self.cells,
            metas: self.metas,
            segments: self.segments,
            version: self.version,
            recovery_view: self.recovery_view,
        })
    }
}

pub(crate) enum Top<'a> {
    AppCell(&'a StmtFunctionDef),
    Setup,
    ReadOnly,
    Literal,
}

pub(crate) fn classify(stmt: &Stmt) -> Top<'_> {
    match stmt {
        Stmt::FunctionDef(func) => match app_decorator_attr(func) {
            Some("cell") => Top::AppCell(func),
            Some("function") => Top::ReadOnly,
            _ => Top::Literal,
        },
        Stmt::ClassDef(class) => match class.decorator_list.iter().find_map(decorator_app_attr) {
            Some("class_definition") => Top::ReadOnly,
            _ => Top::Literal,
        },
        Stmt::With(with) => {
            if is_setup(with) {
                Top::Setup
            } else {
                Top::Literal
            }
        }
        Stmt::Expr(expr) => {
            if is_unparsable_cell(&expr.value) {
                Top::ReadOnly
            } else {
                Top::Literal
            }
        }
        _ => Top::Literal,
    }
}

/// The `app.<attr>` name of a cell's decorator, if any.
fn app_decorator_attr(func: &StmtFunctionDef) -> Option<&str> {
    func.decorator_list.iter().find_map(decorator_app_attr)
}

fn decorator_app_attr(decorator: &Decorator) -> Option<&str> {
    let mut expr = &decorator.expression;
    if let Expr::Call(call) = expr {
        expr = &call.func;
    }
    app_attr(expr)
}

/// Match `<name>.<attr>` where the value is `app`; returns `attr`.
fn app_attr(expr: &Expr) -> Option<&str> {
    if let Expr::Attribute(attribute) = expr
        && let Expr::Name(value) = &*attribute.value
        && value.id.as_str() == "app"
    {
        return Some(attribute.attr.id.as_str());
    }
    None
}

fn is_setup(with: &ruff_python_ast::StmtWith) -> bool {
    with.items.first().is_some_and(|item| {
        let mut expr = &item.context_expr;
        if let Expr::Call(call) = expr {
            expr = &call.func;
        }
        app_attr(expr) == Some("setup")
    })
}

fn is_unparsable_cell(expr: &Expr) -> bool {
    if let Expr::Call(call) = expr {
        return app_attr(&call.func) == Some("_unparsable_cell");
    }
    false
}

/// An `@app.cell` block: capture the verbatim block, the decorator+signature
/// header, the body indent, and the trailing `return` (regenerated by marimo,
/// so stripped from the editable source unless it is the body's only
/// statement with a value: marimo's own IR reports such a cell as empty, so
/// keeping its return in the source is what makes the content visible).
pub(crate) fn app_cell(
    src: &str,
    func: &StmtFunctionDef,
    start: usize,
    end: usize,
) -> (Cell, CellMeta) {
    let body = &func.body;
    let first_start = body
        .first()
        .map_or(end, |stmt| stmt.range().start().to_usize());
    let first_line = line_start(src, first_start);
    let indent = src[first_line..first_start].to_string();
    // The AST skips comments, so walk back over any comment lines directly
    // above the first statement to keep them part of the editable body.
    let body_line_start = absorb_leading_comments(src, first_line);

    let (body_end, return_suffix) = if let Some(Stmt::Return(ret)) = body.last() {
        let ret_line = line_start(src, ret.range().start().to_usize());
        // A body whose ONLY statement is a return WITH a value is a "stale
        // return" file: marimo's own IR reports the cell as empty. Keeping
        // the return out of the source would hide the cell's whole content
        // from every read and lose it on duplicate or restore, so this
        // cell's source is the return itself (see [`trailing_return`] for the
        // write-back split). A bare `return` carries no content and stays the
        // generated suffix, so an empty cell still reads as empty.
        let body_end = if body.len() == 1 && ret.value.is_some() {
            end
        } else {
            ret_line
        };
        (body_end, Some(src[ret_line..end].to_string()))
    } else {
        (end, None)
    };

    let header = src[start..body_line_start].to_string();
    let raw_body = &src[body_line_start..body_end];
    let (cell_type, source, indent_memory, md) =
        match super::markdown::detect(src, body, body_line_start) {
            Some(detected) => (
                "markdown".to_string(),
                detected.text,
                None,
                Some(MdInfo {
                    tag: detected.tag,
                    comments: detected.comments,
                }),
            ),
            None => {
                let (source, indent_memory) = super::indent::strip_fixed_indent(raw_body, &indent);
                ("code".to_string(), source, indent_memory, None)
            }
        };
    (
        Cell {
            extra: marimo_extra("cell", cell_name(func)),
            ..Cell::from_text(cell_type, &source)
        },
        CellMeta {
            kind: Kind::AppCell,
            block: src[start..end].to_string(),
            header,
            indent,
            indent_memory,
            return_suffix,
            md,
            edited: false,
        },
    )
}

/// A cell's name for addressing: the `def` name of a named cell, `None` for
/// marimo's anonymous placeholders (`def _():` today, `def __():` in files
/// written by older marimo versions). A name is a stable reference that
/// survives reordering, exactly the role `id` plays in Jupyter 4.5 files; the
/// anonymous slots carry no reference, and scope analysis treats `_`-prefixed
/// names as cell-local.
pub(crate) fn cell_name(func: &StmtFunctionDef) -> Option<&str> {
    addressable_name(func.name.as_str())
}

/// The name a cell can be addressed by: everything except marimo's anonymous
/// `_` and `__` placeholders, which carry no reference in any block kind.
fn addressable_name(name: &str) -> Option<&str> {
    (name != "_" && name != "__").then_some(name)
}

/// Walk backwards from `line_start` over contiguous comment lines, returning
/// the start of the earliest one (so leading comments stay in the body).
fn absorb_leading_comments(src: &str, line_start_offset: usize) -> usize {
    let mut current = line_start_offset;
    while current > 0 {
        let prev = line_start(src, current - 1);
        if prev >= current {
            break;
        }
        let line = src[prev..current].trim_end_matches(['\n', '\r']);
        if line.trim_start().starts_with('#') {
            current = prev;
        } else {
            break;
        }
    }
    current
}

/// A `with app.setup:` block: editable body, no trailing return.
pub(crate) fn setup_cell(src: &str, stmt: &Stmt, start: usize, end: usize) -> (Cell, CellMeta) {
    let (body, header_end) = match stmt {
        Stmt::With(with) => {
            let first = with
                .body
                .first()
                .map_or(end, |stmt| stmt.range().start().to_usize());
            (&with.body[..], line_start(src, first))
        }
        _ => (&[][..], end),
    };
    let first_start = body
        .first()
        .map_or(end, |stmt| stmt.range().start().to_usize());
    let indent = src[header_end..first_start].to_string();
    let header = src[start..header_end].to_string();
    let (source, indent_memory) = super::indent::strip_fixed_indent(&src[header_end..end], &indent);
    (
        Cell {
            extra: marimo_extra("setup", None),
            ..Cell::from_text("code", &source)
        },
        CellMeta {
            kind: Kind::Setup,
            block: src[start..end].to_string(),
            header,
            indent,
            indent_memory,
            return_suffix: None,
            md: None,
            edited: false,
        },
    )
}

/// `@app.function`, `@app.class_definition`, `app._unparsable_cell(...)`:
/// shown verbatim, editing not supported (the whole block is the source).
pub(crate) fn read_only_cell(src: &str, stmt: &Stmt, start: usize, end: usize) -> (Cell, CellMeta) {
    let (kind, name) = match stmt {
        Stmt::FunctionDef(func) => (Kind::Function, cell_name(func)),
        Stmt::ClassDef(class) => (Kind::Class, addressable_name(class.name.as_str())),
        _ => (Kind::Unparsable, None),
    };
    let block = src[start..end].to_string();
    (
        Cell {
            extra: marimo_extra(kind.label(), name),
            ..Cell::from_text("code", &block)
        },
        CellMeta {
            kind,
            block,
            header: String::new(),
            indent: String::new(),
            indent_memory: None,
            return_suffix: None,
            md: None,
            edited: false,
        },
    )
}

pub(crate) fn marimo_extra(
    kind: &str,
    name: Option<&str>,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    let mut extra = std::collections::BTreeMap::new();
    let mut info = serde_json::Map::new();
    info.insert("kind".into(), serde_json::Value::String(kind.to_string()));
    if let Some(name) = name {
        info.insert("name".into(), serde_json::Value::String(name.to_string()));
    }
    extra.insert("marimo".into(), serde_json::Value::Object(info));
    extra
}

pub(crate) fn line_start(src: &str, offset: usize) -> usize {
    // Python ends lines at `\n`, `\r\n`, and a bare `\r` alike; keying on `\n`
    // alone walks past a CR-terminated line and yields offsets outside the
    // statement being framed.
    src[..offset]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1)
}

/// A cell source split at its trailing top-level `return`.
pub(crate) struct TrailingReturn<'a> {
    /// The body before the return statement.
    pub(crate) body: &'a str,
    /// The return statement itself, from its first token to the end of the
    /// source (trailing comments included).
    pub(crate) statement: &'a str,
    /// The returned expression, when the return has one (`None` for a bare
    /// `return`).
    pub(crate) value: Option<&'a str>,
    /// 0-based line index of the return's first line in the source. A return
    /// sharing its line with a previous statement (`x = 1; return x`) reports
    /// that shared line.
    pub(crate) line: usize,
}

/// Split a cell source at its last top-level statement when that statement is
/// a `return`, the shape marimo's serializer generates. A return-only cell
/// carries the return in its editable source (see [`app_cell`]); the write
/// path splits it here so exactly one `return` reaches the file, whether the
/// body is only the return or the caller typed one after real statements.
/// `None` when the source does not parse or does not end in a return.
pub(crate) fn trailing_return(source: &str) -> Option<TrailingReturn<'_>> {
    let parsed = parse_module(source).ok()?;
    let split = match parsed.syntax().body.last() {
        Some(Stmt::Return(ret)) => {
            let start = ret.range().start().to_usize();
            source.get(..start).map(|body| TrailingReturn {
                body,
                statement: &source[start..],
                value: ret.value.as_ref().map(|value| {
                    &source[value.range().start().to_usize()..value.range().end().to_usize()]
                }),
                line: body.matches('\n').count(),
            })
        }
        _ => None,
    };
    guarded_drop(parsed, source.len());
    split
}
