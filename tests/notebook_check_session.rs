//! `notebook_check` session section: cells changed since the first read.

use serde_json::json;
use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

#[test]
fn check_lists_cells_changed_since_the_first_read() {
    let dir = temp_dir("check-session");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [
            {"cell_type": "code", "source": "x = 1\n"},
            {"cell_type": "markdown", "source": "# title\n"}
        ]}),
    );
    assert!(!err, "{text}");
    let mut revision = revision_of(&text);
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let initial_revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": 0, "source": "x = 10\n",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    revision = sc["revision"].as_str().must().to_string();

    let (err, text, check) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(check["session_changes"]["changed_count"], 1, "{text}");
    assert_eq!(check["session_changes"]["changed"][0]["cell"], 0, "{text}");
    assert_eq!(
        check["session_changes"]["base_revision"],
        initial_revision.as_str(),
        "{text}"
    );
    assert_eq!(check["revision"], revision.as_str(), "{text}");

    // Markdown carries the same report-only section.
    let (err, text, _) = server.call("notebook_check", json!({"path": path}));
    assert!(!err, "{text}");
    assert!(text.contains("changed since the first read"), "{text}");
    assert!(text.contains("+x = 10"), "{text}");
}

#[test]
fn check_without_a_prior_read_has_no_session_section() {
    let dir = temp_dir("check-session-missing");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let (err, text, check) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(
        check.get("session_changes").is_none(),
        "no read baseline, no session section: {text}"
    );
}

#[test]
fn check_after_a_no_op_is_quiet() {
    let dir = temp_dir("check-session-noop");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    let (err, text, check) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(
        check.get("session_changes").is_none(),
        "an unchanged file has no session section: {text}"
    );
}
