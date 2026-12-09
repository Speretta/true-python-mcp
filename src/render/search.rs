//! The `notebook_search` view: finding cells by content or by failure,
//! rendered as a match view (only the matching cells with their evidence)
//! instead of full bodies.
//!
//! The evidence is where the match is: `source:N` line numbers (as
//! `cell_set_source` ranges use) or `output N` positions. A failed cell
//! carries the identity of its stored error output (ename/evalue) plus a
//! capped traceback — the answer to "which cells dropped and why".

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::notebook::OutputView;
use crate::notebook::{AnyNotebook, Cell, Notebook};

use super::inline_value;

/// Maximum matching cells rendered in one response; the rest are reported
/// as a count with a steering line (page or narrow the query).
const MATCH_CELL_CAP: usize = 100;

/// Maximum bytes of one matching line rendered; truncation backs off to a
/// char boundary, so multibyte lines can end slightly earlier.
const MATCH_LINE_BYTES: usize = 120;

/// Maximum traceback lines rendered per failed cell.
const TRACEBACK_LINES: usize = 20;

/// One evidence line: where it matched and the (trimmed, capped) text.
pub struct Hit {
    /// `source:12` or `output 1:7` — the location of the match.
    pub at: String,
    pub text: String,
}

/// One matching cell: its position, its stable reference (Jupyter id or
/// marimo name) when it has one, the evidence lines, and for failed cells
/// the error identity.
pub struct CellHits {
    pub index: usize,
    pub id: Option<String>,
    pub cell_type: String,
    /// marimo block label (`setup`, `broken`, ...) when not a plain cell.
    pub kind: Option<String>,
    pub hits: Vec<Hit>,
    /// `(ename, evalue, capped traceback)` for cells with error outputs.
    pub error: Option<(String, String, Vec<String>)>,
}

/// The result of one search: the rendered page of hits plus the totals the
/// response reports so the caller can page or narrow.
pub struct Search {
    pub query: Option<String>,
    /// What was searched: "source", "output" or "both".
    pub scope: &'static str,
    pub only_failed: bool,
    /// The one cell this search was restricted to, when `cell` was given.
    pub cell: Option<usize>,
    pub hits: Vec<CellHits>,
    /// Total matching cells in the notebook (before paging).
    pub matched_cells: usize,
    /// Total evidence lines in the notebook (before paging).
    pub matched_lines: usize,
    /// Total cells with a stored error output, regardless of the query.
    pub failed_cells: usize,
    /// Failed cells matching the query before `cell`/`cell_type` filters.
    pub failed_matches: usize,
    /// Matching cells left after this page (window plus cap).
    pub more: usize,
    /// An honest note about what the search could not look at (marimo files
    /// store no outputs, for example). Never silent about a missing half.
    pub note: Option<String>,
}

/// The parameters of one search, resolved from the tool arguments.
pub struct SearchSpec {
    pub query: Option<String>,
    pub sources: bool,
    pub outputs: bool,
    pub only_failed: bool,
    pub cell: Option<usize>,
    pub cell_type: Option<String>,
}

