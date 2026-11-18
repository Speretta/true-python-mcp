//! Construction of new marimo cells and files: the empty-file scaffold,
//! the app/markdown cell shapes tpmcp generates, the markdown-header surgery
//! behind `set_type`, and the `mo` definition markdown cells need to run.
//!
//! Everything here writes NEW blocks (created files, inserted or converted
//! cells); parsed files serialize from their captured bytes and never pass
//! through this module.

use ruff_python_ast::{Expr, Stmt};
use ruff_python_parser::parse_module;
use ruff_text_size::Ranged;

use super::{
    CellMeta, Kind, MarimoNotebook, MdInfo, Segment, parse::TrailingReturn, parse::guarded_drop,
    parse::indent, parse::markdown, parse::trailing_return, scope,
};
use crate::error::Error;
use crate::notebook::{Cell, Notebook};
use serde_json::Value;

/// Version stamped into newly created marimo files. Inert metadata: marimo
/// never validates it and refreshes it on its next save, so a stale value
/// cannot affect compatibility. Bump only for cosmetic freshness.
pub const MARIMO_VERSION: &str = "0.25.2";

/// The import markdown cells need: every `mo.md(...)` cell takes `mo` as a
/// graph reference, and marimo's own converter adds this cell when a file
/// gains markdown cells without a definition of `mo`.
/// The scaffold import marimo's converter (and [`MarimoNotebook::ensure_mo_definition`])
/// injects for markdown cells: its body shape identifies the scaffold cell.
pub(super) const MO_IMPORT: &str = "import marimo as mo";

impl MarimoNotebook {
    /// A new empty marimo notebook (header + run guard, no cells). When
    /// `dependencies` or `requires_python` is supplied, a PEP 723
    /// `# /// script` block is emitted above `import marimo`.
    pub(crate) fn create(dependencies: Option<&[String]>, requires_python: Option<&str>) -> Self {
        let header = pep723_header(dependencies, requires_python).unwrap_or_default();
        let head = format!(
            "{header}import marimo\n\n__generated_with = \"{MARIMO_VERSION}\"\napp = marimo.App()\n"
        );
        Self {
            cells: Vec::new(),
            metas: Vec::new(),
            segments: vec![
                Segment::Lit(head),
                // The header literal ends with a newline, so the gap to the
                // run guard is two newlines (two blank lines), the spacing
                // marimo writes between its header and the first block.
                Segment::Lit("\n\n".to_string()),
                Segment::Lit("if __name__ == \"__main__\":\n    app.run()\n".to_string()),
            ],
            version: Some(MARIMO_VERSION.to_string()),
            recovery_view: false,
        }
    }

    /// A new markdown cell: `@app.cell(hide_code=True)` wrapping the content
    /// in `mo.md(r""")`, with `mo` as a parameter unless setup provides it.
    /// `name` preserves a restored cell's `def name(...)` signature; a fresh
    /// cell passes `None`. The source is stored as given: callers that accept
    /// a new body normalize through [`normalize_markdown_source`] first, while
    /// edits, duplicates and restores must preserve the existing text.
    pub(super) fn new_markdown_cell(&self, source: &str, name: Option<&str>) -> (Cell, CellMeta) {
        let indent = "    ".to_string();
        let params = if self.setup_defines("mo") { "" } else { "mo" };
        let def_name = name.unwrap_or("_");
        (
            marimo_cell("markdown", source, name),
            CellMeta {
                kind: Kind::AppCell,
                block: String::new(),
                header: format!("@app.cell(hide_code=True)\ndef {def_name}({params}):\n"),
                indent,
                indent_memory: None,
                return_suffix: Some("    return".to_string()),
                md: Some(MdInfo {
                    tag: "r".to_string(),
                    comments: String::new(),
                }),
                edited: true,
            },
        )
    }

    /// The after-mutation fixups: when the mutation at `index` introduced a
    /// markdown cell, make sure the file defines `mo`, the same scaffold
    /// marimo's own converter adds, and disclose the scaffold cell in the
    /// result. A no-op otherwise.
    pub(crate) fn finalize_mutation(&mut self, index: usize) -> Result<Vec<String>, Error> {
        if !self.cells[index].is_markdown() {
            return Ok(Vec::new());
        }
        Ok(self.ensure_mo_definition()?.into_iter().collect())
    }

    /// Inject the `import marimo as mo` cell that marimo's own converter adds:
    /// markdown cells call `mo.md(...)`, and a file where no cell binds `mo`
    /// fails with a NameError in the marimo runtime even though it parses and
    /// compiles. Returns the warning announcing the added cell, or `None`
    /// when nothing was needed.
    pub(crate) fn ensure_mo_definition(&mut self) -> Result<Option<String>, Error> {
        // The same predicate check.rs's missing-mo finding guards on, so the
        // auto-fix repairs exactly the notebooks the check flags.
        if self.has_markdown_cell() && !self.defines("mo") {
            self.insert(0, "code", MO_IMPORT)?;
            return Ok(Some(format!(
                "added a first cell `{MO_IMPORT}`: markdown cells need a definition of `mo` \
                 to run in marimo"
            )));
        }
        Ok(None)
    }

