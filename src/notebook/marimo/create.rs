//! Construction of new marimo cells and files: the empty-file scaffold,
//! the app/markdown cell shapes tpmcp generates, the markdown-header surgery
//! behind `set_type`, and the `mo` definition markdown cells need to run.
//!
//! Everything here writes NEW blocks (created files, inserted or converted
//! cells); parsed files serialize from their captured bytes and never pass
//! through this module.

use std::ops::Range;

use ruff_python_ast::{Expr, Stmt};
use ruff_python_parser::parse_module;
use ruff_text_size::Ranged;

use super::{
    CellMeta, Kind, MarimoNotebook, MdInfo, Segment,
    check::header::{HeaderParam, HeaderSignature, ParamKind, parse_params},
    parse::TrailingReturn,
    parse::guarded_drop,
    parse::indent,
    parse::markdown,
    parse::trailing_return,
    scope,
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
                    return_statement(&meta.indent, &exported, blank_line)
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

/// One parameter of the rebuilt list: a retained header parameter with its
/// kind and preserved text, or a new bare name.
struct EmittedParam<'a> {
    name: &'a str,
    retained: Option<&'a HeaderParam>,
    kind: ParamKind,
    has_default: bool,
}

impl EmittedParam<'_> {
    fn positional(&self) -> bool {
        matches!(
            self.kind,
            ParamKind::PositionalOnly | ParamKind::PositionalOrKeyword
        )
    }
}

/// Python's required group order in a parameter list: positional-only (before
/// `/`), positional-or-keyword, `*args`, keyword-only (after `*` or `*args`),
/// `**kwargs`. Sorting by this rank puts the list in its emission order and
/// keeps the caller's sorted name order inside each section.
fn emission_rank(kind: ParamKind) -> u8 {
    match kind {
        ParamKind::PositionalOnly => 0,
        ParamKind::PositionalOrKeyword => 1,
        ParamKind::VarArgs => 2,
        ParamKind::KeywordOnly => 3,
        ParamKind::KwArgs => 4,
    }
}

/// The source text a rebuilt parameter emits: its retained text with or
/// without the default, or the bare new name. A retained range always comes
/// from the parser over this signature's probe, so `unwrap_or` is a guard
/// against a malformed range, not an expected path.
fn emitted_text<'a>(signature: &'a HeaderSignature, parameter: &EmittedParam<'a>) -> &'a str {
    let Some(retained) = parameter.retained else {
        return parameter.name;
    };
    let range = if parameter.has_default {
        &retained.full
    } else {
        &retained.without_default
    };
    signature.text(range).unwrap_or(parameter.name)
}

