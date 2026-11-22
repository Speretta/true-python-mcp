//! The shared JSON-value-or-JSON-string argument rule.
//!
//! Models routinely serialize an array or an object to a string and pass the
//! string (`"cells": "[10, 11]"`, `"metadata": "{\"tags\": [\"a\"]}"`). The
//! old `Vec`/`Map` fields refused that with an opaque serde message and
//! echoed the whole string. This module accepts exactly one extra form: the
//! expected JSON value, or a string containing valid JSON of that value. It
//! does not coerce an invalid value: invalid JSON, a decoded value of the
//! wrong type, floats, booleans, null, and arrays/objects of the wrong shape
//! are refused with the accepted form and one concrete example.
//!
//! The schema wrappers next to the deserializers advertise the same union
//! compactly (`type: ["array", "string"]` / `["object", "string"]`), so a
//! validating client sees the runtime contract.
//!
//! There is deliberately no cross-call repeated-identical-call detector here:
//! rmcp extracts `Parameters` before a tool method runs, so a detector would
//! need a server-global cache and a hook into the generated router. Every
//! refusal instead carries the exact expected shape and one corrected
//! example, which is the corrective path without shared mutable state.

use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::Error as _;
use serde_json::{Map, Value};

/// The longest excerpt of a refused value echoed in a message. A model that
/// sends a 3 KB string should not pay ~700 tokens to learn it was the wrong
/// shape; the first 120 characters identify the value.
const MAX_ECHO_CHARS: usize = 120;

/// A field whose accepted JSON shape is one specific container (array or
/// object). Implemented next to each container type so the message can name
/// the element shape and give a real example.
pub(crate) trait JsonShape: Sized {
    /// The argument name used in the refusal, e.g. `cells`.
    const FIELD: &'static str;
    /// The accepted shape, without the string form.
    const EXPECTED: &'static str;
    /// One concrete accepted JSON value, e.g. `[2]`.
    const EXAMPLE: &'static str;
    /// Validate a JSON value of the expected container shape. The error is a
    /// detail phrase; the caller prefixes the field, the accepted shape and
    /// the example.
    fn parse(value: Value) -> Result<Self, String>;
}

/// A short, escaped excerpt of a refused JSON value.
pub(crate) fn excerpt(value: &Value) -> String {
    let text = value.to_string();
    let count = text.chars().count();
    if count <= MAX_ECHO_CHARS {
        return text;
    }
    let head: String = text.chars().take(MAX_ECHO_CHARS).collect();
    format!("{head}... ({} chars omitted)", count - MAX_ECHO_CHARS)
}

/// The shared refusal prefix: the exact accepted form and one corrected
/// example, so a repeated identical call carries the fix instead of only
/// serde's type name.
fn accepted<T: JsonShape>() -> String {
    format!(
        "`{}` must be {} or a string containing that JSON value; example: {}",
        T::FIELD,
        T::EXPECTED,
        T::EXAMPLE
    )
}

/// Parse the value or a string containing it. Exactly one decoding step:
/// a double-encoded string is still a wrong shape and is refused.
fn decode<T: JsonShape>(value: Value) -> Result<T, String> {
    match value {
        Value::String(text) => {
            let parsed: Value = serde_json::from_str(&text).map_err(|error| {
                format!(
                    "{}; the string is not valid JSON ({error})",
                    accepted::<T>()
                )
            })?;
            T::parse(parsed).map_err(|detail| {
                format!(
                    "{}; the string decoded to a value that is not accepted: {detail}",
                    accepted::<T>()
                )
            })
        }
        Value::Null => Err(format!(
            "{}; got null, which is not accepted (omit an optional field to use its default)",
            accepted::<T>()
        )),
        value => T::parse(value).map_err(|detail| format!("{}; {detail}", accepted::<T>())),
    }
}

/// Deserializer for a required array/object field: the expected JSON value or
/// a string containing it. Only the unit tests here exercise the required
/// form; live tools use the optional form below.
#[cfg(test)]
pub(crate) fn deserialize_json_or_string<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: JsonShape,
{
    decode::<T>(Value::deserialize(deserializer)?).map_err(D::Error::custom)
}

