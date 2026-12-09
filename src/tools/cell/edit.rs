//! `cell_edit` and `cell_set_source`: source replacement on one cell, plus
//! their batch forms (`edits` and `updates`).

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{Cell, Notebook};
use crate::render::{self, Detail, WithOutputs};
use crate::server::Tpmcp;
use crate::tools::{
    BatchMode, blocking, mutation_result, resolve_batch, resolve_text_or_file, with_notebook,
};

use super::edit_single::{EditOutcome, edit_one_cell, single_edit};
use super::format_hint;
use super::request::resolve_index;
use super::{CellEditArgs, CellSetSourceArgs, batch, edit_batch, preview_line, source_batch};

#[tool_router(router = cell_edit_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Edit Cell",
        description = "Replace exact old_string with new_string in one cell. old_string \
                       must be non-empty and unique unless replace_all is set. Returns a unified \
                       diff and the new revision. Address by 0-based index, Jupyter id or marimo \
                       name; \"2\" falls back to an index. Batch: edits applies many edits at the \
                       current revision (never rebases) \
                       with on_error=atomic|prefix|continue (default continue; dry_run=true \
                       writes nothing). Example: {\"cell\": 2, \"old_string\": \"x = 1\", \
                       \"new_string\": \"x = 2\"}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_edit(
        &self,
        Parameters(args): Parameters<CellEditArgs>,
    ) -> Result<CallToolResult, Error> {
        let on_stale = self.on_stale();
        blocking(move || {
            if args.edits.is_some() {
                return run_edit_batch(&args);
            }
            if args.on_error.is_some() || args.dry_run {
                return Err(Error::invalid_input(
                    "on_error and dry_run apply to the batch form (edits); the single form has \
                     one entry and always writes. Omit them, or pass edits",
                ));
            }
            let single = single_edit(&args)?;
            let outcome = fs::with_file_lock(&args.path, || edit_one_cell(&single, on_stale))?;
            let EditOutcome {
                index,
                diff,
                revision,
                base_revision,
                previous_revision,
                rebased,
                already_applied,
                anchor_status,
                format_hint,
            } = outcome;
            let summary = if already_applied {
                format!("cell {index} already contains new_string (0-based); nothing was written")
            } else {
                format!("edited cell {index} (0-based)")
            };
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &revision,
                || {
                    let mut extra = if already_applied {
                        format!(
                            "already applied: cell {index} (0-based) already contains \
                             new_string; the edit was not applied again"
                        )
                    } else if rebased {
                        format!(
                            "rebased: true (base {base_revision}, applied onto \
                             {previous_revision})\n\n```diff\n{diff}```"
                        )
                    } else {
                        format!("```diff\n{diff}```")
                    };
                    if let Some(hint) = &format_hint {
                        extra.push_str("\n\n");
                        extra.push_str(&hint.markdown());
                    }
                    Some(extra)
                },
                || {
                    let mut value = json!({
                        "cell": index,
                        "diff": diff.as_str(),
                        "rebased": rebased,
                        "base_revision": base_revision.as_str(),
                        "previous_revision": previous_revision.as_str(),
                        "already_applied": already_applied,
                        "anchor_status": anchor_status,
                    });
                    if let Some(hint) = &format_hint {
                        value["format_hint"] = hint.json();
                    }
                    value
                },
            ))
        })
        .await
    }

    #[tool(
        title = "Set Cell Source",
        description = "Set one cell's source or a 1-based line range. A range that covers the \
                       entire cell body is a \
                       whole-cell replacement; a partial range is a literal patch. source or \
                       source_file supplies the text; restore_initial restores the first-read \
                       bytes. Batch: updates \
                       replaces many whole cells at the current revision (never rebases) with \
                       on_error=atomic|prefix|continue (default atomic; dry_run=true writes \
                       nothing). Returns the new revision. Address by 0-based index, Jupyter id \
                       or marimo name; \"2\" \
                       falls back to an index. Markdown cells take raw Markdown text: choose \
                       the markdown cell type and pass the text. Do not write `mo.md(...)`; \
                       tpmcp adds the wrapper. For a computed value, use a code cell whose \
                       source is `mo.md(f\"...\")`. Example: {\"cell\": 2, \"source\": \
                       \"# Title\"}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_set_source(
        &self,
        Parameters(args): Parameters<CellSetSourceArgs>,
    ) -> Result<CallToolResult, Error> {
        let snapshots = self.snapshots();
        blocking(move || {
            if let Some(updates) = args.updates.as_deref() {
                return source_batch::run(&args, updates);
            }
            if args.on_error.is_some() || args.dry_run {
                if args.restore_initial {
                    return Err(Error::invalid_input(
                        "on_error and dry_run apply to the batch form (updates); restore_initial \
                         has one entry and always writes. Omit on_error and dry_run",
                    ));
                }
                return Err(Error::invalid_input(
                    "on_error and dry_run apply to the batch form (updates); the single form \
                     has one entry and always writes. Omit them, or pass updates",
                ));
            }
            if args.restore_initial {
                return super::restore_initial::run(&args, &snapshots);
            }
            let cell = args.cell.as_ref().ok_or_else(|| {
                Error::invalid_input(
                    "provide cell, source/source_file and revision (the single form) or updates \
                     (the batch form)",
                )
            })?;
            let incoming = resolve_text_or_file(
                args.source.clone(),
                args.source_file.as_deref(),
                "source",
                "source_file",
            )?;
            let ((index, cell_type, previous, source), new_revision) =
                with_notebook(&args.path, &args.revision, |notebook| {
                    let index = resolve_index(notebook.cells(), cell)?;
                    // The old bytes are part of the answer: a caller replacing
                    // a cell needs to see whether the new source kept the
                    // trailing newline, not just its line count.
                    let previous = notebook.cells()[index].source_text().into_owned();
                    // A range that names every logical line is the whole body:
                    // it is a caller-supplied new body, not a literal patch, so
                    // it takes the same normalization as (None, None). A
                    // partial range keeps the literal patch contract.
                    let current_lines = fs::logical_lines(&previous).len();
                    let (whole_body, updated) = match (args.start_line, args.end_line) {
                        (None, None) => (true, incoming.clone()),
                        (Some(start), Some(end))
                            if start <= end && current_lines > 0 && start == 1
                                && end == current_lines =>
                        {
                            (true, incoming.clone())
                        }
                        (Some(start), Some(end)) => {
                            let updated = fs::replace_line_range(
                                &previous,
                                start,
                                end,
                                &fs::logical_lines(&incoming),
                            )
                            .map_err(|message| {
                                Error::invalid_input(format!("cell {index}: {message}"))
                            })?;
                            (false, updated)
                        }
                        _ => {
                            return Err(Error::invalid_input(
                                "start_line and end_line must be provided together",
                            ));
                        }
                    };
                    if whole_body {
                        notebook.set_new_source(index, &updated)?;
                    } else {
                        notebook.set_source(index, &updated)?;
                    }
                    let cell_type = notebook.cells()[index].cell_type.clone();
                    let stored = notebook.cells()[index].source_text().into_owned();
                    Ok((index, cell_type, previous, stored))
                })?;
            let line_count = fs::logical_lines(&source).len();
            let previous_bytes = previous.len();
            let new_bytes = source.len();
            let trailing_newline_before = previous.ends_with('\n');
            let trailing_newline_after = source.ends_with('\n');
            // The bytes are written exactly as supplied: no newline is ever
            // added or removed, and the answer makes a trailing-newline
            // change explicit.
            let trailing_note = if trailing_newline_before == trailing_newline_after {
                String::new()
            } else if trailing_newline_after {
                "\ntrailing newline: added (the new source ends with a newline, the old one did not)"
                    .to_string()
            } else {
                "\ntrailing newline: removed (the new source does not end with a newline; nothing was added)"
                    .to_string()
            };
            let first_line = preview_line(source.lines().next());
            let last_line = preview_line(source.lines().last());
            // An unchanged source must not carry a format note: no write
            // changed the cell, and the caller already saw the source.
            let changed = previous != source;
            let hint = changed
                .then(|| format_hint::check(&args.path, index, &cell_type, &source))
                .flatten();
            let preview = Cell::from_text(cell_type, &source);
            Ok(mutation_result(
                args.format,
                format!("updated source of cell {index} (0-based)"),
                &args.path,
                &new_revision,
                || {
                    let mut rendered = render::cell_markdown(
                        index,
                        &preview,
                        Detail::Full,
                        WithOutputs::None,
                        None,
                    );
                    rendered.push_str(&format!(
                        "\nbytes: {previous_bytes} -> {new_bytes} ({line_count} line(s))"
                    ));
                    rendered.push_str(&trailing_note);
                    if let Some(hint) = &hint {
                        rendered.push_str("\n\n");
                        rendered.push_str(&hint.markdown());
                    }
                    Some(rendered)
                },
                || {
                    let mut value = json!({
                        "cell": index,
                        "line_count": line_count,
                        "old_bytes": previous_bytes,
                        "new_bytes": new_bytes,
                        "byte_delta": new_bytes as isize - previous_bytes as isize,
                        "trailing_newline_before": trailing_newline_before,
                        "trailing_newline_after": trailing_newline_after,
                        "trailing_newline_changed": trailing_newline_before != trailing_newline_after,
                        "first_line": first_line,
                        "last_line": last_line,
                        "source": source.as_str(),
                    });
                    if let Some(hint) = &hint {
                        value["format_hint"] = hint.json();
                    }
                    value
                },
            ))
        })
        .await
    }
}

/// The batch `cell_edit` branch: exactly one form, current revision only.
fn run_edit_batch(args: &CellEditArgs) -> Result<CallToolResult, Error> {
    let edits = args.edits.as_deref().unwrap_or_default();
    if edits.is_empty() {
        return Err(Error::invalid_input(
            "edits must not be empty: pass at least one edit object",
        ));
    }
    if args.cell.is_some()
        || args.old_string.is_some()
        || args.new_string.is_some()
        || args.replace_all
    {
        return Err(Error::invalid_input(
            "edits is the batch form: cell, old_string, new_string and replace_all are the \
             single form, and replace_all is per entry in a batch. Pass exactly one form",
        ));
    }
    let (mode, dry_run) = resolve_batch(args.on_error, args.dry_run, BatchMode::Continue);
    let outcome = batch::run_batch(
        &args.path,
        &args.revision,
        mode,
        dry_run,
        edits.len(),
        |notebook| Ok(edit_batch::apply(&args.path, notebook, edits, mode)),
    )?;
    Ok(batch::finish(args.format, &args.path, "edited", outcome))
}
