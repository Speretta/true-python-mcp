//! End-to-end tests that drive the real `tpmcp` binary over the MCP stdio
//! protocol: cell metadata replacement. Sibling of tests/tools.rs.

use tpmcp_test_support::{Must, Server, revision_of, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};
use tpmcp::notebook::JupyterNotebook;

/// cell_set_metadata over the wire: full replace with the previous object
/// echoed back (markdown and JSON shapes), revision chaining and conflict
/// refusal, restore-from-echo, out-of-range index, and the marimo refusal.
#[test]
fn cell_set_metadata_over_the_wire() {
    let dir = temp_dir("setmeta");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let mut revision = revision_of(&text);

    // Full replace of the empty metadata; the JSON shape echoes it back.
    let tags = json!({"tags": ["parameters"], "jupyter": {"source_hidden": true}});
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "metadata": tags,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["ok"], true);
    assert_eq!(sc["updated"][0]["index"], 0);
    assert_eq!(sc["updated"][0]["previous_metadata"], json!({}));
    revision = sc["revision"].as_str().must().to_string();

    // The markdown shape echoes the previous (now non-empty) metadata as a
    // JSON block, and clears it back to {} — a restore fed by the echo.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "metadata": {}, "revision": revision}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("previous metadata:"), "{text}");
    assert!(text.contains("\"tags\""), "{text}");
    assert!(text.contains("\"parameters\""), "{text}");
    revision = revision_of(&text);

    // On disk: the metadata is replaced, every other field is untouched,
    // and the file stays byte-exact canonical.
    let raw = std::fs::read_to_string(&path).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    assert_eq!(parsed["cells"][0]["metadata"], json!({}));
    assert_eq!(parsed["cells"][0]["source"], json!(["x = 1\n"]));
    assert_eq!(parsed["cells"][0]["outputs"], json!([]));
    assert_eq!(parsed["cells"][0]["execution_count"], Value::Null);
    assert!(parsed["cells"][0]["id"].as_str().is_some(), "{raw}");
    let notebook = JupyterNotebook::parse(&raw).must();
    assert_eq!(
        notebook.to_string_canonical(),
        raw,
        "file stays byte-exact canonical"
    );

    // A stale revision is refused with the structured conflict error.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "metadata": tags, "revision": "0000000000000000"}),
    );
    assert!(err, "stale revision must be rejected");
    assert!(text.contains("revision conflict"), "{text}");
    assert_eq!(sc["error"], "conflict");
    assert!(sc["current_revision"].as_str().is_some());

    // An out-of-range index is a tool error, not a write.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [7], "metadata": {}, "revision": revision}),
    );
    assert!(err && text.contains("out of bounds"), "{text}");

    // marimo is refused with an explanation naming where its cell
    // configuration actually lives; the file is not touched.
    let (err, text, _) = server.call(
        "notebook_read",
        json!({"path": "tests/data/marimo/emoji.py"}),
    );
    assert!(!err, "{text}");
    let marimo_revision = revision_of(&text);
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": "tests/data/marimo/emoji.py", "cells": [0], "metadata": {},
               "revision": marimo_revision}),
    );
    assert!(err, "{text}");
    assert!(
        text.contains("marimo cell configuration lives in code"),
        "{text}"
    );
    assert!(text.contains("Jupyter notebooks only"), "{text}");
}

/// cell_set_type raw <-> code: converting a raw cell to code keeps its
/// source verbatim and adds the schema-required empty outputs/execution_count;
/// converting back to raw removes them again. (The marimo code <-> markdown
/// branch is covered in tests/marimo_markdown.rs; this is the Jupyter raw
/// path.)
#[test]
fn cell_set_type_raw_to_code_and_back() {
    let dir = temp_dir("settype");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "raw", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);

    // raw -> code: the source becomes the code source, with empty
    // outputs/execution_count per nbformat.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "code",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["index"], 0);
    assert_eq!(sc["updated"][0]["cell_type"], "code");
    let revision = sc["revision"].as_str().must().to_string();
    let raw = std::fs::read_to_string(&path).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    assert_eq!(parsed["cells"][0]["cell_type"], "code");
    assert_eq!(parsed["cells"][0]["source"], json!(["x = 1\n"]));
    assert_eq!(parsed["cells"][0]["outputs"], json!([]));
    assert_eq!(parsed["cells"][0]["execution_count"], Value::Null);

    // code -> raw: the source stays, outputs and execution_count are removed.
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "raw", "revision": revision}),
    );
    assert!(!err, "{text}");
    let raw = std::fs::read_to_string(&path).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    assert_eq!(parsed["cells"][0]["cell_type"], "raw");
    assert_eq!(parsed["cells"][0]["source"], json!(["x = 1\n"]));
    assert!(parsed["cells"][0].get("outputs").is_none(), "{raw}");
    assert!(parsed["cells"][0].get("execution_count").is_none(), "{raw}");
}

