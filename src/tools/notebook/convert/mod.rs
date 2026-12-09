//! `notebook_convert`: copy or move a notebook between formats and paths.
//!
//! The create tool never converts; this module owns the conversion pair
//! semantics the `notebook` model exposes ([`AnyNotebook::convert`] and
//! [`AnyNotebook::export_markdown`]) plus the target path contract: no
//! overwrite, a read guard on the source, verification of the written target,
//! and a source delete only for a move whose verification, revision and
//! lossiness gates all pass.

use std::path::Path;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{self, AnyNotebook, Format as NotebookFormat, Notebook};
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, respond_with_core};

mod args;

pub use args::{ConvertMode, ConvertTarget, NotebookConvertArgs};

mod verify;

use verify::{Verification, verify_content};

/// The target format: `to` when given, the extension otherwise. A `to` that
/// contradicts a recognized extension is a caller error, never a guess.
fn resolve_target(args: &NotebookConvertArgs) -> Result<ConvertTarget, Error> {
    let inferred = ConvertTarget::from_extension(&args.path);
    match (args.to, inferred) {
        (Some(explicit), Some(inferred)) if explicit != inferred => {
            Err(Error::invalid_input(format!(
                "`to` is {} but the target extension picks {}; use a matching path or drop `to`",
                explicit.label(),
                inferred.label()
            )))
        }
        (Some(explicit), _) => Ok(explicit),
        (None, Some(inferred)) => Ok(inferred),
        (None, None) => Err(Error::invalid_input(format!(
            "cannot infer the target format from {}; use a .ipynb, .py or .md path, or pass `to`",
            args.path.display()
        ))),
    }
}

/// The same file must never be source and target: a create would replace the
/// source bytes and a move would then delete the only copy.
fn same_file(source: &Path, target: &Path) -> bool {
    if source == target {
        return true;
    }
    matches!(
        (std::fs::canonicalize(source), std::fs::canonicalize(target)),
        (Ok(source), Ok(target)) if source == target
    )
}

fn ensure_parent(path: &Path) -> Result<(), Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|source| Error::io(parent.to_path_buf(), source))?;
    }
    Ok(())
}

