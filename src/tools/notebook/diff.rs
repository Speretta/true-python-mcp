//! Cell-level diffs between a recorded baseline and the current notebook.
//!
//! Cells are matched by their stable reference (a Jupyter id or marimo name)
//! so a move shows as a move, not as a rewrite of every index after it. A
//! file without stable references falls back to index matching and says so:
//! a move then legitimately appears as a set of changes.
//!
//! Rendering is shared by `notebook_read(detail=diff)` and the
//! `notebook_check` session section.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::notebook::{AnyNotebook, Cell, Notebook};
use crate::render;

/// One changed cell, with the source diff.
struct Changed {
    cell: usize,
    base_cell: usize,
    id: Option<String>,
    name: Option<String>,
    diff: String,
}

/// One cell present only in the current notebook.
struct Added {
    cell: usize,
    cell_type: String,
    id: Option<String>,
    name: Option<String>,
    source: String,
}

/// One cell present only in the baseline.
struct Removed {
    base_cell: usize,
    cell_type: String,
    id: Option<String>,
    name: Option<String>,
    source: String,
}

/// The complete comparison between a baseline and the current notebook.
pub(crate) struct Diff {
    changed: Vec<Changed>,
    added: Vec<Added>,
    removed: Vec<Removed>,
    unchanged: usize,
    base_cells: usize,
    current_cells: usize,
    /// The reference rule that matched cells: `id`, `name`, or `index`.
    matched_by: &'static str,
}

impl Diff {
    pub(crate) fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }

    fn counts(&self) -> String {
        format!(
            "changed {}, added {}, removed {}, unchanged {}",
            self.changed.len(),
            self.added.len(),
            self.removed.len(),
            self.unchanged
        )
    }

    /// The `notebook_read(detail=diff)` markdown view.
    pub(crate) fn markdown(
        &self,
        path: &str,
        base: &str,
        base_revision: &str,
        revision: &str,
    ) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "notebook diff: {path}\nrevision: {revision}\nbase: {base} · revision \
             {base_revision}\ncurrent: revision {revision}\ncells: {} -> {} · {}\n",
            self.base_cells,
            self.current_cells,
            self.counts()
        );
        if self.matched_by == "index" {
            out.push_str(
                "matching: index (the file has cells without a stable id/name; a move appears \
                 as changes)\n",
            );
        }
        if self.is_empty() {
            out.push_str("\nno source changes since the baseline\n");
            return out;
        }
        out.push('\n');
        self.write_details(&mut out);
        out
    }

    /// The `notebook_read(detail=diff)` JSON view.
    pub(crate) fn json(
        &self,
        path: &str,
        base: &str,
        base_revision: &str,
        revision: &str,
    ) -> Value {
        let changed: Vec<Value> = self
            .changed
            .iter()
            .map(|change| {
                json!({
                    "cell": change.cell,
                    "base_cell": change.base_cell,
                    "id": change.id,
                    "name": change.name,
                    "diff": change.diff,
                })
            })
            .collect();
        let added: Vec<Value> = self
            .added
            .iter()
            .map(|cell| {
                json!({
                    "cell": cell.cell,
                    "cell_type": cell.cell_type,
                    "id": cell.id,
                    "name": cell.name,
                    "source": cell.source,
                })
            })
            .collect();
        let removed: Vec<Value> = self
            .removed
            .iter()
            .map(|cell| {
                json!({
                    "base_cell": cell.base_cell,
                    "cell_type": cell.cell_type,
                    "id": cell.id,
                    "name": cell.name,
                    "source": cell.source,
                })
            })
            .collect();
        json!({
            "path": path,
            "base": base,
            "base_revision": base_revision,
            "revision": revision,
            "base_cells": self.base_cells,
            "cell_count": self.current_cells,
            "matched_by": self.matched_by,
            "changed_count": self.changed.len(),
            "added_count": self.added.len(),
            "removed_count": self.removed.len(),
            "unchanged_count": self.unchanged,
            "changed": changed,
            "added": added,
            "removed": removed,
        })
    }

    /// The `notebook_check` section header and detail, without the notebook
    /// header `notebook_check` already printed.
    pub(crate) fn session_markdown(&self, base_revision: &str, revision: &str) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "\nchanged since the first read in this session ({base_revision} -> {revision}): {}\n",
            self.counts()
        );
        if self.matched_by == "index" {
            out.push_str(
                "matching: index (the file has cells without a stable id/name; a move appears \
                 as changes)\n",
            );
        }
        out.push('\n');
        self.write_details(&mut out);
        out
    }

    /// The `notebook_check` JSON section.
    pub(crate) fn session_json(&self, base_revision: &str, revision: &str) -> Value {
        let changed: Vec<Value> = self
            .changed
            .iter()
            .map(|change| {
                json!({
                    "cell": change.cell,
                    "base_cell": change.base_cell,
                    "id": change.id,
                    "name": change.name,
                    "diff": change.diff,
                })
            })
            .collect();
        let added: Vec<Value> = self
            .added
            .iter()
            .map(|cell| {
                json!({
                    "cell": cell.cell,
                    "cell_type": cell.cell_type,
                    "id": cell.id,
                    "name": cell.name,
                    "source": cell.source,
                })
            })
            .collect();
        let removed: Vec<Value> = self
            .removed
            .iter()
            .map(|cell| {
                json!({
                    "base_cell": cell.base_cell,
                    "cell_type": cell.cell_type,
                    "id": cell.id,
                    "name": cell.name,
                    "source": cell.source,
                })
            })
            .collect();
        json!({
            "base": "initial",
            "base_revision": base_revision,
            "revision": revision,
            "matched_by": self.matched_by,
            "changed_count": self.changed.len(),
            "added_count": self.added.len(),
            "removed_count": self.removed.len(),
            "unchanged_count": self.unchanged,
            "changed": changed,
            "added": added,
            "removed": removed,
        })
    }

    fn write_details(&self, out: &mut String) {
        for change in &self.changed {
            let _ = write!(
                out,
                "### [{}] changed (base [{}]",
                change.cell, change.base_cell
            );
            write_identity(out, change.id.as_deref(), change.name.as_deref());
            out.push_str(")\n");
            let _ = write!(out, "```diff\n{}```\n", change.diff);
        }
        for cell in &self.added {
            let _ = write!(
                out,
                "### [{}] added ({})",
                cell.cell,
                crate::render::inline_value(&cell.cell_type)
            );
            write_identity(out, cell.id.as_deref(), cell.name.as_deref());
            out.push('\n');
            write_source(out, &cell.source);
        }
        for cell in &self.removed {
            let _ = write!(
                out,
                "### base [{}] removed ({})",
                cell.base_cell,
                crate::render::inline_value(&cell.cell_type)
            );
            write_identity(out, cell.id.as_deref(), cell.name.as_deref());
            out.push('\n');
            write_source(out, &cell.source);
        }
    }
}

