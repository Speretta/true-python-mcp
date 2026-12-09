//! Analysis tools: `ruff_check` (lint, optionally fixing) and `ruff_format`.
//!
//! Read-only invocations need no revision. Mutating invocations (`fix=true`,
//! or formatting in place) run under the path lock, verify the caller's
//! revision, and return the new revision: same conflict-safety contract as
//! the cell tools.

use std::path::{Path, PathBuf};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{AnyNotebook, Notebook, Severity};
use crate::render::Format;
use crate::ruff::{self, FormatWrite, SafeFixes};
use crate::server::Tpmcp;
use crate::tools::blocking;
use crate::tools::cell::CellRef;
use crate::tools::{
    OneOrMany, OneOrManySchema, Snapshots, deserialize_opt_one_or_many, read_notebook, respond,
    respond_with_core,
};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RuffCheckArgs {
    /// Path to a .py/.pyi file or a .ipynb notebook.
    pub path: PathBuf,
    /// Apply safe automatic fixes in place. Requires `revision`.
    #[serde(default)]
    pub fix: bool,
    /// Current revision; required when fix=true.
    #[serde(default)]
    pub revision: Option<String>,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RuffFormatArgs {
    /// Path to a .py/.pyi file or a .ipynb notebook.
    pub path: PathBuf,
    /// Dry run: report what would change without writing. When false
    /// (default) the file is formatted in place and `revision` is required.
    #[serde(default)]
    pub check: bool,
    /// Current revision; required unless check=true.
    #[serde(default)]
    pub revision: Option<String>,
    /// Format only these Jupyter cells (0-based index or Jupyter id); one item or an array; a single item is treated as one element. Non-code cells are skipped and reported; .py and marimo are refused.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NotebookCheckArgs {
    /// Path to the notebook (.ipynb or marimo .py).
    pub path: PathBuf,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[tool_router(router = analysis_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Ruff Check",
        description = "Lint a .py/.pyi file or .ipynb notebook with ruff (nearest project \
                       ruff/pyproject config, then the global user config). Notebook \
                       diagnostics carry a 0-based cell index and a cell-relative line. \
                       Responses report the revision; pass fix=true with it to apply safe \
                       fixes in place. Example: {\"path\": \"main.py\"}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn ruff_check(
        &self,
        Parameters(args): Parameters<RuffCheckArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            let outcome = if args.fix {
                let revision = args.revision.ok_or_else(|| {
                    Error::invalid_input("ruff_check with fix=true requires `revision`")
                })?;
                fs::with_file_lock(&args.path, || {
                    // Single read (CPU-F2): verify the caller's revision and lint
                    // the exact same bytes, strictly tighter than verify-then-
                    // reread, since the file cannot change between the two reads.
                    let snapshot = fs::read_verified(&args.path, &revision)?;
                    let current = snapshot.revision.clone();
                    let mut outcome = ruff::check(&args.path, SafeFixes::Apply, snapshot)?;
                    // A mutating call always reports a revision to chain on,
                    // even when the safe fixes changed nothing: the caller
                    // sent one and needs the one that is current now.
                    outcome.new_revision.get_or_insert(current);
                    Ok(outcome)
                })?
            } else {
                // Single read: lint these bytes and report their revision, so a
                // follow-up fix=true call chains onto the snapshot we linted.
                let snapshot = fs::read(&args.path)?;
                let current = snapshot.revision.clone();
                let mut outcome = ruff::check(&args.path, SafeFixes::ReportOnly, snapshot)?;
                outcome.new_revision = Some(current);
                outcome
            };
            Ok(respond_with_core(
                args.format,
                || check_markdown(&args.path, &outcome),
                || check_json(&args.path, &outcome),
                || {
                    json!({
                        "ok": true,
                        "summary": if outcome.changed { "ruff check applied fixes" } else { "ruff check" },
                        "path": args.path.display().to_string(),
                        "revision": &outcome.new_revision,
                    })
                },
            ))
        })
        .await
    }

    #[tool(
        title = "Ruff Format",
        description = "Format a .py/.pyi file or .ipynb notebook with ruff. Formats in place by \
                       default (requires revision, returns the new revision); check=true \
                       returns a diff without writing. Notebook formatting changes only the \
                       reformatted cells; a non-canonical layout normalizes once on the first \
                       write. Pass cells (0-based index or Jupyter id) to format selected code \
                       cells in isolation through the notebook serializer, so each is a \
                       standalone format fixed point; a selected markdown or raw cell is skipped \
                       and reported in skipped_non_code_cells. Example: {\"path\": \"main.py\", \
                       \"check\": true}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn ruff_format(
        &self,
        Parameters(args): Parameters<RuffFormatArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            if let Some(cells) = args.cells {
                return format_selected_cells(
                    &args.path,
                    &cells,
                    args.check,
                    args.revision.as_deref(),
                    args.format,
                );
            }
            // Single read (CPU-F2): read the file once, format those bytes, and
            // report the revision of that same snapshot for read-only outcomes.
            let (outcome, current_revision) = if args.check {
                let snapshot = fs::read(&args.path)?;
                let current = snapshot.revision.clone();
                let outcome = ruff::format_file(&args.path, FormatWrite::DryRun, snapshot)?;
                (outcome, Some(current))
            } else {
                let revision = args.revision.ok_or_else(|| {
                    Error::invalid_input(
                        "ruff_format (in-place) requires `revision`; use check=true for a dry run",
                    )
                })?;
                fs::with_file_lock(&args.path, || {
                    let snapshot = fs::read_verified(&args.path, &revision)?;
                    let current = snapshot.revision.clone();
                    let outcome = ruff::format_file(&args.path, FormatWrite::InPlace, snapshot)?;
                    // An in-place write carries its own new revision; otherwise
                    // report the revision of the bytes we formatted.
                    let current = match &outcome {
                        ruff::FormatOutcome::Written { .. } => None,
                        _ => Some(current),
                    };
                    Ok((outcome, current))
                })?
            };
            let (status, revision) = match &outcome {
                ruff::FormatOutcome::Unchanged => {
                    ("unchanged", current_revision.clone().unwrap_or_default())
                }
                ruff::FormatOutcome::Written { new_revision } => {
                    ("formatted", new_revision.clone())
                }
                ruff::FormatOutcome::WouldReformat { .. } => (
                    "would_reformat",
                    current_revision.clone().unwrap_or_default(),
                ),
            };
            Ok(respond_with_core(
                args.format,
                || format_markdown(&args.path, &outcome, current_revision.as_deref()),
                || format_json(&args.path, &outcome, current_revision.as_deref()),
                || {
                    json!({
                        "ok": true,
                        "summary": format!("ruff format: {status}"),
                        "path": args.path.display().to_string(),
                        "revision": revision,
                    })
                },
            ))
        })
        .await
    }

    #[tool(
        title = "Check Notebook",
        description = "Validate a notebook without writing. Jupyter: nbformat subset (cell \
                       types, ids, metadata, outputs, execution_count) plus conflict markers. \
                       marimo: graph semantics (multiple definitions, cycles, setup root, syntax \
                       errors), duplicate names, undefined mo, and stale return/signature drift. \
                       Returns error/warning/info findings; none means clean. A report-only style \
                       section names each code cell ruff format would change with its diff; a \
                       session section lists cells changed since the first read. Nothing is \
                       written and the revision is unchanged. Use after edits or merges.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn notebook_check(
        &self,
        Parameters(args): Parameters<NotebookCheckArgs>,
    ) -> Result<CallToolResult, Error> {
        let snapshots = self.snapshots();
        blocking(move || {
            let (snapshot, notebook) = read_notebook(&args.path)?;
            let findings = notebook.check();
            let style = style::StyleReport::check(&args.path, &notebook);
            let label = notebook.format_label();
            let session = session_changes(&snapshots, &args.path, &snapshot, &notebook);
            Ok(respond(
                args.format,
                || {
                    let mut out = notebook_check_markdown(
                        &args.path,
                        &label,
                        &snapshot.revision,
                        &findings,
                        &style,
                    );
                    if let Some((base_revision, diff)) = &session {
                        out.push_str(&diff.session_markdown(base_revision, &snapshot.revision));
                    }
                    out
                },
                || {
                    let mut value = json!({
                        "path": args.path.display().to_string(),
                        "format": label,
                        "revision": snapshot.revision,
                        "error_count": count(&findings, Severity::Error),
                        "warning_count": count(&findings, Severity::Warning),
                        "info_count": count(&findings, Severity::Info),
                        "findings": findings,
                        "style": report::style_json(&style),
                    });
                    if let Some((base_revision, diff)) = &session {
                        value["session_changes"] =
                            diff.session_json(base_revision, &snapshot.revision);
                    }
                    value
                },
            ))
        })
        .await
    }
}

mod cell_format;
mod report;
mod style;

use report::count;

use cell_format::format_selected_cells;
use report::{check_json, check_markdown, format_json, format_markdown, notebook_check_markdown};

/// The report-only `notebook_check` section for cells changed since the first
/// read in this session. `None` when the path has no recorded baseline or the
/// bytes still match it.
fn session_changes(
    snapshots: &Snapshots,
    path: &Path,
    snapshot: &fs::Snapshot,
    notebook: &AnyNotebook,
) -> Option<(String, crate::tools::notebook::diff::Diff)> {
    let base = snapshots.initial(path)?;
    if base.revision == snapshot.revision {
        return None;
    }
    let base_notebook = crate::notebook::open(&base.content).ok()?;
    let diff = crate::tools::notebook::diff::compare(&base_notebook, notebook);
    (!diff.is_empty()).then_some((base.revision, diff))
}
