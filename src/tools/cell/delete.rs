//! `cell_delete`: explicit references or one full-source literal predicate,
//! with restore payloads and a no-mutation preview.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::{Value, json};

use crate::error::Error;
use crate::notebook::{Cell, Notebook};
use crate::render::{self, Format};
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, with_notebook_if_changed};

use super::request::resolve_indices;
use super::{CellDeleteArgs, CellRef};

const CONFIRM_RULE: &str = "source_contains deletes every matching cell; pass confirm=true \
    to apply, or dry_run=true to preview";

#[tool_router(router = cell_delete_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Delete Cells",
        description = "Delete cells permanently. cells: 0-based index, Jupyter id, or marimo \
                       name (\"2\" falls back to an index). source_contains: cells whose FULL \
                       source contains the literal, Markdown and strings included; mutually \
                       exclusive with cells; empty or no match is an error. Source deletes need \
                       confirm=true; dry_run=true previews without writing. Markdown embeds the \
                       restore payload for cell_restore in a fenced block. Duplicate refs error; \
                       cell_move moves without deleting. Returns the new revision. Example: \
                       {\"cells\": [2]}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_delete(
        &self,
        Parameters(args): Parameters<CellDeleteArgs>,
    ) -> Result<CallToolResult, Error> {
        let CellDeleteArgs {
            path,
            cells,
            source_contains,
            dry_run,
            confirm,
            revision,
            format,
        } = args;
        blocking(move || {
            let predicate = match (cells.is_some(), source_contains.as_deref()) {
                (true, Some(_)) => {
                    return Err(Error::invalid_input(
                        "cells and source_contains are mutually exclusive: pass explicit \
                         references or one source predicate, not both",
                    ));
                }
                (false, None) => {
                    return Err(Error::invalid_input("provide cells or source_contains"));
                }
                (true, None) => None,
                (false, Some("")) => {
                    return Err(Error::invalid_input(
                        "source_contains must not be empty: an empty literal matches every cell",
                    ));
                }
                (false, Some(needle)) => Some(needle),
            };
            if predicate.is_some() && !dry_run && !confirm {
                return Err(Error::invalid_input(CONFIRM_RULE));
            }
            let ((entries, rendered), new_revision) =
                with_notebook_if_changed(&path, &revision, |notebook| {
                    let indices = match predicate {
                        Some(needle) => matching_indices(notebook.cells(), needle)?,
                        None => explicit_indices(
                            notebook.cells(),
                            cells.as_deref().unwrap_or_default(),
                        )?,
                    };
                    let mut entries = Vec::with_capacity(indices.len());
                    let mut rendered = Vec::with_capacity(indices.len());
                    if dry_run {
                        // Preview payloads have the same shape as a real
                        // delete, but nothing is removed and no write follows.
                        for &index in &indices {
                            let (entry, view) = payload(index, &notebook.cells()[index]);
                            entries.push(entry);
                            rendered.push(view);
                        }
                    } else {
                        for &index in indices.iter().rev() {
                            let cell = notebook.delete(index)?;
                            let (entry, view) = payload(index, &cell);
                            entries.push(entry);
                            rendered.push(view);
                        }
                        entries.reverse();
                        rendered.reverse();
                    }
                    Ok(((entries, rendered), !dry_run))
                })?;
            let count = entries.len();
            let payload = if dry_run {
                json!({"dry_run": true, "would_delete": entries})
            } else {
                json!({"deleted": entries})
            };
            let summary = if dry_run {
                format!(
                    "dry run: would delete {count} cell(s) (0-based indexes); nothing was written"
                )
            } else {
                format!("deleted {count} cell(s) (0-based indexes)")
            };
            Ok(match format {
                Format::Markdown => {
                    let body = payload.to_string();
                    let fence = render::code_fence(&body);
                    let header = if dry_run {
                        "preview of the restore payloads (nothing was written; a confirming \
                         delete returns the same entries):"
                    } else {
                        "restore payloads (pass one `deleted` entry to cell_restore):"
                    };
                    let extra = format!(
                        "{header}\n{fence}json\n{body}\n{fence}\n\n{}",
                        rendered.join("\n\n").trim_end()
                    );
                    mutation_result(
                        format,
                        summary,
                        &path,
                        &new_revision,
                        || Some(extra),
                        || Value::Null,
                    )
                }
                Format::Json => {
                    mutation_result(format, summary, &path, &new_revision, || None, || payload)
                }
            })
        })
        .await
    }
}

/// Explicit references keep the batch contract: resolve against the pre-call
/// notebook, refuse an empty list, and refuse a duplicate reference.
fn explicit_indices(cells: &[Cell], references: &[CellRef]) -> Result<Vec<usize>, Error> {
    if references.is_empty() {
        return Err(Error::invalid_input("cells must not be empty"));
    }
    resolve_indices(cells, references)
}

/// Every cell whose full source (Markdown included, outputs excluded)
/// contains the literal. No match is refused rather than reported as a
/// successful delete of nothing.
fn matching_indices(cells: &[Cell], needle: &str) -> Result<Vec<usize>, Error> {
    let matches: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter(|(_, cell)| cell.source_text().contains(needle))
        .map(|(index, _)| index)
        .collect();
    if matches.is_empty() {
        return Err(Error::invalid_input(
            "source_contains matched no cell; nothing was deleted",
        ));
    }
    Ok(matches)
}

/// The restore payload for one cell plus its brief human view.
fn payload(index: usize, cell: &Cell) -> (Value, String) {
    let extra = Value::Object(
        cell.extra
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    let entry = json!({
        "index": index,
        "cell_type": cell.cell_type.clone(),
        "source": cell.source_text().to_string(),
        "extra": extra,
    });
    (entry, render::cell_markdown_for_delete(index, cell))
}
