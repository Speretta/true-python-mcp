//! The shared batch runner and answer for `cell_edit.edits` and
//! `cell_set_source.updates`.
//!
//! One lock and one verified read cover the whole batch; entries are applied
//! in memory in call order and the file is written at most once. The mode
//! (`atomic`, `prefix`, `continue`) decides what a failure writes, and
//! `dry_run` suppresses the write without changing the validation.

use std::path::Path;

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value, json};

use crate::error::Error;
use crate::fs;
use crate::notebook::{AnyNotebook, Notebook};
use crate::render::Format;
use crate::tools::BatchMode;

use super::format_hint::{self, BatchHint};

/// One entry applied in memory, in batch order.
pub(super) struct AppliedEntry {
    /// 0-based batch index.
    pub index: usize,
    /// The resolved cell index, when the reference resolved.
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
    pub applied: Vec<AppliedEntry>,
    pub failed: Vec<FailedEntry>,
    pub not_attempted: Vec<usize>,
    pub format_note: Option<BatchHint>,
}

/// The batch outcome handed to the answer builder.
pub(super) struct BatchOutcome {
    /// The mode label echoed in the answer; `dry_run` when the shorthand was
    /// used, otherwise the write policy's name.
    pub mode_label: &'static str,
    pub dry_run: bool,
    pub applied: Vec<AppliedEntry>,
    pub failed: Vec<FailedEntry>,
    pub not_attempted: Vec<usize>,
    /// The new revision, or the verified current revision when nothing was
    /// written.
    pub revision: String,
    pub wrote: bool,
    pub total: usize,
    pub format_note: Option<BatchHint>,
}

/// Run one batch under the path lock: verify the current revision, apply the
/// entries in memory, and write at most once.
pub(super) fn run_batch(
    path: &Path,
    revision: &str,
    mode: BatchMode,
    mode_label: &'static str,
    dry_run: bool,
    total: usize,
    apply: impl FnOnce(&mut AnyNotebook) -> Result<BatchApply, Error>,
) -> Result<BatchOutcome, Error> {
    fs::with_file_lock(path, || {
        let snapshot = fs::read_verified(path, revision)?;
        let mut notebook = crate::notebook::open(&snapshot.content)
            .map_err(|message| Error::parse(path, message))?;
        let BatchApply {
            applied,
            failed,
            not_attempted,
            format_note,
        } = apply(&mut notebook)?;
        let may_write = !dry_run
            && match mode {
                BatchMode::Atomic => failed.is_empty(),
                BatchMode::Prefix | BatchMode::Continue => !applied.is_empty(),
            };
        let serialized = notebook.serialize();
        let (revision, wrote) = if may_write && serialized != snapshot.content {
            (fs::write(path, &serialized)?, true)
        } else {
            (snapshot.revision.clone(), false)
        };
        Ok(BatchOutcome {
            mode_label,
            dry_run,
            applied,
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
    let failed = !outcome.failed.is_empty();
    let is_error = !outcome.wrote && failed;
    let summary = summary(verb, &outcome);
    let payload = payload(path, &summary, &outcome);
    if is_error {
        let mut result =
            CallToolResult::error(vec![ContentBlock::text(markdown(path, &summary, &outcome))]);
        result.structured_content = Some(payload);
        result
    } else {
        match format {
            Format::Markdown => CallToolResult::success(vec![ContentBlock::text(markdown(
                path, &summary, &outcome,
            ))]),
            Format::Json => CallToolResult::structured(payload),
        }
    }
}

/// One summary line naming the counts and what the write did.
fn summary(verb: &str, outcome: &BatchOutcome) -> String {
    let applied = outcome.applied.len();
    let failed = outcome.failed.len();
    let skipped = outcome.not_attempted.len();
    let mut line = format!(
        "{verb} {applied} of {} batch entr{} (0-based); applied: {applied}, failed: {failed}, \
         not attempted: {skipped}",
        outcome.total,
        if outcome.total == 1 { "y" } else { "ies" }
    );
    if outcome.dry_run {
        line.push_str("; dry run, nothing was written");
    } else if outcome.wrote {
        if failed > 0 {
            line.push_str("; the successful entries were written");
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
        outcome.mode_label,
        outcome.dry_run
    );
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
    let is_error = !outcome.wrote && !outcome.failed.is_empty();
    let applied: Vec<Value> = outcome
        .applied
        .iter()
        .map(|entry| {
            let mut value = Map::new();
            value.insert("index".into(), json!(entry.index));
            value.insert("cell".into(), json!(entry.cell));
            value.insert("diff".into(), json!(entry.diff));
            for (key, extra) in &entry.extra {
                value.insert(key.clone(), extra.clone());
            }
            Value::Object(value)
        })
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
        "ok": !is_error,
        "summary": summary,
        "path": path.display().to_string(),
        "revision": outcome.revision,
        "mode": outcome.mode_label,
        "dry_run": outcome.dry_run,
        "written": outcome.wrote,
        "applied": applied,
        "failed": failed,
        "not_attempted": outcome.not_attempted,
    });
    if is_error {
        value["error"] = json!("batch_failed");
    }
    if let Some(note) = &outcome.format_note {
        value["format_hint"] = note.json();
    }
    value
}

/// Check the changed code cells once each and build one aggregate note.
pub(super) fn format_note(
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

fn cell_label(cell: Option<usize>) -> String {
    cell.map_or_else(|| "unresolved".to_string(), |cell| cell.to_string())
}