    /// Rewrite every edited app cell's trailing `return` and signature the way
    /// marimo's serializer writes them: `return` names exactly the cell's
    /// defs that some cell refs (sorted), and the signature takes exactly the
    /// refs that are not allowed (own defs, setup defs, toplevel names,
    /// unshadowed builtins), sorted, the same expectations check.rs reports
    /// drift against, so an edited cell whose body carries no return of its
    /// own never carries a stale-return or stale-signature finding. The
    /// signature is rebuilt surgically (see [`rebuild_header`]): decorator
    /// arguments, `async`, the def name, the return annotation and every
    /// retained parameter's annotation and default survive the edit. A source
    /// that ends in its own top-level `return` is preserved verbatim (that is
    /// the file's return; rewriting it would discard the caller's expression),
    /// so the tracked suffix mirrors it. Parsed-but-unedited cells serialize
    /// from their captured bytes and are never touched, so roundtrips stay
    /// byte-exact.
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
                    return_statement(&meta.indent, &exported, blank_line)
                }
            };
            // A named app cell (`def foo():`) keeps its name through an edit
            // or a restore; only an anonymous cell uses marimo's `_` slot.
            let header = rebuild_header(&meta.header, &params);
            let meta = &mut self.metas[index];
            meta.return_suffix = Some(suffix);
            meta.header = header;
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
pub(super) fn indent_of_statement(meta: &CellMeta, trailing: &TrailingReturn<'_>) -> String {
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

/// A markdown cell stores raw Markdown. A caller that pastes a whole
/// `mo.md(...)` wrapper means the text inside it; a constant call is unwrapped
/// so the file never renders the wrapper literally. An interpolated call
/// cannot become a static markdown cell, so it is refused with the route that
/// works: a code cell whose source is `mo.md(f"...")`.
pub(super) fn normalize_markdown_source(source: &str) -> Result<String, Error> {
    let trimmed = source.trim_start();
    if !trimmed.starts_with("mo.md(") {
        return Ok(source.to_string());
    }
    let parsed = parse_module(trimmed)
        .map_err(|error| wrapper_error(&format!("it does not parse as a Python call ({error})")))?;
    let statement = parsed.syntax().body.first();
    let result = match statement {
        Some(Stmt::Expr(expr)) if parsed.syntax().body.len() == 1 => match &*expr.value {
            Expr::Call(call) if is_mo_md_call(call) && call.arguments.args.len() == 1 => {
                constant_markdown(&call.arguments.args[0])
            }
            _ => Err(wrapper_error("it is not a single `mo.md(...)` call")),
        },
        _ => Err(wrapper_error("it is not a single `mo.md(...)` call")),
    };
    guarded_drop(parsed, trimmed.len());
    result
}

fn wrapper_error(detail: &str) -> Error {
    Error::invalid_input(format!(
        "markdown cells take raw Markdown text, not a `mo.md(...)` wrapper: {detail}. Pass the text alone; tpmcp adds the `mo.md` wrapper. For a value computed at run time, use a code cell whose source is `mo.md(f\"...\")` instead of a markdown cell"
    ))
}

fn is_mo_md_call(call: &ruff_python_ast::ExprCall) -> bool {
    let Expr::Attribute(attribute) = &*call.func else {
        return false;
    };
    attribute.attr.as_str() == "md"
        && matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "mo")
}

