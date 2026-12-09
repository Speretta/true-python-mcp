//! The shared batch runner and answer for `cell_edit.edits` and
//! `cell_set_source.updates`.
//!
//! One lock and one verified read cover the whole batch; entries are applied
//! in memory in call order and the file is written at most once. The mode
//! (`atomic`, `prefix`, `continue`) decides what a failure writes, and
//! `dry_run` suppresses the write without changing the validation. `applied`
//! always means written; entries validated without a write are `validated`.

use std::path::Path;

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value, json};

use crate::error::Error;
use crate::fs;
use crate::notebook::{AnyNotebook, Notebook};
use crate::render::Format;
use crate::tools::BatchMode;
use crate::tools::markdown_with_core;

use super::format_hint::{self, BatchHint};
use super::request::CellRef;

/// One entry that passed validation and was applied in memory.
pub(super) struct AppliedEntry {
    /// 0-based batch index.
    pub index: usize,
    /// The resolved cell index.
    pub cell: Option<usize>,
    /// Unified diff for this entry (empty for a no-op).
    pub diff: String,
    /// Per-entry fields: source bytes for `cell_set_source`, nothing extra for
    /// `cell_edit`.
    pub extra: Map<String, Value>,
}

/// One entry that failed, with the typed error kind.
pub(super) struct FailedEntry {
    /// 0-based batch index.
    pub index: usize,
    /// The resolved cell index when it is known; the raw index for an
    /// integer reference that failed to resolve; `None` otherwise.
    pub cell: Option<usize>,
    /// The stable error kind, e.g. `anchor_not_found`.
    pub kind: &'static str,
    /// The full error message.
    pub message: String,
}

/// What one apply pass produced.
pub(super) struct BatchApply {
    /// Entries that passed and were applied in memory, in call order.
    pub valid: Vec<AppliedEntry>,
    pub failed: Vec<FailedEntry>,
    pub not_attempted: Vec<usize>,
    /// Cells this pass changed in memory; the format note is computed from
    /// them only after a write actually happened.
    pub changed: Vec<usize>,
}

/// The batch outcome handed to the answer builder.
pub(super) struct BatchOutcome {
    pub mode: BatchMode,
    pub dry_run: bool,
    /// The written pass, including no-op entries marked `no_op: true` (the
    /// source already matched and no bytes changed for that entry). Empty
    /// when nothing was written.
    pub applied: Vec<AppliedEntry>,
    /// Entries that passed in memory when nothing was written (atomic failure
    /// or dry run).
    pub validated: Vec<AppliedEntry>,
    pub failed: Vec<FailedEntry>,
    pub not_attempted: Vec<usize>,
    /// The new revision, or the verified current revision when nothing was
    /// written.
    pub revision: String,
    pub wrote: bool,
    pub total: usize,
    pub format_note: Option<BatchHint>,
}

impl BatchOutcome {
    /// Every entry succeeded: no failure and nothing left unattempted. A
    /// partial prefix or continue batch is a transport success but not `ok`.
    fn ok(&self) -> bool {
        self.failed.is_empty() && self.not_attempted.is_empty()
    }

    /// A call that wrote nothing and failed at least once is an error result.
    fn is_error(&self) -> bool {
        !self.wrote && !self.failed.is_empty()
    }
}

/// Run one batch under the path lock: verify the current revision, apply the
/// entries in memory, and write at most once.
pub(super) fn run_batch(
    path: &Path,
    revision: &str,
    mode: BatchMode,
    dry_run: bool,
    total: usize,
    apply: impl FnOnce(&mut AnyNotebook) -> Result<BatchApply, Error>,
) -> Result<BatchOutcome, Error> {
    fs::with_file_lock(path, || {
        let snapshot = fs::read_verified(path, revision)?;
        let mut notebook = crate::notebook::open(&snapshot.content)
            .map_err(|message| Error::parse(path, message))?;
        let BatchApply {
            valid,
            failed,
            not_attempted,
            mut changed,
        } = apply(&mut notebook)?;
        let may_write = !dry_run
            && match mode {
                BatchMode::Atomic => failed.is_empty(),
                BatchMode::Prefix | BatchMode::Continue => !valid.is_empty(),
            };
        let serialized = notebook.serialize();
        let (revision, wrote) = if may_write && serialized != snapshot.content {
            (fs::write(path, &serialized)?, true)
        } else {
            (snapshot.revision.clone(), false)
        };
        let format_note = wrote
            .then(|| batch_format_note(path, &notebook, &mut changed))
            .flatten();
        let (applied, validated) = if wrote {
            (valid, Vec::new())
        } else {
            (Vec::new(), valid)
        };
        Ok(BatchOutcome {
            mode,
            dry_run,
            applied,
            validated,
            failed,
            not_attempted,
            revision,
            wrote,
            total,
            format_note,
        })
    })
}

/// Build the success or error result. Nothing written plus at least one
/// failed entry is an error result carrying the same fields; a written
/// partial batch is a success.
pub(super) fn finish(
    format: Format,
    path: &Path,
    verb: &str,
    outcome: BatchOutcome,
) -> CallToolResult {
    let summary = summary(verb, &outcome);
    let core = json!({
        "ok": outcome.ok(),
        "summary": &summary,
        "path": path.display().to_string(),
        "revision": &outcome.revision,
    });
    if outcome.is_error() {
        let mut result =
            CallToolResult::error(vec![ContentBlock::text(markdown(path, &summary, &outcome))]);
        result.structured_content = Some(payload(path, &summary, &outcome));
        result
    } else {
        match format {
            Format::Markdown => markdown_with_core(markdown(path, &summary, &outcome), core),
            Format::Json => CallToolResult::structured(payload(path, &summary, &outcome)),
        }
    }
}

