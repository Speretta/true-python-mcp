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
                       only; full replace, previous value returned), clear outputs (Jupyter only), \
                       a marimo name \
                       (\"\" clears it to def _()), and/or a Jupyter cell id (1-64 ASCII \
                       letters, digits, '-' or '_'; unique; every other field preserved). cells: \
                       one reference or an array (index, \
                       Jupyter id or marimo name). Omit it only to clear outputs everywhere \
                       (name and id need one target). At least one property. A name rename \
                       changes only the \
                       def name (decorators, async and annotations stay; an inline body is \
                       refused). Conversions disclose dropped outputs; a markdown/raw to code \
                       conversion that would drop attachments is refused unless \
                       drop_attachments=true; marimo wraps markdown in mo.md(...). Returns the \
                       new revision. \
                       0-based index, Jupyter id or marimo \
                       name; \"2\" falls back to an index. Example: {\"cells\": [2], \
                       \"clear_outputs\": true}.",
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
                && args.id.is_none()
            {
                return Err(Error::invalid_input(
                    "provide at least one of cell_type, metadata, clear_outputs, name, id",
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
            // The same rule for a Jupyter id rename.
            if args.id.is_some() {
                match args.cells.as_deref() {
                    Some([_]) => {}
                    Some(_) => {
                        return Err(Error::invalid_input(
                            "id changes one cell: cells must hold exactly one reference. \
                             Rename the cells one call at a time, or drop id",
                        ));
                    }
                    None => {
                        return Err(Error::invalid_input(
                            "id changes one cell and requires cells with exactly one \
                             reference; omitting cells targets every code cell",
                        ));
                    }
                }
            }
            if args.name.is_some() && args.id.is_some() {
                return Err(Error::invalid_input(
                    "name and id are mutually exclusive: name renames a marimo cell and id \
                     renames a Jupyter cell; set exactly one",
                ));
            }
            let requested_name = args.name.clone();
            let requested_id = args.id.clone();
            let has_other_property =
                args.cell_type.is_some() || args.metadata.is_some() || args.clear_outputs;
            let new_type = args
                .cell_type
                .as_ref()
                .map(|kind| kind.as_str().to_string());
            let ((updated, renamed, renamed_id, warning), new_revision) =
                with_notebook_if_changed(&args.path, &args.revision, |notebook| {
                    let targets: Vec<usize> = match &args.cells {
                        Some(refs) => resolve_indices(notebook.cells(), refs)?,
                        None => (0..notebook.cells().len())
                            .filter(|index| notebook.cells()[*index].cell_type == "code")
                            .collect(),
                    };
                    // A name or id has exactly one target (checked above);
                    // remember it before the loop consumes the list. Both run
                    // after the fixup, so they add the scaffold shift.
                    let name_target = requested_name.as_ref().map(|_| targets[0]);
                    let id_target = requested_id.as_ref().map(|_| targets[0]);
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
                    // A Jupyter id rename is last and touches only the `id`
                    // field. A Jupyter notebook has no scaffold shift, but the
                    // target is computed with it so the rule stays uniform.
                    let renamed_id = match (&requested_id, id_target) {
                        (Some(requested), Some(target)) => {
                            let target = target + shift;
                            let previous = notebook.cells()[target].id().map(str::to_string);
                            if previous.as_deref() == Some(requested.as_str()) {
                                Some((target, previous, false))
                            } else {
                                notebook.set_cell_id(target, requested)?;
                                Some((target, previous, true))
                            }
                        }
                        _ => None,
                    };
                    let changed = has_other_property
                        || renamed.as_ref().is_some_and(|outcome| outcome.renamed)
                        || renamed_id.as_ref().is_some_and(|(_, _, changed)| *changed);
                    Ok(((updated, renamed, renamed_id, warnings), changed))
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
            let name_renamed = renamed.as_ref().is_some_and(|outcome| outcome.renamed);
            let base_summary = match (&renamed, has_other_property) {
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
            let requested_id_text = requested_id.as_deref().unwrap_or_default();
            let summary = match &renamed_id {
                Some((target, previous, true)) if !has_other_property && !name_renamed => format!(
                    "renamed cell {target} (0-based) id: {} -> {requested_id_text}",
                    id_display(previous.as_deref())
                ),
                Some((target, previous, true)) => format!(
                    "renamed cell {target} (0-based) id: {} -> {requested_id_text}; updated {} \
                     cell(s)",
                    id_display(previous.as_deref()),
                    updated.len()
                ),
                Some((target, _, false)) if !has_other_property && !name_renamed => format!(
                    "cell {target} (0-based) already has id {requested_id_text}; nothing was \
                     written"
                ),
                _ => base_summary,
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
                    if let Some((target, previous, changed)) = &renamed_id {
                        if *changed {
                            parts.push(format!(
                                "cell {target} id: {} -> {requested_id_text}",
                                id_display(previous.as_deref())
                            ));
                        } else if has_other_property || name_renamed {
                            parts.push(format!(
                                "id unchanged: cell {target} (0-based) was already \
                                 {requested_id_text}"
                            ));
                        }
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
                    if let Some((target, previous, changed)) = &renamed_id {
                        value["cell"] = json!(target);
                        value["previous_id"] = json!(previous);
                        value["id"] = json!(requested_id);
                        value["id_renamed"] = json!(changed);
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

/// How an id appears in an answer: the stored id or `(none)`.
fn id_display(id: Option<&str>) -> &str {
    id.unwrap_or("(none)")
}
