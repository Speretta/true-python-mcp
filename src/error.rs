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
use serde_json::{Map, Value};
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
            Self::Conflict { .. } => "conflict",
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
