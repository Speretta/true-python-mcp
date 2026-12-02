//! `matched_by` names the real stable reference: a marimo cell name is
//! `name`, not `id`, in both session diff and restore.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

/// The marimo file scaffold: header, app cells, guard.
fn marimo() -> String {
    "import marimo\n\n__generated_with = \"0.25.2\"\napp = marimo.App()\n\n\
     @app.cell\ndef load():\n    x = 1\n    return (x,)\n\n\
     @app.cell\ndef show(x):\n    print(x)\n\n\
     if __name__ == \"__main__\":\n    app.run()\n"
        .to_string()
}

#[test]
fn diff_and_restore_match_a_marimo_name() {
    let dir = temp_dir("session-diff-marimo");
    let path = dir.join("app.py");
    std::fs::write(&path, marimo()).must();
    let mut server = Server::start(BIN, &[]);

    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let revision = read["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": "load", "old_string": "x = 1", "new_string": "x = 2",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");

    let (err, text, diff) = server.call(
        "notebook_read",
        json!({"path": path, "detail": "diff", "base": "initial", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(diff["matched_by"], "name", "{text}");
    assert_eq!(diff["changed_count"], 1, "{text}");

    let (err, text, sc) = server.call(
        "cell_set_source",
        json!({"path": path, "cell": "load", "restore_initial": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["matched_by"], "name", "{text}");
    assert_eq!(sc["restored"], true, "{text}");
    assert!(sc["source"].as_str().must().contains("x = 1"), "{text}");
}
