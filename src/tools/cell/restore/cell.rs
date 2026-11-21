//! `cell_restore`: put one deleted-array entry back, preserving source, id,
//! outputs, metadata, execution_count and attachments where the target can
//! carry them, and disclose what it cannot.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::{Value, json};

use crate::error::Error;
use crate::notebook::{Notebook, name_hazard};
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, with_notebook_if_changed};

use super::super::request::CellRestoreArgs;

/// The caveat a successful restore carries when the target stores no identity
/// a repeat can match, so a second call with the same payload inserts another
/// copy: a Jupyter file without cell ids, a payload without a usable id, or an
/// anonymous marimo cell.
const RETRY_DUPLICATES: &str = "warning: a repeat of this restore inserts a second copy: this \
     target has no cell identity to match the payload (Jupyter without cell ids, a payload \
     without an id, or an anonymous marimo cell)";

#[tool_router(router = cell_restore_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Restore Deleted Cell",
        description = "Restore a cell deleted by cell_delete: pass exactly one deleted-array entry \
                       unchanged. Restoring an already-present cell is a no-op (nothing written); an \
                       id taken by another cell reports taken_id and no-ops when an identical cell \
                       exists, else inserts a copy under a fresh id; a payload without extra restores \
                       empty outputs/metadata. Jupyter keeps source, metadata, outputs, \
                       execution_count and attachments; a free id is reused. marimo \
                       rebuilds an app code or markdown cell under its name: identical content is \
                       the same no-op, otherwise the name is refused, as is a block cell. A \
                       retried restore duplicates when no id matches; it warns. Inserts \
                       at index (0-based; default recorded, clamped). Returns the new \
                       revision. Example: {\"cell\": <one deleted entry>, \"index\": 2}.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_restore(
        &self,
        Parameters(args): Parameters<CellRestoreArgs>,
    ) -> Result<CallToolResult, Error> {
        // A payload that is not a cell_delete entry is refused before the file
        // is opened: the answer names the offending fields and the file (and
        // its revision) cannot change.
        if let Some(message) = args.payload_error() {
            return Err(Error::invalid_input(message));
        }
        blocking(move || {
            let requested = args.index.unwrap_or(args.cell.index);
            let cell_type = args.cell.cell_type.as_str();
            // The payload's spelling of the name, for the disclosure below: a
            // legacy payload may carry the anonymous `__` slot or a
            // compatibility spelling the parser normalizes.
            let payload_name = args
                .cell
                .extra
                .get("marimo")
                .and_then(|marimo| marimo.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let ((index, outcome, restored_name, notices), new_revision) =
                with_notebook_if_changed(&args.path, &args.revision, |notebook| {
                    let index = requested.min(notebook.cells().len());
                    let before = notebook.cells().len();
                    let outcome = notebook.restore_cell(
                        index,
                        cell_type,
                        &args.cell.source,
                        args.cell.extra,
                    )?;
                    // An already-present payload is a no-op: no cell was
                    // inserted, so the fixup must not run and no write may
                    // happen. Report the existing cell's index.
                    if outcome.already_present {
                        let existing = outcome.existing_index.unwrap_or(index);
                        let name = notebook.cells()[existing].marimo_name().map(str::to_string);
                        return Ok(((existing, outcome, name, Vec::new()), false));
                    }
                    // The same after-mutation fixup every insert runs: a
                    // restored markdown cell needs the `mo` definition, and
                    // the scaffold is inserted at index 0, so the reported
                    // index is the cell's final position.
                    let notices = notebook.finalize_mutation(index)?;
                    let shift = notebook.cells().len() - before - 1;
                    let at = index + shift;
                    let name = notebook.cells()[at].marimo_name().map(str::to_string);
                    Ok(((at, outcome, name, notices), true))
                })?;
            // The identity is part of the answer: the caller needs to know
            // whether the original id came back or a fresh one was minted.
            let mut notes = Vec::new();
            // The restored cell must carry the name a read reports, so a
            // legacy `_`/`__` slot is dropped and a compatibility spelling is
            // stored normalized; both are disclosed.
            let name_note = match &payload_name {
                Some(requested) if Some(requested.as_str()) != restored_name.as_deref() => {
                    Some(match &restored_name {
                        Some(restored) => format!(
                            "the payload's name {requested:?} was normalized to {restored:?} \
                             (Python normalizes identifiers to NFKC)"
                        ),
                        None => format!(
                            "the payload's name {requested:?} is marimo's anonymous slot, so the \
                             cell was restored unnamed"
                        ),
                    })
                }
                _ => None,
            };
            if let Some(note) = &name_note {
                notes.push(note.clone());
            }
            // A name the old payload carries can be a module binding or a
            // keyword after normalization; the file loads only in the first
            // sense, so the consequence is part of the answer.
            let name_warning = match (&payload_name, &restored_name) {
                (Some(raw), Some(stored)) => name_hazard(raw, stored),
                _ => None,
            };
            if let Some(warning) = &name_warning {
                notes.push(warning.clone());
            }
            if outcome.already_present {
                let id = outcome
                    .id
                    .as_deref()
                    .map(|id| format!(" under id {id}"))
                    .unwrap_or_default();
                let taken = outcome
                    .taken_id
                    .as_deref()
                    .map(|taken| format!("; the payload id {taken} belongs to a different cell"))
                    .unwrap_or_default();
                notes.push(format!(
                    "already present: cell {index} (0-based) already has this content{id}{taken}; \
                     nothing was inserted, nothing was written, and the revision did not change"
                ));
            } else if !outcome.idempotent {
                // The inserted copy has no identity the payload can match on a
                // retry, so say so instead of leaving the caller to discover
                // the duplicate.
                notes.push(RETRY_DUPLICATES.to_string());
            }
            if let Some(id) = &outcome.id
                && !outcome.already_present
            {
                notes.push(if outcome.id_reused {
                    format!("id: {id} (reused)")
                } else if let Some(taken) = &outcome.taken_id {
                    format!(
                        "id: {id} (new; a different cell already uses the deleted id {taken}, \
                         so the restored cell is a copy under a fresh id)"
                    )
                } else {
                    format!("id: {id} (new; the deleted id was unusable or absent)")
                });
            }
            if !outcome.dropped_fields.is_empty() {
                notes.push(format!(
                    "fields the target cannot store on this cell, dropped: {}",
                    outcome.dropped_fields.join(", ")
                ));
            }
            notes.extend(notices);
            let warning = (!notes.is_empty()).then(|| notes.join("\n"));
            let id = outcome.id.clone();
            let id_reused = outcome.id_reused;
            let already_present = outcome.already_present;
            let taken_id = outcome.taken_id.clone();
            let dropped = outcome.dropped_fields.clone();
            let idempotent = outcome.idempotent;
            let retry_warning = (!outcome.idempotent).then(|| RETRY_DUPLICATES.to_string());
            let summary = if already_present {
                format!(
                    "cell {index} (0-based, {cell_type}) is already present; nothing was written"
                )
            } else {
                format!("restored cell {index} (0-based, {cell_type})")
            };
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &new_revision,
                || warning.clone(),
                || {
                    let mut payload = json!({
                        "cell": index,
                        "cell_type": cell_type,
                        "id": id,
                        "id_reused": id_reused,
                        "already_present": already_present,
                        "taken_id": taken_id,
                        "dropped_fields": dropped,
                        "idempotent": idempotent,
                    });
                    if let Some(warning) = &retry_warning {
                        payload["warning"] = json!(warning);
                    }
                    if let Some(note) = &name_note {
                        payload["name_note"] = json!(note);
                    }
                    if let Some(warning) = &name_warning {
                        payload["name_warning"] = json!(warning);
                    }
                    payload
                },
            ))
        })
        .await
    }
}