/// Deserializer for an optional array/object field. An absent field is
/// `None`; a present value must be the expected shape (or a string containing
/// it). An explicit `null` is refused rather than silently read as absent:
/// the caller can omit the field to get the same default without guessing.
pub(crate) fn deserialize_opt_json_or_string<'de, D, T>(
    deserializer: D,
) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: JsonShape,
{
    decode::<T>(Value::deserialize(deserializer)?)
        .map(Some)
        .map_err(D::Error::custom)
}

/// Deserializer for an optional array/object field where an explicit JSON
/// `null` is a second spelling of "absent". Used only by `cell_update.metadata`:
/// omitting the field and passing null both leave metadata unchanged, matching
/// the schema's `default: null`. The other optional fields keep the stricter
/// rule so an explicit null cannot silently widen a cell selection.
pub(crate) fn deserialize_opt_json_or_string_null_as_none<'de, D, T>(
    deserializer: D,
) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: JsonShape,
{
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        value => decode::<T>(value).map(Some).map_err(D::Error::custom),
    }
}

/// The advertised schema for `Vec<T>` when the field also accepts a string
/// containing the array: `type: ["array", "string"]` plus the item schema.
/// The string form is one JSON text; the item schema still describes the
/// decoded array.
pub(crate) struct JsonArraySchema<T>(PhantomData<T>);

impl<T: schemars::JsonSchema> schemars::JsonSchema for JsonArraySchema<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("JsonArrayOf{}", T::schema_name()).into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let items = generator.subschema_for::<T>();
        schemars::json_schema!({
            "type": ["array", "string"],
            "items": items
        })
    }
}

/// The advertised schema for an object-or-string-or-null field, used by
/// `cell_update.metadata`: explicit null means "leave metadata unchanged",
/// matching `default: null` and the shared deserializer.
pub(crate) struct JsonNullableObjectSchema;

impl schemars::JsonSchema for JsonNullableObjectSchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "JsonNullableObject".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": ["object", "string", "null"],
            "additionalProperties": true
        })
    }
}

impl JsonShape for Map<String, Value> {
    const FIELD: &'static str = "metadata";
    const EXPECTED: &'static str = "a JSON object";
    const EXAMPLE: &'static str = "{\"tags\": [\"a\"]}";

    fn parse(value: Value) -> Result<Self, String> {
        match value {
            Value::Object(map) => Ok(map),
            other => Err(format!(
                "got {}, which is not a JSON object",
                excerpt(&other)
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use tpmcp_test_support::{Must, MustErr};

    use super::*;

    #[derive(Debug)]
    struct Strings(Vec<String>);

    impl JsonShape for Strings {
        const FIELD: &'static str = "cells";
        const EXPECTED: &'static str = "a JSON array of strings";
        const EXAMPLE: &'static str = "[\"a\"]";

        fn parse(value: Value) -> Result<Self, String> {
            let Value::Array(items) = value else {
                return Err(format!(
                    "got {}, which is not a JSON array",
                    excerpt(&value)
                ));
            };
            let mut strings = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(text) => strings.push(text),
                    other => {
                        return Err(format!(
                            "got the item {}, which is not a string",
                            excerpt(&other)
                        ));
                    }
                }
            }
            Ok(Self(strings))
        }
    }

    #[derive(Debug, Deserialize)]
    struct StringArgs {
        #[serde(deserialize_with = "deserialize_json_or_string")]
        cells: Strings,
    }

    #[derive(Debug, Deserialize)]
    struct MapArgs {
        #[serde(default, deserialize_with = "deserialize_opt_json_or_string")]
        metadata: Option<Map<String, Value>>,
    }

    #[test]
    fn an_array_or_a_string_containing_one_is_the_same_value() {
        let direct: StringArgs = serde_json::from_value(serde_json::json!({"cells": ["a"]})).must();
        let quoted: StringArgs =
            serde_json::from_value(serde_json::json!({"cells": "[\"a\"]"})).must();
        assert_eq!(direct.cells.0, quoted.cells.0);
        let absent: MapArgs = serde_json::from_value(serde_json::json!({})).must();
        assert!(absent.metadata.is_none());
        let present: MapArgs =
            serde_json::from_value(serde_json::json!({"metadata": "{\"tags\": [\"a\"]}"})).must();
        assert_eq!(present.metadata.must()["tags"], serde_json::json!(["a"]));
    }

    #[test]
    fn invalid_values_name_the_shape_and_example() {
        for value in [
            serde_json::json!({"cells": "[a]"}),
            serde_json::json!({"cells": "{}"}),
            serde_json::json!({"cells": {}}),
            serde_json::json!({"cells": [1]}),
            serde_json::json!({"cells": null}),
        ] {
            let error = serde_json::from_value::<StringArgs>(value).must_err();
            let message = error.to_string();
            assert!(
                message.contains("must be a JSON array of strings"),
                "{message}"
            );
            assert!(message.contains("example: [\"a\"]"), "{message}");
        }
    }

    #[derive(Debug, Deserialize)]
    struct NullableMapArgs {
        #[serde(
            default,
            deserialize_with = "deserialize_opt_json_or_string_null_as_none"
        )]
        metadata: Option<Map<String, Value>>,
    }

