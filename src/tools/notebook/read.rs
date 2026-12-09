//! The `notebook_read` pipeline: the query and validation phases and the
//! view both response formats render from.

use std::path::Path;

use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use super::{DiagnosticsLevel, NotebookReadArgs};
use crate::error::Error;
use crate::fs;
use crate::notebook::{self, AnyNotebook, Finding, Notebook};
use crate::render::{self, Detail, Lint, Window, WithOutputs};
use crate::ruff::{self, SafeFixes};
use crate::tools::{Snapshots, respond};

/// How many raw-text lines the fallback view renders by default, matching
/// `py_read`'s rendering cap.
const MAX_FALLBACK_LINES: usize = 2000;

/// The validation attached to a `notebook_read` response: the structural
/// findings plus the lint half.
pub(super) struct Validation {
    findings: Vec<Finding>,
    lint: Lint,
}

/// The validation phase, on the same snapshot the response renders (reads
/// never lock; the reported revision is the one these findings were computed
/// from). `content` moves into ruff for check+lint: no second read, no
/// clone. A ruff failure degrades to [`Lint::Unavailable`]: an optional
/// attachment must never cost the caller the notebook itself.
pub(super) fn run_validation(
    args: &NotebookReadArgs,
    notebook: &AnyNotebook,
    content: String,
    revision: &str,
) -> Option<Validation> {
    let lint = match args.diagnostics {
        DiagnosticsLevel::None => return None,
        DiagnosticsLevel::Check => Lint::NotRequested,
        DiagnosticsLevel::CheckLint => {
            let snapshot = fs::Snapshot {
                content,
                revision: revision.to_string(),
            };
            match ruff::check(&args.path, SafeFixes::ReportOnly, snapshot) {
                Ok(outcome) => Lint::Issues(outcome.diagnostics),
                Err(error) => Lint::Unavailable(error.to_string()),
            }
        }
    };
    Some(Validation {
        findings: notebook.check(),
        lint,
    })
}

/// Everything one `notebook_read` response renders from.
pub(super) struct ReadView<'a> {
    pub(super) path: &'a str,
    pub(super) revision: &'a str,
    pub(super) notebook: &'a AnyNotebook,
    pub(super) detail: Detail,
    pub(super) with_outputs: WithOutputs,
    pub(super) window: Window,
    pub(super) output_limit: Option<usize>,
    pub(super) validation: Option<&'a Validation>,
}

/// The post-parse `notebook_read` pipeline: record the read, then render the
/// requested detail. `detail=diff` resolves its baseline before the current
/// read replaces the last-read snapshot.
pub(super) fn read_response(
    args: &NotebookReadArgs,
    snapshot: fs::Snapshot,
    notebook: AnyNotebook,
    snapshots: Snapshots,
) -> Result<CallToolResult, Error> {
    if args.detail == Detail::Diff {
        if args.start.is_some()
            || args.limit.is_some()
            || !matches!(args.diagnostics, DiagnosticsLevel::None)
        {
            return Err(Error::invalid_input(
                "detail=diff does not page and does not run diagnostics; omit start, limit and \
                 diagnostics",
            ));
        }
        return diff_response(args, &snapshot, &notebook, &snapshots);
    }
    if args.base.is_some() {
        return Err(Error::invalid_input(
            "base applies only to detail=diff; omit it for brief, full or outline",
        ));
    }
    snapshots.record(&args.path, &snapshot);
    let fs::Snapshot { content, revision } = snapshot;
    let path = args.path.display().to_string();
    let validation = run_validation(args, &notebook, content, &revision);
    let view = ReadView {
        path: &path,
        revision: &revision,
        notebook: &notebook,
        detail: args.detail,
        with_outputs: args.with_outputs,
        window: Window::resolve(notebook.cells().len(), args.start, args.limit),
        output_limit: args.output_limit,
        validation: validation.as_ref(),
    };
    Ok(respond(args.format, || view.markdown(), || view.json()))
}

/// `detail=diff`: compare the cached baseline with the bytes just read.
fn diff_response(
    args: &NotebookReadArgs,
    snapshot: &fs::Snapshot,
    notebook: &AnyNotebook,
    snapshots: &Snapshots,
) -> Result<CallToolResult, Error> {
    let base_key = args.base.as_deref().unwrap_or("initial");
    // A revision equal to the bytes just read is a valid baseline even when
    // the path has no cached snapshot yet: the diff is empty by definition.
    if base_key == snapshot.revision {
        snapshots.record(&args.path, snapshot);
        let path = args.path.display().to_string();
        let diff = super::diff::compare(notebook, notebook);
        return Ok(respond(
            args.format,
            || diff.markdown(&path, base_key, &snapshot.revision, &snapshot.revision),
            || diff.json(&path, base_key, &snapshot.revision, &snapshot.revision),
        ));
    }
    let Some(base) = snapshots.resolve(&args.path, base_key) else {
        return Err(Error::invalid_input(format!(
            "detail=diff needs a snapshot of {} recorded in this session, but base \
             {base_key:?} was not found. Read the notebook first with notebook_read: the \
             first read records the initial baseline and the last read records the \
             last-read baseline. Accepted bases: initial, last_read, or the initial or most \
             recent read revision; intermediate revisions are not retained",
            args.path.display()
        )));
    };
    // Resolve first, then record: base=last_read means the state before this
    // read, not the bytes being compared.
    snapshots.record(&args.path, snapshot);
    let base_notebook =
        notebook::open(&base.content).map_err(|message| Error::parse(&args.path, message))?;
    let diff = super::diff::compare(&base_notebook, notebook);
    let path = args.path.display().to_string();
    Ok(respond(
        args.format,
        || diff.markdown(&path, base_key, &base.revision, &snapshot.revision),
        || diff.json(&path, base_key, &base.revision, &snapshot.revision),
    ))
}

