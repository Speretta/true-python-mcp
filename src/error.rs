//! Domain error taxonomy shared by every tpmcp operation.
//!
//! Errors are rendered to the LLM as tool-level error results
//! (`isError = true`) with a machine-readable `structured_content` payload,
//! never as opaque JSON-RPC protocol errors, so the model always sees an
//! actionable message and can recover (re-read after a conflict, fix a bad
//! line range, and so on).

use std::path::PathBuf;

use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, ErrorData};
use serde_json::{Map, Value, json};
use thiserror::Error as ThisError;

/// Everything that can go wrong inside a tpmcp tool call.
#[derive(Debug, ThisError)]
pub enum Error {
    /// The target path does not exist.
    #[error("file not found: {}", path.display())]
    NotFound { path: PathBuf },

    /// A create-only tool was pointed at an existing file.
    #[error("file already exists: {}", path.display())]
    AlreadyExists { path: PathBuf },

    /// The caller-supplied revision no longer matches the file on disk.
    #[error(
        "revision conflict for {}: expected {expected}, file is now at {current}; \
         re-read the file and retry with its current revision",
        path.display()
    )]
    Conflict {
        path: PathBuf,
        expected: String,
        current: String,
    },

    /// `cell_edit` found no `old_string` in the resolved cell. The message
    /// carries both the anchor diagnosis and the revision facts.
    #[error(
        "old_string not found in cell {cell}{detail}\n{}",
        revision_note(*stale, expected, current)
    )]
    AnchorNotFound {
        path: PathBuf,
        cell: usize,
        /// The mode's note and numbered preview, starting with a newline.
        detail: String,
        expected: String,
        current: String,
        /// Whether the caller's revision was stale. Shapes the trailing
        /// re-read advice, not the kind.
        stale: bool,
    },

    /// `cell_edit` found more than one occurrence and `replace_all` was not
    /// set.
    #[error(
        "old_string occurs {occurrences} times in cell {cell}; add more context or set \
         replace_all=true\n{}",
        revision_note(*stale, expected, current)
    )]
    AnchorAmbiguous {
        path: PathBuf,
        cell: usize,
        occurrences: usize,
        expected: String,
        current: String,
        stale: bool,
    },

    /// A batch `cell_edit` entry found no `old_string`. The anchor was
    /// checked against the in-memory notebook after the earlier entries, so
    /// the message never claims the file itself is at the supplied revision.
    #[error(
        "batch entry {entry}: old_string not found in cell {cell}. The anchor was checked \
         against the in-memory batch state after the earlier entries; the top-level written \
         and applied fields report what landed. Retrying with the same revision can repeat \
         this failure; re-read and retry with the current revision.{detail}"
    )]
    BatchAnchorNotFound {
        path: PathBuf,
        entry: usize,
        cell: usize,
        /// The mode's note and the in-memory preview, starting with a newline.
        detail: String,
    },

    /// A batch `cell_edit` entry found more than one occurrence and its
    /// `replace_all` was not set.
    #[error(
        "batch entry {entry}: old_string occurs {occurrences} times in cell {cell} after the \
         earlier entries (in-memory batch state); add more context or set replace_all=true \
         on the entry"
    )]
    BatchAnchorAmbiguous {
        path: PathBuf,
        entry: usize,
        cell: usize,
        occurrences: usize,
    },

    /// A stale `cell_edit` was addressed by index. The anchor still matches,
    /// but a racing index may now name a different cell, so the edit is
    /// refused rather than applied to the wrong place.
    #[error(
        "rebase needs a stable cell reference: the file changed since your read \
         ({expected} → {current}) and cell {cell} is an index, so it may now point at a \
         different cell. Your old_string still matches, so the edit was not applied. Retry \
         with the cell's Jupyter id or marimo name; if the notebook has no cell ids, re-read \
         and retry with the current revision. A single call that is not racing another \
         writer may still use an index."
    )]
    RebaseNeedsStableRef {
        path: PathBuf,
        cell: usize,
        expected: String,
        current: String,
    },

    /// A stale `cell_edit` with `replace_all` set: the match count may have
    /// changed, so rebasing would apply the replacement to a different set of
    /// occurrences.
    #[error(
        "rebase cannot apply replace_all: the file changed since your read and the match \
         count may differ. Retry with a unique old_string (no replace_all)."
    )]
    RebaseUnsafeReplaceAll {
        path: PathBuf,
        expected: String,
        current: String,
    },

    /// A stale `cell_edit` with `on_stale=conflict`: the anchor still matches
    /// but the strict policy leaves the retry to the caller. Kind `conflict`,
    /// so a wire client sees the same classification as every other refused
    /// stale write.
    #[error(
        "the file changed since your read (expected {expected}, current {current}) and \
         old_string still matches; the edit was not applied because stale edits are refused \
         (on_stale=conflict). Re-read the cell and retry with the current revision."
    )]
    StaleEditRefused {
        path: PathBuf,
        expected: String,
        current: String,
    },

    /// The caller-supplied string is not a tpmcp revision token.
    #[error(
        "invalid revision {value:?}: expected b3:<16 lowercase hex> (the BLAKE3 content \
         token returned by notebook_read, py_read, or ruff_format with check=true)"
    )]
    InvalidRevision { value: String },

    /// The caller-supplied revision uses a foreign scheme: a host read tool's
    /// SHA-256 fingerprint, which can never match tpmcp's BLAKE3 token.
    #[error(
        "revision {value:?} for {} is not a tpmcp revision: tpmcp uses b3:<16 lowercase \
         hex> (BLAKE3); a 64-hex or sha256: value is a host read tool's SHA-256 \
         fingerprint and never matches. Read the file with notebook_read or py_read (or \
         ruff_format with check=true) and pass the b3: revision it returns",
        path.display()
    )]
    ForeignRevision { path: PathBuf, value: String },

    /// The path no longer resolves to the file the revision was verified
    /// against: a symlink was retargeted, or the entry was replaced, between
    /// the read and the write.
    #[error(
        "the path {} now resolves to {}, not {}: a symlink was retargeted or the file \
         was replaced between the read and the write; nothing was written. Re-read the \
         file and retry with its current revision",
        path.display(),
        now.display(),
        was.display()
    )]
    Retargeted {
        path: PathBuf,
        was: PathBuf,
        now: PathBuf,
    },

    /// The file is not valid UTF-8; tpmcp only edits text.
    #[error("file is not valid UTF-8 text: {}", path.display())]
    NotUtf8 { path: PathBuf },

    /// The file is larger than the supported limit.
    #[error("file exceeds the {max_mib} MiB limit: {}", path.display())]
    TooLarge { path: PathBuf, max_mib: u64 },

    /// The file could not be parsed (invalid JSON, invalid notebook, ...).
    #[error("cannot parse {}: {message}", path.display())]
    Parse { path: PathBuf, message: String },

    /// A tool argument is semantically invalid (bad range, unknown cell, ...).
    #[error("{message}")]
    InvalidInput { message: String },

    /// The analysis engine (ruff/ty) failed internally. Lint diagnostics are
    /// results, not errors; this covers crashes and configuration failures.
    #[error("analysis failed: {message}")]
    Analysis { message: String },

    /// A tool task died catastrophically: a dependency panicked, or the task
    /// was cancelled. tpmcp's own code is panic-free; containing third-party
    /// failures here keeps one bad tool call from killing the server.
    #[error("internal error: {message}")]
    Internal { message: String },

    /// Underlying filesystem failure.
    #[error("I/O error{}: {source}", path_suffix(path.as_ref()))]
    Io {
        path: Option<PathBuf>,
        source: std::io::Error,
    },
}

