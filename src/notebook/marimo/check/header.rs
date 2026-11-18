//! Header parsing helpers shared by the graph analysis and the signature
//! rebuild: `return` tuples, signature parameters and cell labels.

use std::ops::Range;

use ruff_python_ast::{Parameter, ParameterWithDefault, Stmt};
use ruff_python_parser::parse_module;
use ruff_text_size::{Ranged, TextRange};

use super::super::parse::guarded_drop;
use super::super::scope::CellInfo;

/// A cell prepared for graph analysis.
pub(crate) struct Node {
    pub(crate) info: CellInfo,
    /// Display label used in messages, e.g. "cell 2" or "the setup cell".
    pub(crate) label: String,
}

/// Names bound by a `return (a, b)` / `return x` suffix.
pub(crate) fn parse_return(suffix: &str) -> Vec<String> {
    let rest = suffix.trim();
    let Some(rest) = rest.strip_prefix("return") else {
        return Vec::new();
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return Vec::new();
    }
    split_top_level(rest.trim_matches(|c| c == '(' || c == ')'))
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// One bound parameter of a function header, with the source ranges its text
/// occupies in the parsed probe (`header` plus a throwaway body).
pub(crate) struct HeaderParam {
    pub(crate) name: String,
    pub(crate) kind: ParamKind,
    /// `name: annotation`, without the `= default` tail; for a variadic
    /// parameter, the whole `*name` / `**name` text.
    pub(crate) without_default: Range<usize>,
    /// The parameter exactly as the header wrote it, default and variadic
    /// marker included.
    pub(crate) full: Range<usize>,
    pub(crate) has_default: bool,
}

/// Where a bound name sits in the parameter list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamKind {
    /// Before the `/` marker.
    PositionalOnly,
    /// After `/` (or with none), before `*` / `*args`.
    PositionalOrKeyword,
    /// The `*args` parameter.
    VarArgs,
    /// After `*` / `*args`, before `**kwargs`.
    KeywordOnly,
    /// The `**kwargs` parameter.
    KwArgs,
}

/// The signature of the last top-level `def` in a cell header. A header is
/// decorators plus a `def` line with no body, so it is parsed by appending a
/// throwaway `pass` body; every range below indexes that probe, whose first
/// `header.len()` bytes are the header itself.
pub(crate) struct HeaderSignature {
    probe: String,
    /// The `def` name token, positioned in the header bytes.
    pub(crate) name: Range<usize>,
    /// The `Parameters` node: from the opening `(` through the closing `)`.
    pub(crate) range: Range<usize>,
    /// Parameters in source order. For valid Python, the AST's kind-grouped
    /// order is source order.
    pub(crate) params: Vec<HeaderParam>,
}

impl HeaderSignature {
    /// Parse `header` plus a throwaway body. `None` when the header is not a
    /// function definition the parser accepts; callers keep the header
    /// verbatim in that case.
    pub(crate) fn parse(header: &str) -> Option<Self> {
        let mut probe = String::with_capacity(header.len() + PROBE_BODY.len() + 1);
        probe.push_str(header);
        if !header.ends_with('\n') {
            probe.push('\n');
        }
        probe.push_str(PROBE_BODY);
        let parsed = parse_module(&probe).ok()?;
        let function = match parsed.syntax().body.last() {
            Some(Stmt::FunctionDef(function)) => function,
            _ => {
                guarded_drop(parsed, probe.len());
                return None;
            }
        };
        let parameters = &function.parameters;
        let mut params = Vec::with_capacity(parameters.len());
        for parameter in &parameters.posonlyargs {
            params.push(HeaderParam::from_parameter(
                parameter,
                ParamKind::PositionalOnly,
            ));
        }
        for parameter in &parameters.args {
            params.push(HeaderParam::from_parameter(
                parameter,
                ParamKind::PositionalOrKeyword,
            ));
        }
        if let Some(parameter) = &parameters.vararg {
            params.push(HeaderParam::from_variadic(parameter, ParamKind::VarArgs));
        }
        for parameter in &parameters.kwonlyargs {
            params.push(HeaderParam::from_parameter(
                parameter,
                ParamKind::KeywordOnly,
            ));
        }
        if let Some(parameter) = &parameters.kwarg {
            params.push(HeaderParam::from_variadic(parameter, ParamKind::KwArgs));
        }
        let signature = Self {
            range: to_range(parameters.range),
            name: to_range(function.name.range()),
            params,
            probe,
        };
        guarded_drop(parsed, signature.probe.len());
        Some(signature)
    }

    /// The probe text at `range`, or `None` when the range is out of bounds.
    /// Every range in [`HeaderParam`] comes from the parser over this probe.
    pub(crate) fn text(&self, range: &Range<usize>) -> Option<&str> {
        self.probe.get(range.clone())
    }

    /// Replace only the `def` name of `header`, so the decorator lines (with
    /// their arguments), `async`, the parameter list text and the return
    /// annotation stay byte-identical. `None` when the header does not parse
    /// as a function definition or its name range does not sit in the header
    /// bytes: rewriting such a header would lose text the caller never asked
    /// to change.
    pub(crate) fn rename_def(header: &str, name: &str) -> Option<String> {
        let signature = Self::parse(header)?;
        let range = signature.name;
        if range.start > range.end || range.end > header.len() {
            return None;
        }
        let mut renamed = String::with_capacity(header.len() + name.len());
        renamed.push_str(&header[..range.start]);
        renamed.push_str(name);
        renamed.push_str(&header[range.end..]);
        Some(renamed)
    }
}

impl HeaderParam {
    fn from_parameter(parameter: &ParameterWithDefault, kind: ParamKind) -> Self {
        Self {
            name: parameter.name().to_string(),
            kind,
            without_default: to_range(parameter.parameter.range),
            full: to_range(parameter.range),
            has_default: parameter.default.is_some(),
        }
    }

    fn from_variadic(parameter: &Parameter, kind: ParamKind) -> Self {
        let range = to_range(parameter.range);
        Self {
            name: parameter.name().to_string(),
            kind,
            without_default: range.clone(),
            full: range,
            has_default: false,
        }
    }
}

/// The body appended to a header to make it a parsable module.
const PROBE_BODY: &str = "    pass\n";

fn to_range(range: TextRange) -> Range<usize> {
    range.start().to_usize()..range.end().to_usize()
}

/// Bound parameter names of a `def _(a, b: int = 2):` signature, in source
/// order. Parsed with the ruff parser against the header plus a throwaway
/// body, so a default holding commas (a string, a lambda, a multi-line
/// expression) or a parenthesised return annotation cannot leak into the
/// names, and `*args` / `**kwargs` yield their bound names.
pub(crate) fn parse_params(header: &str) -> Vec<String> {
    HeaderSignature::parse(header)
        .map(|signature| {
            signature
                .params
                .into_iter()
                .map(|parameter| parameter.name)
                .collect()
        })
        .unwrap_or_default()
}

/// Split on commas that are not nested in brackets.
pub(crate) fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

pub(crate) fn cells_list(cells: &[usize]) -> String {
    cells
        .iter()
        .map(|index| index.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
