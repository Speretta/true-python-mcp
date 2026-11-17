//! Validation findings and their severity, shared by every format checker.

/// Severity of a [`Finding`] reported by notebook validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Blocks correct execution/loading of the notebook.
    Error,
    /// Likely a mistake, but the notebook still works.
    Warning,
    /// Cosmetic drift that the editor regenerates on its next save.
    Info,
}

/// One validation finding for a notebook.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct Finding {
    pub severity: Severity,
    /// 0-based cell index for cell-scoped findings; `None` notebook-wide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<usize>,
    /// Stable machine-readable code, e.g. `cycle` or `multiple-definitions`.
    pub code: String,
    /// Human/LLM-readable description.
    pub message: String,
}

impl Finding {
    /// One validation finding: `code` is the stable machine-readable
    /// identifier, `message` the human/LLM-readable description, and `cell`
    /// the 0-based cell index for cell-scoped findings. Shared by the
    /// format checkers so a finding is spelled one way everywhere.
    pub(crate) fn new(
        severity: Severity,
        cell: Option<usize>,
        code: &str,
        message: String,
    ) -> Self {
        Self {
            severity,
            cell,
            code: code.to_string(),
            message,
        }
    }

    /// A finding that blocks correct execution/loading of the notebook.
    pub(crate) fn error(cell: Option<usize>, code: &str, message: String) -> Self {
        Self::new(Severity::Error, cell, code, message)
    }
}
