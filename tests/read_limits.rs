//! Read caps and temp-file hardening. Both tests need a debug-only gate or
//! the tagged temp suffix, so they only run in debug builds.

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

/// D18: a file that grows past the 32 MiB cap after the stat is stopped at
/// the cap instead of being buffered whole and rejected afterwards.
#[cfg(debug_assertions)]
#[test]
fn a_file_growing_past_the_cap_is_rejected_at_the_cap() {
    let dir = temp_dir("grow-read");
    let path = dir.join("grow.py");
    std::fs::write(&path, "x = 1\n").must();
    let gate = dir.join("gate");
    std::fs::create_dir_all(&gate).must();

    let mut server = Server::start_with_env(
        BIN,
        &["--file-tools"],
        &[("TPMCP_TEST_READ_GATE", gate.to_str().must())],
    );
    let call = server.send_call("py_read", json!({"path": path, "format": "json"}));
    let ready = gate.join(format!("read-ready-{}", server.pid()));
    assert!(
        wait_for_file(&ready, Duration::from_secs(60)),
        "the read never reached the stat/read gate"
    );

    // Grow the file past the cap inside the stat-to-read window. A sparse
    // extension is enough: the reader sees 32 MiB + 1 bytes of data.
    let file = std::fs::OpenOptions::new().write(true).open(&path).must();
    file.set_len(32 * 1024 * 1024 + 1).must();
    drop(file);
    std::fs::write(gate.join("go"), b"").must();

    let (err, text, sc) = server.recv_call(call);
    assert!(err, "a file over the cap must be refused: {text}");
    assert_eq!(sc["error"], "too_large", "{sc}");
}

/// D20: a pre-created symlink at the first temp candidate is not followed.
/// The write retries with a fresh candidate, the victim file is untouched,
/// and the hostile entry survives.
#[cfg(all(debug_assertions, unix))]
#[test]
fn temp_creation_refuses_a_precreated_symlink() {
    let dir = temp_dir("temp-symlink");
    let target = dir.join("note.py");
    let victim = dir.join("victim.py");
    std::fs::write(&victim, "safe\n").must();
    let hostile = dir.join(".collide-0.note.py.tpmcp-tmp");
    std::os::unix::fs::symlink(&victim, &hostile).must();

    let mut server = Server::start_with_env(
        BIN,
        &["--file-tools"],
        &[("TPMCP_TEST_TEMP_TAG", "collide")],
    );
    let (err, text, _) = server.call("py_write", json!({"path": target, "content": "new\n"}));
    assert!(!err, "{text}");
    assert_eq!(std::fs::read_to_string(&victim).must(), "safe\n");
    assert_eq!(std::fs::read_to_string(&target).must(), "new\n");
    assert!(
        std::fs::symlink_metadata(&hostile)
            .must()
            .file_type()
            .is_symlink(),
        "the hostile entry must not be followed, replaced or swept"
    );
    assert!(
        !dir.join(".collide-1.note.py.tpmcp-tmp").exists(),
        "the second candidate is renamed away"
    );
}
