//! `cell_update`: change one cell property or a batch, preserving outputs,
//! metadata and execution_count unless the caller asked to drop them, and
//! report the previous metadata and the one fixup's shifted indexes.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::{Value, json};

use crate::error::Error;
use crate::notebook::Notebook;
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, with_notebook_if_changed};

use super::super::request::{CellUpdateArgs, resolve_indices};

#[tool_router(router = cell_update_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Update Cell Properties",
        description = "Change cell properties: type (code, markdown, raw), metadata (Jupyter \
                       only; full replace, previous value returned), clear outputs (Jupyter \
                       only), and/or a marimo name (\"\" clears it to def _()). cells is always an \
                       array (index, Jupyter id or marimo name), even for one; omit it only to \
                       clear outputs everywhere (name needs one target). At least one property. A rename \
                       changes only the def name (decorators, async and annotations stay; a \
                       `def` with an inline body is refused). Jupyter conversions disclose \
                       dropped outputs; a \
                       markdown/raw to code conversion that would drop attachments is refused \
                       unless drop_attachments=true. marimo converts code to markdown (wrapping \
                       the source in mo.md(...)) and back. Returns the new revision. \
                       0-based index, Jupyter id or marimo name; \"2\" falls back to an index. \
                       Example: {\"cells\": [2], \"clear_outputs\": true}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn cell_update(
        &self,
        Parameters(args): Parameters<CellUpdateArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            if args.cell_type.is_none()
                && args.metadata.is_none()
                && !args.clear_outputs
                && args.name.is_none()
            {
                return Err(Error::invalid_input(
                    "provide at least one of cell_type, metadata, clear_outputs, name",
                ));
            }
            // Only clearing outputs may target "every code cell" implicitly;
            // changing type or replacing metadata must name its cells.
            if (args.cell_type.is_some() || args.metadata.is_some()) && args.cells.is_none() {
                return Err(Error::invalid_input(
                    "cells is required with cell_type or metadata (omit it only to clear \
                     outputs everywhere)",
                ));
            }
            // A name belongs to one cell: `cells` omitted means "every code
            // cell", and a batch cannot carry one name.
            if args.name.is_some() {
                match args.cells.as_deref() {
                    Some([_]) => {}
                    Some(_) => {
                        return Err(Error::invalid_input(
                            "name changes one cell: cells must hold exactly one reference. \
                             Rename the cells one call at a time, or drop name",
                        ));
                    }
                    None => {
                        return Err(Error::invalid_input(
                            "name changes one cell and requires cells with exactly one \
                             reference; omitting cells targets every code cell",
                        ));
                    }
                }
            }
            let requested_name = args.name.clone();
            let has_other_property =
                args.cell_type.is_some() || args.metadata.is_some() || args.clear_outputs;
            let new_type = args
                .cell_type
                .as_ref()
                .map(|kind| kind.as_str().to_string());
            let ((updated, renamed, warning), new_revision) =
                with_notebook_if_changed(&args.path, &args.revision, |notebook| {
                    let targets: Vec<usize> = match &args.cells {
                        Some(refs) => resolve_indices(notebook.cells(), refs)?,
                        None => (0..notebook.cells().len())
                            .filter(|index| notebook.cells()[*index].cell_type == "code")
                            .collect(),
                    };
                    // A name has exactly one target (checked above); remember
                    // it before the loop consumes the list. The rename runs
                    // after the fixup, so it adds the scaffold shift.
                    let name_target = requested_name.as_ref().map(|_| targets[0]);
                    let mut updated = Vec::new();
                    // Disclosures are recorded with the pre-scaffold index:
                    // the fixup may insert the marimo `mo` cell at index 0,
                    // which shifts every index in the answer and in the
                    // warning text. `shift` is applied to both below.
                    let mut disclosures: Vec<(usize, String)> = Vec::new();
                    let before = notebook.cells().len();
                    let mut markdown_index = None;
                    for index in targets {
                        let mut entry =
                            Value::Object([("index".into(), json!(index))].into_iter().collect());
                        // Outputs first: a code->markdown conversion would
                        // leave nothing to clear, and one call should not
                        // fail on its own ordering.
                        if args.clear_outputs {
                            notebook.clear_outputs(Some(index))?;
                            entry["outputs_cleared"] = json!(true);
                        }
                        if let Some(metadata) = &args.metadata {
                            let previous = notebook.set_metadata(index, metadata.clone())?;
                            entry["previous_metadata"] = json!(previous);
                        }
                        if let Some(new_type) = &new_type {
                            let previous = notebook.cells()[index].cell_type.clone();
                            // An attachment would be dropped by the conversion:
                            // refuse before mutating, so the default path can
                            // never lose it silently. The explicit opt-in
                            // reports the count below.
                            let attachments =
                                notebook.cells()[index].extra.contains_key("attachments");
                            if attachments && new_type == "code" && !args.drop_attachments {
                                return Err(Error::invalid_input(format!(
                                    "cell {index}: converting {previous} to code would drop its \
                                     attachments; pass drop_attachments=true to convert anyway \
                                     and lose the field, or keep the cell markdown"
                                )));
                            }
                            let dropped = notebook.convert_type(index, new_type)?;
                            if dropped.outputs > 0 {
                                entry["outputs_dropped"] = json!(dropped.outputs);
                                disclosures.push((
                                    index,
                                    format!(
                                        "converting {previous} to {new_type} dropped {} stored \
                                         output(s)",
                                        dropped.outputs
                                    ),
                                ));
                            }
                            // A cell can have run with no stored outputs; the
                            // count is a separate fact, so report it even
                            // when `outputs` was already empty.
                            if dropped.execution_count {
                                entry["execution_count_dropped"] = json!(true);
                                disclosures.push((
                                    index,
                                    format!(
                                        "converting {previous} to {new_type} dropped the \
                                         execution count (the cell had run)"
                                    ),
                                ));
                            }
                            if dropped.attachments > 0 {
                                entry["attachments_dropped"] = json!(dropped.attachments);
                                disclosures.push((
                                    index,
                                    format!(
                                        "converting {previous} to {new_type} dropped {} \
                                         attachment field(s); a {new_type} cell cannot store \
                                         \"attachments\"",
                                        dropped.attachments
                                    ),
                                ));
                            }
                            if markdown_index.is_none() && notebook.cells()[index].is_markdown() {
                                markdown_index = Some(index);
                            }
                            entry["cell_type"] = json!(new_type);
                            entry["previous_type"] = json!(previous);
                        }
                        updated.push(entry);
                    }
                    // One fixup after the whole batch: the marimo `mo`
                    // scaffold is inserted at index 0, so per-target fixups
                    // would make every later warning and index point at the
                    // wrong cell.
                    let notices = match markdown_index {
                        Some(index) => notebook.finalize_mutation(index)?,
                        None => Vec::new(),
                    };
                    let shift = notebook.cells().len() - before;
                    let mut warnings: Vec<String> = disclosures
                        .into_iter()
                        .map(|(index, message)| format!("cell {}: {message}", index + shift))
                        .collect();
                    warnings.extend(notices);
                    // The scaffold shifts the reported indexes with it.
                    if shift > 0 {
                        for entry in &mut updated {
                            if let Some(index) = entry["index"].as_u64() {
                                entry["index"] = json!(index + shift as u64);
                            }
                        }
                    }
                    // The rename is last: a conversion may have rebuilt the
                    // header (and, on a marimo markdown conversion, inserted
                    // the `mo` scaffold in front of the cell).
                    let renamed = match (&requested_name, name_target) {
                        (Some(requested), Some(target)) => {
                            Some(notebook.rename_cell(target + shift, requested)?)
                        }
                        _ => None,
                    };
                    let changed = has_other_property
                        || renamed.as_ref().is_some_and(|outcome| outcome.renamed);
                    Ok(((updated, renamed, warnings), changed))
                })?;
            // The previous metadata is echoed so it can be restored from
            // the answer alone (the disclosure cell_set_metadata made).
            let echoes: Vec<String> = updated
                .iter()
                .filter_map(|entry| {
                    let index = entry.get("index")?;
                    let previous = entry.get("previous_metadata")?;
                    Some(format!(
                        "cell {index} previous metadata:\n```json\n{}\n```",
                        serde_json::to_string_pretty(previous)
                            .unwrap_or_else(|_| previous.to_string())
                    ))
                })
                .collect();
            let warning_text = (!warning.is_empty()).then(|| warning.join("\n\n"));
            // The answer describes what changed: a name request that was
            // already satisfied must not hide a conversion (or another
            // property) that did write. A no-op name alone is the only case
            // that says nothing was written.
            let summary = match (&renamed, has_other_property) {
                (Some(outcome), false) if outcome.renamed => format!(
                    "renamed cell {} (0-based): {} -> {}",
                    outcome.index,
                    name_display(outcome.previous_name.as_deref()),
                    name_display(outcome.name.as_deref()),
                ),
                (Some(outcome), true) if outcome.renamed => format!(
                    "renamed cell {} (0-based): {} -> {}; updated {} cell(s)",
                    outcome.index,
                    name_display(outcome.previous_name.as_deref()),
                    name_display(outcome.name.as_deref()),
                    updated.len(),
                ),
                (Some(outcome), false) => match &outcome.name {
                    Some(name) => format!(
                        "cell {} (0-based) is already named {name}; nothing was written",
                        outcome.index
                    ),
                    None => format!(
                        "cell {} (0-based) is already anonymous; nothing was written",
                        outcome.index
                    ),
                },
                _ => format!("updated {} cell(s)", updated.len()),
            };
            // A name the parser normalized, and a name request that was
            // already satisfied alongside another change, are both disclosed
            // without claiming a write that did not happen (or hiding one
            // that did).
            let requested_raw = args.name.as_deref().filter(|name| !name.is_empty());
            let normalization_note = match (&renamed, requested_raw) {
                (Some(outcome), Some(requested)) if outcome.name.as_deref() != Some(requested) => {
                    Some(format!(
                        "requested name {requested:?} was normalized to {:?} (Python \
                         normalizes identifiers to NFKC)",
                        outcome.name.as_deref().unwrap_or("_")
                    ))
                }
                _ => None,
            };
            let name_note = match &renamed {
                Some(outcome) if !outcome.renamed && has_other_property => {
                    Some(match &outcome.name {
                        Some(name) => format!(
                            "name unchanged: cell {} (0-based) was already named {name}",
                            outcome.index
                        ),
                        None => format!(
                            "name unchanged: cell {} (0-based) was already anonymous",
                            outcome.index
                        ),
                    })
                }
                _ => None,
            };
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &new_revision,
                || {
                    let mut parts = echoes;
                    if let Some(outcome) = &renamed
                        && outcome.renamed
                    {
                        // The new header is the evidence: a caller verifies
                        // the rename without paying for a second read.
                        parts.push(format!("new header:\n```python\n{}```", outcome.header));
                    }
                    if let Some(note) = &name_note {
                        parts.push(note.clone());
                    }
                    if let Some(note) = &normalization_note {
                        parts.push(note.clone());
                    }
                    if let Some(warning) = &warning_text {
                        parts.push(warning.clone());
                    }
                    (!parts.is_empty()).then(|| parts.join("\n\n"))
                },
                || {
                    let mut value = json!({"updated": updated});
                    if let Some(outcome) = &renamed {
                        value["cell"] = json!(outcome.index);
                        value["previous_name"] = json!(outcome.previous_name);
                        value["name"] = json!(outcome.name);
                        value["renamed"] = json!(outcome.renamed);
                        value["header"] = json!(outcome.header.trim_end());
                    }
                    if let Some(requested) = requested_raw
                        && normalization_note.is_some()
                    {
                        value["requested_name"] = json!(requested);
                    }
                    if let Some(warning) = &warning_text {
                        value["warning"] = json!(warning);
                    }
                    value
                },
            ))
        })
        .await
    }
}

/// How a name appears in a one-line answer: the cell's `def` name, or `_` for
/// marimo's anonymous slot.
fn name_display(name: Option<&str>) -> &str {
    name.unwrap_or("_")
}
