//! Cross-process race tests for the revision/lock contract.
//!
//! These need a real second tpmcp process and the debug-only write gate
//! (`TPMCP_TEST_RENAME_GATE`), so they only run in debug builds. The gate
//! pauses a mutation after its verify and before the rename; the test injects
//! the competing operation while the first process provably holds its locks.

#[cfg(debug_assertions)]
use tpmcp_test_support::{Must, Server, temp_dir};

#[cfg(debug_assertions)]
const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[cfg(debug_assertions)]
use serde_json::json;

#[cfg(debug_assertions)]
use std::path::Path;
#[cfg(debug_assertions)]
use std::time::{Duration, Instant};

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

/// D05: `delete` must take the stat fingerprint before reading the bytes. The
/// old order read first and statted second, so an external replace in that
/// window recorded the NEW file's fingerprint beside the OLD bytes' revision;
/// the pre-unlink recheck passed and deleted a file nobody verified.
#[cfg(debug_assertions)]
#[test]
fn delete_stats_before_it_reads() {
    let dir = temp_dir("delete-stat");
    let path = dir.join("victim.py");
    std::fs::write(&path, "old bytes\n").must();
    let revision = tpmcp::fs::read(&path).must().revision;
    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();

    let mut server = Server::start_with_env(
        BIN,
        &["--file-tools"],
        &[("TPMCP_TEST_DELETE_GATE", gate.to_str().must())],
    );
    let call = server.send_call(
        "file_delete",
        json!({"path": path, "revision": revision, "format": "json"}),
    );
    let ready = gate.join(format!("delete-ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the delete never reached the stat gate"
    );

    // Replace the file after its old stat was taken but before the bytes are
    // read. The revision guard must see the new bytes and refuse.
    std::fs::write(&path, "new bytes\n").must();
    std::fs::write(gate.join("go"), b"").must();

    let (err, text, sc) = server.recv_call(call);
    assert!(err, "the delete must be refused: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(
        std::fs::read_to_string(&path).must(),
        "new bytes\n",
        "the unverified replacement must survive"
    );
    std::fs::remove_dir_all(&dir).must();
}

/// D06: a symlink retarget must not bypass the revision stamp. The stamp is
/// keyed by the stable spelling (parent plus name) and stores the target the
/// read resolved to; the write compares that target with its own resolution
/// and refuses instead of treating the new target as a fresh create.
#[cfg(all(unix, debug_assertions))]
#[test]
fn symlink_retarget_is_refused_by_the_verified_stamp() {
    let dir = temp_dir("symlink-retarget");
    let target_a = dir.join("a.py");
    let target_b = dir.join("b.py");
    let link = dir.join("link.py");
    std::fs::write(&target_a, "value = 1\n").must();
    std::fs::write(&target_b, "other = 9\n").must();
    std::os::unix::fs::symlink(&target_a, &link).must();
    let revision = tpmcp::fs::read(&link).must().revision;
    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();

    let mut server = Server::start_with_env(
        BIN,
        &["--file-tools"],
        &[("TPMCP_TEST_RENAME_GATE", gate.to_str().must())],
    );
    let call = server.send_call(
        "py_edit",
        json!({"path": link, "old_string": "value = 1", "new_string": "value = 2",
               "revision": revision, "format": "json"}),
    );
    let ready = gate.join(format!("ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the edit never reached the rename gate"
    );

    // Retarget the link after the read resolved target_a and before the
    // rename. The write must notice it is now aimed at target_b.
    std::fs::remove_file(&link).must();
    std::os::unix::fs::symlink(&target_b, &link).must();
    std::fs::write(gate.join("go"), b"").must();

    let (err, text, sc) = server.recv_call(call);
    assert!(err, "a retargeted symlink must be refused: {text}");
    assert_eq!(sc["error"], "retargeted", "{sc}");
    assert_eq!(
        std::fs::read_to_string(&target_b).must(),
        "other = 9\n",
        "the new target must not receive the write"
    );
    assert_eq!(
        std::fs::read_to_string(&target_a).must(),
        "value = 1\n",
        "the verified target must not receive the write either"
    );
    std::fs::remove_dir_all(&dir).must();
}

/// D04: a move holds the source lock for the whole copy-then-remove flow. A
/// competing `py_edit` on the source used to land at the write gate, after
/// the copy and before the removal; the move then deleted the edited source,
/// silently losing the update. With both paths locked the edit waits, finds
/// the source gone, and reports `not_found` instead of succeeding and being
/// deleted.
#[cfg(debug_assertions)]
#[test]
fn move_locks_the_source_against_a_competing_edit() {
    let dir = temp_dir("move-source-lock");
    let source = dir.join("source.py");
    let dest = dir.join("dest.py");
    std::fs::write(&source, "value = 1\n").must();
    let source_revision = tpmcp::fs::read(&source).must().revision;
    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();

    let mut mover = Server::start_with_env(
        BIN,
        &["--file-tools"],
        &[("TPMCP_TEST_RENAME_GATE", gate.to_str().must())],
    );
    let mut editor = Server::start(BIN, &["--file-tools"]);

    let move_call = mover.send_call(
        "file_move",
        json!({"source": source, "dest": dest, "format": "json"}),
    );
    let ready = gate.join(format!("ready-{}", mover.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the move never reached the rename gate"
    );

    // The source is still on disk (the copy is verified, the removal has not
    // run) and its lock is held by the mover. The edit must block here.
    let edit_call = editor.send_call(
        "py_edit",
        json!({"path": source, "old_string": "value = 1", "new_string": "value = 2",
               "revision": source_revision}),
    );
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(gate.join("go"), b"").must();

    let (move_err, move_text, _) = mover.recv_call(move_call);
    let (edit_err, edit_text, edit_sc) = editor.recv_call(edit_call);
    assert!(!move_err, "the move must land: {move_text}");
    assert!(
        edit_err,
        "the competing edit must not land after the source was moved: {edit_text}"
    );
    assert_eq!(edit_sc["error"], "not_found", "{edit_sc}");
    assert!(!source.exists(), "the move removes the source");
    assert_eq!(
        std::fs::read_to_string(&dest).must(),
        "value = 1\n",
        "the moved bytes are the pre-edit source"
    );
    std::fs::remove_dir_all(&dir).must();
}
