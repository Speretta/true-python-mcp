//! Structural verification of a written conversion target: the same
//! `notebook.check()` findings `notebook_check` reports, without a subprocess
//! and without ruff's format-style pass.

use serde_json::{Value, json};

use crate::notebook::{self, Finding, Notebook, Severity};

use super::ConvertTarget;

/// The outcome of verifying a written target.
pub(super) enum Verification {
    Notebook {
        format: String,
        findings: Vec<Finding>,
    },
    ParseFailed {
        message: String,
    },
    NotApplicable {
        note: String,
    },
}

impl Verification {
    /// Whether a move may remove the source. A markdown export is not a
    /// notebook, so the structural check does not apply and does not block.
    pub(super) fn passed(&self) -> bool {
        match self {
            Self::Notebook { findings, .. } => !findings
                .iter()
                .any(|finding| finding.severity == Severity::Error),
            Self::ParseFailed { .. } => false,
            Self::NotApplicable { .. } => true,
        }
    }

    pub(super) fn json(&self) -> Value {
        match self {
            Self::Notebook { format, findings } => json!({
                "checked": true,
                "passed": self.passed(),
                "format": format,
                "error_count": count(findings, Severity::Error),
                "warning_count": count(findings, Severity::Warning),
                "info_count": count(findings, Severity::Info),
                "findings": findings,
            }),
            Self::ParseFailed { message } => json!({
                "checked": true,
                "passed": false,
                "parse_error": message,
            }),
            Self::NotApplicable { note } => json!({
                "checked": false,
                "passed": null,
                "note": note,
            }),
        }
    }

    pub(super) fn markdown(&self) -> String {
        match self {
            Self::Notebook { format, findings } => {
                let errors = count(findings, Severity::Error);
                let warnings = count(findings, Severity::Warning);
                let infos = count(findings, Severity::Info);
                let verdict = if errors == 0 { "passed" } else { "FAILED" };
                let mut out = format!(
                    "verification: {verdict} ({format}; {errors} error(s), {warnings} warning(s), \
                     {infos} info(s))"
                );
                if errors > 0 {
                    for finding in findings.iter().filter(|f| f.severity == Severity::Error) {
                        out.push_str(&format!("\n- {}", finding.message));
                    }
                }
                out
            }
            Self::ParseFailed { message } => {
                format!("verification: FAILED (the target does not parse: {message})")
            }
            Self::NotApplicable { note } => format!("verification: not applicable ({note})"),
        }
    }
}

fn count(findings: &[Finding], severity: Severity) -> usize {
    findings
        .iter()
        .filter(|finding| finding.severity == severity)
        .count()
}

/// Verify `content` as the target of `target`. Markdown is not a notebook:
/// the structural check does not apply and says so instead of guessing.
pub(super) fn verify_content(content: &str, target: ConvertTarget) -> Verification {
    if target == ConvertTarget::Markdown {
        return Verification::NotApplicable {
            note: "a markdown export is not a notebook; the structural checks do not apply"
                .to_string(),
        };
    }
    match notebook::open(content) {
        Ok(notebook) => Verification::Notebook {
            format: notebook.format_label(),
            findings: notebook.check(),
        },
        Err(message) => Verification::ParseFailed { message },
    }
}