/// Rebuild an app-cell header with `params` as its bound names, keeping
/// everything an edit must not lose: the decorator lines (including
/// `@app.cell(...)` arguments), the `async` keyword, the def name, the return
/// annotation, each retained parameter's annotation and default verbatim, and
/// each retained parameter's kind with its marker: positional-only (`/`),
/// positional-or-keyword, keyword-only (`*`), `*args`, `**kwargs`.
///
/// New names join bare, and dropped names disappear. A new name joins the
/// keyword-only section when it sorts after the first emitted keyword-side
/// parameter, so names on each side of the marker stay sorted, the order
/// check.rs compares against; otherwise it stays positional. A signature
/// whose retained kinds interleave sorted names across sections keeps the
/// kind order Python requires, and check.rs may report the ordering
/// difference. A variadic parameter no cell references is dropped like any
/// other unreferenced parameter.
///
/// When the names differ, the list is re-emitted as a canonical
/// comma-separated list: comments, trailing commas and the multi-line layout
/// between parameters are dropped; a retained parameter's own text, including
/// a multi-line default, is kept verbatim.
/// `canonicalize_edited_cells` skips this function when the name multiset is
/// unchanged, so that trivia survives a body-only edit.
///
/// Python rejects a positional parameter without a default that follows one
/// with a default, and emitting the sections in kind order can produce exactly
/// that, so the rule is applied over the emitted list: every positional
/// parameter before the last bare one in the combined positional section
/// (positional-only, then positional-or-keyword) is emitted without its
/// default and with its annotation kept. A file that compiles beats a verbatim
/// default. Keyword-only parameters may follow a defaulted one legally, and a
/// variadic parameter is never positional, so neither loses a default to
/// ordering.
///
/// The rebuilt header is parsed (`header` plus a throwaway `pass` body) before
/// it is returned, so a shape the file could not be re-opened with is never
/// written. The fallback when the preserved text does not reassemble is the
/// same names and markers emitted bare, which is always valid Python and loses
/// only annotations and defaults; when even that fails, the original header is
/// kept (it parsed by the guard above). tpmcp therefore never writes a header
/// it cannot re-open.
///
/// An input header that does not parse is kept verbatim: rewriting it from
/// scratch would silently drop decorators, `async` or annotations, and the
/// next `notebook_check` surfaces any signature drift instead.
fn rebuild_header(header: &str, params: &[&str]) -> String {
    let Some(signature) = HeaderSignature::parse(header) else {
        return header.to_string();
    };
    let (start, end) = (signature.range.start, signature.range.end);
    // The probe only appends after the header; a parameter range outside it
    // means the header is not the shape this function understands.
    if start > end || end > header.len() {
        return header.to_string();
    }
    let retained = |name: &str| {
        signature
            .params
            .iter()
            .find(|parameter| parameter.name == name)
    };
    // A new name joins the keyword-only section when it sorts after the first
    // emitted keyword-side parameter (`*args` or the first keyword-only
    // parameter): the marker sits there, and putting the name after it keeps
    // the two sides sorted. A name sorting before it stays positional and is
    // emitted ahead of the marker.
    let keyword_threshold = params
        .iter()
        .copied()
        .filter_map(&retained)
        .find(|parameter| matches!(parameter.kind, ParamKind::VarArgs | ParamKind::KeywordOnly))
        .map(|parameter| parameter.name.as_str());

    let mut emitted: Vec<EmittedParam<'_>> = params
        .iter()
        .copied()
        .map(|name| match retained(name) {
            Some(parameter) => EmittedParam {
                name,
                retained: Some(parameter),
                kind: parameter.kind,
                has_default: parameter.has_default,
            },
            None => {
                let kind = match keyword_threshold {
                    Some(threshold) if name > threshold => ParamKind::KeywordOnly,
                    _ => ParamKind::PositionalOrKeyword,
                };
                EmittedParam {
                    name,
                    retained: None,
                    kind,
                    has_default: false,
                }
            }
        })
        .collect();
    // Python rejects a positional parameter without a default that follows
    // one with a default, and the emission order below groups by kind, so the
    // rule is applied over that order, never over the caller's sorted name
    // order. Sorting by `emission_rank` makes the combined positional section
    // (positional-only, then positional-or-keyword) a contiguous prefix whose
    // order is exactly what the list emits; every parameter before the last
    // bare one is emitted without its default and keeps its annotation.
    // Keyword-only parameters may freely follow a defaulted one, and a
    // variadic parameter is not positional, so neither loses a default here.
    emitted.sort_by_key(|parameter| emission_rank(parameter.kind));
    let positional_len = emitted
        .iter()
        .take_while(|parameter| parameter.positional())
        .count();
    if let Some(last_bare) = emitted[..positional_len]
        .iter()
        .rposition(|parameter| !parameter.has_default)
    {
        for parameter in &mut emitted[..last_bare] {
            parameter.has_default = false;
        }
    }

    // Never write a header the file cannot be re-opened with: the preserved
    // text is valid for every signature the parser accepts, but it is kept
    // verbatim, so the assembled header is parsed before it is returned. The
    // fallback is the same names and markers emitted bare, which is always
    // valid Python and loses only annotations and defaults; the original
    // header is the last resort, and it parsed by the guard at the top.
    let list = parameter_list(&emitted, Some(&signature));
    let bare = parameter_list(&emitted, None);
    first_parsing(header, &signature.range, &[list, bare]).unwrap_or_else(|| header.to_string())
}

