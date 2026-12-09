//! End-to-end tests that drive the real `tpmcp` binary over the MCP stdio
//! protocol: the create-only `notebook_create` surface. Conversion lives in
//! tests/tools_convert.rs.

use tpmcp_test_support::{Must, Server, ground_truth_python, run_python, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use serde_json::{Value, json};

/// `notebook_format` overrides the format the extension would select: a `.py`
/// path created with `notebook_format: "jupyter"` is written as nbformat JSON,
/// and a `.ipynb` path with `notebook_format: "marimo"` is written as a
/// marimo file.
#[test]
fn notebook_format_overrides_extension() {
    let dir = temp_dir("format-override");
    let mut server = Server::start(BIN, &[]);

    // .py extension, jupyter override -> nbformat JSON on disk.
    let as_py = dir.join("jupyter.py");
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": as_py, "notebook_format": "jupyter",
               "cells": [{"cell_type": "code", "source": "x = 1\n"}], "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 1);
    let raw = std::fs::read_to_string(&as_py).must();
    let parsed: Value = serde_json::from_str(&raw).must();
    assert_eq!(parsed["nbformat"], 4);
    assert_eq!(parsed["cells"][0]["cell_type"], "code");

    // .ipynb extension, marimo override -> a marimo file on disk.
    let as_ipynb = dir.join("marimo.ipynb");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": as_ipynb, "notebook_format": "marimo",
               "cells": [{"cell_type": "code", "source": "y = 2\n"}]}),
    );
    assert!(!err, "{text}");
    let raw = std::fs::read_to_string(&as_ipynb).must();
    assert!(!raw.trim_start().starts_with('{'), "not JSON: {raw}");
    assert!(raw.contains("import marimo"), "{raw}");
    assert!(raw.contains("@app.cell"), "{raw}");
    assert!(raw.contains("app.run()"), "{raw}");
}

/// `dependencies` + `requires_python` emit a PEP 723 `# /// script` block
/// above `import marimo` (marimo's single-line serializer shape), the file
/// still opens as a healthy marimo notebook, and the block is absent from the
/// default scaffold.
#[test]
fn create_with_pep723_header_emits_block() {
    let dir = temp_dir("pep723-create");
    let mut server = Server::start(BIN, &[]);
    let target = dir.join("app.py");
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": target, "format": "json",
               "requires_python": ">=3.12",
               "dependencies": ["marimo", "wigglystuff==0.5.0"],
               "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 1);
    let raw = std::fs::read_to_string(&target).must();
    assert!(
        raw.starts_with(
            "# /// script\n# requires-python = \">=3.12\"\n\
             # dependencies = [\"marimo\", \"wigglystuff==0.5.0\"]\n# ///\n\nimport marimo\n"
        ),
        "PEP 723 header precedes import marimo: {raw}"
    );

    // The header is part of the recognized file, not a parse error.
    let (err, text, read) = server.call("notebook_read", json!({"path": target, "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(read["cell_count"], 1);

    // The default scaffold stays untouched: no block when neither is given.
    let plain = dir.join("plain.py");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": plain, "format": "json",
               "cells": [{"cell_type": "code", "source": "x = 1\n"}]}),
    );
    assert!(!err, "{text}");
    let plain_raw = std::fs::read_to_string(&plain).must();
    assert!(plain_raw.starts_with("import marimo\n"), "{plain_raw}");
    assert!(!plain_raw.contains("# ///"), "{plain_raw}");
}

/// The PEP 723 args are marimo-create-only: Jupyter targets refuse them
/// instead of silently dropping the metadata.
#[test]
fn pep723_args_reject_non_marimo_targets() {
    let dir = temp_dir("pep723-reject");
    let mut server = Server::start(BIN, &[]);

    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": dir.join("nb.ipynb"), "dependencies": ["marimo"]}),
    );
    assert!(err && text.contains("only to marimo"), "{text}");
}

/// The emitted block byte-matches real marimo's own PEP 723 serializer
/// (`tomlkit.dumps` wrapped in `# /// script` markers), parses back to the
/// same manifest, and that manifest equals the real fixture
/// `tutorials/external_dependencies.py`'s, pinning the format against both
/// the installed marimo and a shipped marimo fixture.
#[test]
fn pep723_header_matches_marimos_serializer() {
    let dir = temp_dir("pep723-oracle");
    let mut server = Server::start(BIN, &[]);
    let target = dir.join("app.py");
    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": target, "format": "json",
               "requires_python": ">=3.12",
               "dependencies": ["marimo", "wigglystuff==0.5.0"]}),
    );
    assert!(!err, "{text}");

    let Some(python) = ground_truth_python() else {
        return;
    };
    const CHECK: &str = r#"
import sys, tomlkit
from pathlib import Path
from marimo._environments.script_metadata import loads, wrap_block
path = sys.argv[1]
manifest = loads(open(path).read())
fixture = loads(Path("tests/data/marimo/tutorials/external_dependencies.py").read_text())
assert manifest == fixture, (manifest, fixture)
assert manifest == {"requires-python": ">=3.12", "dependencies": ["marimo", "wigglystuff==0.5.0"]}, manifest
block = wrap_block(tomlkit.dumps(manifest))
text = open(path).read()
assert text.startswith(block + "\n\nimport marimo"), text[:200]
print("ok")
"#;
    let report = run_python(&python, CHECK, &[target.to_str().must()]);
    assert!(report.contains("ok"), "{report}");
}

/// `notebook_create` is create-only: the removed `from_path` field is an
/// unknown argument (the schema still rejects unknown fields), and a `.md`
/// target is refused with a pointer to `notebook_convert`.
#[test]
fn create_rejects_conversion_arguments_and_markdown_targets() {
    let dir = temp_dir("create-only");
    let mut server = Server::start(BIN, &[]);
    let source = dir.join("source.ipynb");
    std::fs::copy("tests/data/nbformat_empty.ipynb", &source).must();

    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": dir.join("out.py"), "from_path": source, "format": "json"}),
    );
    assert!(err, "from_path must be rejected: {text}");
    assert!(text.contains("from_path"), "{text}");
    assert!(!dir.join("out.py").exists(), "nothing was created");

    let (err, text, _) = server.call(
        "notebook_create",
        json!({"path": dir.join("out.md"), "cells": []}),
    );
    assert!(err && text.contains("notebook_convert"), "{text}");
    assert!(!dir.join("out.md").exists(), "no markdown target");

    // The removed conversion arguments are not advertised either.
    let tools = server.tools();
    let create = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "notebook_create")
        .must();
    for field in ["from_path", "source_revision"] {
        assert!(
            create["inputSchema"]["properties"].get(field).is_none(),
            "notebook_create must not advertise {field}: {create}"
        );
    }
}
