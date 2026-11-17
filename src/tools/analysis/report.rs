//! Markdown and JSON rendering for the analysis tools.

use std::path::Path;

use serde_json::json;

use crate::notebook::{Finding, Severity};
use crate::render;
use crate::ruff::{self, CheckOutcome};

pub(super) fn check_markdown(path: &Path, outcome: &CheckOutcome) -> String {
    let fixable = outcome.fixable_count();
    let mut out = String::new();
    out.push_str(&format!("ruff check: {}\n", path.display()));
    if outcome.changed {
        out.push_str(&format!(
            "applied automatic fixes\nrevision: {}\n",
            outcome.new_revision.as_deref().unwrap_or("?")
        ));
    } else if let Some(revision) = &outcome.new_revision {
        out.push_str(&format!("revision: {revision}\n"));
    }
    if outcome.diagnostics.is_empty() {
        out.push_str("no issues found\n");
        return out;
    }
    out.push_str(&format!(
        "{} diagnostic(s), {fixable} fixable\n",
        outcome.diagnostics.len()
    ));
    for diagnostic in &outcome.diagnostics {
        out.push_str(&format!("\n{}", render::diagnostic_line(diagnostic)));
    }
    out.push('\n');
    out
}

pub(super) fn check_json(path: &Path, outcome: &CheckOutcome) -> serde_json::Value {
    let fixable = outcome.fixable_count();
    json!({
        "path": path.display().to_string(),
        "changed": outcome.changed,
        "revision": outcome.new_revision,
        "diagnostic_count": outcome.diagnostics.len(),
        "fixable_count": fixable,
        "diagnostics": outcome.diagnostics,
    })
}

pub(super) fn format_markdown(
    path: &Path,
    outcome: &ruff::FormatOutcome,
    current_revision: Option<&str>,
) -> String {
    match outcome {
        ruff::FormatOutcome::Unchanged => {
            let mut out = format!("ruff format: {}\nalready formatted\n", path.display());
            if let Some(revision) = current_revision {
                out.push_str(&format!("revision: {revision}\n"));
            }
            out
        }
        ruff::FormatOutcome::Written { new_revision } => format!(
            "ruff format: {}\nformatted\nrevision: {new_revision}\n",
            path.display()
        ),
        ruff::FormatOutcome::WouldReformat { diff } => {
            let mut out = format!(
                "ruff format (dry run): {}\nwould reformat\n",
                path.display()
            );
            if let Some(revision) = current_revision {
                out.push_str(&format!("revision: {revision}\n"));
            }
            if let Some(diff) = diff {
                out.push_str(&format!("\n```diff\n{diff}```\n"));
            }
            out
        }
    }
}

pub(super) fn format_json(
    path: &Path,
    outcome: &ruff::FormatOutcome,
    current_revision: Option<&str>,
) -> serde_json::Value {
    let (status, revision, diff) = match outcome {
        ruff::FormatOutcome::Unchanged => ("unchanged", current_revision, None),
        ruff::FormatOutcome::Written { new_revision } => {
            ("formatted", Some(new_revision.as_str()), None)
        }
        ruff::FormatOutcome::WouldReformat { diff } => {
            ("would_reformat", current_revision, diff.as_deref())
        }
    };
    json!({
        "path": path.display().to_string(),
        "status": status,
        "revision": revision,
        "diff": diff,
    })
}

pub(super) fn count(findings: &[Finding], severity: Severity) -> usize {
    findings
        .iter()
        .filter(|finding| finding.severity == severity)
        .count()
}

pub(super) fn notebook_check_markdown(
    path: &Path,
    label: &str,
    revision: &str,
    findings: &[Finding],
) -> String {
    let mut out = format!(
        "notebook_check: {}\nformat: {label} · revision: {revision}\n",
        path.display()
    );
    if findings.is_empty() {
        out.push_str("no findings: the notebook passes this check\n");
        return out;
    }
    out.push_str(&format!(
        "{} finding(s): {} error(s), {} warning(s), {} info\n",
        findings.len(),
        count(findings, Severity::Error),
        count(findings, Severity::Warning),
        count(findings, Severity::Info),
    ));
    for finding in findings {
        let severity = match finding.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        let cell = finding
            .cell
            .map_or(String::new(), |cell| format!(" cell {cell}"));
        out.push_str(&format!(
            "\n- {severity}{cell} `{}`: {}",
            finding.code, finding.message
        ));
    }
    out.push('\n');
    out
}
