//! The markdown cell shape and header surgery: the `mo.md(...)` wrapper check,
//! the raw-Markdown normalization, and `hide_code` add/remove for `set_type`.

use ruff_python_ast::{Expr, Stmt};
use ruff_python_parser::parse_module;

use super::super::{CellMeta, Kind, MarimoNotebook, MdInfo, parse::guarded_drop, parse::markdown};
use super::cells::marimo_cell;
use crate::error::Error;
use crate::notebook::Cell;

impl MarimoNotebook {
    /// A new markdown cell: `@app.cell(hide_code=True)` wrapping the content
    /// in `mo.md(r""")`, with `mo` as a parameter unless setup provides it.
    /// `name` preserves a restored cell's `def name(...)` signature; a fresh
    /// cell passes `None`. The source is stored as given: callers that accept
    /// a new body normalize through [`normalize_markdown_source`] first, while
    /// edits, duplicates and restores must preserve the existing text.
    pub(in crate::notebook::marimo) fn new_markdown_cell(
        &self,
        source: &str,
        name: Option<&str>,
    ) -> (Cell, CellMeta) {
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
                // marimo 0.26.0 strips the bare return from a markdown
                // cell (no defs, no trailing newline in the call).
                return_suffix: Some(String::new()),
                md: Some(MdInfo {
                    tag: "r".to_string(),
                    comments: String::new(),
                }),
                edited: true,
            },
        )
    }
}

/// A markdown cell stores raw Markdown. A caller that pastes a whole
/// `mo.md(...)` wrapper means the text inside it; a constant call is unwrapped
/// so the file never renders the wrapper literally. An interpolated call
/// cannot become a static markdown cell, so it is refused with the route that
/// works: a code cell whose source is `mo.md(f"...")`.
pub(in crate::notebook::marimo) fn normalize_markdown_source(
    source: &str,
) -> Result<String, Error> {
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

/// Rebuild a header for a markdown cell: ensure `hide_code=True` on the
/// decorator and set the signature to the markdown cell's only reference
/// (`mo`), unless the setup cell provides it.
pub(in crate::notebook::marimo) fn to_markdown_header(header: &str, needs_mo: bool) -> String {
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
pub(in crate::notebook::marimo) fn strip_hide_code(header: &str) -> String {
    header
        .lines()
        .map(strip_hide_code_from_line)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
