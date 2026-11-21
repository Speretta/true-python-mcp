//! Notebook-level tools: reading and creating notebooks (`.ipynb` and
//! marimo `.py`).
//!
//! Cell-level editing lives in [`crate::tools::cell`]. Reads never mutate;
//! `notebook_read` returns the file revision that every mutating tool
//! requires.

use std::path::Path;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{self, Format as NotebookFormat, Notebook};
use crate::render::{self, Window};
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, read_notebook, respond};

mod args;
mod read;

pub use args::{
    DiagnosticsLevel, NewCell, NotebookCreateArgs, NotebookReadArgs, NotebookSearchArgs,
    SearchScope,
};
use read::{ReadView, run_validation};

#[tool_router(router = notebook_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Read Notebook",
        description = "Read a notebook (Jupyter .ipynb or marimo .py) as indexed, \
                       token-efficient markdown or JSON. detail=outline lists each cell \
                       without its body; notebook_search filters cells by content or failure, \
                       and diagnostics attaches \
                       validation and lint findings. start/limit page through cells. Returns \
                       the revision required by \
                       all mutating tools. Never read notebooks as raw JSON or Python. A file \
                       that is not a notebook (a .md export, a corrupt .ipynb, any readable \
                       text) comes back as raw numbered lines under a fallback marker; there \
                       start/limit page through lines. Example: \
                       {\"path\": \"nb.ipynb\", \"detail\": \"outline\"}.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn notebook_read(
        &self,
        Parameters(args): Parameters<NotebookReadArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            // A file that is not a notebook is not a read failure: `.md`
            // exports and corrupt `.ipynb` files come back as raw text under
            // an explicit fallback marker (see `read::fallback`), because a
            // caller without file tools otherwise cannot see them at all.
            let snapshot = fs::read(&args.path)?;
            let notebook = match notebook::open(&snapshot.content) {
                Ok(notebook) => notebook,
                Err(reason) => {
                    return read::fallback(
                        &args.path,
                        &snapshot,
                        &reason,
                        read::FallbackFilter::Read,
                        args.start,
                        args.limit,
                        args.format,
                    );
                }
            };
            let fs::Snapshot { content, revision } = snapshot;
            let path = args.path.display().to_string();
            let validation = run_validation(&args, &notebook, content, &revision);
            let view = ReadView {
                path: &path,
                revision: &revision,
                notebook: &notebook,
                detail: args.detail,
                with_outputs: args.with_outputs,
                window: Window::resolve(notebook.cells().len(), args.start, args.limit),
                output_limit: args.output_limit,
                validation: validation.as_ref(),
            };
            Ok(respond(args.format, || view.markdown(), || view.json()))
        })
        .await
    }

    #[tool(
        title = "Search Notebook",
        description = "Find cells without reading the notebook: a case-insensitive substring \
                       in cell sources and/or stored outputs (search_scope), or only the cells \
                       that failed when the notebook ran (only_failed) with the error name, \
                       value and a capped traceback. Returns only matching cells with the \
                       location of each match (source:N, output N:line). A non-notebook is \
                       searched as raw text lines under a fallback marker. marimo stores no \
                       outputs, so output scope and only_failed there say so. start/limit page \
                       through matches. Example: {\"query\": \"total\"}.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn notebook_search(
        &self,
        Parameters(args): Parameters<NotebookSearchArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            if args.query.is_none() && !args.only_failed {
                return Err(Error::invalid_input("provide a query and/or only_failed"));
            }
            if args
                .query
                .as_ref()
                .is_some_and(|query| query.trim().is_empty())
            {
                return Err(Error::invalid_input("query must not be empty"));
            }
            let (sources, outputs) = match args.search_scope {
                SearchScope::Source => (true, false),
                SearchScope::Output => (false, true),
                SearchScope::Both => (true, true),
            };
            let snapshot = fs::read(&args.path)?;
            let notebook = match notebook::open(&snapshot.content) {
                Ok(notebook) => notebook,
                // A non-notebook is still searchable: its raw lines.
                Err(reason) => {
                    return read::fallback(
                        &args.path,
                        &snapshot,
                        &reason,
                        read::FallbackFilter::Search(args.query.as_deref()),
                        args.start,
                        args.limit,
                        args.format,
                    );
                }
            };
            let spec = render::search::SearchSpec {
                query: args.query,
                sources,
                outputs,
                only_failed: args.only_failed,
                cell_type: args.cell_type.map(|kind| kind.as_str().to_string()),
            };
            let mut search =
                render::search::search(notebook.cells(), &spec, args.start, args.limit);
            // A format that stores no outputs says so instead of reporting
            // a clean "nothing failed" or "no output matches".
            if (outputs || spec.only_failed)
                && let Some(note) = notebook.outputs_absent_note()
            {
                search.note = Some(note);
            }
            let path = args.path.display().to_string();
            Ok(respond(
                args.format,
                || render::search::search_markdown(&path, &snapshot.revision, &notebook, &search),
                || render::search::search_json(&path, &snapshot.revision, &notebook, &search),
            ))
        })
        .await
    }

    #[tool(
        title = "Create or Convert Notebook",
        description = "Create a notebook file, or convert an existing one via from_path (.ipynb \
                       to marimo .py, or either to markdown). The extension picks the format \
                       (.ipynb Jupyter nbformat 4.5, .py marimo, .md markdown export); \
                       notebook_format overrides Jupyter/marimo. Fails if the file already \
                       exists; use the cell tools to modify an existing notebook. A fresh \
                       marimo file with no cells is flagged as broken until a cell is added; \
                       seed at least one cell. Conversions never drop content silently: cells \
                       that cannot convert exactly are kept \
                       and reported as per-cell warnings. With source_revision and from_path a \
                       same-format notebook is relocated byte-for-byte: the target must equal \
                       the source revision, and only then is the source deleted; a \
                       different-format conversion keeps the source. Example: \
                       {\"path\": \"app.py\", \"cells\": [{\"cell_type\": \"code\", \"source\": \
                       \"x = 1\"}]}.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn notebook_create(
        &self,
        Parameters(args): Parameters<NotebookCreateArgs>,
    ) -> Result<CallToolResult, Error> {
        blocking(move || {
            if args.from_path.is_some() && args.cells.is_some() {
                return Err(Error::invalid_input(
                    "from_path and cells are mutually exclusive",
                ));
            }
            let has_pep723 = args.dependencies.is_some() || args.requires_python.is_some();
            if has_pep723 && args.from_path.is_some() {
                return Err(Error::invalid_input(
                    "dependencies and requires_python apply only to a fresh marimo notebook; \
                     they cannot be combined with from_path",
                ));
            }
            if args.from_path.is_none() && has_extension(&args.path, "md") {
                return Err(Error::invalid_input("a .md target requires from_path"));
            }
            if args.notebook_format.is_some() && has_extension(&args.path, "md") {
                return Err(Error::invalid_input(
                    "notebook_format does not apply to a .md export target",
                ));
            }
            if args.source_revision.is_some() && args.from_path.is_none() {
                return Err(Error::invalid_input("source_revision requires from_path"));
            }
            // A relocation must never delete a source the caller has not
            // seen: the revision is checked before anything is written, so a
            // stale one refuses the whole create under the usual conflict
            // contract. The verified revision is kept for the guarded delete.
            let source_revision = match (&args.from_path, &args.source_revision) {
                (Some(from_path), Some(expected)) => {
                    let expected = fs::normalize_revision(from_path, expected)?;
                    let current = fs::read(from_path)?.revision;
                    if current != expected {
                        return Err(Error::Conflict {
                            path: from_path.clone(),
                            expected,
                            current,
                        });
                    }
                    Some(expected)
                }
                _ => None,
            };
            // The target format, when the target is not a markdown export.
            let target_format = if has_extension(&args.path, "md") {
                None
            } else {
                args.notebook_format
                    .or_else(|| notebook::format_from_extension(&args.path))
            };
            // A byte-exact relocation: the same notebook format on both
            // sides. A conversion changes bytes by definition, so it is not a
            // move and never deletes the source.
            let relocating = source_revision.is_some()
                && target_format.is_some()
                && args
                    .from_path
                    .as_deref()
                    .and_then(notebook::format_from_extension)
                    == target_format;

            let mut source_removed = None;
            let mut source_note = None;
            let new_revision;
            let cell_count;
            let warnings;
            let summary;

            if let (Some(from_path), true, Some(revision)) =
                (&args.from_path, relocating, &source_revision)
            {
                // Parse for the cell count (a non-canonical but valid
                // notebook parses fine), then copy the exact source bytes.
                let (_, source) = read_notebook(from_path)?;
                cell_count = source.cells().len();
                warnings = Vec::new();
                let (target_revision, _bytes) =
                    fs::with_file_locks(&[from_path, &args.path], || {
                        // Re-verify under the source lock: the check above
                        // ran before any other work.
                        let verified = fs::read_verified(from_path, revision)?;
                        // The create/convert path creates a missing target
                        // directory through `fs::create`; a relocation must do
                        // the same, or moving into a fresh folder fails with
                        // ENOENT instead of creating it.
                        if let Some(parent) = args.path.parent()
                            && !parent.as_os_str().is_empty()
                        {
                            std::fs::create_dir_all(parent)
                                .map_err(|source| Error::io(parent.to_path_buf(), source))?;
                        }
                        if fs::exists(&args.path) {
                            return Err(Error::AlreadyExists {
                                path: args.path.clone(),
                            });
                        }
                        let (target_revision, bytes) =
                            fs::copy_stream(from_path, &args.path, None)?;
                        // The copy is byte-for-byte, so the target revision
                        // must be the verified source revision. If it is not,
                        // the file changed mid-copy and the delete below must
                        // not run against stale intent.
                        if target_revision != verified.revision {
                            return Err(Error::Conflict {
                                path: from_path.clone(),
                                expected: verified.revision,
                                current: target_revision,
                            });
                        }
                        Ok((target_revision, bytes))
                    })?;
                new_revision = target_revision;
                match fs::delete(from_path, Some(revision)) {
                    Ok(_) => source_removed = Some(true),
                    Err(Error::Conflict { .. }) => {
                        source_removed = Some(false);
                        source_note = Some(format!(
                            "the source changed during the move and was NOT removed: {}",
                            from_path.display()
                        ));
                    }
                    Err(error) => {
                        source_removed = Some(false);
                        source_note = Some(format!("the source could not be removed: {error}"));
                    }
                }
                summary = format!(
                    "moved notebook with {cell_count} cells from {} to {} (byte-exact)",
                    from_path.display(),
                    args.path.display()
                );
            } else {
                let (content, count, conversion_warnings) = match &args.from_path {
                    Some(from_path) => {
                        let (_, source) = read_notebook(from_path)?;
                        if has_extension(&args.path, "md") {
                            let (content, warnings) = source.export_markdown();
                            (content, source.cells().len(), warnings)
                        } else {
                            let target = match target_format {
                                Some(format) => format,
                                None => {
                                    return Err(Error::invalid_input(format!(
                                        "cannot infer a target format from {}; use a .ipynb or \
                                         .py path, or pass notebook_format",
                                        args.path.display()
                                    )));
                                }
                            };
                            let converted = source.convert(target)?;
                            (converted.content, converted.cell_count, converted.warnings)
                        }
                    }
                    None => {
                        let format = match target_format {
                            Some(format) => format,
                            None => {
                                return Err(Error::invalid_input(format!(
                                    "cannot infer notebook format from {}; use a .ipynb or .py \
                                     path, or pass notebook_format",
                                    args.path.display()
                                )));
                            }
                        };
                        if has_pep723 && format != NotebookFormat::Marimo {
                            return Err(Error::invalid_input(
                                "dependencies and requires_python apply only to marimo notebooks",
                            ));
                        }
                        let mut notebook = notebook::create_with_dependencies(
                            format,
                            args.dependencies.as_deref(),
                            args.requires_python.as_deref(),
                        );
                        for new_cell in args.cells.unwrap_or_default() {
                            let source = if let Some(path) = new_cell.source_file {
                                if !new_cell.source.is_empty() {
                                    return Err(Error::invalid_input(
                                        "source and source_file are mutually exclusive",
                                    ));
                                }
                                fs::read(&path)?.content
                            } else {
                                new_cell.source
                            };
                            let index = notebook.cells().len();
                            notebook.insert_new(index, new_cell.cell_type.as_str(), &source)?;
                        }
                        // cell_count reports the requested cells; a scaffold cell
                        // tpmcp adds (the `mo` import marimo markdown cells need)
                        // is disclosed in the warnings instead.
                        let cell_count = notebook.cells().len();
                        let warnings = notebook.finalize_creation()?;
                        (notebook.serialize(), cell_count, warnings)
                    }
                };
                cell_count = count;
                warnings = conversion_warnings;
                new_revision = fs::with_file_lock(&args.path, || {
                    // Existence check INSIDE the lock, so concurrent creators are
                    // serialized and exactly one wins; stat-based, so entries
                    // fs::read cannot see (non-UTF-8, oversized, permission-denied,
                    // directories, dangling symlinks) are refused instead of
                    // silently clobbered.
                    if fs::exists(&args.path) {
                        return Err(Error::AlreadyExists {
                            path: args.path.clone(),
                        });
                    }
                    fs::create(&args.path, &content)
                })?;
                summary = match &args.from_path {
                    Some(from_path) => format!(
                        "created notebook with {cell_count} cells from {}",
                        from_path.display()
                    ),
                    None => format!("created notebook with {cell_count} cells"),
                };
                // A conversion is not a move: its bytes differ from the
                // source, so deleting the source would destroy a file the
                // caller can no longer reconstruct from the target.
                if let Some(from_path) = &args.from_path
                    && args.source_revision.is_some()
                {
                    source_removed = Some(false);
                    source_note = Some(format!(
                        "the target is a conversion: its bytes differ from {}, so the source was \
                         kept. Delete it explicitly with file_delete if the conversion should \
                         replace it",
                        from_path.display()
                    ));
                }
            }
            Ok(mutation_result(
                args.format,
                summary,
                &args.path,
                &new_revision,
                || {
                    let mut parts = Vec::new();
                    if !warnings.is_empty() {
                        let lines: Vec<String> = warnings
                            .iter()
                            .map(|warning| format!("- {warning}"))
                            .collect();
                        parts.push(format!("warnings:\n{}", lines.join("\n")));
                    }
                    if let Some(note) = &source_note {
                        parts.push(format!("note: {note}"));
                    }
                    (!parts.is_empty()).then(|| parts.join("\n\n"))
                },
                || {
                    json!({
                        "cell_count": cell_count,
                        "warnings": &warnings,
                        "source_removed": source_removed,
                        "note": source_note,
                    })
                },
            ))
        })
        .await
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().and_then(|found| found.to_str()) == Some(extension)
}
