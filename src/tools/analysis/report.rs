//! Markdown and JSON rendering for the analysis tools.

use std::path::Path;

use serde_json::json;

use crate::notebook::{Finding, Severity};
use crate::render;
use crate::ruff::{self, CheckOutcome};

use super::style::StyleReport;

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
    style: &StyleReport,
) -> String {
    let mut out = format!(
        "notebook_check: {}\nformat: {label} · revision: {revision}\n",
        path.display()
    );
    if findings.is_empty() {
        out.push_str("no findings: the notebook passes this check\n");
    } else {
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
    }
    out.push('\n');
    out.push_str(&style_markdown(style));
    out
}

/// The report-only style section. It is deliberately separate from
/// `findings`: a cell that a checker accepts may still differ from
/// `ruff format`, and this section must not turn that into a rejection.
fn style_markdown(style: &StyleReport) -> String {
    let mut out = String::from("style (ruff format, report only): ");
    match style.status() {
        "no_code_cells" => {
            out.push_str("no code cells to check\n");
            return out;
        }
        "unavailable" => out.push_str(&format!(
            "unavailable for all {} code cell(s)\n",
            style.checked
        )),
        "partial" => out.push_str(&format!(
            "{} of {} code cell(s) checked; {} unavailable\n",
            style.checked - style.unavailable.len(),
            style.checked,
            style.unavailable.len()
        )),
        _ => {
            if style.issues.is_empty() {
                out.push_str(&format!(
                    "every code cell is a ruff format fixed point ({} checked)\n",
                    style.checked
                ));
            } else {
                out.push_str(&format!(
                    "{} cell(s) would be reformatted ({} code cell(s) checked)\n",
                    style.issues.len(),
                    style.checked
                ));
            }
        }
    }
    for issue in &style.issues {
        let fence = render::code_fence(&issue.diff);
        out.push_str(&format!(
            "\n- cell {}: not a ruff format fixed point; the diff is the exact change\n\
             {fence}diff\n{}{fence}\n",
            issue.cell, issue.diff
        ));
    }
    for unavailable in &style.unavailable {
        let message = unavailable.message.replace('\n', " ");
        out.push_str(&format!(
            "\n- cell {}: style unavailable: {message}\n",
            unavailable.cell
        ));
    }
    out
}

/// The JSON form of the style section.
pub(super) fn style_json(style: &StyleReport) -> serde_json::Value {
    let issues: Vec<serde_json::Value> = style
        .issues
        .iter()
        .map(|issue| json!({"cell": issue.cell, "diff": issue.diff}))
        .collect();
    let unavailable: Vec<serde_json::Value> = style
        .unavailable
        .iter()
        .map(|entry| json!({"cell": entry.cell, "message": entry.message}))
        .collect();
    json!({
        "status": style.status(),
        "checked_cells": style.checked,
        "issue_count": style.issues.len(),
        "issues": issues,
        "unavailable": unavailable,
    })
}