/// Find every cell matching `spec`, then page through the MATCH LIST (not
/// the notebook) with `start`/`limit`.
pub fn search(
    cells: &[Cell],
    spec: &SearchSpec,
    start: Option<usize>,
    limit: Option<usize>,
) -> Search {
    let needle = spec.query.as_ref().map(|query| query.to_lowercase());
    let failed_cells = cells.iter().filter(|cell| has_failed_output(cell)).count();
    let mut matched = Vec::new();
    let mut matched_lines = 0;
    let mut failed_matches = 0;
    for (index, cell) in cells.iter().enumerate() {
        let failed = failed_cell(cell);
        let mut hits = Vec::new();
        if let Some(needle) = &needle {
            if spec.sources {
                let source = cell.source_text();
                let lower = source.to_lowercase();
                let lower_lines = crate::fs::logical_lines(&lower);
                for (number, line) in crate::fs::logical_lines(&source).iter().enumerate() {
                    if lower_lines[number].contains(needle) {
                        hits.push(Hit {
                            at: format!("source:{}", number + 1),
                            text: cap_line(line),
                        });
                    }
                }
            }
            if spec.outputs {
                for (position, output) in cell.outputs().iter().enumerate() {
                    let text = OutputView::new(output).search_text();
                    for (number, line) in crate::fs::logical_lines(&text).iter().enumerate() {
                        if line.to_lowercase().contains(needle) {
                            hits.push(Hit {
                                at: format!("output {position}:{}", number + 1),
                                text: cap_line(line),
                            });
                        }
                    }
                }
            }
        }
        // The note must distinguish "no failed cell matches" from "the
        // filter hid a failed match", so count before applying filters.
        if failed.is_some() && !hits.is_empty() {
            failed_matches += 1;
        }
        if spec.cell.is_some_and(|wanted| wanted != index) {
            continue;
        }
        if let Some(wanted) = &spec.cell_type
            && cell.cell_type != *wanted
        {
            continue;
        }
        if spec.only_failed && failed.is_none() {
            continue;
        }
        let error = spec.only_failed.then_some(failed).flatten();
        let is_hit = if needle.is_some() {
            !hits.is_empty()
        } else if spec.only_failed {
            error.is_some()
        } else {
            // With no query and no only_failed, the only meaningful search
            // is one restricted to a cell: return it as the identity hit so
            // an agent can locate it by id or name.
            spec.cell == Some(index)
        };
        if !is_hit {
            continue;
        }
        matched_lines += hits.len();
        matched.push(CellHits {
            index,
            id: cell.stable_ref().map(str::to_string),
            cell_type: cell.cell_type.clone(),
            kind: cell.block_label().map(str::to_string),
            hits,
            error,
        });
    }
    let matched_cells = matched.len();
    let start = start.unwrap_or(0).min(matched_cells);
    let end = match limit {
        Some(limit) => start.saturating_add(limit).min(matched_cells),
        None => matched_cells,
    };
    let end = end.min(start.saturating_add(MATCH_CELL_CAP));
    let more = matched_cells - end;
    Search {
        query: spec.query.clone(),
        scope: match (spec.sources, spec.outputs) {
            (true, true) => "both",
            (false, true) => "output",
            _ => "source",
        },
        only_failed: spec.only_failed,
        cell: spec.cell,
        hits: matched.into_iter().skip(start).take(end - start).collect(),
        matched_cells,
        matched_lines,
        failed_cells,
        failed_matches,
        more,
        note: None,
    }
}

/// Whether `cell` stores at least one error output.
fn has_failed_output(cell: &Cell) -> bool {
    cell.outputs()
        .iter()
        .any(|output| OutputView::new(output).error_identity().is_some())
}

/// The stored error identity of `cell`, if it failed when it ran: the first
/// error output's ename/evalue and a capped traceback.
fn failed_cell(cell: &Cell) -> Option<(String, String, Vec<String>)> {
    for output in cell.outputs() {
        let view = OutputView::new(output);
        if let Some((name, value)) = view.error_identity() {
            let traceback: Vec<String> = crate::fs::logical_lines(&view.search_text())
                .iter()
                .skip(1) // the "ename: evalue" line the text starts with
                .take(TRACEBACK_LINES)
                .map(|line| line.to_string())
                .collect();
            return Some((name, value, traceback));
        }
    }
    None
}

fn cap_line(line: &str) -> String {
    let text = line.trim();
    text[..text.floor_char_boundary(MATCH_LINE_BYTES)].to_string()
}

