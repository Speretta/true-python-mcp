//! `cell_set_source(restore_initial=true)`: put one cell back to the source
//! bytes recorded by the first `notebook_read` in this session.
//!
//! Matching is by the cell's stable reference (Jupyter id or marimo name), so
//! a cell that moved is still restored in its current position. A file
//! without stable references falls back to the same index only when the cell
//! count is unchanged; otherwise the restore refuses instead of guessing.

use rmcp::model::CallToolResult;
use serde_json::json;

use crate::error::Error;
use crate::notebook::{self, Cell, Notebook};
use crate::render::{self, Detail, WithOutputs};
use crate::tools::{Snapshots, mutation_result, with_notebook_if_changed};

use super::request::resolve_index;
use super::{CellSetSourceArgs, preview_line};

/// Which reference matched the current cell to the initial snapshot.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchedBy {
    Id,
    Name,
    Index,
}

impl MatchedBy {
    fn label(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Name => "name",
            Self::Index => "index",
        }
    }

    fn is_index(self) -> bool {
        matches!(self, Self::Index)
    }
}

/// The restore body. `with_notebook_if_changed` verifies the caller's
/// revision, and an already-matching cell skips the write entirely.
pub(super) fn run(
    args: &CellSetSourceArgs,
    snapshots: &Snapshots,
) -> Result<CallToolResult, Error> {
    if args.updates.is_some() {
        return Err(Error::invalid_input(
            "restore_initial is the single-cell form: updates is the batch form. Pass exactly \
             one form",
        ));
    }
    let Some(cell) = args.cell.as_ref() else {
        return Err(Error::invalid_input(
            "restore_initial requires cell (the single-cell form)",
        ));
    };
    if args.source.is_some()
        || args.source_file.is_some()
        || args.start_line.is_some()
        || args.end_line.is_some()
    {
        return Err(Error::invalid_input(
            "restore_initial restores the whole cell from the first read in this session; do \
             not pass source, source_file, start_line or end_line",
        ));
    }
    let Some(base) = snapshots.initial(&args.path) else {
        return Err(Error::invalid_input(format!(
            "no initial snapshot of {} in this session. Read the notebook with notebook_read \
             before restoring from it; nothing was written",
            args.path.display()
        )));
    };
    let base_notebook =
        notebook::open(&base.content).map_err(|message| Error::parse(&args.path, message))?;
    let ((index, cell_type, previous, restored, matched_by, exact), new_revision) =
        with_notebook_if_changed(&args.path, &args.revision, |notebook| {
            let index = resolve_index(notebook.cells(), cell)?;
            let current_count = notebook.cells().len();
            let base_count = base_notebook.cells().len();
            let current = &notebook.cells()[index];
            let reference = current.stable_ref().map(str::to_string);
            let reference_kind = if current.id().is_some() {
                MatchedBy::Id
            } else {
                MatchedBy::Name
            };
            let (base_index, matched_by) = match reference.as_deref() {
                Some(reference) => (
                    base_notebook
                        .cells()
                        .iter()
                        .position(|cell| cell.stable_ref() == Some(reference))
                        .ok_or_else(|| {
                            Error::invalid_input(format!(
                                "cell {index} (reference {reference:?}) has no matching cell in \
                                 the initial snapshot; it may have been added after the first \
                                 read. Nothing was written"
                            ))
                        })?,
                    reference_kind,
                ),
                None if current_count == base_count => (index, MatchedBy::Index),
                None => {
                    return Err(Error::invalid_input(format!(
                        "cell {index} has no stable id or name and the notebook has \
                         {current_count} cells while the initial snapshot has {base_count}; \
                         matching by index is unsafe after a move or insert. Nothing was written"
                    )));
                }
            };
            let previous = notebook.cells()[index].source_text().into_owned();
            let restored = base_notebook.cells()[base_index].source_text().into_owned();
            if restored == previous {
                let cell_type = notebook.cells()[index].cell_type.clone();
                return Ok((
                    (index, cell_type, previous, restored, matched_by, true),
                    false,
                ));
            }
            notebook.set_source(index, &restored)?;
            let stored = notebook.cells()[index].source_text().into_owned();
            let cell_type = notebook.cells()[index].cell_type.clone();
            let exact = stored == restored;
            Ok((
                (index, cell_type, previous, stored, matched_by, exact),
                true,
            ))
        })?;
    let changed = restored != previous;
    let bytes_before = previous.len();
    let bytes_after = restored.len();
    let trailing_newline_before = previous.ends_with('\n');
    let trailing_newline_after = restored.ends_with('\n');
    let diff = changed.then(|| render::unified_diff(&previous, &restored));
    let first_line = preview_line(restored.lines().next());
    let last_line = preview_line(restored.lines().last());
    let preview = Cell::from_text(cell_type, &restored);
    let base_revision = base.revision.clone();
    Ok(mutation_result(
        args.format,
        if changed {
            format!("restored cell {index} to its initial source (0-based)")
        } else {
            format!(
                "cell {index} already matches its initial source (0-based); nothing was written"
            )
        },
        &args.path,
        &new_revision,
        || {
            let mut rendered =
                render::cell_markdown(index, &preview, Detail::Full, WithOutputs::None, None);
            rendered.push_str(&format!(
                "\nrestored from: initial · revision {base_revision}\nbytes: {bytes_before} -> \
                 {bytes_after}"
            ));
            if matched_by.is_index() {
                rendered.push_str(
                    "\nmatched by: index (the initial snapshot has no id or name for this cell; \
                     a move may have changed which cell is restored)",
                );
            }
            if !exact {
                rendered.push_str(
                    "\nnote: the serializer did not reproduce the initial bytes exactly; the \
                     source above is what the file now stores",
                );
            }
            if let Some(diff) = &diff {
                rendered.push_str(&format!("\n```diff\n{diff}```"));
            }
            Some(rendered)
        },
        || {
            let mut value = json!({
                "cell": index,
                "restored_from": "initial",
                "base_revision": base_revision,
                "restored": changed,
                "old_bytes": bytes_before,
                "new_bytes": bytes_after,
                "trailing_newline_before": trailing_newline_before,
                "trailing_newline_after": trailing_newline_after,
                "exact_bytes": exact,
                "matched_by": matched_by.label(),
                "first_line": first_line,
                "last_line": last_line,
                "source": restored,
            });
            if let Some(diff) = &diff {
                value["diff"] = json!(diff);
            }
            value
        },
    ))
}
