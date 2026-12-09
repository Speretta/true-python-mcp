//! Structural cell tools: insert, delete, move and duplicate.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::Notebook;
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, with_notebook};

use super::references;
use super::request::{resolve_index, resolve_indices};
use super::{CellDuplicateArgs, CellInsertArgs, CellMoveArgs};

#[tool_router(router = cell_insert_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Insert Cell",
        description = "Insert cells (code, markdown, raw) at a 0-based index; omit it to append. \
                       index accepts an integer or a decimal string. Creates a FRESH cell (new \
                       id, empty outputs/metadata) unless you assign a Jupyter cell id with the \
                       single-form `id` or each `cells[].id`: an id is 1-64 ASCII letters, \
                       digits, '-' or '_' and must be unique; marimo uses `name`, so an id is \
                       refused there. Use cell_move to keep identity, or read+insert to copy \
                       (ids are never copied automatically). Pass cells or cell_type with \
                       source; source may be empty, and source_file streams a large payload. \
                       Returns the new revision and the inserted indexes (an assigned id is \
                       echoed). index is a 0-based insertion position; cell references are not \
                       accepted here. Markdown cells \
                       take raw Markdown text: choose the markdown cell type and pass the text. \
                       Do not write `mo.md(...)`; tpmcp adds the wrapper. For a computed value, \
                       use a code cell whose source is `mo.md(f\"...\")`. Example: \
                       {\"index\": 2, \"cell_type\": \"markdown\", \"source\": \"# Title\"}.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_insert(
        &self,
        Parameters(args): Parameters<CellInsertArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            // A batch (`cells`) and the single-cell form are mutually
            // exclusive; an empty source is a valid empty cell here (unlike
            // cell_set_source), so neither param set is not an error.
            if args.cells.is_some() && args.id.is_some() {
                return Err(Error::invalid_input(
                    "id applies to the single-cell form; put `id` in each cell object when \
                     using `cells`",
                ));
            }
            let single_id = args.id;
            let mut batch: Vec<(String, String, Option<String>)> = Vec::new();
            match (args.cells, args.cell_type) {
                (Some(cells), None) => {
                    for cell in cells {
                        // source may legitimately be empty; source_file is
                        // the stream path. An unreadable file is an error,
                        // never an empty cell.
                        let source = if let Some(path) = cell.source_file {
                            if !cell.source.is_empty() {
                                return Err(Error::invalid_input(
                                    "source and source_file are mutually exclusive",
                                ));
                            }
                            fs::read(&path)?.content
                        } else {
                            cell.source
                        };
                        batch.push((cell.cell_type.as_str().to_string(), source, cell.id));
                    }
                    if batch.is_empty() {
                        return Err(Error::invalid_input("cells must not be empty"));
                    }
                }
                (None, Some(cell_type)) => {
                    let source = match (args.source, args.source_file) {
                        (Some(_), Some(_)) => {
                            return Err(Error::invalid_input(
                                "source and source_file are mutually exclusive",
                            ));
                        }
                        (Some(text), None) => text,
                        (None, Some(path)) => fs::read(&path)?.content,
                        (None, None) => String::new(),
                    };
                    batch.push((cell_type.as_str().to_string(), source, single_id));
                }
                (Some(_), Some(_)) => {
                    return Err(Error::invalid_input(
                        "cells and cell_type are mutually exclusive",
                    ));
                }
                (None, None) => {
                    return Err(Error::invalid_input("provide cells or cell_type"));
                }
            }
            let ((index, inserted, warning), new_revision) =
                with_notebook(&args.path, &args.revision, |notebook| {
                    let start = args.index.unwrap_or(notebook.cells().len());
                    let before = notebook.cells().len();
                    // Insert the whole batch first. A per-cell fixup inside
                    // this loop inserts the `mo` scaffold at index 0 on the
                    // first markdown cell, shifting the not-yet-inserted
                    // cells: the batch used to land out of order and the
                    // returned indexes went stale.
                    for (offset, (cell_type, source, id)) in batch.iter().enumerate() {
                        notebook.insert_new(start + offset, cell_type, source)?;
                        // A requested id is assigned before the fixup: the
                        // cell keeps it when the scaffold shifts the batch.
                        if let Some(id) = id {
                            notebook.set_cell_id(start + offset, id)?;
                        }
                    }
                    // One fixup pass after the batch, aimed at the first
                    // inserted markdown cell. The scaffold is always inserted
                    // at index 0, so every batch cell shifts by the number of
                    // cells the fixup added.
                    let markdown_index = batch
                        .iter()
                        .position(|(cell_type, _, _)| cell_type == "markdown")
                        .map(|offset| start + offset);
                    let notices = match markdown_index {
                        Some(index) => notebook.finalize_mutation(index)?,
                        None => Vec::new(),
                    };
                    let shift = notebook.cells().len() - before - batch.len();
                    let mut inserted = Vec::with_capacity(batch.len());
                    for (offset, (cell_type, _, requested_id)) in batch.iter().enumerate() {
                        let final_index = start + offset + shift;
                        let mut entry = json!({
                            "index": final_index,
                            "cell_type": cell_type,
                        });
                        if requested_id.is_some()
                            && let Some(id) = notebook.cells()[final_index].id()
                        {
                            entry["id"] = json!(id);
                        }
                        inserted.push(entry);
                    }
                    let warning = (!notices.is_empty()).then(|| notices.join("\n\n"));
                    Ok((start + shift, inserted, warning))
                })?;
            Ok(mutation_result(
                args.format,
                format!(
                    "inserted {} cell(s) at index {index} (0-based)",
                    batch.len()
                ),
                &args.path,
                &new_revision,
                || warning.clone(),
                || {
                    let mut value = json!({"first_index": index, "inserted": inserted});
                    if let Some(warning) = &warning {
                        value["warning"] = json!(warning);
                    }
                    value
                },
            ))
        })
        .await
    }
}