/// The search view as markdown: the notebook header, the query totals, then
/// only the matching cells with their evidence.
pub fn search_markdown(
    path: &str,
    revision: &str,
    notebook: &AnyNotebook,
    search: &Search,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "notebook: {path}");
    if let Some((index, title)) = super::view::document_title(notebook.cells()) {
        let _ = writeln!(out, "title: {} (cell {index})", inline_value(&title));
    }
    let _ = write!(
        out,
        "revision: {revision}\ncells: {} ({}) · {}\n",
        notebook.cells().len(),
        super::view::cell_type_census(notebook.cells()),
        notebook.format_label()
    );
    match (&search.query, search.only_failed) {
        (Some(query), true) => {
            let _ = writeln!(
                out,
                "search: {query:?} in {} of failed cells — {} cell(s), {} line(s)",
                search.scope, search.matched_cells, search.matched_lines
            );
        }
        (Some(query), false) => {
            let _ = writeln!(
                out,
                "search: {query:?} in {} — {} cell(s), {} line(s)",
                search.scope, search.matched_cells, search.matched_lines
            );
        }
        (None, true) => {
            let _ = writeln!(
                out,
                "failed cells: {} (stored error outputs)",
                search.failed_cells
            );
        }
        (None, false) => match search.cell {
            Some(cell) if search.hits.iter().any(|hit| hit.index == cell) => {
                let _ = writeln!(
                    out,
                    "cell: {cell} (0-based; identity hit, no content filter)"
                );
            }
            Some(_) => {}
            None => out.push_str("search: all cells\n"),
        },
    }
    if search.query.is_some() && search.failed_cells > 0 {
        let _ = writeln!(
            out,
            "failed cells: {} (stored error outputs)",
            search.failed_cells
        );
    }
    if search.only_failed
        && search.query.is_some()
        && search.failed_cells > 0
        && search.matched_cells < search.failed_cells
    {
        if search.failed_matches > 0 {
            let _ = writeln!(
                out,
                "note: {} failed cell(s) match the query; {} in the filtered view",
                search.failed_matches, search.matched_cells
            );
        } else {
            let _ = writeln!(
                out,
                "note: {} failed cell(s) exist; 0 match the query",
                search.failed_cells
            );
        }
    }
    if let Some(note) = &search.note {
        let _ = writeln!(out, "note: {note}");
    }
    if search.hits.is_empty() {
        // An empty PAGE is not "no matches": say which one it is.
        if search.matched_cells == 0 {
            out.push_str("\n(no cells match)\n");
        } else {
            let _ = writeln!(
                out,
                "\n(this page is empty: {} matching cell(s) in total; page with start/limit)",
                search.matched_cells
            );
        }
        return out;
    }
    for hit in &search.hits {
        out.push('\n');
        let _ = write!(out, "### [{}] {}", hit.index, hit.cell_type);
        if let Some(kind) = &hit.kind {
            let _ = write!(out, " ({kind})");
        }
        if let Some(id) = &hit.id {
            let _ = write!(out, " · id {id}");
        }
        if let Some((name, value, traceback)) = &hit.error {
            let _ = write!(out, "\nerror: {name}: {value}");
            for line in traceback {
                let _ = write!(out, "\n  {line}");
            }
        }
        for evidence in &hit.hits {
            let _ = write!(out, "\n{}: {}", evidence.at, evidence.text);
        }
        out.push('\n');
    }
    if search.more > 0 {
        let _ = write!(
            out,
            "\n({} more matching cell(s); page with start/limit or narrow the query)\n",
            search.more
        );
    }
    out
}