impl ReadView<'_> {
    pub(super) fn markdown(&self) -> String {
        let mut out = render::notebook_markdown(
            self.path,
            self.revision,
            self.notebook,
            self.detail,
            self.with_outputs,
            self.window,
            self.output_limit,
        );
        if let Some(validation) = self.validation {
            out.push_str(&render::diagnostics_markdown(
                &validation.findings,
                &validation.lint,
            ));
        }
        out
    }

    pub(super) fn json(&self) -> Value {
        let mut value = render::notebook_json(
            self.path,
            self.revision,
            self.notebook,
            self.detail,
            self.with_outputs,
            self.window,
            self.output_limit,
        );
        if let Some(validation) = self.validation {
            value["findings"] = json!(validation.findings);
            render::diagnostics::lint_json(&validation.lint, &mut value);
        }
        value
    }
}

/// Raw-text fallback for files that are not notebooks. `notebook_read` used
/// to refuse them outright, which left callers without file tools unable to
/// see a rendered `.md` export or the raw JSON of a corrupt `.ipynb`. The
/// text comes back as numbered lines under an explicit `fallback` marker —
/// never as cells, never with validation. `notebook_search` shares it to
/// filter lines; `notebook_read` only pages them.
///
/// Why the fallback renders: `notebook_read` pages raw lines and rejects
/// `query`; `notebook_search` filters them. The note must describe only the
/// path that is actually running.
pub(super) enum FallbackFilter<'a> {
    Read,
    Search(Option<&'a str>),
}

/// In fallback mode `start`/`limit` page through lines (there are no cells).
/// `notebook_search` shares the renderer and filters the lines; `notebook_read`
/// never does, so the note must not advertise a parameter the read tool
/// rejects.
pub(super) fn fallback(
    path: &Path,
    snapshot: &fs::Snapshot,
    reason: &str,
    filter: FallbackFilter<'_>,
    start: Option<usize>,
    limit: Option<usize>,
    format: crate::render::Format,
) -> Result<CallToolResult, Error> {
    let (query, search) = match filter {
        FallbackFilter::Read => (None, false),
        FallbackFilter::Search(query) => (query, true),
    };
    if let Some(query) = query
        && query.trim().is_empty()
    {
        return Err(Error::invalid_input("query must not be empty"));
    }
    let lines: Vec<&str> = fs::logical_lines(&snapshot.content);
    let needle = query.map(|query| query.to_lowercase());
    let matched: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| match &needle {
            Some(needle) => line.to_lowercase().contains(needle),
            None => true,
        })
        .map(|(index, line)| (index + 1, *line))
        .collect();
    let start = start.unwrap_or(0).min(matched.len());
    let end = limit
        .map_or(start + MAX_FALLBACK_LINES, |limit| start + limit)
        .min(matched.len());
    let shown = &matched[start..end];
    let truncated = end < matched.len();
    let first = shown.first().map_or(0, |(number, _)| *number);
    let last = shown.last().map_or(0, |(number, _)| *number);
    let note = if search {
        "raw text, not notebook cells: detail/with_outputs and diagnostics do not apply; \
         start/limit page through matching lines (case-insensitive substring; only_failed \
         does not apply to raw text)"
    } else {
        "raw text, not notebook cells: detail/with_outputs and diagnostics do not apply; \
         start/limit page through lines"
    }
    .to_string();
    Ok(respond(
        format,
        || {
            let mut out = format!(
                "notebook read: {}\nrevision: {}\nfallback: raw text, not a notebook ({reason})\nnote: {note}\n",
                path.display(),
                snapshot.revision
            );
            match query {
                Some(query) => out.push_str(&format!(
                    "lines {first}-{last} of {} matching {query:?} ({} matches)\n",
                    lines.len(),
                    matched.len()
                )),
                None => out.push_str(&format!("lines {first}-{last} of {}\n", lines.len())),
            }
            if truncated {
                out.push_str("note: more lines exist; page with start/limit\n");
            }
            out.push('\n');
            let width = last.to_string().len().max(1);
            for (number, text) in shown {
                out.push_str(&format!("{number:width$}: {text}\n"));
            }
            out
        },
        || {
            json!({
                "ok": true,
                "fallback": true,
                "path": path.display().to_string(),
                "revision": snapshot.revision,
                "reason": reason,
                "note": note,
                "total_lines": lines.len(),
                "matched_lines": matched.len(),
                "query": query,
                "line_start": first,
                "line_end": last,
                "truncated": truncated,
                "lines": shown
                    .iter()
                    .map(|(number, text)| json!({"line": number, "text": text}))
                    .collect::<Vec<_>>(),
            })
        },
    ))
}
