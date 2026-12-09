//! The advertised tool contract: descriptions keep the canonical examples for
//! addressing and cell type, carry the markdown, revision and shell rules
//! once, and stay non-empty and free of internal narration. Sizes are
//! measured, not gated.

use tpmcp_test_support::{Must, Server};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

/// The exact rule from the product contract, shared by the server
/// instructions and the two markdown-writing cell tools.
const MARKDOWN_RULE: &str = "Markdown cells take raw Markdown text: choose the markdown cell \
type and pass the text. Do not write `mo.md(...)`; tpmcp adds the wrapper. For a computed \
value, use a code cell whose source is `mo.md(f\"...\")`.";

const REVISION_RULE: &str = "Use the revision returned by the last mutation. cell_edit may apply a single edit onto a \
     newer revision when the cell is addressed by id or name and old_string still matches; \
     cell_set_source and every other mutation need the current revision, and the batch forms \
     (cell_edit.edits, cell_set_source.updates) never rebase.";

const ON_ERROR_RULE: &str = "Batch on_error decides what a failed entry writes: cell_edit atomic \
     stops at the first failure; cell_set_source atomic validates every entry; both write \
     nothing in atomic. prefix writes the entries before the failure; continue writes every \
     valid entry; dry_run=true writes nothing. Defaults: edits continue, updates atomic.";

const SHELL_RULE: &str = "In tpmcp + shell, shell `mv` is allowed; structured notebook and JSON \
edits should use tpmcp.";

const WHOLE_RANGE_RULE: &str = "A range that covers the entire cell body is a whole-cell \
replacement; a partial range is a literal patch.";

#[test]
fn descriptions_keep_the_canonical_examples_and_rules() {
    let mut server = Server::start(BIN, &[]);
    let descriptions = server.tool_descriptions();

    // Addressing: one canonical index, one id, and the numeric-string
    // fallback. Only the tools that take a CellRef advertise id/name
    // addressing; cell_insert takes an integer insertion position.
    let tools = server.tools();
    let schema = serde_json::to_string(&tools).must();
    assert!(schema.contains("\\\"2\\\""), "index fallback: {schema}");
    assert!(
        schema.contains("d07cd600"),
        "canonical Jupyter id example: {schema}"
    );
    assert!(
        schema.contains("0-based index"),
        "index addressing: {schema}"
    );
    assert!(
        schema.contains("no id or name matches"),
        "numeric-string fallback: {schema}"
    );
    for name in [
        "cell_delete",
        "cell_duplicate",
        "cell_edit",
        "cell_move",
        "cell_set_source",
        "cell_update",
    ] {
        let description = &descriptions[name];
        assert!(
            description.contains("Jupyter id") && description.contains("marimo name"),
            "{name} must advertise the id/name addressing it supports: {description}"
        );
        assert!(
            description.contains("\"2\" falls back to an index"),
            "{name} must advertise the numeric-string fallback: {description}"
        );
        assert!(
            description.contains("0-based"),
            "{name} must state the index base: {description}"
        );
    }
    let insert = &descriptions["cell_insert"];
    assert!(
        insert.contains("Jupyter cell id") && insert.contains("marimo uses `name`"),
        "cell_insert advertises id assignment and the marimo rule: {insert}"
    );
    assert!(
        insert.contains("0-based insertion position")
            && insert.contains("cell references are not accepted here"),
        "cell_insert takes an integer position, not a CellRef: {insert}"
    );
    let insert_schema = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_insert")
        .must();
    assert!(
        insert_schema["inputSchema"]["properties"]
            .get("cell")
            .is_none(),
        "cell_insert has no cell reference property: {insert_schema}"
    );
    assert!(
        insert_schema["inputSchema"]["properties"]
            .get("id")
            .is_some(),
        "cell_insert advertises its id assignment: {insert_schema}"
    );
    let index_schema =
        serde_json::to_string(&insert_schema["inputSchema"]["properties"]["index"]).must();
    assert!(
        index_schema.contains("integer")
            && index_schema.contains("string")
            && index_schema.contains("^[0-9]+$"),
        "cell_insert index must advertise an integer or a decimal string: {index_schema}"
    );
    // The move destination and the read window use the same rule; `to` is
    // signed, so its string pattern admits a leading minus.
    let move_schema = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_move")
        .must();
    let to_schema = serde_json::to_string(&move_schema["inputSchema"]["properties"]["to"]).must();
    assert!(
        to_schema.contains("integer")
            && to_schema.contains("string")
            && to_schema.contains("^-?[0-9]+$"),
        "cell_move to must advertise an integer or a decimal string: {to_schema}"
    );
    let read_schema = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "notebook_read")
        .must();
    for field in ["start", "limit", "output_limit"] {
        let field_schema =
            serde_json::to_string(&read_schema["inputSchema"]["properties"][field]).must();
        assert!(
            field_schema.contains("integer")
                && field_schema.contains("string")
                && field_schema.contains("^[0-9]+$"),
            "notebook_read {field} must advertise an integer or a decimal string: {field_schema}"
        );
    }
    assert_eq!(
        read_schema["inputSchema"]["additionalProperties"], false,
        "notebook_read rejects fields it does not declare: {read_schema}"
    );
    // The format enum advertises the markdown, md and json spellings.
    let format_schema =
        serde_json::to_string(&read_schema["inputSchema"]["properties"]["format"]).must();
    for spelling in ["markdown", "md", "json"] {
        assert!(
            format_schema.contains(&format!("\"{spelling}\"")),
            "notebook_read format advertises {spelling}: {format_schema}"
        );
    }

    // Cell type: markdown is raw text, computed values are code cells with an
    // f-string wrapper.
    assert!(insert.contains(MARKDOWN_RULE), "{insert}");
    assert!(
        insert.contains("\"cell_type\": \"markdown\", \"source\": \"# Title\""),
        "{insert}"
    );
    let set_source = &descriptions["cell_set_source"];
    assert!(set_source.contains(MARKDOWN_RULE), "{set_source}");
    assert!(set_source.contains(WHOLE_RANGE_RULE), "{set_source}");

    // The revision rule lives in the instructions, not in every description.
    let instructions = server.instructions();
    assert!(instructions.contains(REVISION_RULE), "{instructions}");
    assert!(instructions.contains(ON_ERROR_RULE), "{instructions}");
    assert!(instructions.contains(MARKDOWN_RULE), "{instructions}");
    assert!(instructions.contains(SHELL_RULE), "{instructions}");
    assert!(instructions.contains(WHOLE_RANGE_RULE), "{instructions}");

    // Every mutating description names its return contract.
    for name in [
        "cell_delete",
        "cell_duplicate",
        "cell_edit",
        "cell_insert",
        "cell_move",
        "cell_restore",
        "cell_set_source",
        "cell_update",
        "notebook_convert",
        "notebook_create",
        "ruff_check",
        "ruff_format",
        "ty_check",
    ] {
        let description = &descriptions[name];
        assert!(
            description.contains("revision"),
            "{name} omits the revision contract: {description}"
        );
    }

    let update = &descriptions["cell_update"];
    assert!(
        update.contains("drop_attachments=true"),
        "cell_update must keep the attachment refusal: {update}"
    );
    assert!(update.contains("attachments"), "{update}");

    // Canonical call examples for the tools whose addressing or cell type is
    // ambiguous.
    for (name, example) in [
        ("cell_delete", "{\"cells\": [2]}"),
        ("cell_duplicate", "{\"cell\": 2}"),
        ("cell_edit", "{\"cell\": 2"),
        ("cell_insert", "{\"index\": 2"),
        ("cell_move", "{\"from\": 2, \"to\": 0}"),
        ("cell_restore", "{\"cell\": <one deleted entry>"),
        ("cell_set_source", "{\"cell\": 2"),
        ("cell_update", "{\"cells\": [2]"),
        ("py_docs", "{\"symbol\": \"json.dumps\"}"),
        ("py_module_members", "{\"module\": \"json\"}"),
        ("ty_check", "{\"path\": \"app.py\"}"),
    ] {
        let description = &descriptions[name];
        assert!(
            description.contains(example),
            "{name} omits the canonical example {example}: {description}"
        );
    }
}