#[tool_router(router = convert_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Convert Notebook",
        description = "Copy or move a notebook between formats and paths. `to` (or the \
                       target extension) picks jupyter, marimo or markdown; a mismatch is an \
                       error. copy (default) keeps the source; same-format copy is byte-exact, \
                       cross-format reports warnings. move requires source_revision, verifies \
                       the target, then deletes the source only if the revision still matches \
                       and warnings are empty or allow_lossy=true. No overwrite; dry_run \
                       writes nothing. Returns the revision. Example: {\"from_path\": \
                       \"nb.ipynb\", \"path\": \"app.py\"}.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn notebook_convert(
        &self,
        Parameters(args): Parameters<NotebookConvertArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            let target = resolve_target(&args)?;
            if same_file(&args.from_path, &args.path) {
                return Err(Error::invalid_input(format!(
                    "source and target are the same file: {}",
                    args.from_path.display()
                )));
            }
            if fs::exists(&args.path) {
                return Err(Error::AlreadyExists {
                    path: args.path.clone(),
                });
            }
            if args.mode == ConvertMode::Move && args.source_revision.is_none() {
                return Err(Error::invalid_input(
                    "mode=move requires source_revision: the move deletes the source only \
                     after verifying that it still matches the revision you read",
                ));
            }
            // Parse the source once and keep the revision this interpretation
            // belongs to. A supplied revision is verified before any work.
            let source_snapshot = fs::read(&args.from_path)?;
            let source_revision = source_snapshot.revision.clone();
            if let Some(expected) = &args.source_revision {
                let expected = fs::normalize_revision(&args.from_path, expected)?;
                if expected != source_revision {
                    return Err(Error::Conflict {
                        path: args.from_path.clone(),
                        expected,
                        current: source_revision,
                    });
                }
            }
            let source = notebook::open(&source_snapshot.content)
                .map_err(|message| Error::parse(&args.from_path, message))?;

            // Same format is a byte-exact copy of the source bytes; a
            // different format (or markdown) goes through the converter.
            let (content, cell_count, warnings, byte_exact) = match target.notebook_format() {
                Some(format) if format == source_format(&source) => (
                    source_snapshot.content.clone(),
                    source.cells().len(),
                    Vec::new(),
                    true,
                ),
                Some(format) => {
                    let converted = source.convert(format)?;
                    (
                        converted.content,
                        converted.cell_count,
                        converted.warnings,
                        false,
                    )
                }
                None => {
                    let (content, warnings) = source.export_markdown();
                    (content, source.cells().len(), warnings, false)
                }
            };

            if args.dry_run {
                let verification = args.verify.then(|| verify_content(&content, target));
                let would_remove = args.mode == ConvertMode::Move
                    && warnings.is_empty()
                    && (target != ConvertTarget::Markdown || args.allow_lossy)
                    && verification.as_ref().is_none_or(Verification::passed);
                return Ok(dry_run_result(DryRun {
                    args: &args,
                    target,
                    cell_count,
                    content: &content,
                    warnings: &warnings,
                    byte_exact,
                    would_remove,
                    verification,
                }));
            }

            // The verified source revision is re-checked under the source and
            // target locks: the target must be written from the bytes the
            // conversion above was computed from.
            let target_revision = fs::with_file_locks(&[&args.from_path, &args.path], || {
                let verified = fs::read_verified(&args.from_path, &source_revision)?;
                if fs::exists(&args.path) {
                    return Err(Error::AlreadyExists {
                        path: args.path.clone(),
                    });
                }
                if byte_exact {
                    ensure_parent(&args.path)?;
                    let (target_revision, _bytes) =
                        fs::copy_stream(&args.from_path, &args.path, None)?;
                    if target_revision != verified.revision {
                        return Err(Error::Conflict {
                            path: args.from_path.clone(),
                            expected: verified.revision,
                            current: target_revision,
                        });
                    }
                    Ok(target_revision)
                } else {
                    fs::create(&args.path, &content)
                }
            })?;

            // Verification reads the written file back, so it judges the
            // bytes on disk rather than the string we think we wrote.
            let verification = if args.verify {
                Some(match fs::read(&args.path) {
                    Ok(written) => verify_content(&written.content, target),
                    Err(error) => Verification::ParseFailed {
                        message: error.to_string(),
                    },
                })
            } else {
                None
            };

            let mut source_removed = false;
            let mut source_kept_reason: Option<String> = None;
            if args.mode == ConvertMode::Move {
                if !warnings.is_empty() && !args.allow_lossy {
                    source_kept_reason = Some(format!(
                        "the conversion has {} warning(s) and allow_lossy=false; the source was \
                         kept. Pass allow_lossy=true to remove it",
                        warnings.len()
                    ));
                } else if target == ConvertTarget::Markdown && !args.allow_lossy {
                    source_kept_reason = Some(
                        "a markdown export is not a notebook and cannot be verified; the \
                         source was kept. Pass allow_lossy=true to remove it"
                            .to_string(),
                    );
                } else if verification.as_ref().is_some_and(|v| !v.passed()) {
                    source_kept_reason = Some(
                        "the written target failed verification; the source was kept. Fix the \
                         target and delete the source explicitly, or retry with verify=false"
                            .to_string(),
                    );
                } else {
                    let expected = args.source_revision.as_deref().is_some_and(|revision| {
                        fs::normalize_revision(&args.from_path, revision)
                            .is_ok_and(|revision| revision == source_revision)
                    });
                    if !expected {
                        source_kept_reason = Some(format!(
                            "the source changed during the move (now at a different revision); \
                             the target stands but {} was NOT removed",
                            args.from_path.display()
                        ));
                    } else {
                        match fs::delete(&args.from_path, Some(&source_revision)) {
                            Ok(_) => source_removed = true,
                            Err(Error::Conflict { .. }) => {
                                source_kept_reason = Some(format!(
                                    "the source changed during the move and was NOT removed: {}",
                                    args.from_path.display()
                                ));
                            }
                            Err(error) => {
                                source_kept_reason =
                                    Some(format!("the source could not be removed: {error}"));
                            }
                        }
                    }
                }
            } else {
                source_kept_reason = Some("mode=copy keeps the source".to_string());
            }

            let summary = summary(&args, target, cell_count, byte_exact, source_removed);
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &target_revision,
                || {
                    markdown_extras(
                        &warnings,
                        source_kept_reason.as_deref(),
                        verification.as_ref(),
                    )
                },
                || {
                    let mut extras = json!({
                        "target_format": target.label(),
                        "cell_count": cell_count,
                        "warnings": &warnings,
                        "source_removed": source_removed,
                        "source_kept_reason": source_kept_reason,
                        "verification": verification.as_ref().map(Verification::json),
                        "dry_run": false,
                        "byte_exact": byte_exact,
                    });
                    if let Some(extras) = extras.as_object_mut() {
                        extras.insert(
                            "source_path".into(),
                            json!(args.from_path.display().to_string()),
                        );
                    }
                    extras
                },
            ))
        })
        .await
    }
}

