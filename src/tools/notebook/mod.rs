//! Notebook-level tools: reading, creating and converting notebooks
//! (`.ipynb` and marimo `.py`).
//!
//! Cell-level editing lives in [`crate::tools::cell`]; the copy/move
//! conversion tool lives in [`convert`]. Reads never mutate; `notebook_read`
//! returns the file revision that every mutating tool requires.

use std::path::Path;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use serde_json::json;

use crate::error::Error;
use crate::fs;
use crate::notebook::{self, Format as NotebookFormat, Notebook};
use crate::render;
use crate::server::Tpmcp;
use crate::tools::{blocking, mutation_result, respond};

mod args;
mod convert;
pub(crate) mod diff;
mod read;

pub use args::{
    DiagnosticsLevel, NewCell, NotebookCreateArgs, NotebookReadArgs, NotebookSearchArgs,
    SearchScope,
};

#[tool_router(router = notebook_router, vis = "pub")]
impl Tpmcp {
    #[tool(
        title = "Read Notebook",
        description = "Read a notebook (Jupyter .ipynb or marimo .py) as indexed markdown or \
                       JSON. detail=brief (default) previews up to 40 source lines in markdown \
                       with each line capped at 4,000 bytes; JSON brief caps its one source \
                       string at 4,000 bytes and sets source_truncated when cut. detail=full \
                       numbers every line and returns the full source; detail=outline lists \
                       cells by first line; detail=diff compares \
                       sources with a recorded baseline (base=initial, last_read, or the \
                       initial/most recent read revision) and reports changed/added/removed \
                       cells; diagnostics attaches validation \
                       and lint findings. start/limit page through cells. with_outputs=full \
                       returns whole output payloads unless output_limit names a cap, which \
                       applies in markdown and JSON. Returns \
                       the revision. \
                       Never read notebooks as raw JSON or Python. A non-notebook (.md export, corrupt .ipynb, any readable text) \
                       comes back as raw numbered lines under a fallback marker; there \
                       start/limit page lines. Example: \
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
        let snapshots = self.snapshots();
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
            read::read_response(&args, snapshot, notebook, snapshots)
        })
        .await
    }

    #[tool(
        title = "Search Notebook",
        description = "Find cells without reading the notebook: a case-insensitive substring \
                       in cell sources and/or stored outputs (search_scope), or only the cells \
                       that failed when the notebook ran (only_failed) with the error name, \
                       value and a capped traceback. cell (index, Jupyter id or marimo name) \
                       restricts the search to one cell; with no query and no only_failed it \
                       returns that cell as an identity hit so an agent can locate it by id or \
                       name. The answer reports failed_cells even when a query filters them out, \
                       and failed_matches before the cell/cell_type filters, so a hidden \
                       failure is not reported as no match. \
                       Returns only matching cells with the \
                       location of each match (source:N, output N:line). Non-notebooks search \
                       as raw text; marimo has no outputs. start/limit page through matches. Example: {\"query\": \"total\"}.",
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
            if args.query.is_none() && !args.only_failed && args.cell.is_none() {
                return Err(Error::invalid_input(
                    "provide a query, only_failed, or cell",
                ));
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
                    if args.cell.is_some() {
                        return Err(Error::invalid_input(
                            "cell applies only to a notebook; this path is not a recognized \
                             notebook, so search it by query or with only_failed",
                        ));
                    }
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
            let cell = match &args.cell {
                Some(reference) => Some(crate::tools::cell::resolve_index(
                    notebook.cells(),
                    reference,
                )?),
                None => None,
            };
            let spec = render::search::SearchSpec {
                query: args.query,
                sources,
                outputs,
                only_failed: args.only_failed,
                cell,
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
        title = "Create Notebook",
        description = "Create a new notebook from cells (.ipynb Jupyter or .py marimo); \
                       notebook_format overrides the extension and an existing file is never \
                       overwritten. dependencies and requires_python add a PEP 723 header to \
                       marimo. A .md target is a conversion: use notebook_convert. Returns the \
                       new revision. Example: {\"path\": \"app.py\", \"cells\": [{\"cell_type\": \
                       \"code\", \"source\": \"x = 1\"}]}.",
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
            // A .md export is a conversion, not a create: only read/write means
            // it must keep the source and carries the conversion warnings.
            if has_extension(&args.path, "md") {
                return Err(Error::invalid_input(
                    "a .md target is a conversion, not a create; use notebook_convert (it \
                     writes a markdown export and keeps the source by default)",
                ));
            }
            let format = match args
                .notebook_format
                .or_else(|| notebook::format_from_extension(&args.path))
            {
                Some(format) => format,
                None => {
                    return Err(Error::invalid_input(format!(
                        "cannot infer notebook format from {}; use a .ipynb or .py path, or \
                         pass notebook_format",
                        args.path.display()
                    )));
                }
            };
            let has_pep723 = args.dependencies.is_some() || args.requires_python.is_some();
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
                let crate::tools::notebook::NewCell {
                    cell_type,
                    source,
                    source_file,
                    id,
                } = new_cell;
                let source = if let Some(path) = source_file {
                    if !source.is_empty() {
                        return Err(Error::invalid_input(
                            "source and source_file are mutually exclusive",
                        ));
                    }
                    fs::read(&path)?.content
                } else {
                    source
                };
                let index = notebook.cells().len();
                notebook.insert_new(index, cell_type.as_str(), &source)?;
                if let Some(id) = id {
                    notebook.set_cell_id(index, &id)?;
                }
            }
            // cell_count reports the requested cells; a scaffold cell tpmcp
            // adds (the `mo` import marimo markdown cells need) is disclosed
            // in the warnings instead.
            let cell_count = notebook.cells().len();
            let warnings = notebook.finalize_creation()?;
            let content = notebook.serialize();
            let new_revision = fs::with_file_lock(&args.path, || {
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
            Ok(mutation_result(
                args.format,
                format!("created notebook with {cell_count} cells"),
                &args.path,
                &new_revision,
                || {
                    (!warnings.is_empty()).then(|| {
                        let lines: Vec<String> = warnings
                            .iter()
                            .map(|warning| format!("- {warning}"))
                            .collect();
                        format!("warnings:\n{}", lines.join("\n"))
                    })
                },
                || {
                    json!({
                        "cell_count": cell_count,
                        "warnings": &warnings,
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
