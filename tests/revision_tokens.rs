//! The revision-token contract over the wire: tpmcp emits `b3:` plus 16
//! lowercase hex (BLAKE3 truncated to 64 bits), accepts a legacy bare
//! 16-hex token, and refuses a host read tool's 64-hex SHA-256 fingerprint
//! with a typed error instead of a false "the file changed" conflict.

use tpmcp_test_support::{Must, Server, assert_revision_token, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::json;

const SHA256_LOOKALIKE: &str = "5ff6b39ecadeef43a1f0a4f6c1c9b3a0d2e4f60718293a4b5c6d7e8f90a1b2c3";

#[test]
fn reads_and_mutations_emit_b3_tokens() {
    let dir = temp_dir("revision-b3");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    assert_revision_token(&revision_of(&text));

    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must();
    assert_revision_token(revision);

    // A mutation answers with the next canonical token.
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": revision}),
    );
    assert!(!err, "{text}");
    assert_revision_token(&revision_of(&text));
}

#[test]
fn legacy_bare_hex_revision_is_accepted() {
    let dir = temp_dir("revision-legacy");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let canonical = revision_of(&text);
    let legacy = canonical.strip_prefix("b3:").must_msg("b3 prefix");

    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": legacy}),
    );
    assert!(
        !err,
        "a bare 16-hex token is accepted for transition: {text}"
    );
}

#[test]
fn host_sha256_revision_is_rejected_with_the_expected_form() {
    let dir = temp_dir("revision-foreign");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let before = std::fs::read(&path).must();

    // cell_edit: a host read's SHA-256 fingerprint never matches; say why.
    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": SHA256_LOOKALIKE, "format": "json"}),
    );
    assert!(err, "a foreign revision must be refused: {text}");
    assert_eq!(sc["error"], "foreign_revision", "{sc}");
    assert!(text.contains("b3:<16 lowercase hex>"), "{text}");
    assert!(text.contains("notebook_read"), "{text}");
    assert!(!text.contains("file is now at"), "{text}");
    assert_eq!(std::fs::read(&path).must(), before);

    // A sha256: prefix is the same foreign scheme.
    let (err, _, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1", "new_string": "x = 2",
               "revision": format!("sha256:{SHA256_LOOKALIKE}"), "format": "json"}),
    );
    assert!(err, "{sc}");
    assert_eq!(sc["error"], "foreign_revision", "{sc}");
}

#[test]
fn foreign_revision_in_notebook_convert_and_ruff_format_is_rejected() {
    let dir = temp_dir("revision-foreign-create");
    let mut server = Server::start(BIN, &[]);
    let source = dir.join("source.ipynb");
    let target = dir.join("target.py");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": source, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");

    let (err, text, sc) = server.call(
        "notebook_convert",
        json!({"path": target, "from_path": source, "source_revision": SHA256_LOOKALIKE,
               "format": "json"}),
    );
    assert!(err, "a foreign source_revision must be refused: {text}");
    assert_eq!(sc["error"], "foreign_revision", "{sc}");
    assert!(!target.exists(), "nothing may be written");

    let py = dir.join("sample.py");
    std::fs::write(&py, "x=1\n").must();
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": py, "revision": format!("sha256:{SHA256_LOOKALIKE}"), "format": "json"}),
    );
    assert!(
        err,
        "a foreign ruff_format revision must be refused: {text}"
    );
    assert_eq!(sc["error"], "foreign_revision", "{sc}");
    assert_eq!(std::fs::read_to_string(&py).must(), "x=1\n");
}

#[test]
fn conflict_message_reports_the_current_b3_token() {
    let dir = temp_dir("revision-conflict");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let stale = "b3:0000000000000000";

    // cell_set_source keeps the exact-revision contract; cell_edit's rebase
    // has its own refusal kinds, covered in tests/cell_edit_rebase.rs.
    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 2\n",
               "revision": stale, "format": "json"}),
    );
    assert!(err, "a stale token must conflict: {text}");
    assert_eq!(sc["error"], "conflict", "{sc}");
    assert_eq!(sc["expected_revision"], stale, "{sc}");
    let current = sc["current_revision"].as_str().must();
    assert_revision_token(current);
    assert!(text.contains("file is now at b3:"), "{text}");
}
