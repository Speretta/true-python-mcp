//! Shared tool argument types.

use std::borrow::Cow;

use serde::Deserialize;
use serde::de::Error as _;

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CellType {
    Code,
    Markdown,
    Raw,
}

/// Whether `text` is a plain unsigned decimal literal: non-empty ASCII digits
/// only. `parse::<usize>` also accepts a leading `+`, which the advertised
/// schema (`^[0-9]+$`) rejects; the deserializer and the schema must agree.
fn is_unsigned_decimal(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether `text` is a plain signed decimal literal: an optional `-` followed
/// by non-empty ASCII digits. A leading `+` is rejected, matching the
/// advertised schema.
fn is_signed_decimal(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// A JSON integer or a decimal string. Every index, line and limit argument
/// accepts both shapes, because models routinely quote a number (`"2"`) and
/// the old `Option<usize>` rejected it with `invalid type: string "2"`.
///
/// The value is matched explicitly rather than through an untagged enum, so a
/// boolean or an object gets the accepted shape in the message instead of
/// serde's "data did not match any variant" for a private type.
fn unsigned_index(value: &serde_json::Value) -> Result<usize, String> {
    match value {
        serde_json::Value::Number(number) => number
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| {
                format!(
                    "expected a non-negative integer or a decimal string such as \"2\"; \
                     got the number {number}"
                )
            }),
        serde_json::Value::String(text) if is_unsigned_decimal(text) => {
            text.parse::<usize>().map_err(|_| {
                format!(
                    "expected a non-negative integer or a decimal string such as \"2\"; \
                     got the string {text:?}"
                )
            })
        }
        serde_json::Value::String(text) => Err(format!(
            "expected a non-negative integer or a decimal string such as \"2\"; \
             got the string {text:?}"
        )),
        other => Err(format!(
            "expected a non-negative integer or a decimal string such as \"2\"; got {other}"
        )),
    }
}

/// The signed counterpart of [`unsigned_index`], for `cell_move.to`.
fn signed_index(value: &serde_json::Value) -> Result<isize, String> {
    match value {
        serde_json::Value::Number(number) => number
            .as_i64()
            .and_then(|value| isize::try_from(value).ok())
            .ok_or_else(|| {
                format!(
                    "expected an integer or a decimal string such as \"-1\"; got the number \
                     {number}"
                )
            }),
        serde_json::Value::String(text) if is_signed_decimal(text) => {
            text.parse::<isize>().map_err(|_| {
                format!(
                    "expected an integer or a decimal string such as \"-1\"; got the string \
                     {text:?}"
                )
            })
        }
        serde_json::Value::String(text) => Err(format!(
            "expected an integer or a decimal string such as \"-1\"; got the string {text:?}"
        )),
        other => Err(format!(
            "expected an integer or a decimal string such as \"-1\"; got {other}"
        )),
    }
}

/// Deserializer for an optional non-negative index (`index`, `start`, `limit`,
/// `start_line`, `end_line`): a JSON integer or a decimal string such as
/// `"2"`. A negative number, a float or a non-numeric string is refused with
/// the accepted shape in the message.
pub(crate) fn deserialize_opt_index<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<serde_json::Value>::deserialize(deserializer)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => unsigned_index(&value).map(Some).map_err(D::Error::custom),
    }
}

/// Deserializer for an optional signed index (`cell_move.to`): a JSON integer
/// or a decimal string such as `"-1"`. A float or a non-numeric string is
/// refused with the accepted shape in the message.
pub(crate) fn deserialize_opt_signed_index<'de, D>(
    deserializer: D,
) -> Result<Option<isize>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<serde_json::Value>::deserialize(deserializer)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => signed_index(&value).map(Some).map_err(D::Error::custom),
    }
}

/// Deserializer for a required non-negative index. Used by the strict
/// `cell_delete` restore payload, whose recorded `index` is written by tpmcp
/// as an integer but is still accepted quoted for recovery.
pub(crate) fn deserialize_index<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_opt_index(deserializer)?
        .ok_or_else(|| D::Error::custom("expected a non-negative integer, not null"))
}