fn source_format(source: &AnyNotebook) -> NotebookFormat {
    match source {
        AnyNotebook::Jupyter(_) => NotebookFormat::Jupyter,
        AnyNotebook::Marimo(_) => NotebookFormat::Marimo,
    }
}

fn summary(
    args: &NotebookConvertArgs,
    target: ConvertTarget,
    cell_count: usize,
    byte_exact: bool,
    source_removed: bool,
) -> String {
    let action = match (args.mode, source_removed) {
        (ConvertMode::Move, true) => "moved",
        _ => "copied",
    };
    let detail = if byte_exact {
        "byte-exact".to_string()
    } else {
        target.label().to_string()
    };
    let kept = if args.mode == ConvertMode::Move && !source_removed {
        "; the source was kept"
    } else {
        ""
    };
    format!(
        "{action} notebook with {cell_count} cells from {} to {} ({detail}){kept}",
        args.from_path.display(),
        args.path.display()
    )
}

fn markdown_extras(
    warnings: &[String],
    source_kept_reason: Option<&str>,
    verification: Option<&Verification>,
) -> Option<String> {
    let mut parts = Vec::new();
    if !warnings.is_empty() {
        let lines: Vec<String> = warnings
            .iter()
            .map(|warning| format!("- {warning}"))
            .collect();
        parts.push(format!("warnings:\n{}", lines.join("\n")));
    }
    if let Some(reason) = source_kept_reason {
        parts.push(format!("source: {reason}"));
    }
    if let Some(verification) = verification {
        parts.push(verification.markdown());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

struct DryRun<'a> {
    args: &'a NotebookConvertArgs,
    target: ConvertTarget,
    cell_count: usize,
    content: &'a str,
    warnings: &'a [String],
    byte_exact: bool,
    would_remove: bool,
    verification: Option<Verification>,
}

fn dry_run_result(plan: DryRun<'_>) -> CallToolResult {
    let DryRun {
        args,
        target,
        cell_count,
        content,
        warnings,
        byte_exact,
        would_remove,
        verification,
    } = plan;
    let path = args.path.display().to_string();
    let source = args.from_path.display().to_string();
    let projected = fs::revision_of(content.as_bytes());
    let summary = format!(
        "dry run: would convert notebook with {cell_count} cells from {source} to {path} ({})",
        target.label()
    );
    respond_with_core(
        args.format,
        || {
            let mut out = format!(
                "dry run: would convert notebook with {cell_count} cells from {source} to \
                 {path} ({})\npath: {path}\nrevision (projected): {projected}\n\
                 source removed: no (dry run)\nwould remove source: {}\n",
                target.label(),
                if would_remove { "yes" } else { "no" },
            );
            if let Some(extras) = markdown_extras(
                warnings,
                Some("dry run: nothing was written"),
                verification.as_ref(),
            ) {
                out.push('\n');
                out.push_str(&extras);
                out.push('\n');
            }
            out
        },
        || {
            json!({
                "ok": true,
                "dry_run": true,
                "summary": &summary,
                "path": &path,
                "source_path": &source,
                "revision": &projected,
                "target_format": target.label(),
                "cell_count": cell_count,
                "warnings": warnings,
                "source_removed": false,
                "source_kept_reason": "dry run: nothing was written",
                "would_remove_source": would_remove,
                "verification": verification.as_ref().map(Verification::json),
                "byte_exact": byte_exact,
            })
        },
        || {
            json!({
                "ok": true,
                "summary": &summary,
                "path": &path,
                "revision": &projected,
            })
        },
    )
}