/// EC-4 end to end: the cell-level `execution_count` follows nbformat's
/// integer-or-null policy, so notebook_check no longer calls a file valid
/// that nbformat rejects (float spellings, negatives) or that the next
/// tpmcp write would turn into an invalid file (a beyond-u64 integer is
/// re-spelled as a float by the serializer).
#[test]
fn execution_count_policy_over_the_wire() {
    fn notebook_with_count(count: &str) -> String {
        format!(
            r#"{{
 "cells": [
  {{
   "cell_type": "code",
   "execution_count": {count},
   "id": "c0000001",
   "metadata": {{}},
   "outputs": [],
   "source": ["x = 1\n"]
  }}
 ],
 "metadata": {{}},
 "nbformat": 4,
 "nbformat_minor": 5
}}"#
        )
    }

    let dir = temp_dir("execcount");
    let mut server = Server::start(BIN, &[]);
    for (name, count, valid) in [
        ("null", "null", true),
        ("integer", "3", true),
        ("u64_max", "18446744073709551615", true),
        ("float", "3.0", false),
        ("negative", "-1", false),
        ("beyond_u64", "18446744073709551616", false),
        ("string", "\"3\"", false),
    ] {
        let path = dir.join(format!("{name}.ipynb"));
        std::fs::write(&path, notebook_with_count(count)).must();
        let (err, text, sc) =
            server.call("notebook_check", json!({"path": path, "format": "json"}));
        assert!(!err, "{text}");
        let codes: Vec<&str> = sc["findings"]
            .as_array()
            .must()
            .iter()
            .map(|finding| finding["code"].as_str().must())
            .collect();
        if valid {
            assert!(codes.is_empty(), "{name}: {codes:?}");
        } else {
            assert!(codes.contains(&"execution-count"), "{name}: {codes:?}");
        }
    }

    // The EC-4 scenario: a beyond-u64 count survives an edit re-spelled as
    // a float, and the check reports the file as what it now is.
    let path = dir.join("edited.ipynb");
    std::fs::write(&path, notebook_with_count("18446744073709551616")).must();
    let (err, text, _) = server.call("notebook_read", json!({"path": path}));
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let (err, text, _) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "x = 1",
               "new_string": "x = 2", "revision": revision}),
    );
    assert!(!err, "{text}");
    let raw = std::fs::read_to_string(&path).must();
    assert!(
        !raw.contains("18446744073709551616"),
        "the integer literal is gone after the write: {raw}"
    );
    let (err, _, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err);
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(codes.contains(&"execution-count"), "{codes:?}");
}

/// Introducing markdown into a marimo notebook that lacks a `mo` definition
/// scaffolds `import marimo as mo` and warns — the cell_insert/cell_set_type
/// twin of the create/convert scaffold (without it the file NameErrors at
/// runtime under real marimo).
#[test]
fn markdown_mutations_scaffold_mo_in_marimo() {
    let dir = temp_dir("mo-scaffold");
    let mut server = Server::start(BIN, &[]);

    let path = dir.join("app.py");
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "x = 1\n"}], "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();

    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "revision": revision, "cell_type": "markdown",
               "source": "# Title\n", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("import marimo as mo"),
        "{sc}"
    );
    let content = std::fs::read_to_string(&path).must();
    assert!(content.contains("import marimo as mo"), "{content}");

    // A second markdown insert must NOT scaffold again.
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "revision": revision, "cell_type": "markdown",
               "source": "## More\n", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(sc["warning"].is_null(), "{sc}");

    // cell_set_type to markdown scaffolds the same way.
    let path2 = dir.join("app2.py");
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path2, "cells": [{"cell_type": "code", "source": "y = 2\n"}], "format": "json"}),
    );
    assert!(!err, "{text}");
    let revision = sc["revision"].as_str().must().to_string();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path2, "revision": revision, "cells": [0],
               "cell_type": "markdown", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("import marimo as mo"),
        "{sc}"
    );
}

