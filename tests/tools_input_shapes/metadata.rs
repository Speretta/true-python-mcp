//! Metadata object-or-string and the opt-in null-as-absent rule.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, raw_cell, read_revision, write_notebook};

#[test]
fn metadata_accepts_a_json_string_and_keeps_the_previous_value() {
    let dir = temp_dir("input-shapes-metadata-accepted");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);

    let metadata = json!({"tags": ["a"], "collapsed": false}).to_string();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": metadata,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["updated"][0]["previous_metadata"],
        json!({"tags": ["target"]}),
        "{sc}"
    );
    assert_eq!(
        raw_cell(&path, 1)["metadata"],
        json!({"tags": ["a"], "collapsed": false}),
        "the string decoded to the same object"
    );
}

#[test]
fn metadata_null_is_absent_and_the_schema_says_so() {
    let dir = temp_dir("input-shapes-metadata-null");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);

    // Explicit null is a second spelling of omission, matching the schema's
    // `default: null` and its `null` type. With another property it changes
    // nothing except that property, exactly like omission.
    let revision = read_revision(&mut server, &path);
    let before_metadata = raw_cell(&path, 1)["metadata"].clone();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "clear_outputs": true, "metadata": null,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"][0]["outputs_cleared"], true, "{sc}");
    assert!(
        sc["updated"][0].get("previous_metadata").is_none(),
        "null must not replace metadata: {sc}"
    );
    assert_eq!(
        raw_cell(&path, 1)["metadata"],
        before_metadata,
        "null left metadata unchanged"
    );
    assert_eq!(raw_cell(&path, 1)["outputs"], json!([]));

    // Null alone is the same as omission: no property was supplied. Both
    // fail with the semantic "provide at least one" message, not a type
    // error.
    let revision = read_revision(&mut server, &path);
    for args in [
        json!({"path": path, "cells": [1], "metadata": null, "revision": revision}),
        json!({"path": path, "cells": [1], "revision": revision}),
    ] {
        let (err, text, _) = server.call("cell_update", args);
        assert!(err, "{text}");
        assert!(
            text.contains("provide at least one of cell_type, metadata, clear_outputs, name"),
            "{text}"
        );
    }

    // The expected object form still replaces metadata.
    let revision = read_revision(&mut server, &path);
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": {"tags": ["object"]},
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(
        sc["updated"][0]["previous_metadata"], before_metadata,
        "{sc}"
    );
    assert_eq!(raw_cell(&path, 1)["metadata"], json!({"tags": ["object"]}));

    // The JSON-string form still replaces metadata.
    let revision = read_revision(&mut server, &path);
    let (err, text, _) = server.call(
        "cell_update",
        json!({"path": path, "cells": [1], "metadata": "{\"tags\": [\"string\"]}",
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(raw_cell(&path, 1)["metadata"], json!({"tags": ["string"]}));

    // Invalid values are refused, including a string that only spells null.
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read_to_string(&path).must();
    for argument in [
        json!("[1]"),
        json!("[]"),
        json!([]),
        json!(1.5),
        json!(true),
        json!("null"),
        json!("{bad"),
    ] {
        let (err, text, _) = server.call(
            "cell_update",
            json!({"path": path, "cells": [1], "metadata": argument, "revision": revision}),
        );
        assert!(err, "metadata={argument} must be refused: {text}");
        assert!(text.contains("`metadata` must be a JSON object"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }

    // The advertised schema and the runtime agree on all five forms.
    let tools = server.tools();
    let metadata = &tools["tools"]
        .as_array()
        .must()
        .iter()
        .find(|tool| tool["name"] == "cell_update")
        .must()["inputSchema"]["properties"]["metadata"];
    assert_eq!(
        metadata["type"],
        json!(["object", "string", "null"]),
        "the null form is advertised: {metadata}"
    );
    assert_eq!(
        metadata["default"],
        json!(null),
        "the default is the accepted null form: {metadata}"
    );
    assert_eq!(metadata["additionalProperties"], true, "{metadata}");
}
