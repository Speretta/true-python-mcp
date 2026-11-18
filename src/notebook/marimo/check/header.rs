//! Header parsing helpers shared by the graph analysis: `return` tuples,
//! signature parameters and cell labels.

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

/// Parameter names of a `def _(a, b: int):` signature line. A parameter is
/// `name`, optionally followed by `: annotation` and `= default`; the name
/// ends at the first marker, so an unannotated default does not leak into the
/// comparison against marimo's generated signature.
pub(crate) fn parse_params(header: &str) -> Vec<String> {
    let Some(line) = header.lines().find(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("def ") || trimmed.starts_with("async def ")
    }) else {
        return Vec::new();
    };
    let Some(open) = line.find('(') else {
        return Vec::new();
    };
    let Some(close) = line.rfind(')') else {
        return Vec::new();
    };
    if close <= open {
        return Vec::new();
    }
    split_top_level(&line[open + 1..close])
        .into_iter()
        .map(|part| {
            part.split(':')
                .next()
                .unwrap_or("")
                .split('=')
                .next()
                .unwrap_or("")
                .trim()
        })
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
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
