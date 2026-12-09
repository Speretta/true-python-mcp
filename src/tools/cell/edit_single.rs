//! The single-cell `cell_edit` body: one read, the stale-revision policy,
//! the anchor check and at most one write.

use std::path::Path;

use crate::error::Error;
use crate::fs;
use crate::notebook::Notebook;
use crate::render;
use crate::tools::{
    Anchor, EditMode, OnStale, check_edit_request, classify_anchor, replace_anchor,
};

use super::CellEditArgs;
use super::format_hint::{self, FormatHint};
use super::request::{CellRef, is_stable_ref, resolve_index};

/// What one `cell_edit` call did, in the terms the ledger records.
pub(super) struct EditOutcome {
    pub(super) index: usize,
    pub(super) diff: String,
    pub(super) revision: String,
    pub(super) base_revision: String,
    pub(super) previous_revision: String,
    pub(super) rebased: bool,
    pub(super) already_applied: bool,
    pub(super) anchor_status: &'static str,
    pub(super) format_hint: Option<FormatHint>,
}

/// The single-cell `cell_edit` form, borrowed from the request.
pub(super) struct SingleEdit<'a> {
    path: &'a Path,
    revision: &'a str,
    cell: &'a CellRef,
    old_string: &'a str,
    new_string: &'a str,
    replace_all: bool,
}

/// Build the single-cell form, naming every missing field instead of guessing.
pub(super) fn single_edit(args: &CellEditArgs) -> Result<SingleEdit<'_>, Error> {
    let (Some(cell), Some(old_string), Some(new_string)) =
        (&args.cell, &args.old_string, &args.new_string)
    else {
        let mut missing = Vec::new();
        if args.cell.is_none() {
            missing.push("cell");
        }
        if args.old_string.is_none() {
            missing.push("old_string");
        }
        if args.new_string.is_none() {
            missing.push("new_string");
        }
        if missing.len() == 3 {
            return Err(Error::invalid_input(
                "provide cell, old_string and new_string (the single form) or edits (the batch \
                 form)",
            ));
        }
        return Err(Error::invalid_input(format!(
            "the single form needs cell, old_string and new_string; missing {}",
            missing.join(", ")
        )));
    };
    Ok(SingleEdit {
        path: &args.path,
        revision: &args.revision,
        cell,
        old_string,
        new_string,
        replace_all: args.replace_all,
    })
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
pub(super) fn edit_one_cell(
    edit: &SingleEdit<'_>,
    on_stale: OnStale,
) -> Result<EditOutcome, Error> {
    let base_revision = fs::normalize_revision(edit.path, edit.revision)?;
    let read = fs::read_stamped(edit.path)?;
    let previous_revision = read.snapshot.revision.clone();
    let rev_ok = previous_revision == base_revision;
    let mut notebook = crate::notebook::open(&read.snapshot.content)
        .map_err(|message| Error::parse(edit.path, message))?;
    let index = resolve_index(notebook.cells(), edit.cell)?;
    check_edit_request(edit.old_string, edit.new_string, &format!("cell {index}"))?;
    let source = notebook.cells()[index].source_text().into_owned();
    let anchor = classify_anchor(
        &source,
        edit.old_string,
        edit.replace_all,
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
            if !rev_ok && !edit.new_string.is_empty() && source.contains(edit.new_string) {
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
                path: edit.path.to_path_buf(),
                cell: index,
                detail,
                expected: base_revision,
                current: previous_revision,
                stale: !rev_ok,
            });
        }
        Anchor::Ambiguous { occurrences } => {
            return Err(Error::AnchorAmbiguous {
                path: edit.path.to_path_buf(),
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
                path: edit.path.to_path_buf(),
                expected: base_revision,
                current: previous_revision,
            });
        }
        if !is_stable_ref(notebook.cells(), edit.cell, index) {
            return Err(Error::RebaseNeedsStableRef {
                path: edit.path.to_path_buf(),
                cell: index,
                expected: base_revision,
                current: previous_revision,
            });
        }
        if edit.replace_all {
            return Err(Error::RebaseUnsafeReplaceAll {
                path: edit.path.to_path_buf(),
                expected: base_revision,
                current: previous_revision,
            });
        }
    }
    let updated = replace_anchor(&source, edit.old_string, edit.new_string, edit.replace_all);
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
        fs::record_stamp(edit.path, &read);
        fs::write(edit.path, &serialized)?
    };
    let cell_type = notebook.cells()[index].cell_type.clone();
    let hint = (revision != previous_revision)
        .then(|| format_hint::check(edit.path, index, &cell_type, &stored))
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