#[test]
fn descriptions_are_non_empty_and_not_marketing() {
    let mut server = Server::start(BIN, &[]);
    let descriptions = server.tool_descriptions();
    assert_eq!(descriptions.len(), 18);

    let total: usize = descriptions.values().map(String::len).sum();
    let max = descriptions.values().map(String::len).max().unwrap_or(0);
    let tools = server.tools();
    let serialized = serde_json::to_string(&tools).must();
    // Measured, not gated: the surface and description sizes are reported by
    // the verification run; only behavior and schema contracts are assertions.
    eprintln!(
        "default tools/list: {} bytes; descriptions: total {total} bytes, max {max} bytes",
        serialized.len()
    );
    for (name, description) in &descriptions {
        assert!(!description.is_empty(), "{name} has no description");
        // The prompt should not leak into the schema as internal narration.
        assert!(
            !description.contains("This tool is used to"),
            "{name}: marketing prose: {description}"
        );
    }
}

/// The restore payload is strict in both directions: the advertised schema
/// says additionalProperties: false, so a client validates the same shape the
/// runtime enforces and a notebook_read cell object cannot pass.
#[test]
fn cell_restore_payload_schema_is_strict() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let restore = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_restore")
        .must();
    let cell = &restore["inputSchema"]["properties"]["cell"];
    let alternatives = cell["anyOf"].as_array().must();
    let reference = alternatives
        .iter()
        .find_map(|schema| schema["$ref"].as_str())
        .must();
    let definition = reference.rsplit('/').next().must();
    let schema = &restore["inputSchema"]["$defs"][definition];
    assert_eq!(schema["additionalProperties"], false, "{schema}");
    let properties = schema["properties"].as_object().must();
    assert_eq!(
        properties.len(),
        4,
        "exactly the cell_delete entry fields: {schema}"
    );
    for name in ["index", "cell_type", "source", "extra"] {
        assert!(properties.contains_key(name), "missing {name}: {schema}");
    }
}