/// The search view as JSON.
pub fn search_json(path: &str, revision: &str, notebook: &AnyNotebook, search: &Search) -> Value {
    let hits: Vec<Value> = search
        .hits
        .iter()
        .map(|hit| {
            let mut value = json!({
                "index": hit.index,
                "cell_type": hit.cell_type,
                "kind": hit.kind,
                "id": hit.id,
                "matches": hit.hits.iter()
                    .map(|evidence| json!({"at": evidence.at, "text": evidence.text}))
                    .collect::<Vec<_>>(),
            });
            if let Some((name, value_text, traceback)) = &hit.error {
                value["error"] = json!({
                    "ename": name,
                    "evalue": value_text,
                    "traceback": traceback,
                });
            }
            value
        })
        .collect();
    let mut value = json!({
        "path": path,
        "revision": revision,
        "format": notebook.format_label(),
        "cell_count": notebook.cells().len(),
        "query": search.query,
        "search_scope": search.scope,
        "only_failed": search.only_failed,
        "cell": search.cell,
        "matched_cells": search.matched_cells,
        "matched_lines": search.matched_lines,
        "failed_cells": search.failed_cells,
        "failed_matches": search.failed_matches,
        "more": search.more,
        "note": search.note,
        "hits": hits,
    });
    if let Some((index, title)) = super::view::document_title(notebook.cells()) {
        value["title"] = json!(title);
        value["title_cell"] = json!(index);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notebook::Format;

    /// A Jupyter notebook whose cells are the given `(cell_type, source)`
    /// pairs, in order.
    fn build_notebook(cells: &[(&str, &str)]) -> AnyNotebook {
        let mut notebook = crate::notebook::create(Format::Jupyter);
        for (cell_type, source) in cells {
            let index = notebook.cells().len();
            let inserted = notebook.insert(index, cell_type, source);
            assert!(inserted.is_ok(), "insert failed: {inserted:?}");
        }
        notebook
    }

    fn source_search(notebook: &AnyNotebook, query: &str) -> String {
        let spec = SearchSpec {
            query: Some(query.to_string()),
            sources: true,
            outputs: false,
            only_failed: false,
            cell: None,
            cell_type: None,
        };
        let result = search(notebook.cells(), &spec, None, None);
        search_markdown("review.ipynb", "b3:0123456789abcdef", notebook, &result)
    }

    /// The search view carries the same `title:` line as the read view.
    #[test]
    fn search_markdown_header_names_title_cell() {
        let notebook = build_notebook(&[
            ("markdown", "# Churn regression baseline\nBody\n"),
            ("code", "needle = 1\n"),
        ]);
        let markdown = source_search(&notebook, "needle");
        assert!(
            markdown.starts_with(
                "notebook: review.ipynb\ntitle: Churn regression baseline (cell 0)\nrevision: b3:0123456789abcdef\n"
            ),
            "{markdown}"
        );
        assert!(markdown.contains("### [1] code"), "{markdown}");
    }

    /// No title means no line, and the revision/cells header is unchanged.
    #[test]
    fn search_markdown_omits_missing_title() {
        let notebook = build_notebook(&[("code", "needle = 1\n")]);
        let markdown = source_search(&notebook, "needle");
        assert!(
            markdown.starts_with("notebook: review.ipynb\nrevision: b3:0123456789abcdef\n"),
            "{markdown}"
        );
        assert!(!markdown.contains("\ntitle: "), "{markdown}");
    }

    /// The JSON view carries the same title facts, and omits both keys when
    /// there is no title.
    #[test]
    fn search_json_adds_title_only_when_present() {
        let notebook = build_notebook(&[
            ("markdown", "# Churn regression baseline\nBody\n"),
            ("code", "needle = 1\n"),
        ]);
        let spec = SearchSpec {
            query: Some("needle".to_string()),
            sources: true,
            outputs: false,
            only_failed: false,
            cell: None,
            cell_type: None,
        };
        let result = search(notebook.cells(), &spec, None, None);
        let value = search_json("review.ipynb", "b3:0123456789abcdef", &notebook, &result);
        assert_eq!(value["title"], "Churn regression baseline");
        assert_eq!(value["title_cell"], 0);

        let notebook = build_notebook(&[("code", "needle = 1\n")]);
        let result = search(notebook.cells(), &spec, None, None);
        let value = search_json("review.ipynb", "b3:0123456789abcdef", &notebook, &result);
        assert!(value.get("title").is_none(), "{value}");
        assert!(value.get("title_cell").is_none(), "{value}");
    }
}
