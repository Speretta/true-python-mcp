//! The advertised schemas match the runtime input forms.

use serde_json::json;
use tpmcp_test_support::{Must, Server};

use super::BIN;

#[test]
fn schemas_advertise_the_string_forms_and_keep_the_restore_entry_strict() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let find = |name: &str| {
        tools["tools"]
            .as_array()
            .must()
            .iter()
            .find(|tool| tool["name"] == name)
            .must()
            .clone()
    };

    for (tool, field) in [
        ("cell_insert", "cells"),
        ("cell_delete", "cells"),
        ("cell_move", "cells"),
        ("cell_update", "cells"),
        ("notebook_create", "cells"),
        ("ruff_format", "cells"),
    ] {
        let properties = &find(tool)["inputSchema"]["properties"][field];
        let branches = properties["anyOf"].as_array().must();
        assert!(
            branches
                .iter()
                .any(|branch| branch["type"] == "array" && branch.get("items").is_some()),
            "{tool}.{field} advertises the array form: {properties}"
        );
        assert!(
            branches.iter().any(|branch| branch["type"] == "string"),
            "{tool}.{field} advertises the string form: {properties}"
        );
        assert!(
            branches
                .iter()
                .any(|branch| branch.get("$ref").is_some() || branch.get("properties").is_some()),
            "{tool}.{field} advertises the single-item form: {properties}"
        );
    }
    assert_eq!(
        find("cell_update")["inputSchema"]["properties"]["metadata"]["type"],
        json!(["object", "string", "null"])
    );
    assert_eq!(
        find("cell_update")["inputSchema"]["properties"]["metadata"]["default"],
        json!(null)
    );

    let restore = find("cell_restore");
    let cell = &restore["inputSchema"]["properties"]["cell"];
    let alternatives = cell["anyOf"].as_array().must();
    assert!(
        alternatives.iter().any(|schema| schema["type"] == "string"),
        "the string form is advertised: {cell}"
    );
    let reference = alternatives
        .iter()
        .find_map(|schema| schema["$ref"].as_str())
        .must();
    let definition = reference.rsplit('/').next().must();
    let entry = &restore["inputSchema"]["$defs"][definition];
    assert_eq!(entry["additionalProperties"], false, "{entry}");
    assert_eq!(
        entry["properties"].as_object().must().len(),
        4,
        "exactly the cell_delete entry fields: {entry}"
    );
    for name in ["index", "cell_type", "source", "extra"] {
        assert!(
            entry["properties"].get(name).is_some(),
            "missing {name}: {entry}"
        );
    }
    let envelope = alternatives
        .iter()
        .find(|schema| schema["required"] == json!(["deleted"]))
        .must();
    assert_eq!(
        envelope["properties"]["deleted"]["maxItems"], 1,
        "the envelope advertises exactly one entry: {envelope}"
    );
}

/// A single object in a one-or-many field is validated against the item
/// schema; the compact union alone would accept a missing entry body.
#[test]
fn one_or_many_single_objects_keep_their_item_schema() {
    let mut server = Server::start(BIN, &[]);
    let tools = server.tools();
    let find = |name: &str| {
        tools["tools"]
            .as_array()
            .must()
            .iter()
            .find(|tool| tool["name"] == name)
            .must()
            .clone()
    };

    for (tool, field, required) in [
        (
            "cell_edit",
            "edits",
            vec!["cell", "old_string", "new_string"],
        ),
        ("cell_insert", "cells", vec!["cell_type"]),
        ("notebook_create", "cells", vec!["cell_type"]),
    ] {
        let schema = &find(tool)["inputSchema"];
        let branches = schema["properties"][field]["anyOf"].as_array().must();
        let reference = branches
            .iter()
            .find_map(|branch| branch["$ref"].as_str())
            .must();
        let definition = reference.rsplit('/').next().must();
        let item = &schema["$defs"][definition];
        assert_eq!(item["additionalProperties"], false, "{tool}: {item}");
        let item_required = item["required"].as_array().must();
        for name in required {
            assert!(
                item_required.contains(&json!(name)),
                "{tool}.{field} single item requires {name}: {item}"
            );
        }
    }

    let updates = &find("cell_set_source")["inputSchema"]["properties"]["updates"];
    let branches = updates["anyOf"].as_array().must();
    let item = branches
        .iter()
        .find(|branch| branch.get("oneOf").is_some())
        .must();
    assert_eq!(item["additionalProperties"], false, "{item}");
    assert!(
        item["required"].as_array().must().contains(&json!("cell")),
        "{item}"
    );
    let choices = item["oneOf"].as_array().must();
    assert_eq!(choices.len(), 2, "{item}");
    for field in ["source", "source_file"] {
        let choice = choices
            .iter()
            .find(|choice| choice["required"] == json!([field]))
            .must();
        assert_eq!(choice["properties"][field]["type"], "string", "{choice}");
        assert!(
            choice.get("not").is_none(),
            "the choice is string-based, not presence-only: {choice}"
        );
    }
    // The array branch carries the same entry rule.
    let array = branches
        .iter()
        .find(|branch| branch["type"] == "array")
        .must();
    assert_eq!(array["items"]["oneOf"], item["oneOf"], "{array}");
    assert_eq!(array["items"]["additionalProperties"], false, "{array}");
    assert!(
        item["properties"]["source"]["description"]
            .as_str()
            .must()
            .contains("exactly one"),
        "{item}"
    );
    assert!(
        item["properties"]["source_file"]["description"]
            .as_str()
            .must()
            .contains("exactly one"),
        "{item}"
    );
}
