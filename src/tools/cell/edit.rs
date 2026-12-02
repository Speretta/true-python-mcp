//! `cell_edit` and `cell_set_source`: source replacement on one cell.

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
    Anchor, EditMode, OnStale, blocking, check_edit_request, classify_anchor, mutation_result,
    replace_anchor, resolve_text_or_file, with_notebook,
};

use super::format_hint::{self, FormatHint};
use super::request::{is_stable_ref, resolve_index};
use super::{CellEditArgs, CellSetSourceArgs, preview_line};

/// What one `cell_edit` call did, in the terms the ledger records.
struct EditOutcome {
    index: usize,
    diff: String,
    revision: String,
    base_revision: String,
    previous_revision: String,
    rebased: bool,
    already_applied: bool,
    anchor_status: &'static str,
    format_hint: Option<FormatHint>,
}

#[tool_router(router = cell_edit_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Edit Cell",
        description = "Surgically replace exact old_string with new_string inside one cell: \
                       like an editor's edit tool. old_string must be non-empty and unique \
                       unless replace_all is set. Returns a unified diff and the new revision; \
                       outputs and metadata are preserved. Address by 0-based index, Jupyter id or marimo \
                       name; \"2\" falls back to an index. If another writer may change the file \
                       between your read and this call, address the cell by id or name; a single \
                       sequential call may use an index. A code write that is not a ruff format \
                       fixed point gets a format note. Example: {\"cell\": 2, \
                       \"old_string\": \"x = 1\", \"new_string\": \"x = 2\"}.",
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
            let outcome = fs::with_file_lock(&args.path, || edit_one_cell(&args, on_stale))?;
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
        description = "Set one cell's source: the whole cell, or the 1-based inclusive range \
                       start_line..=end_line (notebook_read detail=full shows line numbers). A \
                       range that covers the entire cell body is a whole-cell replacement; a \
                       partial range is a literal patch. Provide source inline or via \
                       source_file; restore_initial=true restores the exact first-read bytes \
                       (mutually exclusive with source). A code write that is not a ruff format \
                       fixed point gets a format note. Returns the new cell source and \
                       revision; outputs and metadata are preserved. Address by 0-based index, \
                       Jupyter id or marimo name; \"2\" falls back to an index. Markdown cells \
                       take raw Markdown text: choose the markdown cell type and pass the text. \
                       Do not write `mo.md(...)`; tpmcp adds the wrapper. For a computed value, \
                       use a code cell whose source is `mo.md(f\"...\")`. Example: {\"cell\": 2, \
                       \"source\": \"# Title\"}.",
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
            if args.restore_initial {
                return super::restore_initial::run(&args, &snapshots);
            }
            let incoming = resolve_text_or_file(
                args.source,
                args.source_file.as_deref(),
                "source",
                "source_file",
            )?;
            let ((index, cell_type, previous, source), new_revision) =
                with_notebook(&args.path, &args.revision, |notebook| {
                    let index = resolve_index(notebook.cells(), &args.cell)?;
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
                        (None, None) => (true, incoming),
                        (Some(start), Some(end))
                            if start <= end && current_lines > 0 && start == 1
                                && end == current_lines =>
                        {
                            (true, incoming)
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

/// The `cell_edit` body inside the path lock. One read yields the content,
/// its revision and the pre-read stat; the anchor is checked against that
/// same snapshot; the write happens only after every check passed.
///
/// A stale caller revision is not automatically an error: when
/// `on_stale = rebase`, the cell is addressed by a Jupyter id or marimo name,
/// the anchor matches, and `replace_all` is off, the edit is applied onto the
/// current file and reported as `rebased`. The verified stamp records the
/// revision that was actually edited, so the pre-rename recheck stays
/// correct.
fn edit_one_cell(args: &CellEditArgs, on_stale: OnStale) -> Result<EditOutcome, Error> {
    let base_revision = fs::normalize_revision(&args.path, &args.revision)?;
    let read = fs::read_stamped(&args.path)?;
    let previous_revision = read.snapshot.revision.clone();
    let rev_ok = previous_revision == base_revision;
    let mut notebook = crate::notebook::open(&read.snapshot.content)
        .map_err(|message| Error::parse(&args.path, message))?;
    let index = resolve_index(notebook.cells(), &args.cell)?;
    check_edit_request(&args.old_string, &args.new_string, &format!("cell {index}"))?;
    let source = notebook.cells()[index].source_text().into_owned();
    let anchor = classify_anchor(
        &source,
        &args.old_string,
        args.replace_all,
        EditMode::CellBody,
    );
    match anchor {
        Anchor::NotFound { detail } => {
            // Idempotency applies only to a STALE revision: another writer
            // may have applied the same edit since the caller read. With a
            // fresh revision the caller is looking at the current file, so a
            // missing anchor is a real miss and already_applied would mask it.
            // Nothing is written here, so this answer cannot lose a
            // concurrent edit.
            if !rev_ok && !args.new_string.is_empty() && source.contains(&args.new_string) {
                return Ok(EditOutcome {
                    index,
                    diff: String::new(),
                    revision: previous_revision.clone(),
                    base_revision,
                    previous_revision,
                    rebased: false,
                    already_applied: true,
                    anchor_status: "not_found",
                    format_hint: None,
                });
            }
            return Err(Error::AnchorNotFound {
                path: args.path.clone(),
                cell: index,
                detail,
                expected: base_revision,
                current: previous_revision,
                stale: !rev_ok,
            });
        }
        Anchor::Ambiguous { occurrences } => {
            return Err(Error::AnchorAmbiguous {
                path: args.path.clone(),
                cell: index,
                occurrences,
                expected: base_revision,
                current: previous_revision,
                stale: !rev_ok,
            });
        }
        Anchor::Matched => {}
    }
    if !rev_ok {
        if on_stale == OnStale::Conflict {
            return Err(Error::StaleEditRefused {
                path: args.path.clone(),
                expected: base_revision,
                current: previous_revision,
            });
        }
        if !is_stable_ref(notebook.cells(), &args.cell, index) {
            return Err(Error::RebaseNeedsStableRef {
                path: args.path.clone(),
                cell: index,
                expected: base_revision,
                current: previous_revision,
            });
        }
        if args.replace_all {
            return Err(Error::RebaseUnsafeReplaceAll {
                path: args.path.clone(),
                expected: base_revision,
                current: previous_revision,
            });
        }
    }
    let updated = replace_anchor(
        &source,
        &args.old_string,
        &args.new_string,
        args.replace_all,
    );
    notebook.set_source(index, &updated)?;
    // Report the bytes actually stored, not the pre-mutation request: a
    // format normalization must never make the answer disagree with the file.
    let stored = notebook.cells()[index].source_text().into_owned();
    let diff = render::unified_diff(&source, &stored);
    let serialized = notebook.serialize();
    let revision = if serialized == read.snapshot.content {
        // No-op: never rewrite, so an untouched file keeps its mtime and the
        // flow consumes no stamp.
        previous_revision.clone()
    } else {
        fs::record_stamp(&args.path, &read);
        fs::write(&args.path, &serialized)?
    };
    let cell_type = notebook.cells()[index].cell_type.clone();
    let hint = (revision != previous_revision)
        .then(|| format_hint::check(&args.path, index, &cell_type, &stored))
        .flatten();
    Ok(EditOutcome {
        index,
        diff,
        revision,
        base_revision,
        previous_revision,
        rebased: !rev_ok,
        already_applied: false,
        anchor_status: "matched",
        format_hint: hint,
    })
}
