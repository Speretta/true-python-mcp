//! Refused cell and metadata shapes leave the file untouched.

use serde_json::json;
use tpmcp_test_support::{Must, Server, temp_dir};

use super::{BIN, read_revision, write_notebook};

#[test]
fn stringified_cells_and_metadata_refuse_wrong_shapes_without_writing() {
    let dir = temp_dir("input-shapes-refused");
    let path = dir.join("nb.ipynb");
    write_notebook(&path);
    let mut server = Server::start(BIN, &[]);
    let revision = read_revision(&mut server, &path);
    let before = std::fs::read_to_string(&path).must();

    // The decoded value, not the string form, decides the shape.
    for argument in [
        // A string that is not JSON is one bare name for `cells` (the
        // one-or-many rule), so it is refused later as an unknown name, not
        // as a shape.
        json!("{}"),
        json!("[0.5]"),
        json!("[true]"),
        json!("[null]"),
        json!({"index": 0}),
        json!([0.5]),
        json!([true]),
        json!([null]),
        json!(true),
        json!(null),
    ] {
        let (err, text, _) = server.call(
            "cell_move",
            json!({"path": path, "cells": argument, "to": 0, "revision": revision}),
        );
        assert!(err, "cells={argument} must be refused: {text}");
        assert!(text.contains("`cells` must be"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }

    for argument in [
        json!("[1]"),
        json!("[]"),
        json!([]),
        json!(1.5),
        json!(true),
        json!("{bad"),
    ] {
        let (err, text, _) = server.call(
            "cell_update",
            json!({"path": path, "cells": [0], "metadata": argument, "revision": revision}),
        );
        assert!(err, "metadata={argument} must be refused: {text}");
        assert!(text.contains("`metadata` must be a JSON object"), "{text}");
        assert!(text.contains("example:"), "{text}");
        assert_eq!(std::fs::read_to_string(&path).must(), before);
    }
}
