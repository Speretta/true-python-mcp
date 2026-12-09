//! The 07b report's `notebook_read` findings: brief/outline preview caps and
//! a `with_outputs="full"` that is actually full unless `output_limit` says
//! otherwise.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

fn write_notebook(path: &std::path::Path, source: &str, outputs: serde_json::Value) {
    let fixture = json!({
        "cells": [{
            "cell_type": "code",
            "execution_count": 1,
            "id": "huge1",
            "metadata": {},
            "outputs": outputs,
            "source": source,
        }],
        "metadata": {},
        "nbformat": 4,
        "nbformat_minor": 5,
    });
    std::fs::write(path, serde_json::to_string(&fixture).must()).must();
}

/// A single 100 KB source line cannot defeat `detail=brief` or
/// `detail=outline`; `detail=full` still returns every byte.
#[test]
fn brief_and_outline_cap_one_huge_source_line_but_full_does_not() {
    let dir = temp_dir("report-read-preview");
    let path = dir.join("huge.ipynb");
    let long = "A".repeat(100 * 1024);
    write_notebook(&path, &long, json!([]));
    let mut server = Server::start(BIN, &[]);

    let (err, brief, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{brief}");
    assert!(brief.len() < 20_000, "brief stayed small: {}", brief.len());
    assert!(
        brief.contains("… truncated (102400 bytes; use detail=\"full\")"),
        "the brief line names the size and the widening argument: {brief}"
    );
    assert!(
        !brief.contains(&long[..5_000]),
        "the brief view is not the whole source: {}",
        brief.len()
    );

    let (err, outline, _) =
        server.call("notebook_read", json!({"path": path, "detail": "outline"}));
    assert!(!err, "{outline}");
    assert!(
        outline.len() < 5_000,
        "outline stayed navigational: {}",
        outline.len()
    );
    assert!(
        outline.contains("… truncated (102400 bytes; use detail=\"full\")"),
        "the outline row says what it hid: {outline}"
    );
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "outline", "format": "json"}),
    );
    assert!(!err, "{text}");
    let first_line = sc["cells"][0]["first_line"].as_str().must();
    assert!(
        first_line.len() <= 80,
        "the JSON outline row is capped: {first_line}"
    );

    let (err, full, _) = server.call("notebook_read", json!({"path": path, "detail": "full"}));
    assert!(!err, "{}", &full[..full.len().min(200)]);
    assert!(
        full.contains(&long),
        "detail=full must contain the complete 100 KB source line: {} bytes",
        full.len()
    );
    assert!(!full.contains("truncated ("), "{full}");

    // JSON brief is a preview too; JSON full is the stored source.
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source_bytes"], 102400, "{sc}");
    assert_eq!(sc["cells"][0]["source_truncated"], true, "{sc}");
    let brief_source = sc["cells"][0]["source"].as_str().must();
    assert!(brief_source.len() < 5_000, "{}", brief_source.len());
    assert!(
        brief_source.contains("use detail=\"full\")"),
        "{brief_source}"
    );
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "full", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["cells"][0]["source"].as_str().must().len(),
        102400,
        "full JSON is not capped"
    );
    assert!(sc["cells"][0].get("source_truncated").is_none(), "{sc}");
}

/// `with_outputs="full"` without `output_limit` returns the whole stream; an
/// explicit `output_limit` truncates and names the knob.
#[test]
fn full_outputs_are_full_until_an_explicit_limit() {
    let dir = temp_dir("report-read-outputs");
    let path = dir.join("loud.ipynb");
    let long = "y".repeat(20 * 1024);
    write_notebook(
        &path,
        "print('loud')\n",
        json!([{"output_type": "stream", "name": "stdout", "text": [format!("{long}\n")]}]),
    );
    let mut server = Server::start(BIN, &[]);

    let (err, full, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "full", "with_outputs": "full"}),
    );
    assert!(!err, "{}", &full[..full.len().min(200)]);
    assert!(
        full.contains(&long),
        "with_outputs=full with no output_limit must return all 20 KB: {} bytes",
        full.len()
    );
    assert!(!full.contains("truncated ("), "{full}");

    let (err, capped, _) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "full", "with_outputs": "full", "output_limit": 1000}),
    );
    assert!(!err, "{}", &capped[..capped.len().min(200)]);
    assert!(
        capped.contains("truncated (") && capped.contains("raise output_limit"),
        "the explicit cap says so: {capped}"
    );
    assert!(
        !capped.contains(&long),
        "the explicit cap actually truncates: {} bytes",
        capped.len()
    );
}

/// JSON brief must flag a cut even when the marker makes the rendered string
/// exactly as long as the original, and when a multibyte character straddles
/// the 4,000-byte boundary.
#[test]
fn json_brief_flags_exact_boundary_and_multibyte_cuts() {
    let dir = temp_dir("report-read-boundary");
    let mut server = Server::start(BIN, &[]);

    let exact_path = dir.join("exact.ipynb");
    let exact = "A".repeat(4_045);
    write_notebook(&exact_path, &exact, json!([]));
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": exact_path, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source_bytes"], 4_045, "{sc}");
    let rendered = sc["cells"][0]["source"].as_str().must();
    assert_eq!(
        rendered.len(),
        4_045,
        "the marker restores the original length in this exact case: {rendered}"
    );
    assert_eq!(
        sc["cells"][0]["source_truncated"], true,
        "the cut is derived from the Owned preview, not a length mismatch: {sc}"
    );

    let multibyte_path = dir.join("multibyte.ipynb");
    let multibyte = format!("{}{}", "a".repeat(3_999), "é".repeat(2));
    write_notebook(&multibyte_path, &multibyte, json!([]));
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": multibyte_path, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cells"][0]["source_bytes"], 4_003, "{sc}");
    assert_eq!(sc["cells"][0]["source_truncated"], true, "{sc}");
    assert!(
        sc["cells"][0]["source"]
            .as_str()
            .must()
            .contains("truncated ("),
        "{sc}"
    );
}

/// The JSON view keeps the raw output array; the full default carries the
/// complete payload there too.
#[test]
fn json_full_outputs_are_not_silently_capped() {
    let dir = temp_dir("report-read-json-outputs");
    let path = dir.join("loud-json.ipynb");
    let long = "z".repeat(20 * 1024);
    write_notebook(
        &path,
        "print('loud')\n",
        json!([{"output_type": "stream", "name": "stdout", "text": [format!("{long}\n")]}]),
    );
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "with_outputs": "full", "format": "json"}),
    );
    assert!(!err, "{text}");
    let payload = sc["cells"][0]["outputs"][0]["text"][0].as_str().must();
    assert_eq!(payload.len(), long.len() + 1, "{}", sc);
    assert!(payload.starts_with(&long), "{}", &payload[..50]);

    let (err, text, sc) = server.call(
        "notebook_read",
        json!({"path": path, "with_outputs": "full", "output_limit": 1000,
               "format": "json"}),
    );
    assert!(!err, "{text}");
    let output = &sc["cells"][0]["outputs"][0];
    assert_eq!(output["truncated"], true, "{sc}");
    let capped = output["text"].as_str().must();
    assert!(
        capped.contains("raise output_limit"),
        "the JSON cap says so: {capped}"
    );
    assert!(
        !capped.contains(&long),
        "the JSON output is capped: {} bytes",
        capped.len()
    );
}