/// An empty `old_string` with `replace_all` is refused before the write: it
/// used to insert the replacement at every character boundary of the cell.
#[test]
fn cell_edit_rejects_an_empty_old_string() {
    let dir = temp_dir("cell-empty-old");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": path, "cells": [{"cell_type": "code", "source": "ab"}]}),
    );
    assert!(!err, "{text}");
    let revision = revision_of(&text);
    let before = std::fs::read(&path).must();

    let (err, text, sc) = server.call(
        "cell_edit",
        json!({"path": path, "cell": 0, "old_string": "", "new_string": "x",
               "replace_all": true, "revision": revision, "format": "json"}),
    );
    assert!(err, "an empty old_string must be refused: {text}");
    assert_eq!(sc["error"], "invalid_input", "{sc}");
    assert!(text.contains("old_string must not be empty"), "{text}");
    assert_eq!(
        std::fs::read(&path).must(),
        before,
        "the notebook bytes must not change"
    );
}

/// D09: converting a Jupyter cell type must disclose what it drops, and the
/// result must stay schema-valid in both directions. Code to markdown loses
/// outputs and the execution count; markdown to code loses `attachments`
/// (a code cell does not allow that field).
#[test]
fn type_conversion_discloses_dropped_fields_and_stays_schema_valid() {
    let dir = temp_dir("type-drops");
    let path = dir.join("nb.ipynb");
    std::fs::write(
        &path,
        serde_json::to_string(&json!({
            "cells": [
                {
                    "cell_type": "code", "execution_count": 2, "id": "a", "metadata": {},
                    "outputs": [{"output_type": "stream", "name": "stdout", "text": ["hi\n"]}],
                    "source": ["x = 1\n"]
                },
                {
                    "cell_type": "markdown", "id": "b", "metadata": {},
                    "attachments": {"image.png": {"image/png": "AAAA"}},
                    "source": ["# title\n"]
                }
            ],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5
        }))
        .must(),
    )
    .must();
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("notebook_read", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // Code -> markdown: outputs and execution count are dropped and reported.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [0], "cell_type": "markdown",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["outputs_dropped"], 1, "{sc}");
    assert_eq!(sc["updated"][0]["execution_count_dropped"], true, "{sc}");
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("dropped 1 stored output"),
        "{sc}"
    );
    assert!(
        sc["warning"]
            .as_str()
            .must()
            .contains("dropped the execution count"),
        "{sc}"
    );
    revision = sc["revision"].as_str().must().to_string();

    // Markdown -> code without the opt-in: refused, nothing written.
    let before_refusal = std::fs::read_to_string(&path).must();
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "cell_type": "code",
               "revision": revision, "format": "json"}),
    );
    assert!(err, "a conversion that would drop attachments must refuse");
    assert!(text.contains("drop_attachments"), "{text}");
    assert_eq!(std::fs::read_to_string(&path).must(), before_refusal);

    // With the explicit opt-in: attachments are dropped and reported.
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "cell_type": "code",
               "drop_attachments": true, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["attachments_dropped"], 1, "{sc}");
    assert!(
        sc["warning"].as_str().must().contains("attachments"),
        "{sc}"
    );

    // Both conversions leave a notebook the checker accepts: no
    // unexpected-field finding from a leftover outputs/attachments object.
    let (err, text, sc) = server.call("notebook_check", json!({"path": path, "format": "json"}));
    assert!(!err, "{text}");
    let codes: Vec<&str> = sc["findings"]
        .as_array()
        .must()
        .iter()
        .map(|finding| finding["code"].as_str().must())
        .collect();
    assert!(!codes.contains(&"unexpected-field"), "{codes:?}");
    assert!(!codes.contains(&"execution-count"), "{codes:?}");
}