/// One summary line naming every count and what the write did.
fn summary(verb: &str, outcome: &BatchOutcome) -> String {
    let applied = outcome.applied.len();
    let validated = outcome.validated.len();
    let failed = outcome.failed.len();
    let skipped = outcome.not_attempted.len();
    let no_op = outcome
        .applied
        .iter()
        .chain(outcome.validated.iter())
        .filter(|entry| entry.extra.get("no_op") == Some(&Value::Bool(true)))
        .count();
    let mut line = format!(
        "{verb} {} of {} batch entr{} (0-based); applied: {applied}, validated: {validated}, \
         no-op: {no_op}, failed: {failed}, not attempted: {skipped}",
        applied + validated,
        outcome.total,
        if outcome.total == 1 { "y" } else { "ies" }
    );
    if outcome.dry_run {
        line.push_str("; dry run, nothing was written");
    } else if outcome.wrote {
        if !outcome.failed.is_empty() || !outcome.not_attempted.is_empty() {
            line.push_str("; the applied entries were written");
        }
    } else if failed > 0 {
        line.push_str("; nothing was written");
    } else {
        line.push_str("; nothing to write");
    }
    line
}

fn markdown(path: &Path, summary: &str, outcome: &BatchOutcome) -> String {
    let mut out = format!(
        "{summary}\npath: {}\nrevision: {}\nmode: {}\ndry_run: {}",
        path.display(),
        outcome.revision,
        outcome.mode.as_str(),
        outcome.dry_run
    );
    if !outcome.validated.is_empty() {
        let entries = entry_list(&outcome.validated);
        out.push_str(&format!("\nvalidated in memory (not written): {entries}"));
    }
    if !outcome.failed.is_empty() {
        out.push_str("\nfailed entries:");
        for failed in &outcome.failed {
            out.push_str(&format!(
                "\n- entry {} (cell {}): {}: {}",
                failed.index,
                cell_label(failed.cell),
                failed.kind,
                failed.message
            ));
        }
    }
    if !outcome.not_attempted.is_empty() {
        let indexes: Vec<String> = outcome
            .not_attempted
            .iter()
            .map(|index| index.to_string())
            .collect();
        out.push_str(&format!("\nnot attempted: {}", indexes.join(", ")));
    }
    for applied in &outcome.applied {
        if applied.diff.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "\n\nentry {} (cell {}):\n```diff\n{}```",
            applied.index,
            cell_label(applied.cell),
            applied.diff
        ));
    }
    if let Some(note) = &outcome.format_note {
        out.push_str("\n\n");
        out.push_str(&note.markdown());
    }
    out
}

fn payload(path: &Path, summary: &str, outcome: &BatchOutcome) -> Value {
    let applied: Vec<Value> = outcome
        .applied
        .iter()
        .map(|entry| entry_json(entry, true))
        .collect();
    let validated: Vec<Value> = outcome
        .validated
        .iter()
        .map(|entry| entry_json(entry, false))
        .collect();
    let failed: Vec<Value> = outcome
        .failed
        .iter()
        .map(|entry| {
            json!({
                "index": entry.index,
                "cell": entry.cell,
                "error": entry.kind,
                "message": entry.message,
            })
        })
        .collect();
    let mut value = json!({
        "ok": outcome.ok(),
        "summary": summary,
        "path": path.display().to_string(),
        "revision": outcome.revision,
        "mode": outcome.mode.as_str(),
        "dry_run": outcome.dry_run,
        "written": outcome.wrote,
        "applied": applied,
        "validated": validated,
        "failed": failed,
        "not_attempted": outcome.not_attempted,
    });
    if outcome.is_error() {
        value["error"] = json!("batch_failed");
    }
    if let Some(note) = &outcome.format_note {
        value["format_hint"] = note.json();
    }
    value
}

fn entry_json(entry: &AppliedEntry, include_diff: bool) -> Value {
    let mut value = Map::new();
    value.insert("index".into(), json!(entry.index));
    value.insert("cell".into(), json!(entry.cell));
    if include_diff {
        value.insert("diff".into(), json!(entry.diff));
    }
    for (key, extra) in &entry.extra {
        value.insert(key.clone(), extra.clone());
    }
    Value::Object(value)
}

/// The resolved integer of an index reference, used as a failure's cell when
/// the reference itself did not resolve.
pub(super) fn raw_cell(reference: &CellRef) -> Option<usize> {
    match reference {
        CellRef::Index(index) => usize::try_from(*index).ok(),
        CellRef::Name(_) => None,
    }
}

/// Check the changed code cells once each and build one aggregate note. Only
/// called after a write, so a dry run or an atomic failure carries no note.
fn batch_format_note(
    path: &Path,
    notebook: &AnyNotebook,
    changed: &mut Vec<usize>,
) -> Option<BatchHint> {
    changed.sort_unstable();
    changed.dedup();
    let cells: Vec<(usize, String, String)> = changed
        .iter()
        .map(|&index| {
            let cell = &notebook.cells()[index];
            (
                index,
                cell.cell_type.clone(),
                cell.source_text().into_owned(),
            )
        })
        .collect();
    format_hint::check_many(path, &cells)
}

fn entry_list(entries: &[AppliedEntry]) -> String {
    entries
        .iter()
        .map(|entry| format!("entry {} (cell {})", entry.index, cell_label(entry.cell)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn cell_label(cell: Option<usize>) -> String {
    cell.map_or_else(|| "unresolved".to_string(), |cell| cell.to_string())
}