/// The parameter list text in emission order with its markers: the
/// positional-only section, its `/` marker, the positional-or-keyword
/// parameters, `*args`, a bare `*` opening the keyword-only section when no
/// `*args` does, the keyword-only parameters, and `**kwargs`.
/// `signature: None` emits every name bare (name only), the last-resort shape
/// [`rebuild_header`] falls back to when the preserved text does not
/// reassemble into a parseable header.
fn parameter_list<'a>(
    emitted: &'a [EmittedParam<'a>],
    signature: Option<&'a HeaderSignature>,
) -> Vec<&'a str> {
    let mut list = Vec::with_capacity(emitted.len() + 2);
    for (index, parameter) in emitted.iter().enumerate() {
        let text = match signature {
            Some(signature) => emitted_text(signature, parameter),
            None => parameter.name,
        };
        match parameter.kind {
            ParamKind::PositionalOnly => {
                list.push(text);
                // The `/` marker closes the positional-only section.
                let ends_section = !matches!(
                    emitted.get(index + 1).map(|next| next.kind),
                    Some(ParamKind::PositionalOnly)
                );
                if ends_section {
                    list.push("/");
                }
            }
            ParamKind::KeywordOnly => {
                // A bare `*` introduces the keyword-only section unless
                // `*args` already did.
                let opens_section = index == 0
                    || !matches!(
                        emitted[index - 1].kind,
                        ParamKind::VarArgs | ParamKind::KeywordOnly
                    );
                if opens_section {
                    list.push("*");
                }
                list.push(text);
            }
            ParamKind::PositionalOrKeyword | ParamKind::VarArgs | ParamKind::KwArgs => {
                list.push(text)
            }
        }
    }
    list
}

/// Splice a parameter list into a header: the text before the parameter list,
/// the list in parentheses, and the text after it (the return annotation).
fn assemble(header: &str, range: &Range<usize>, list: &[&str]) -> String {
    let mut rebuilt = String::with_capacity(header.len() + list.len() * 2);
    rebuilt.push_str(&header[..range.start]);
    rebuilt.push('(');
    rebuilt.push_str(&list.join(", "));
    rebuilt.push(')');
    rebuilt.push_str(&header[range.end..]);
    rebuilt
}