/// The batch surface: both tools advertise the batch field, the mode and the
/// dry-run flag; every one-or-many field states the single-item rule.
#[test]
fn batch_forms_are_advertised_with_their_defaults() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let find = |name: &str| {
        tools["tools"]
            .as_array()
            .must()
            .iter()
            .find(|tool| tool["name"] == name)
            .must()
    };
    let one_item = "one item or an array; a single item is treated as one element";
    let edit = find("cell_edit");
    let edit_props = &edit["inputSchema"]["properties"];
    for field in ["edits", "on_error", "dry_run"] {
        assert!(
            edit_props.get(field).is_some(),
            "cell_edit lacks {field}: {edit}"
        );
    }
    assert!(
        edit_props["edits"]["description"]
            .as_str()
            .must()
            .contains(one_item),
        "{edit}"
    );
    let edit_modes = serde_json::to_string(&edit_props["on_error"]).must();
    for mode in ["atomic", "prefix", "continue"] {
        assert!(
            edit_modes.contains(mode),
            "cell_edit on_error lacks {mode}: {edit_modes}"
        );
    }
    assert!(
        !edit_modes.contains("dry_run"),
        "dry_run is the boolean, not an on_error value: {edit_modes}"
    );
    let edit_description = &descriptions_named(&tools, "cell_edit");
    assert!(
        edit_description.contains("default continue"),
        "{edit_description}"
    );

    let set = find("cell_set_source");
    let set_props = &set["inputSchema"]["properties"];
    for field in ["updates", "on_error", "dry_run"] {
        assert!(
            set_props.get(field).is_some(),
            "cell_set_source lacks {field}: {set}"
        );
    }
    assert!(
        set_props["updates"]["description"]
            .as_str()
            .must()
            .contains(one_item),
        "{set}"
    );
    let set_description = &descriptions_named(&tools, "cell_set_source");
    assert!(
        set_description.contains("default atomic"),
        "{set_description}"
    );

    for name in ["cell_delete", "cell_insert", "cell_move", "cell_update"] {
        let cells = &find(name)["inputSchema"]["properties"]["cells"];
        assert!(
            cells["description"].as_str().must().contains(one_item),
            "{name} cells must state the one-item rule: {cells}"
        );
    }
}

fn descriptions_named(tools: &serde_json::Value, name: &str) -> String {
    tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == name)
        .must()["description"]
        .as_str()
        .must()
        .to_string()
}

#[test]
fn file_tools_list_has_the_expected_count() {
    let mut server = Server::start(BIN, &["--file-tools"]);
    let tools = server.tools();
    let count = tools["tools"].as_array().must().len();
    assert_eq!(count, 24, "18 default tools plus 6 file tools");
    let serialized = serde_json::to_string(&tools).must();
    // Measured, not gated.
    eprintln!("file tools/list: {} bytes", serialized.len());
}

#[test]
fn file_move_description_keeps_the_transfer_contract() {
    let mut server = Server::start(BIN, &["--file-tools"]);
    let descriptions = server.tool_descriptions();
    let description = &descriptions["file_move"];
    assert!(description.contains("source"), "{description}");
    assert!(description.contains("dest"), "{description}");
    assert!(description.contains("revision"), "{description}");
    assert!(
        description.contains("{\"source\": \"a.py\", \"dest\": \"b.py\"}"),
        "{description}"
    );
    let copy = &descriptions["file_copy"];
    assert!(copy.contains("across volumes"), "cross-volume note: {copy}");
}

/// The `cell_delete` predicate parameters describe themselves in the
/// generated schema, and the server instructions point at the predicate path
/// and its post-delete verification.
#[test]
fn cell_delete_schema_describes_the_source_predicate() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let delete = tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_delete")
        .must();
    let properties = &delete["inputSchema"]["properties"];
    let source = properties["source_contains"]["description"].as_str().must();
    assert!(source.contains("FULL-source substring"), "{source}");
    assert!(source.contains("Markdown and strings included"), "{source}");
    assert!(source.contains("deletes every matching cell"), "{source}");
    assert!(source.contains("not exact equality"), "{source}");
    assert!(source.contains("Mutually exclusive with cells"), "{source}");
    assert!(source.contains("dry_run=true"), "{source}");
    let confirm = properties["confirm"]["description"].as_str().must();
    assert!(confirm.contains("confirm=true"), "{confirm}");
    assert!(confirm.contains("source_contains"), "{confirm}");

    let instructions = server.instructions();
    assert!(
        instructions.contains("first source line only"),
        "{instructions}"
    );
    assert!(
        instructions.contains("cell_delete(source_contains"),
        "{instructions}"
    );
    assert!(instructions.contains("0 matches"), "{instructions}");
}
