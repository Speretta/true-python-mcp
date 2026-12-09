//! Shared tool plumbing: notebook reads under the revision protocol and the
//! standard tool responses.

use std::path::Path;

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

use crate::error::Error;
use crate::fs::{self, Snapshot};
use crate::notebook::{AnyNotebook, Notebook};
use crate::render::Format;

/// [`Error::Internal`] tool result instead of killing the server.
pub async fn blocking(
    work: impl FnOnce() -> Result<CallToolResult, Error> + Send + 'static,
) -> Result<CallToolResult, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(Error::internal)?
}

/// rename, so a reader always sees a complete file.
pub fn read_notebook(path: &Path) -> Result<(Snapshot, AnyNotebook), Error> {
    let snapshot = fs::read(path)?;
    let notebook =
        crate::notebook::open(&snapshot.content).map_err(|message| Error::parse(path, message))?;
    Ok((snapshot, notebook))
}

/// Lock, verify `revision`, parse, mutate, write back. Returns the
/// callback's value plus the new file revision.
pub fn with_notebook<T>(
    path: &Path,
    revision: &str,
    mutate: impl FnOnce(&mut AnyNotebook) -> Result<T, Error>,
) -> Result<(T, String), Error> {
    with_notebook_commit(path, revision, |notebook| Ok((mutate(notebook)?, true)))
}

/// [`with_notebook`] for a callback that also reports whether it changed the
/// notebook. An unchanged callback skips the write entirely: the file keeps
/// its bytes, mtime and inode, and the returned revision is the one the read
/// verified. One lock still covers the read, the mutation and the optional
/// write; `cell_restore` uses this for an already-present payload, which must
/// be a true no-op.
pub(crate) fn with_notebook_if_changed<T>(
    path: &Path,
    revision: &str,
    mutate: impl FnOnce(&mut AnyNotebook) -> Result<(T, bool), Error>,
) -> Result<(T, String), Error> {
    with_notebook_commit(path, revision, mutate)
}

fn with_notebook_commit<T>(
    path: &Path,
    revision: &str,
    mutate: impl FnOnce(&mut AnyNotebook) -> Result<(T, bool), Error>,
) -> Result<(T, String), Error> {
    fs::with_file_lock(path, || {
        let snapshot = fs::read_verified(path, revision)?;
        let mut notebook = crate::notebook::open(&snapshot.content)
            .map_err(|message| Error::parse(path, message))?;
        let (value, changed) = mutate(&mut notebook)?;
        let new_revision = if changed {
            fs::write(path, &notebook.serialize())?
        } else {
            snapshot.revision
        };
        Ok((value, new_revision))
    })
}

pub fn check_cell_index(notebook: &AnyNotebook, cell: usize) -> Result<(), Error> {
    crate::notebook::check_index(notebook.cells().len(), cell)
}

/// Resolve a text payload given either inline or as a path to a file to
/// read (the "stream" path for huge content): exactly one must be set. When
/// `file` is set the bytes are read by [`fs::read`] — sharing its size cap
/// and UTF-8 check — instead of trusting the inline text, so a large blob
/// never round-trips through the caller's context.
pub fn resolve_text_or_file(
    inline: Option<String>,
    file: Option<&Path>,
    inline_name: &str,
    file_name: &str,
) -> Result<String, Error> {
    match (inline, file) {
        (Some(_), Some(_)) => Err(Error::invalid_input(format!(
            "{inline_name} and {file_name} are mutually exclusive"
        ))),
        (Some(text), None) => Ok(text),
        (None, Some(path)) => Ok(fs::read(path)?.content),
        (None, None) => Err(Error::invalid_input(format!(
            "provide either {inline_name} or {file_name}"
        ))),
    }
}

/// Build the tool result for the requested format, computing only the
/// branch that is needed.
pub fn respond(
    format: Format,
    markdown: impl FnOnce() -> String,
    json: impl FnOnce() -> Value,
) -> CallToolResult {
    match format {
        Format::Markdown => CallToolResult::success(vec![ContentBlock::text(markdown())]),
        Format::Json => CallToolResult::structured(json()),
    }
}

/// A markdown answer that still carries a compact machine envelope in
/// `structuredContent`. Mutating tools use this so a caller that omitted
/// `format` (or used the `md` alias) can chain the revision without parsing
/// the human text.
pub fn markdown_with_core(text: String, core: Value) -> CallToolResult {
    let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
    result.structured_content = Some(core);
    result
}

/// [`respond`] for a mutating or analysis tool that must expose the same
/// core envelope in both formats. `core` runs only for markdown; the JSON
/// branch already carries its full payload.
pub fn respond_with_core(
    format: Format,
    markdown: impl FnOnce() -> String,
    json: impl FnOnce() -> Value,
    core: impl FnOnce() -> Value,
) -> CallToolResult {
    match format {
        Format::Markdown => markdown_with_core(markdown(), core()),
        Format::Json => CallToolResult::structured(json()),
    }
}

/// Standard confirmation returned by mutating tools: what happened, where,
/// and the new revision to use for the next mutation. The extras are lazy:
/// each format branch builds only its own payload, so a markdown caller
/// never pays for the JSON extra (a rendered diff, cloned outputs) or vice
/// versa.
///
/// Revisions are content hashes over the file bytes, not per-session state:
/// every tpmcp process (stdio is one process per client) derives the same
/// revision for the same bytes, so a revision is global to the file and an
/// older one is simply stale.
pub fn mutation_result(
    format: Format,
    summary: String,
    path: &Path,
    new_revision: &str,
    extra_markdown: impl FnOnce() -> Option<String>,
    extra_json: impl FnOnce() -> Value,
) -> CallToolResult {
    let core = || {
        json!({
            "ok": true,
            "summary": summary,
            "path": path.display().to_string(),
            "revision": new_revision,
        })
    };
    match format {
        Format::Markdown => {
            let mut out = format!(
                "{summary}\npath: {}\nrevision: {new_revision}\n",
                path.display()
            );
            if let Some(extra) = extra_markdown() {
                out.push('\n');
                out.push_str(&extra);
            }
            markdown_with_core(out, core())
        }
        Format::Json => {
            let payload = match (core(), extra_json()) {
                (Value::Object(mut payload), Value::Object(extra)) => {
                    for (key, value) in extra {
                        payload.insert(key, value);
                    }
                    Value::Object(payload)
                }
                (payload, _) => payload,
            };
            CallToolResult::structured(payload)
        }
    }
}
