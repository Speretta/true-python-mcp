//! The app-cell signature rebuild: parameter kinds, retained text, default
//! dropping over the emission order, and the parse-back guard that keeps a
//! header tpmcp cannot re-open out of the file.

use std::ops::Range;

use super::super::check::header::{HeaderParam, HeaderSignature, ParamKind};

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
pub(super) fn rebuild_header(header: &str, params: &[&str]) -> String {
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

#[cfg(test)]
mod tests;
