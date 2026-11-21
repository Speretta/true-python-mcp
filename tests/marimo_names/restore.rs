//! A legacy `cell_restore` payload keeps the names it carried: the
//! anonymous slot and the NFKC rewriting are disclosed, never refused.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, marimo, read_revision, write};

/// N15 (F3): a payload from the previous version still restores. `_`/`__` are
/// the anonymous slot and are dropped; reserved and dunder names were legal in
/// an old payload and are written back; a compatibility spelling is normalized
/// and disclosed. The refusal only applies to a name the caller chooses now.
#[test]
fn legacy_restore_names_are_not_refused() {
    let dir = temp_dir("marimo-legacy-name");
    let path = write(&dir, "legacy.py", &marimo(&[]));
    let mut server = Server::start(BIN, &[]);

    let payload = |name: &str| {
        json!({
            "index": 0,
            "cell_type": "code",
            "source": "x = 1",
            "extra": {"marimo": {"kind": "cell", "name": name}},
        })
    };

    // A legacy `def __()` cell restored from its payload: the anonymous slot
    // is dropped and said so; the file carries marimo's current `def _()`.
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("__"), "revision": revision, "format": "json"}),
    );
    assert!(
        !err,
        "the only copy of a legacy anonymous cell must restore: {text}"
    );
    assert!(
        sc["name_note"].as_str().must().contains("anonymous slot"),
        "{sc}"
    );
    assert_eq!(sc["idempotent"], false, "{sc}");
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert!(read["cells"][0]["name"].is_null(), "{read}");
    assert!(
        std::fs::read_to_string(&path).must().contains("def _():"),
        "{read}"
    );

    // A reserved module name and a dunder name were legal in an old payload:
    // both restore instead of being refused as a new choice.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("app"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "a reserved payload name must restore: {text}");
    let app = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][app]["name"], "app", "{read}");
    let app_warning = sc["name_warning"].as_str().must();
    assert!(app_warning.contains("marimo module binding"), "{sc}");
    assert!(app_warning.contains("shadows"), "{sc}");
    assert!(app_warning.contains("cell_update.name"), "{sc}");
    assert!(
        std::fs::read_to_string(&path).must().contains("def app():"),
        "{read}"
    );

    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("__foo"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "a dunder payload name must restore: {text}");
    let dunder = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][dunder]["name"], "__foo", "{read}");

    // A compatibility spelling restores normalized, and the answer says so.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("ｓａｌｅｓ"), "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["name_note"]
            .as_str()
            .must()
            .contains("was normalized to \"sales\""),
        "{sc}"
    );
    let sales = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][sales]["name"], "sales", "{read}");
    assert!(
        std::fs::read_to_string(&path)
            .must()
            .contains("def sales():"),
        "{read}"
    );

    // A compatibility spelling whose NFKC form is a keyword (Python stores
    // `class`) restores with its spelling in the header, because the
    // normalized spelling would not parse. A read reports the NFKC name.
    let revision = read["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_restore",
        json!({"path": path, "cell": payload("ｃｌａｓｓ"), "revision": revision,
               "format": "json"}),
    );
    assert!(
        !err,
        "a payload whose NFKC form is a keyword must restore: {text}"
    );
    assert!(
        sc["name_note"]
            .as_str()
            .must()
            .contains("was normalized to \"class\""),
        "{sc}"
    );
    let keyword_warning = sc["name_warning"].as_str().must();
    assert!(keyword_warning.contains("Python keyword"), "{sc}");
    assert!(
        keyword_warning.contains("cell_duplicate drops the name"),
        "{sc}"
    );
    let keyword = sc["cell"].as_u64().must() as usize;
    let (err, text, read) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cells"][keyword]["name"], "class", "{read}");
    assert!(
        std::fs::read_to_string(&path)
            .must()
            .contains("def ｃｌａｓｓ("),
        "{read}"
    );
}