/// The advertised schema for an index-like field: an integer or a decimal
/// string, matching [`deserialize_opt_index`].
pub(crate) struct IndexSchema;

impl schemars::JsonSchema for IndexSchema {
    fn schema_name() -> Cow<'static, str> {
        "Index".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": ["integer", "string"],
            "minimum": 0,
            "pattern": "^[0-9]+$"
        })
    }
}

/// The advertised schema for a signed index-like field: an integer or a
/// decimal string, matching [`deserialize_opt_signed_index`].
pub(crate) struct SignedIndexSchema;

impl schemars::JsonSchema for SignedIndexSchema {
    fn schema_name() -> Cow<'static, str> {
        "SignedIndex".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": ["integer", "string"],
            "pattern": "^-?[0-9]+$"
        })
    }
}

/// The advertised schema for a wire-optional but non-empty text field: the
/// batch forms make the single-form `old_string` optional at the JSON level,
/// while the value, when present, must be a non-empty string.
pub(crate) struct NonEmptyTextSchema;

impl schemars::JsonSchema for NonEmptyTextSchema {
    fn schema_name() -> Cow<'static, str> {
        "NonEmptyText".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "minLength": 1
        })
    }
}

impl CellType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Raw => "raw",
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;
    use tpmcp_test_support::{Must, MustErr};

    use super::*;

    #[derive(Debug, Deserialize)]
    struct IndexArgs {
        #[serde(default, deserialize_with = "deserialize_opt_index")]
        index: Option<usize>,
        #[serde(default, deserialize_with = "deserialize_opt_signed_index")]
        to: Option<isize>,
    }

    fn parse(value: serde_json::Value) -> IndexArgs {
        serde_json::from_value(value).must()
    }

    #[test]
    fn integers_and_decimal_strings_are_the_same_value() {
        let integer = parse(json!({"index": 2, "to": -1}));
        let quoted = parse(json!({"index": "2", "to": "-1"}));
        assert_eq!(integer.index, Some(2));
        assert_eq!(integer.to, Some(-1));
        assert_eq!(quoted.index, integer.index);
        assert_eq!(quoted.to, integer.to);
        // Absent and null both mean "not provided".
        assert_eq!(parse(json!({})).index, None);
        assert_eq!(parse(json!({"index": null})).index, None);
    }

    #[test]
    fn plus_sign_is_rejected_like_the_schema() {
        // `parse::<usize>()` accepts a leading `+`; the advertised pattern
        // does not. Both a bare and a quoted plus are refused.
        for value in [json!({"index": "+2"}), json!({"to": "+2"})] {
            let error = serde_json::from_value::<IndexArgs>(value).must_err();
            let message = error.to_string();
            assert!(message.contains("decimal string"), "{message}");
            assert!(message.contains("\"+2\""), "{message}");
        }
    }

    #[test]
    fn leading_zeros_and_signed_zero_stay_literal() {
        let value = parse(json!({"index": "02", "to": "-0"}));
        assert_eq!(value.index, Some(2));
        assert_eq!(value.to, Some(0));
    }

    #[test]
    fn out_of_range_and_float_values_name_the_accepted_shape() {
        let error = serde_json::from_value::<IndexArgs>(json!({"index": -1})).must_err();
        assert!(
            error.to_string().contains("non-negative integer"),
            "{error}"
        );
        assert!(error.to_string().contains("decimal string"), "{error}");
        let error = serde_json::from_value::<IndexArgs>(json!({"index": "two"})).must_err();
        assert!(error.to_string().contains("decimal string"), "{error}");
        assert!(error.to_string().contains("\"two\""), "{error}");
        let error = serde_json::from_value::<IndexArgs>(json!({"index": 1.5})).must_err();
        assert!(
            error.to_string().contains("non-negative integer"),
            "{error}"
        );
        let error = serde_json::from_value::<IndexArgs>(json!({"to": 1.5})).must_err();
        assert!(error.to_string().contains("integer"), "{error}");
        let error = serde_json::from_value::<IndexArgs>(json!({"to": true})).must_err();
        assert!(error.to_string().contains("decimal string"), "{error}");
    }
}
