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
    ] {
        let properties = &find(tool)["inputSchema"]["properties"][field];
        let alternatives = properties["anyOf"].as_array().must();
        assert!(
            alternatives.iter().any(|schema| schema["type"] == "array"),
            "{tool}.{field} advertises the array form: {properties}"
        );
        assert!(
            alternatives.iter().any(|schema| schema["type"] == "string"),
            "{tool}.{field} advertises the string form: {properties}"
        );
        assert!(
            alternatives
                .iter()
                .any(|schema| schema.get("$ref").is_some()),
            "{tool}.{field} advertises the single-item form: {properties}"
        );
    }
    // These fields keep the array-or-string shape.
    for (tool, field) in [("ruff_format", "cells"), ("notebook_create", "cells")] {
        let properties = &find(tool)["inputSchema"]["properties"];
        assert_eq!(
            properties[field]["type"],
            json!(["array", "string"]),
            "{tool}.{field} advertises both accepted forms"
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