/// The ` · id x` / ` · name y` suffix shared by every row.
fn write_identity(out: &mut String, id: Option<&str>, name: Option<&str>) {
    if let Some(id) = id {
        let _ = write!(out, " · id {}", render::inline_reference(id));
    }
    if let Some(name) = name {
        let _ = write!(out, " · name {}", render::inline_reference(name));
    }
}

/// A fenced source block that the source itself cannot close.
fn write_source(out: &mut String, source: &str) {
    let fence = render::code_fence(source);
    let _ = write!(out, "{fence}python\n{}\n{fence}\n", source.trim_end());
}

/// Compare a baseline notebook with the current one.
pub(crate) fn compare(base: &AnyNotebook, current: &AnyNotebook) -> Diff {
    let base_cells = base.cells();
    let current_cells = current.cells();
    // The stable reference kind this format uses: Jupyter ids or marimo
    // names. A notebook with neither (or a mixed one) is index-matched.
    let reference_kind = current_cells
        .iter()
        .find_map(|cell| {
            if cell.id().is_some() {
                Some("id")
            } else if cell.marimo_name().is_some() {
                Some("name")
            } else {
                None
            }
        })
        .unwrap_or("index");
    let mut used = vec![false; base_cells.len()];
    let mut mapping: Vec<Option<usize>> = vec![None; current_cells.len()];
    // Stable references first: a move keeps its identity, so it is not
    // reported as a rewrite of every index it crossed.
    for (position, cell) in current_cells.iter().enumerate() {
        let Some(reference) = cell.stable_ref() else {
            continue;
        };
        if let Some(base_position) = base_cells
            .iter()
            .enumerate()
            .position(|(index, candidate)| {
                !used[index] && candidate.stable_ref() == Some(reference)
            })
        {
            mapping[position] = Some(base_position);
            used[base_position] = true;
        }
    }
    // Files without ids (nbformat < 4.5, anonymous marimo cells) keep their
    // order across a source edit, so the same index is the best available
    // match. Only cells with no stable reference on either side are paired:
    // pairing a removed id with an added one would hide both changes.
    let mut used_index = false;
    for (position, slot) in mapping.iter_mut().enumerate() {
        let current_cell = &current_cells[position];
        if current_cell.stable_ref().is_some() {
            // A stable ref either matched above or is a new cell; either way
            // the rest of the notebook was still matched by identity.
            continue;
        }
        used_index = true;
        if slot.is_none()
            && position < base_cells.len()
            && !used[position]
            && base_cells[position].stable_ref().is_none()
        {
            *slot = Some(position);
            used[position] = true;
        }
    }
    let mut changed = Vec::new();
    let mut added = Vec::new();
    let mut unchanged = 0;
    for (position, cell) in current_cells.iter().enumerate() {
        match mapping[position] {
            Some(base_position) => {
                let before = base_cells[base_position].source_text();
                let after = cell.source_text();
                if before == after {
                    unchanged += 1;
                } else {
                    changed.push(Changed {
                        cell: position,
                        base_cell: base_position,
                        id: cell.id().map(str::to_string),
                        name: cell.marimo_name().map(str::to_string),
                        diff: render::unified_diff(&before, &after),
                    });
                }
            }
            None => added.push(added_cell(position, cell)),
        }
    }
    let removed = base_cells
        .iter()
        .enumerate()
        .filter(|(position, _)| !used[*position])
        .map(|(position, cell)| Removed {
            base_cell: position,
            cell_type: cell.cell_type.clone(),
            id: cell.id().map(str::to_string),
            name: cell.marimo_name().map(str::to_string),
            source: cell.source_text().into_owned(),
        })
        .collect();
    Diff {
        changed,
        added,
        removed,
        unchanged,
        base_cells: base_cells.len(),
        current_cells: current_cells.len(),
        matched_by: if used_index { "index" } else { reference_kind },
    }
}

fn added_cell(position: usize, cell: &Cell) -> Added {
    Added {
        cell: position,
        cell_type: cell.cell_type.clone(),
        id: cell.id().map(str::to_string),
        name: cell.marimo_name().map(str::to_string),
        source: cell.source_text().into_owned(),
    }
}