/// The first candidate assembly the parser accepts, or `None` when none does.
/// Every header [`rebuild_header`] returns passes through here, so a header
/// the file cannot be re-opened with is never written.
fn first_parsing(header: &str, range: &Range<usize>, lists: &[Vec<&str>]) -> Option<String> {
    lists
        .iter()
        .map(|list| assemble(header, range, list))
        .find(|candidate| HeaderSignature::parse(candidate).is_some())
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

#[cfg(test)]
mod tests {
    use super::{first_parsing, rebuild_header};
    use crate::notebook::marimo::check::header::{HeaderSignature, parse_params};
    use tpmcp_test_support::Must;

    /// A header the parser rejects is kept byte-for-byte: a from-scratch
    /// rewrite would silently drop decorators, `async` or annotations, and
    /// `notebook_check` reports any resulting signature drift instead.
    #[test]
    fn unparseable_header_is_kept_verbatim() {
        let broken = "@trace\ndef _(*):\n";
        assert_eq!(rebuild_header(broken, &["a"]), broken);
        let no_def = "@app.cell\n";
        assert_eq!(rebuild_header(no_def, &["a"]), no_def);
    }

    /// The reviewer's regression: `def _(z=1, /)` plus a body that references
    /// the new name `b` used to emit `def _(z=1, /, b)`, because the
    /// default-dropping loop ran over the sorted name order instead of the
    /// emission order. Python rejects a bare positional after a default, so
    /// marimo loaded the cell as unparsable. The rule now runs over the
    /// emitted list: the combined positional section (positional-only, then
    /// positional-or-keyword) drops every default before its last bare
    /// parameter, while keyword-only defaults survive.
    #[test]
    fn positional_defaults_drop_in_emission_order() {
        let cases: [(&str, &[&str], &str); 10] = [
            (
                "@app.cell\ndef _(z=1, /):\n",
                &["b", "z"],
                "@app.cell\ndef _(z, /, b):\n",
            ),
            (
                "@app.cell\ndef _(a=1, /):\n",
                &["A", "a"],
                "@app.cell\ndef _(a, /, A):\n",
            ),
            (
                "@app.cell\ndef _(a=1, /, b=1):\n",
                &["A", "a", "b"],
                "@app.cell\ndef _(a, /, A, b=1):\n",
            ),
            (
                "@app.cell\ndef _(z=1, /, a=2):\n",
                &["A", "a", "z"],
                "@app.cell\ndef _(z, /, A, a=2):\n",
            ),
            (
                "@app.cell\ndef _(b, /, a=1):\n",
                &["a", "b", "z"],
                "@app.cell\ndef _(b, /, a, z):\n",
            ),
            (
                "@app.cell\ndef _(a=1, /, *args):\n",
                &["A", "B", "Z", "a", "args"],
                "@app.cell\ndef _(a, /, A, B, Z, *args):\n",
            ),
            (
                "@app.cell\ndef _(a=1, /, **kwargs):\n",
                &["A", "a", "kwargs"],
                "@app.cell\ndef _(a, /, A, **kwargs):\n",
            ),
            (
                "@app.cell\ndef _(*, a: int = 1):\n",
                &["a", "extra"],
                "@app.cell\ndef _(*, a: int = 1, extra):\n",
            ),
            (
                "@app.cell\ndef _(a=1, *, b=2):\n",
                &["A", "a", "b"],
                "@app.cell\ndef _(A, a=1, *, b=2):\n",
            ),
            (
                "@app.cell\ndef _(a=1, b=2):\n",
                &["a", "b", "z"],
                "@app.cell\ndef _(a, b, z):\n",
            ),
        ];
        for (header, params, expected) in cases {
            let rebuilt = rebuild_header(header, params);
            assert_eq!(rebuilt, expected, "header {header:?} with {params:?}");
            assert!(
                HeaderSignature::parse(&rebuilt).is_some(),
                "unparseable rebuild {rebuilt:?}"
            );
        }
    }

    /// Every header the rebuild produces parses, whatever the retained kinds
    /// and the name set: the guarantee is that tpmcp never writes a header it
    /// cannot re-open. `params` is sorted like the graph summary hands it
    /// over, so the new positional names cover the upstream-shifted
    /// (uppercase) and downstream cases.
    #[test]
    fn every_rebuilt_header_parses() {
        let headers = [
            "@app.cell\ndef _():\n",
            "@app.cell\ndef _(a):\n",
            "@app.cell\ndef _(a=1):\n",
            "@app.cell\ndef _(a, /):\n",
            "@app.cell\ndef _(a=1, /):\n",
            "@app.cell\ndef _(b, /, a=1):\n",
            "@app.cell\ndef _(a=1, /, b=2):\n",
            "@app.cell\ndef _(a=1, /, *args):\n",
            "@app.cell\ndef _(a=1, /, **kwargs):\n",
            "@app.cell\ndef _(a, /, b, *args, c=1, **kwargs):\n",
            "@app.cell\ndef _(*args):\n",
            "@app.cell\ndef _(*args, a=1):\n",
            "@app.cell\ndef _(*, a):\n",
            "@app.cell\ndef _(*, a=1):\n",
            "@app.cell\ndef _(*, a: int = 1, b):\n",
            "@app.cell\ndef _(a=1, *, b=2):\n",
            "@app.cell\nasync def _(a=1, /, b=2) -> None:\n",
        ];
        let name_sets: [&[&str]; 7] = [
            &[],
            &["a"],
            &["A"],
            &["A", "B", "Z"],
            &["a", "b"],
            &["A", "a", "b", "args", "kwargs"],
            &["A", "B", "Z", "args", "kwargs", "extra"],
        ];
        for header in headers {
            for names in name_sets {
                let mut params: Vec<&str> = names.to_vec();
                params.sort_unstable();
                let rebuilt = rebuild_header(header, &params);
                assert!(
                    HeaderSignature::parse(&rebuilt).is_some(),
                    "header {header:?} with {params:?} rebuilt to unparseable {rebuilt:?}"
                );
                let mut bound = parse_params(&rebuilt);
                bound.sort_unstable();
                assert_eq!(bound, params, "rebuilt {rebuilt:?}");
            }
        }
    }

    /// The safety net itself: a candidate list that does not assemble into a
    /// parseable header is skipped, and the caller is told when none does, so
    /// [`rebuild_header`] can keep the original header instead of writing a
    /// shape the file cannot be re-opened with.
    #[test]
    fn an_unparseable_candidate_falls_back_to_the_next_shape() {
        let header = "@app.cell\ndef _(x):\n";
        let range = HeaderSignature::parse(header).must().range.clone();
        let rebuilt = first_parsing(header, &range, &[vec!["a=1", "b"], vec!["a", "b"]]).must();
        assert_eq!(rebuilt, "@app.cell\ndef _(a, b):\n");
        assert_eq!(
            first_parsing(header, &range, &[vec!["a=1", "b"]]),
            None,
            "a header no candidate can repair must report None"
        );
    }
}
