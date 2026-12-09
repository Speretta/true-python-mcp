//! The 07b report's `notebook_search` findings: a cell filter, a total
//! failed-cell count even when a query filters the hits out, and the
//! error/traceback output-scope regression cases.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn write_failed_notebook(path: &std::path::Path) {
    let fixture = json!({
        "cells": [
            {
                "cell_type": "code",
                "execution_count": 1,
                "id": "err1",
                "metadata": {},
                "outputs": [{
                    "output_type": "error",
                    "ename": "RuntimeError",
                    "evalue": "CUDA is not available",
                    "traceback": [
                        "Traceback (most recent call last):",
                        "RuntimeError: CUDA is not available",
                    ],
                }],
                "source": ["train()\n"],
            },
            {
                "cell_type": "code",
                "execution_count": 2,
                "id": "clean1",
                "metadata": {},
                "outputs": [{
                    "output_type": "stream",
                    "name": "stdout",
                    "text": ["published\n"],
                }],
                "source": ["print('published')\n"],
            },
        ],
        "metadata": {},
        "nbformat": 4,
        "nbformat_minor": 5,
    });
    std::fs::write(path, serde_json::to_string(&fixture).must()).must();
}

#[test]
fn failed_cells_and_error_tracebacks_are_found() {
    let dir = temp_dir("report-search-failed");
    let path = dir.join("failed.ipynb");
    write_failed_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "only_failed": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 1, "{sc}");
    assert_eq!(sc["failed_cells"], 1, "{sc}");
    assert_eq!(sc["hits"][0]["id"], "err1", "{sc}");
    assert_eq!(sc["hits"][0]["error"]["ename"], "RuntimeError", "{sc}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "query": "RuntimeError",
               "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 1, "{text}");
    assert_eq!(sc["failed_matches"], 1, "{text}");
    assert_eq!(sc["hits"][0]["id"], "err1", "{text}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "query": "Traceback",
               "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 1, "{text}");
    assert_eq!(sc["hits"][0]["id"], "err1", "{text}");
}

/// A query that matches no failed cell still reports the total and says so
/// in markdown, so a 0-hit answer cannot be misread as "nothing failed".
#[test]
fn a_filtered_failed_search_reports_the_total_and_the_mismatch() {
    let dir = temp_dir("report-search-mismatch");
    let path = dir.join("failed.ipynb");
    write_failed_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "only_failed": true, "query": "no-such",
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 0, "{sc}");
    assert_eq!(sc["failed_cells"], 1, "{sc}");

    let (err, text, _) = server.call(
        "notebook_search",
        json!({"path": path, "only_failed": true, "query": "no-such"}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("note: 1 failed cell(s) exist; 0 match the query"),
        "{text}"
    );

    // A query outside only_failed also reports the total.
    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "query": "no-such", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 0, "{sc}");
    assert_eq!(sc["failed_cells"], 1, "{sc}");
    let (err, text, _) = server.call("notebook_search", json!({"path": path, "query": "no-such"}));
    assert!(!err, "{text}");
    assert!(
        text.contains("failed cells: 1 (stored error outputs)"),
        "{text}"
    );
}

/// A filter that hides a real failed match must not claim "0 match the
/// query"; the identity line appears only when that cell is on the page.
#[test]
fn a_filtered_failed_search_names_the_hidden_match() {
    let dir = temp_dir("report-search-filtered");
    let path = dir.join("failed.ipynb");
    write_failed_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "clean1", "only_failed": true,
               "query": "RuntimeError", "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 0, "{sc}");
    assert_eq!(sc["failed_cells"], 1, "{sc}");
    assert_eq!(sc["failed_matches"], 1, "{sc}");
    let (err, text, _) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "clean1", "only_failed": true,
               "query": "RuntimeError", "search_scope": "output"}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("1 failed cell(s) match the query; 0 in the filtered view"),
        "{text}"
    );
    assert!(!text.contains("0 match the query"), "{text}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell_type": "markdown", "only_failed": true,
               "query": "RuntimeError", "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 0, "{sc}");
    assert_eq!(sc["failed_matches"], 1, "{sc}");
    let (err, text, _) = server.call(
        "notebook_search",
        json!({"path": path, "cell_type": "markdown", "only_failed": true,
               "query": "RuntimeError", "search_scope": "output"}),
    );
    assert!(!err, "{text}");
    assert!(
        text.contains("1 failed cell(s) match the query; 0 in the filtered view"),
        "{text}"
    );

    // The identity line is not printed when cell_type filters the cell out.
    let (err, text, _) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "clean1", "cell_type": "markdown"}),
    );
    assert!(!err, "{text}");
    assert!(!text.contains("identity hit"), "{text}");
    assert!(text.contains("(no cells match)"), "{text}");
}

#[test]
fn the_cell_filter_locates_and_restricts() {
    let dir = temp_dir("report-search-cell");
    let path = dir.join("failed.ipynb");
    write_failed_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "err1", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 1, "{text}");
    assert_eq!(sc["cell"], 0, "{text}");
    assert_eq!(sc["hits"][0]["index"], 0, "{text}");
    assert_eq!(sc["hits"][0]["id"], "err1", "{text}");
    assert_eq!(sc["hits"][0]["matches"], json!([]), "{text}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "err1", "query": "RuntimeError",
               "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 1, "{text}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "clean1", "only_failed": true,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_cells"], 0, "{text}");
    assert_eq!(sc["failed_cells"], 1, "{text}");

    let (err, text, sc) = server.call(
        "notebook_search",
        json!({"path": path, "cell": "clean1", "query": "boom",
               "search_scope": "output", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["matched_cells"], 0,
        "the other cell is not searched: {text}"
    );
}