#[tool_router(router = cell_move_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Move Cells",
        description = "Move one cell (from) or a block (cells) in their current order, \
                       preserving the cell object exactly: id, source, outputs, \
                       execution_count, metadata and attachments move with it. Give to \
                       (0-based destination, interpreted AFTER removing the moved cells) or \
                       after_id/before_id (resolved before the move). to is an integer or a \
                       decimal string. cell_insert creates a fresh cell; cell_delete is \
                       permanent. Returns the affected final range and the new revision. Address \
                       by 0-based index, Jupyter id or marimo name; \"2\" falls back to an index. \
                       The answer warns when a moved definition is still referenced outside the \
                       block. Example: {\"from\": 2, \"to\": 0}.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_move(
        &self,
        Parameters(args): Parameters<CellMoveArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            let ((moved, dest, outside), new_revision) =
                with_notebook(&args.path, &args.revision, |notebook| {
                    let indices = match (&args.from, &args.cells) {
                        (Some(from), None) => vec![resolve_index(notebook.cells(), from)?],
                        (None, Some(cells)) => {
                            if cells.is_empty() {
                                return Err(Error::invalid_input("cells must not be empty"));
                            }
                            resolve_indices(notebook.cells(), cells)?
                        }
                        (Some(_), Some(_)) => {
                            return Err(Error::invalid_input(
                                "from and cells are mutually exclusive",
                            ));
                        }
                        (None, None) => {
                            return Err(Error::invalid_input(
                                "provide from (one cell) or cells (a block)",
                            ));
                        }
                    };
                    let len = notebook.cells().len();
                    let count = indices.len();
                    let dest = match (&args.to, &args.after_id, &args.before_id) {
                        (Some(to), None, None) => {
                            let post_len = len - count;
                            let dest = if *to < 0 {
                                post_len as isize + to + 1
                            } else {
                                *to
                            };
                            if dest < 0 || dest as usize > post_len {
                                let lowest = -(post_len as isize) - 1;
                                return Err(Error::invalid_input(format!(
                                    "destination index {to} out of bounds: `to` is interpreted \
                                     after removing {count} cell(s), so the notebook has \
                                     {post_len} cell(s) and the valid destinations are \
                                     0..={post_len} (or {lowest}..=-1 counting from the end; \
                                     the notebook had {len} cell(s) before the move)"
                                )));
                            }
                            dest as usize
                        }
                        (None, Some(anchor), None) => {
                            let at = resolve_index(notebook.cells(), anchor)?;
                            if indices.contains(&at) {
                                return Err(Error::invalid_input(
                                    "the after_id anchor is one of the moved cells; name a cell \
                                     outside the block",
                                ));
                            }
                            (at + 1) - indices.iter().filter(|&&index| index <= at).count()
                        }
                        (None, None, Some(anchor)) => {
                            let at = resolve_index(notebook.cells(), anchor)?;
                            if indices.contains(&at) {
                                return Err(Error::invalid_input(
                                    "the before_id anchor is one of the moved cells; name a cell \
                                     outside the block",
                                ));
                            }
                            at - indices.iter().filter(|&&index| index < at).count()
                        }
                        _ => {
                            return Err(Error::invalid_input(
                                "provide exactly one of to, after_id or before_id",
                            ));
                        }
                    };
                    notebook.move_cells(&indices, dest)?;
                    // A move that changes the order can separate a definition
                    // from a use that stayed behind; name the outside sites so
                    // the caller can decide whether the block is complete.
                    let outside = if indices.first() == Some(&dest) {
                        Vec::new()
                    } else {
                        references::outside_references(notebook, dest, indices.len())
                    };
                    Ok((indices, dest, outside))
                })?;
            let count = moved.len();
            let last = dest + count - 1;
            let summary = if count == 1 {
                format!("moved cell {} to index {dest} (0-based)", moved[0])
            } else {
                format!("moved {count} cells to indexes {dest}..={last} (0-based)")
            };
            let note = outside_reference_note(dest, count, &outside);
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &new_revision,
                || note.clone(),
                || {
                    let cells: Vec<usize> = (dest..=last).collect();
                    let mut value = json!({
                        "from": moved,
                        "to": dest,
                        "cells": cells,
                        "range": [dest, last],
                        "count": count,
                    });
                    if !outside.is_empty() {
                        let sites: Vec<serde_json::Value> = outside
                            .iter()
                            .map(|reference| {
                                json!({
                                    "cell": reference.cell,
                                    "line": reference.line,
                                    "name": reference.name,
                                })
                            })
                            .collect();
                        value["outside_references"] = json!({"moved": cells, "sites": sites});
                    }
                    value
                },
            ))
        })
        .await
    }

    #[tool(
        title = "Duplicate Cell",
        description = "Copy one cell right after itself with a new identity: a fresh Jupyter \
                       id or marimo cell (never the original). Source, metadata and attachments \
                       are copied; stored outputs and the execution count are NOT copied by \
                       default (with_outputs=true copies them), so a Jupyter duplicate starts \
                       unexecuted. A marimo copy keeps the name, so addressing by name is \
                       ambiguous until cell_update renames one; a copy redefining a variable \
                       reports multiple-definitions. Returns the new \
                       cell's 0-based index and id plus the new revision. Address by 0-based \
                       index, Jupyter id or marimo name; \"2\" falls back to an index. Example: \
                       {\"cell\": 2}.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_duplicate(
        &self,
        Parameters(args): Parameters<CellDuplicateArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            let ((source, cell_type, source_name, name, outcome), new_revision) =
                with_notebook(&args.path, &args.revision, |notebook| {
                    let source = resolve_index(notebook.cells(), &args.cell)?;
                    let cell_type = notebook.cells()[source].cell_type.clone();
                    let source_name = notebook.cells()[source].marimo_name().map(str::to_string);
                    let outcome = notebook.duplicate_cell(source, args.with_outputs)?;
                    // A copy keeps the name when it can: two cells under one
                    // name make a valid file with an ambiguous reference, so
                    // the answer says so. A legacy name the model had to drop
                    // (a module binding, or a name a def line cannot carry)
                    // comes back anonymous; the answer names the drop instead.
                    let name = notebook.cells()[outcome.index]
                        .marimo_name()
                        .map(str::to_string);
                    Ok((source, cell_type, source_name, name, outcome))
                })?;
            let dropped_name = source_name.filter(|_| name.is_none());
            let name_warning = match (&name, &dropped_name) {
                (Some(name), None) => Some(format!(
                    "the copy kept the name `{name}`: cells {source} and {} share the name \
                     `{name}`, so addressing by that name is ambiguous (cell_edit by name fails) \
                     until you rename one with cell_update.name",
                    outcome.index
                )),
                (None, Some(dropped)) => Some(format!(
                    "the copy cannot keep the name `{dropped}` (a marimo module binding or a name \
                     that does not form a valid Python identifier), so the copy is anonymous \
                     (`def _`); rename it with cell_update.name"
                )),
                _ => None,
            };
            Ok(mutation_result(
                args.format,
                format!(
                    "duplicated cell {source} to index {} (0-based)",
                    outcome.index
                ),
                &args.path,
                &new_revision,
                || {
                    let mut notes = Vec::new();
                    if let Some(id) = &outcome.id {
                        notes.push(format!("new id: {id}"));
                    }
                    if let Some(warning) = &name_warning {
                        notes.push(warning.clone());
                    }
                    (!notes.is_empty()).then(|| notes.join("\n\n"))
                },
                || {
                    let mut value = json!({
                        "source_cell": source,
                        "cell": outcome.index,
                        "cell_type": cell_type,
                        "id": outcome.id,
                        "outputs_copied": args.with_outputs,
                        "name": name,
                        "name_dropped": dropped_name,
                    });
                    if let Some(warning) = &name_warning {
                        value["warning"] = json!(warning);
                    }
                    value
                },
            ))
        })
        .await
    }
}

/// The move answer's advisory note when a definition moved away from a use
/// that stayed behind. One site reads as a sentence; several list each site,
/// capped so one heavily shared name cannot flood the answer.
fn outside_reference_note(
    dest: usize,
    count: usize,
    outside: &[references::Reference],
) -> Option<String> {
    const MAX_SITES: usize = 8;
    let first = outside.first()?;
    let block = if count == 1 {
        format!("cell {dest}")
    } else {
        format!("cells {dest}-{}", dest + count - 1)
    };
    if outside.len() == 1 {
        return Some(format!(
            "outside reference: moved {block}; cell {} line {} references `{}`",
            first.cell, first.line, first.name
        ));
    }
    let mut lines: Vec<String> = outside
        .iter()
        .take(MAX_SITES)
        .map(|reference| {
            format!(
                "- cell {} line {} references `{}`",
                reference.cell, reference.line, reference.name
            )
        })
        .collect();
    if outside.len() > MAX_SITES {
        lines.push(format!("- ... and {} more", outside.len() - MAX_SITES));
    }
    Some(format!(
        "outside reference: moved {block}; remaining code references names defined in the block:\n{}",
        lines.join("\n")
    ))
}