    #[test]
    fn null_is_absent_only_when_the_field_opts_in() {
        let explicit: NullableMapArgs =
            serde_json::from_value(serde_json::json!({"metadata": null})).must();
        assert!(explicit.metadata.is_none());
        let absent: NullableMapArgs = serde_json::from_value(serde_json::json!({})).must();
        assert!(absent.metadata.is_none());
        let object: NullableMapArgs =
            serde_json::from_value(serde_json::json!({"metadata": {"tags": ["a"]}})).must();
        assert_eq!(object.metadata.must()["tags"], serde_json::json!(["a"]));
        let string: NullableMapArgs =
            serde_json::from_value(serde_json::json!({"metadata": "{\"tags\": [\"a\"]}"})).must();
        assert_eq!(string.metadata.must()["tags"], serde_json::json!(["a"]));
        for value in [
            serde_json::json!({"metadata": "null"}),
            serde_json::json!({"metadata": "[]"}),
            serde_json::json!({"metadata": []}),
            serde_json::json!({"metadata": 1.5}),
            serde_json::json!({"metadata": true}),
            serde_json::json!({"metadata": "{bad"}),
        ] {
            let error = serde_json::from_value::<NullableMapArgs>(value).must_err();
            assert!(
                error
                    .to_string()
                    .contains("`metadata` must be a JSON object"),
                "{error}"
            );
        }
        // The strict rule still refuses null where the field did not opt in.
        let error =
            serde_json::from_value::<MapArgs>(serde_json::json!({"metadata": null})).must_err();
        assert!(error.to_string().contains("got null"), "{error}");
    }

    #[test]
    fn null_and_wrong_container_shapes_are_refused_for_objects() {
        for value in [
            serde_json::json!({"metadata": "[]"}),
            serde_json::json!({"metadata": []}),
            serde_json::json!({"metadata": 1.5}),
            serde_json::json!({"metadata": true}),
            serde_json::json!({"metadata": null}),
        ] {
            let error = serde_json::from_value::<MapArgs>(value).must_err();
            let message = error.to_string();
            assert!(
                message.contains("`metadata` must be a JSON object"),
                "{message}"
            );
            assert!(message.contains("example: {\"tags\""), "{message}");
        }
    }

    #[test]
    fn long_refused_values_are_capped() {
        // Valid JSON of the wrong type, so the decoded value (not the JSON
        // syntax) is what gets excerpted.
        let long = format!("{{\"pad\": \"{}\"}}", "x".repeat(2_000));
        let error =
            serde_json::from_value::<StringArgs>(serde_json::json!({"cells": long})).must_err();
        let message = error.to_string();
        assert!(message.contains("chars omitted"), "{message}");
        assert!(message.len() < 500, "the whole value was echoed: {message}");
    }
}