/// The trailing revision sentence shared by the anchor errors. A stale
/// revision gets the facts plus a re-read instruction; a current revision
/// gets the reminder that the anchor, not the revision, is the problem.
fn revision_note(stale: bool, expected: &str, current: &str) -> String {
    if stale {
        format!(
            "the file changed since your read (expected {expected}, current {current}); \
             re-read the cell and retry."
        )
    } else {
        format!(
            "the file is still at the revision you supplied ({current}); check old_string \
             and retry."
        )
    }
}

fn path_suffix(path: Option<&PathBuf>) -> String {
    match path {
        Some(path) => format!(" for {}", path.display()),
        None => String::new(),
    }
}

impl Error {
    /// Wrap an I/O error that occurred while operating on `path`.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: Some(path.into()),
            source,
        }
    }

    /// Build an [`Error::InvalidInput`] from any displayable message.
    pub fn invalid_input(message: impl std::fmt::Display) -> Self {
        Self::InvalidInput {
            message: message.to_string(),
        }
    }

    /// Build an [`Error::Parse`] for `path`.
    pub fn parse(path: impl Into<PathBuf>, message: impl std::fmt::Display) -> Self {
        Self::Parse {
            path: path.into(),
            message: message.to_string(),
        }
    }

    /// Build an [`Error::Analysis`] from any displayable message.
    pub fn analysis(message: impl std::fmt::Display) -> Self {
        Self::Analysis {
            message: message.to_string(),
        }
    }

    /// Build an [`Error::Internal`] from any displayable message.
    pub fn internal(message: impl std::fmt::Display) -> Self {
        Self::Internal {
            message: message.to_string(),
        }
    }

    /// Stable machine-readable error code used in `structured_content`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "not_found",
            Self::AlreadyExists { .. } => "already_exists",
            Self::Conflict { .. } | Self::StaleEditRefused { .. } => "conflict",
            Self::AnchorNotFound { .. } | Self::BatchAnchorNotFound { .. } => "anchor_not_found",
            Self::AnchorAmbiguous { .. } | Self::BatchAnchorAmbiguous { .. } => "anchor_ambiguous",
            Self::RebaseNeedsStableRef { .. } => "rebase_needs_stable_ref",
            Self::RebaseUnsafeReplaceAll { .. } => "rebase_unsafe_replace_all",
            Self::InvalidRevision { .. } => "invalid_revision",
            Self::ForeignRevision { .. } => "foreign_revision",
            Self::Retargeted { .. } => "retargeted",
            Self::NotUtf8 { .. } => "not_utf8",
            Self::TooLarge { .. } => "too_large",
            Self::Parse { .. } => "parse_error",
            Self::InvalidInput { .. } => "invalid_input",
            Self::Analysis { .. } => "analysis_error",
            Self::Internal { .. } => "internal_error",
            Self::Io { .. } => "io_error",
        }
    }

    /// Machine-readable payload attached to the tool error result.
    fn structured(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("error".into(), Value::String(self.kind().to_string()));
        obj.insert("message".into(), Value::String(self.to_string()));
        match self {
            Self::Conflict {
                path,
                expected,
                current,
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
            }
            Self::StaleEditRefused {
                path,
                expected,
                current,
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
                obj.insert("rebase_refused".into(), Value::String("disabled".into()));
            }
            Self::BatchAnchorNotFound {
                path, entry, cell, ..
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("batch".into(), Value::Bool(true));
                obj.insert("entry".into(), json!(*entry));
                obj.insert("cell".into(), json!(*cell));
                obj.insert("anchor_status".into(), Value::String("not_found".into()));
            }
            Self::BatchAnchorAmbiguous {
                path,
                entry,
                cell,
                occurrences,
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("batch".into(), Value::Bool(true));
                obj.insert("entry".into(), json!(*entry));
                obj.insert("cell".into(), json!(*cell));
                obj.insert("anchor_status".into(), Value::String("ambiguous".into()));
                obj.insert("occurrences".into(), json!(*occurrences));
            }
            Self::AnchorNotFound {
                path,
                cell,
                expected,
                current,
                ..
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("cell".into(), json!(*cell));
                obj.insert("anchor_status".into(), Value::String("not_found".into()));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
            }
            Self::AnchorAmbiguous {
                path,
                cell,
                occurrences,
                expected,
                current,
                ..
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("cell".into(), json!(*cell));
                obj.insert("anchor_status".into(), Value::String("ambiguous".into()));
                obj.insert("occurrences".into(), json!(*occurrences));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
            }
            Self::RebaseNeedsStableRef {
                path,
                cell,
                expected,
                current,
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("cell".into(), json!(*cell));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
                obj.insert("rebase_refused".into(), Value::String("index_ref".into()));
            }
            Self::RebaseUnsafeReplaceAll {
                path,
                expected,
                current,
            } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert("expected_revision".into(), Value::String(expected.clone()));
                obj.insert("current_revision".into(), Value::String(current.clone()));
                obj.insert("rebase_refused".into(), Value::String("replace_all".into()));
            }
            Self::Retargeted { path, was, now } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
                obj.insert(
                    "verified_target".into(),
                    Value::String(was.display().to_string()),
                );
                obj.insert(
                    "current_target".into(),
                    Value::String(now.display().to_string()),
                );
            }
            Self::NotFound { path }
            | Self::AlreadyExists { path }
            | Self::ForeignRevision { path, .. }
            | Self::NotUtf8 { path }
            | Self::TooLarge { path, .. }
            | Self::Parse { path, .. } => {
                obj.insert("path".into(), Value::String(path.display().to_string()));
            }
            Self::Io { path, .. } => {
                if let Some(path) = path {
                    obj.insert("path".into(), Value::String(path.display().to_string()));
                }
            }
            Self::InvalidRevision { .. }
            | Self::InvalidInput { .. }
            | Self::Analysis { .. }
            | Self::Internal { .. } => {}
        }
        Value::Object(obj)
    }
}

/// Render every domain error as an LLM-visible tool error instead of a
/// JSON-RPC protocol error, which hosts usually display opaquely.
impl IntoCallToolResult for Error {
    fn into_call_tool_result(self) -> Result<CallToolResponse, ErrorData> {
        let mut result = CallToolResult::error(vec![ContentBlock::text(self.to_string())]);
        result.structured_content = Some(self.structured());
        Ok(result.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflict_error_carries_revisions() {
        let error = Error::Conflict {
            path: PathBuf::from("/tmp/a.ipynb"),
            expected: "aaaa".into(),
            current: "bbbb".into(),
        };
        let structured = error.structured();
        assert_eq!(structured["error"], "conflict");
        assert_eq!(structured["expected_revision"], "aaaa");
        assert_eq!(structured["current_revision"], "bbbb");
        assert!(error.to_string().contains("re-read"));
    }

    #[test]
    fn io_error_message_includes_path() {
        let error = Error::io(
            "/tmp/x.py",
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"),
        );
        assert_eq!(error.kind(), "io_error");
        assert!(error.to_string().contains("/tmp/x.py"));
        assert!(error.to_string().contains("denied"));
    }
}
