//! Cell arrays accepted as JSON text across every tool that takes `cells`.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::BIN;

#[test]
fn cells_accept_a_json_string_in_every_array_field() {
    let dir = temp_dir("input-shapes-cells-accepted");
    let path = dir.join("nb.ipynb");
    let mut server = Server::start(BIN, &[]);

    // notebook_create: the whole initial array as JSON text.
    let created = json!([
        {"cell_type": "code", "source": "a = 1\n"},
        {"cell_type": "code", "source": "b = 2\n"}
    ])
    .to_string();
    let (err, text, sc) = server.call(
        "notebook_create",
        json!({"path": path, "cells": created, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cell_count"], 2, "{sc}");
    let mut revision = sc["revision"].as_str().must().to_string();

    // cell_insert: a batch array as JSON text.
    let batch = json!([{"cell_type": "code", "source": "c = 3\n"}]).to_string();
    let (err, text, sc) = server.call(
        "cell_insert",
        json!({"path": path, "cells": batch, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["inserted"].as_array().must().len(), 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_move: a block of references as JSON text. After the two-cell
    // block is removed, one cell remains, so destination 1 appends.
    let block = json!([0, 1]).to_string();
    let (err, text, sc) = server.call(
        "cell_move",
        json!({"path": path, "cells": block, "to": 1, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["from"], json!([0, 1]), "{sc}");
    assert_eq!(sc["to"], 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_update: the target array as JSON text.
    let targets = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "cell_update",
        json!({"path": path, "cells": targets, "clear_outputs": true,
               "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["updated"].as_array().must().len(), 1, "{sc}");
    revision = sc["revision"].as_str().must().to_string();

    // cell_delete: the reference array as JSON text.
    let deleted = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "cell_delete",
        json!({"path": path, "cells": deleted, "revision": revision, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["deleted"].as_array().must().len(), 1, "{sc}");

    // ruff_format: the selected-cells array as JSON text.
    let selected = json!([0]).to_string();
    let (err, text, sc) = server.call(
        "ruff_format",
        json!({"path": path, "cells": selected, "check": true, "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["cells"].as_array().must().len(), 1, "{sc}");
}