fn constant_markdown(argument: &Expr) -> Result<String, Error> {
    match argument {
        Expr::StringLiteral(literal) => Ok(markdown::extract(literal.value.to_str())),
        Expr::FString(fstring) => {
            let parts: Vec<_> = fstring.value.iter().collect();
            let literal = match parts.as_slice() {
                [ruff_python_ast::FStringPartRef::FString(part)] => match &part.elements[..] {
                    [ruff_python_ast::InterpolatedStringElement::Literal(literal)] => literal,
                    _ => {
                        return Err(wrapper_error(
                            "the f-string has interpolated values, which a static markdown cell \
                             cannot render",
                        ));
                    }
                },
                _ => {
                    return Err(wrapper_error(
                        "the f-string has interpolated values, which a static markdown cell \
                         cannot render",
                    ));
                }
            };
            Ok(markdown::extract(literal.value.as_ref()))
        }
        _ => Err(wrapper_error(
            "the argument is not a constant string, so it cannot become static Markdown",
        )),
    }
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

/// Refuse a body that already carries a marimo block wrapper. Inserting it
/// inside the generated `@app.cell` would nest a second decorator and its
/// `def` would be dead code: the model that pastes a whole cell block means
/// the body, so say that instead of writing a broken cell.
pub(super) fn reject_block_wrapper(source: &str) -> Result<(), Error> {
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
pub(super) fn new_app_cell(source: &str, name: Option<&str>) -> (Cell, CellMeta) {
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
fn marimo_cell(cell_type: &str, source: &str, name: Option<&str>) -> Cell {
    let mut cell = Cell::from_text(cell_type, source);
    let mut marimo = serde_json::Map::new();
    marimo.insert("kind".into(), Value::String("cell".to_string()));
    if let Some(name) = name {
        marimo.insert("name".into(), Value::String(name.to_string()));
    }
    cell.extra.insert("marimo".into(), Value::Object(marimo));
    cell
}

/// The `def` name in a cell header, when it is not marimo's anonymous `_`.
/// [`rebuild_header`] keeps a parseable header's name in place; this helper
/// names the cell when the header cannot be parsed and the header must be
/// regenerated from scratch.
fn header_def_name(header: &str) -> Option<&str> {
    header.lines().find_map(|line| {
        let line = line.trim_start();
        let rest = line
            .strip_prefix("def ")
            .or_else(|| line.strip_prefix("async def "))?;
        let name = rest.split('(').next()?.trim();
        (!name.is_empty() && name != "_").then_some(name)
    })
}

/// One header parameter whose text survives a footprint change, split so its
/// default can be dropped when Python would reject it.
struct RetainedParam {
    name: String,
    /// `name: annotation`, without the `= default` tail.
    without_default: String,
    /// The parameter exactly as the header wrote it.
    full: String,
    has_default: bool,
}

/// A parameter of the rebuilt list: a retained header parameter or a new bare
/// name, plus whether its emitted text ends with a default.
struct EmittedParam<'a> {
    name: &'a str,
    retained: Option<usize>,
    has_default: bool,
}

/// Rebuild an app-cell header with `params` as its parameter list, keeping
/// everything an edit must not lose: the decorator lines (including
/// `@app.cell(...)` arguments), the `async` keyword, the def name, the return
/// annotation, and each retained parameter's annotation and default verbatim.
/// New names join bare and dropped names disappear; the list keeps the
/// caller's (sorted) order, the one `check.rs` compares against.
///
/// Python rejects a non-default parameter after a defaulted one, and sorting
/// can put a new bare name before a retained default, so that default is
/// dropped and its annotation kept: a file that compiles beats a verbatim
/// default. A header that does not parse falls back to the from-scratch shape
/// (headers tpmcp writes always parse).
fn rebuild_header(header: &str, params: &[&str]) -> String {
    // The captured header is decorators plus a `def` line with no body: give
    // it a throwaway one so the parser accepts it. Every offset before the
    // appended text is the header's own.
    let mut probe = String::with_capacity(header.len() + "    pass\n".len());
    probe.push_str(header);
    probe.push_str("    pass\n");

    let Ok(parsed) = parse_module(&probe) else {
        return generated_header(header, params);
    };
    let signature = parsed.syntax().body.last().and_then(|stmt| match stmt {
        Stmt::FunctionDef(func) => Some((
            func.parameters.range,
            func.parameters
                .iter_non_variadic_params()
                .map(|parameter| RetainedParam {
                    name: parameter.name().to_string(),
                    without_default: probe[parameter.parameter.range.start().to_usize()
                        ..parameter.parameter.range.end().to_usize()]
                        .to_string(),
                    full: probe
                        [parameter.range.start().to_usize()..parameter.range.end().to_usize()]
                        .to_string(),
                    has_default: parameter.default.is_some(),
                })
                .collect::<Vec<_>>(),
        )),
        _ => None,
    });
    guarded_drop(parsed, probe.len());
    let Some((range, retained)) = signature else {
        return generated_header(header, params);
    };
    let (start, end) = (range.start().to_usize(), range.end().to_usize());
    if start > end || end > header.len() {
        return generated_header(header, params);
    }

    let mut emitted: Vec<EmittedParam<'_>> = params
        .iter()
        .copied()
        .map(|name| {
            let matched = retained
                .iter()
                .position(|parameter| parameter.name.as_str() == name);
            EmittedParam {
                name,
                retained: matched,
                has_default: matched.is_some_and(|index| retained[index].has_default),
            }
        })
        .collect();
    if let Some(last_bare) = emitted.iter().rposition(|param| !param.has_default) {
        for param in &mut emitted[..last_bare] {
            param.has_default = false;
        }
    }
    let list: Vec<&str> = emitted
        .iter()
        .map(|param| match param.retained {
            Some(index) if param.has_default => retained[index].full.as_str(),
            Some(index) => retained[index].without_default.as_str(),
            None => param.name,
        })
        .collect();

    let mut rebuilt = String::with_capacity(header.len() + list.len() * 2);
    rebuilt.push_str(&header[..start]);
    rebuilt.push('(');
    rebuilt.push_str(&list.join(", "));
    rebuilt.push(')');
    rebuilt.push_str(&header[end..]);
    rebuilt
}

/// The from-scratch header canonicalization wrote before the surgical rebuild,
/// kept for a header that does not parse as Python.
fn generated_header(header: &str, params: &[&str]) -> String {
    let name = header_def_name(header).unwrap_or("_");
    format!("@app.cell\ndef {name}({}):\n", params.join(", "))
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

/// marimo's `return` shape (`format_tuple_elements` with a naked empty and
/// single-name forms): bare, `(name,)` for one, paren-less for several.
pub(super) fn return_statement(indent: &str, names: &[&str], blank_line: bool) -> String {
    let prefix = if blank_line { "\n" } else { "" };
    match names {
        [] => format!("{prefix}{indent}return"),
        [one] => format!("{prefix}{indent}return ({one},)"),
        many => format!("{prefix}{indent}return {}", many.join(", ")),
    }
}

/// The PEP 723 inline-metadata header a created marimo file carries when the
/// caller supplies `dependencies` or `requires_python`. Emitted above
/// `import marimo`, matching marimo's own serializer (`tomlkit.dumps` wrapped
/// in the `# /// script` markers): a double-quoted `requires-python`, a
/// single-line double-quoted `dependencies` array, the closing marker, and the
/// one blank line marimo writes between the header and the import. `None`
/// when neither is supplied, so the default scaffold stays byte-identical.
fn pep723_header(dependencies: Option<&[String]>, requires_python: Option<&str>) -> Option<String> {
    if dependencies.is_none() && requires_python.is_none() {
        return None;
    }
    let mut lines = vec!["# /// script".to_string()];
    if let Some(python) = requires_python {
        lines.push(format!("# requires-python = {}", toml_string(python)));
    }
    if let Some(deps) = dependencies {
        let quoted: Vec<String> = deps.iter().map(|dep| toml_string(dep)).collect();
        lines.push(format!("# dependencies = [{}]", quoted.join(", ")));
    }
    lines.push("# ///".to_string());
    Some(format!("{}\n\n", lines.join("\n")))
}

/// Quote a value for a double-quoted TOML basic string: escape `\` and `"`,
/// the only escapes a PEP 723 dependency spec or version range can contain.
fn toml_string(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

/// Rebuild a header for a markdown cell: ensure `hide_code=True` on the
/// decorator and set the signature to the markdown cell's only reference
/// (`mo`), unless the setup cell provides it.
pub(super) fn to_markdown_header(header: &str, needs_mo: bool) -> String {
    let params = if needs_mo { "mo" } else { "" };
    let mut out = String::new();
    for line in header.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('@') && !trimmed.contains("hide_code") {
            out.push_str(&add_hide_code_to_decorator(line));
        } else if trimmed.starts_with("def ") || trimmed.starts_with("async def ") {
            let indent = &line[..line.len() - trimmed.len()];
            let (prefix, rest) = match trimmed.strip_prefix("async def ") {
                Some(rest) => ("async def ", rest),
                None => ("def ", &trimmed[4..]),
            };
            let name = rest.split('(').next().unwrap_or("_").trim();
            out.push_str(&format!("{indent}{prefix}{name}({params}):"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// One decorator line of a header, with `hide_code=True` appended to its
/// argument list (the decorator gains parentheses when it had none).
fn add_hide_code_to_decorator(line: &str) -> String {
    match line.strip_suffix(')') {
        Some(before_close) => format!("{before_close}, hide_code=True)"),
        None => format!("{line}(hide_code=True)"),
    }
}

/// Decorator fragments carrying `hide_code=True`, paired with what replaces
/// them (keeping any remaining decorator arguments intact).
const HIDE_CODE_FRAGMENTS: [(&str, &str); 3] = [
    ("(hide_code=True, ", "("),
    (", hide_code=True)", ")"),
    ("(hide_code=True)", ""),
];

fn strip_hide_code_from_line(line: &str) -> String {
    if !line.trim_start().starts_with('@') {
        return line.to_string();
    }
    for (pattern, replacement) in HIDE_CODE_FRAGMENTS {
        if line.contains(pattern) {
            return line.replacen(pattern, replacement, 1);
        }
    }
    line.to_string()
}

/// Remove `hide_code=True` from a header's decorator (markdown → code).
/// The `join("\n") + "\n"` tail is load-bearing: an empty header yields
/// exactly "\n".
pub(super) fn strip_hide_code(header: &str) -> String {
    header
        .lines()
        .map(strip_hide_code_from_line)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
