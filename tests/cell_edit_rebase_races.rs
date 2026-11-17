//! Cross-process and gate-level tests for `cell_edit` rebase: the single read
//! still guards the pre-rename window, a symlink retarget is refused, and an
//! already-applied call never reaches the write path.
//!
//! The gates are compiled into debug builds only, so this file is inert in
//! release runs.

#[cfg(debug_assertions)]
use std::path::Path;
#[cfg(debug_assertions)]
use std::time::{Duration, Instant};

#[cfg(debug_assertions)]
use serde_json::json;
#[cfg(debug_assertions)]
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

#[cfg(debug_assertions)]
const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[cfg(debug_assertions)]
fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    path.exists()
}

#[cfg(debug_assertions)]
fn create_notebook(server: &mut Server, path: &Path, sources: &[&str]) -> String {
    let cells: Vec<serde_json::Value> = sources
        .iter()
        .map(|source| json!({"cell_type": "code", "source": source}))
        .collect();
    let (err, text, _) = server.call("notebook_create", json!({"path": path, "cells": cells}));
    assert!(!err, "{text}");
    revision_of(&text)
}

#[cfg(debug_assertions)]
fn cell_id(path: &Path, index: usize) -> String {
    let raw = std::fs::read_to_string(path).must();
    let parsed: serde_json::Value = serde_json::from_str(&raw).must();
    parsed["cells"][index]["id"].as_str().must().to_string()
}

/// D-rebase: the stamp records the revision the single read actually saw, so
/// an external save between that read and the rename is still a conflict.
#[cfg(debug_assertions)]
#[test]
fn external_save_between_read_and_rename_is_a_conflict() {
    let dir = temp_dir("rebase-recheck");
    let path = dir.join("nb.ipynb");
    let mut setup = Server::start(BIN, &[]);
    let base = create_notebook(&mut setup, &path, &["value = 1\n"]);
    let id = cell_id(&path, 0);
    drop(setup);

    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();
    let mut server = Server::start_with_env(
        BIN,
        &[],
        &[("TPMCP_TEST_RENAME_GATE", gate.to_str().must())],
    );
    let call = server.send_call(
        "cell_edit",
        json!({"path": path, "cell": id, "old_string": "value = 1",
               "new_string": "value = 2", "revision": base, "format": "json"}),
    );
    let ready = gate.join(format!("ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the edit never reached the rename gate"
    );

    // An editor outside tpmcp saves while the temp file is already written.
    let external =
        b"{\n \"cells\": [],\n \"metadata\": {},\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}\n";
    std::fs::write(&path, external).must();
    std::fs::write(gate.join("go"), b"").must();

    let (err, text, sc) = server.recv_call(call);
    assert!(err, "the external save must be refused: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(
        sc["expected_revision"].as_str().must(),
        base,
        "the stamp is the revision the read saw, not the caller's guess"
    );
    assert_eq!(
        sc["current_revision"].as_str().must(),
        tpmcp::fs::revision_of(external)
    );
    assert_eq!(
        std::fs::read(&path).must(),
        external,
        "the external bytes survive"
    );
    std::fs::remove_dir_all(&dir).must();
}

/// D-symlink: the rebase path records the same target the read resolved, so a
/// retarget between the read and the rename is refused instead of written.
#[cfg(all(unix, debug_assertions))]
#[test]
fn symlink_retarget_between_read_and_rename_is_refused() {
    let dir = temp_dir("rebase-symlink");
    let target_a = dir.join("a.ipynb");
    let target_b = dir.join("b.ipynb");
    let link = dir.join("link.ipynb");
    let mut setup = Server::start(BIN, &[]);
    let _ = create_notebook(&mut setup, &target_a, &["value = 1\n"]);
    let _ = create_notebook(&mut setup, &target_b, &["other = 9\n"]);
    drop(setup);
    std::os::unix::fs::symlink(&target_a, &link).must();
    let base = tpmcp::fs::read(&link).must().revision;
    let a_before = std::fs::read(&target_a).must();
    let b_before = std::fs::read(&target_b).must();

    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();
    let mut server = Server::start_with_env(
        BIN,
        &[],
        &[("TPMCP_TEST_RENAME_GATE", gate.to_str().must())],
    );
    let call = server.send_call(
        "cell_edit",
        json!({"path": link, "cell": 0, "old_string": "value = 1",
               "new_string": "value = 2", "revision": base, "format": "json"}),
    );
    let ready = gate.join(format!("ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the edit never reached the rename gate"
    );
    std::fs::remove_file(&link).must();
    std::os::unix::fs::symlink(&target_b, &link).must();
    std::fs::write(gate.join("go"), b"").must();

    let (err, text, sc) = server.recv_call(call);
    assert!(err, "a retargeted link must be refused: {text}");
    assert_eq!(sc["error"], "retargeted", "{sc}");
    assert_eq!(std::fs::read(&target_a).must(), a_before);
    assert_eq!(std::fs::read(&target_b).must(), b_before);
    std::fs::remove_dir_all(&dir).must();
}

/// An already-applied repeat writes nothing: the rename gate marker is not
/// recreated by the second call.
#[cfg(debug_assertions)]
#[test]
fn already_applied_never_reaches_the_write_path() {
    let dir = temp_dir("rebase-no-write");
    let path = dir.join("nb.ipynb");
    let mut setup = Server::start(BIN, &[]);
    let base = create_notebook(&mut setup, &path, &["value = 1\n"]);
    drop(setup);
    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();
    let mut server = Server::start_with_env(
        BIN,
        &[],
        &[("TPMCP_TEST_RENAME_GATE", gate.to_str().must())],
    );

    let call = server.send_call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "value = 1",
               "new_string": "value = 2", "revision": base, "format": "json"}),
    );
    let ready = gate.join(format!("ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the first edit never reached the rename gate"
    );
    std::fs::write(gate.join("go"), b"").must();
    let (err, text, sc) = server.recv_call(call);
    assert!(!err, "{text}");
    let current = sc["revision"].as_str().must().to_string();
    std::fs::remove_file(&ready).must();

    // Same call, now stale and by index: the old text is gone and the new
    // text is present, so the answer is already_applied and no write starts.
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "value = 1",
               "new_string": "value = 2", "revision": base, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["already_applied"], true, "{sc}");
    assert_eq!(sc["revision"].as_str().must(), current);
    assert!(!ready.exists(), "an already-applied call must not write");
    std::fs::remove_dir_all(&dir).must();
}
