//! Guards the walkthroughs against stale tool names, argument shapes and
//! summaries. The examples claim to be captured conversations, so a removed
//! name or an answer the current binary no longer produces is a broken
//! instruction for a reader who follows it.

use tpmcp_test_support::Must;

use std::path::PathBuf;

use serde_json::Value;

/// Names that no longer exist as tools: their operations live in
/// `cell_update` now.
const REMOVED: [&str; 3] = ["cell_set_type", "cell_clear_outputs", "cell_set_metadata"];

/// Every `examples/*.md` file, with its path and contents.
fn example_files() -> Vec<(PathBuf, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&dir).must() {
        let path = entry.must().path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("md") {
            // Windows checkouts may carry CRLF; the fenced-block parser below
            // looks for LF, so normalize before parsing.
            let text = std::fs::read_to_string(&path)
                .must()
                .replace("\r\n", "\n");
            files.push((path, text));
        }
    }
    assert!(
        files.len() >= 12,
        "expected the example markdown files, found {}",
        files.len()
    );
    files
}

/// The JSON blocks fenced with four backticks. Call requests and captured
/// structured answers use that fence; the prose and diffs do not.
fn json_blocks(text: &str) -> Vec<&str> {
    const FENCE: &str = "````json\n";
    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find(FENCE) {
        let start = open + FENCE.len();
        let Some(close) = rest[start..].find("\n````") else {
            break;
        };
        blocks.push(&rest[start..start + close]);
        rest = &rest[start + close..];
    }
    blocks
}

/// Yield every tool-call object (`{"name": ..., "arguments": ...}`).
fn tool_calls(text: &str) -> Vec<(String, Value)> {
    let mut calls = Vec::new();
    for block in json_blocks(text) {
        let Ok(value) = serde_json::from_str::<Value>(block) else {
            continue;
        };
        let Some(name) = value.get("name").and_then(Value::as_str) else {
            continue;
        };
        let arguments = value.get("arguments").cloned().unwrap_or(Value::Null);
        calls.push((name.to_string(), arguments));
    }
    calls
}

#[test]
fn examples_do_not_reference_removed_tool_names() {
    for (path, text) in example_files() {
        for name in REMOVED {
            assert!(
                !text.contains(name),
                "{} still names the removed tool {name}; use cell_update",
                path.display()
            );
        }
    }
}

/// `cell_delete` takes the `cells` array since 0.3.2. A stale `cell` field is
/// rejected by the schema (`missing field 'cells'`).
#[test]
fn cell_delete_examples_use_the_cells_array() {
    let mut seen = 0;
    for (path, text) in example_files() {
        for (name, arguments) in tool_calls(&text) {
            if name != "cell_delete" {
                continue;
            }
            seen += 1;
            assert!(
                arguments.get("cells").is_some_and(Value::is_array),
                "{}: cell_delete must send a `cells` array, got {arguments}",
                path.display()
            );
            assert!(
                arguments.get("cell").is_none(),
                "{}: cell_delete still sends the removed `cell` field",
                path.display()
            );
        }
    }
    assert!(
        seen >= 2,
        "expected the cell_delete walkthroughs, saw {seen}"
    );
}

/// No example may use `cell` where the schema requires `cells`: a
/// `cell_update` with a type or metadata needs the array, and a delete never
/// takes `cell`.
#[test]
fn no_example_uses_the_old_cell_field() {
    for (path, text) in example_files() {
        for (name, arguments) in tool_calls(&text) {
            match name.as_str() {
                "cell_delete" => assert!(
                    arguments.get("cell").is_none(),
                    "{}: cell_delete still sends `cell`",
                    path.display()
                ),
                "cell_update" => {
                    assert!(
                        arguments.get("cell").is_none(),
                        "{}: cell_update still sends `cell`; use `cells`",
                        path.display()
                    );
                    if arguments.get("cell_type").is_some() || arguments.get("metadata").is_some() {
                        assert!(
                            arguments.get("cells").is_some(),
                            "{}: cell_update with a type or metadata needs `cells`, got {arguments}",
                            path.display()
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

/// The query view moved to `notebook_search` in 0.3.2; `notebook_read` no
/// longer accepts `query`.
#[test]
fn notebook_read_examples_do_not_use_query() {
    for (path, text) in example_files() {
        for (name, arguments) in tool_calls(&text) {
            if name == "notebook_read" {
                assert!(
                    arguments.get("query").is_none(),
                    "{}: notebook_read still sends `query`; use notebook_search",
                    path.display()
                );
            }
        }
    }
}

/// The mutation summaries gained a `(0-based)` suffix, and the old
/// tool-specific summaries are gone (`deleted code cell N`, `cleared outputs
/// of N code cells`, `cell N is now markdown`, ...).
#[test]
fn examples_do_not_carry_stale_mutation_summaries() {
    const OLD_PREFIXES: [&str; 7] = [
        "deleted code cell ",
        "deleted markdown cell ",
        "deleted raw cell ",
        "inserted code cell ",
        "inserted markdown cell ",
        "inserted raw cell ",
        "cleared outputs of ",
    ];
    for (path, text) in example_files() {
        for line in text.lines() {
            let line = line.trim_start();
            for prefix in OLD_PREFIXES {
                assert!(
                    !line.starts_with(prefix),
                    "{}: stale summary `{line}` (old prefix `{prefix}`)",
                    path.display()
                );
            }
            assert!(
                !line.starts_with("replaced metadata of cell "),
                "{}: stale summary `{line}`; use `updated N cell(s)`",
                path.display()
            );
            assert!(
                !(line.starts_with("cell ") && line.contains(" is now markdown")),
                "{}: stale summary `{line}`; use `updated N cell(s)`",
                path.display()
            );
            if line.starts_with("edited cell ")
                || line.starts_with("updated source of cell ")
                || line.starts_with("moved cell ")
            {
                assert!(
                    line.contains("(0-based)"),
                    "{}: summary `{line}` is missing (0-based)",
                    path.display()
                );
            }
        }
    }
}
