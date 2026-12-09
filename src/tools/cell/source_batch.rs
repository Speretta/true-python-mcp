//! The in-memory apply pass for `cell_set_source.updates` and its handler.
//!
//! Every entry is a whole-cell replacement: there is no line range and no
//! restore_initial. Entries are independent, so `atomic` validates all of
//! them and reports every invalid one while writing nothing; duplicate cell
//! targets are refused up front because last-wins is ambiguous.

use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::error::Error;
use crate::notebook::{AnyNotebook, Notebook};
use crate::render;
use crate::tools::{BatchMode, resolve_batch, resolve_text_or_file};

use super::batch::{self, AppliedEntry, BatchApply, FailedEntry};
use super::request::{CellRef, resolve_index};
use super::{CellSetSourceArgs, CellSourceUpdate};

/// Run the batch form: validate the shape, apply the entries in memory, and
/// answer with the shared batch contract.
pub(super) fn run(
    args: &CellSetSourceArgs,
    updates: &[CellSourceUpdate],
) -> Result<CallToolResult, Error> {
    if updates.is_empty() {
        return Err(Error::invalid_input(
            "updates must not be empty: pass at least one whole-cell update",
        ));
    }
    if args.restore_initial || args.start_line.is_some() || args.end_line.is_some() {
        return Err(Error::invalid_input(
            "updates replaces whole cells: restore_initial, start_line and end_line are not \
             accepted with updates",
        ));
    }
    if args.cell.is_some() || args.source.is_some() || args.source_file.is_some() {
        return Err(Error::invalid_input(
            "updates is the batch form: cell, source and source_file are the single-cell form. \
             Pass exactly one form",
        ));
    }
    let (mode, dry_run, mode_label) = resolve_batch(args.on_error, args.dry_run, BatchMode::Atomic);
    let outcome = batch::run_batch(
        &args.path,
        &args.revision,
        mode,
        mode_label,
        dry_run,
        updates.len(),
        |notebook| apply(&args.path, notebook, updates, mode),
    )?;
    Ok(batch::finish(args.format, &args.path, "updated", outcome))
}

/// Apply the entries the mode allows. The caller writes at most once.
fn apply(
    path: &std::path::Path,
    notebook: &mut AnyNotebook,
    updates: &[CellSourceUpdate],
    mode: BatchMode,
) -> Result<BatchApply, Error> {
    // Resolve every target against the pre-call notebook so a duplicate is
    // detected before any mutation. A resolution failure is an entry failure,
    // not a reason to skip the duplicate check for the others.
    let mut resolutions: Vec<Result<usize, Error>> = updates
        .iter()
        .map(|entry| resolve_index(notebook.cells(), &entry.cell))
        .collect();
    refuse_duplicates(&resolutions)?;

    let mut applied = Vec::new();
    let mut failed = Vec::new();
    let mut not_attempted = Vec::new();
    let mut changed = Vec::new();
    for (index, (entry, resolved)) in updates.iter().zip(resolutions.drain(..)).enumerate() {
        let cell = resolved
            .as_ref()
            .ok()
            .copied()
            .or_else(|| raw_cell(&entry.cell));
        let result = resolved.and_then(|cell| apply_one(notebook, cell, entry));
        match result {
            Ok((cell, previous, stored, no_op)) => {
                if !no_op {
                    changed.push(cell);
                }
                applied.push(AppliedEntry {
                    index,
                    cell: Some(cell),
                    diff: if no_op {
                        String::new()
                    } else {
                        render::unified_diff(&previous, &stored)
                    },
                    extra: entry_fields(&previous, &stored, no_op),
                });
            }
            Err(error) => {
                failed.push(FailedEntry {
                    index,
                    cell,
                    kind: error.kind(),
                    message: error.to_string(),
                });
                if mode == BatchMode::Prefix {
                    not_attempted.extend((index + 1)..updates.len());
                    break;
                }
            }
        }
    }
    let format_note = batch::format_note(path, notebook, &mut changed);
    Ok(BatchApply {
        applied,
        failed,
        not_attempted,
        format_note,
    })
}

/// Both entries naming one cell would silently leave the last one; refuse the
/// whole call instead.
fn refuse_duplicates(resolutions: &[Result<usize, Error>]) -> Result<(), Error> {
    let mut seen: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (index, resolution) in resolutions.iter().enumerate() {
        let Ok(cell) = resolution else {
            continue;
        };
        if let Some(first) = seen.insert(*cell, index) {
            return Err(Error::invalid_input(format!(
                "cell {cell} is listed twice in updates (batch entries {first} and {index}); \
                 the last write would win silently. List each cell once"
            )));
        }
    }
    Ok(())
}

fn apply_one(
    notebook: &mut AnyNotebook,
    cell: usize,
    entry: &CellSourceUpdate,
) -> Result<(usize, String, String, bool), Error> {
    let source = resolve_text_or_file(
        entry.source.clone(),
        entry.source_file.as_deref(),
        "source",
        "source_file",
    )?;
    let previous = notebook.cells()[cell].source_text().into_owned();
    let stored = if source == previous {
        // An identical whole-cell source is a true no-op: never re-run the
        // serializer for a write that would change nothing.
        previous.clone()
    } else {
        notebook.set_new_source(cell, &source)?;
        notebook.cells()[cell].source_text().into_owned()
    };
    let no_op = stored == previous;
    Ok((cell, previous, stored, no_op))
}

fn entry_fields(previous: &str, stored: &str, no_op: bool) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("old_bytes".into(), json!(previous.len()));
    extra.insert("new_bytes".into(), json!(stored.len()));
    extra.insert("no_op".into(), json!(no_op));
    extra.insert(
        "trailing_newline_changed".into(),
        json!(previous.ends_with('\n') != stored.ends_with('\n')),
    );
    extra
}

fn raw_cell(reference: &CellRef) -> Option<usize> {
    match reference {
        CellRef::Index(index) => usize::try_from(*index).ok(),
        CellRef::Name(_) => None,
    }
}
