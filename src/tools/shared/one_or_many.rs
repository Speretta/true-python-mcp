//! The one-or-many argument rule shared by every batch-shaped field.
//!
//! `cell_edit.edits`, `cell_set_source.updates` and the `cells` fields of
//! `cell_delete`, `cell_insert`, `cell_move` and `cell_update` accept one
//! item or an array of items. The existing JSON-string form keeps working:
//! a string is decoded once and then follows the same rule.

use std::marker::PhantomData;
use std::ops::Deref;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde::de::Error as _;
use serde_json::Value;

/// One item of a one-or-many field: the accepted single-item shape and the
/// example live here so every refusal names the same contract.
pub(crate) trait OneOrManyItem: Sized + DeserializeOwned + schemars::JsonSchema {
    /// The argument name used in a refusal, e.g. `cells`.
    const FIELD: &'static str;
    /// The accepted single-item shape, e.g. "a cell reference (...)".
    const ITEM: &'static str;
    /// One accepted call, e.g. `2 or [2, "d07cd600"]`.
    const EXAMPLE: &'static str;

    /// The advertised schema for one item. The default is the item type's
    /// own schema; an item with extra structural rules overrides it.
    fn item_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        generator.subschema_for::<Self>()
    }

    /// Parse one item. The default is a plain typed decode; item types with
    /// a friendlier refusal override it.
    fn parse_item(value: Value) -> Result<Self, String> {
        serde_json::from_value(value).map_err(|error| error.to_string())
    }

    /// Parse a string that is not valid JSON text as one item. `None` means
    /// the field has no bare-string shorthand: the string form must be JSON.
    /// `CellRef` returns `Name(text)` here, because a marimo name is a plain
    /// string and the JSON-string compatibility form would otherwise swallow
    /// it as malformed JSON.
    fn parse_bare_string(_text: &str) -> Option<Result<Self, String>> {
        None
    }
}

/// A batch field's value: one item or an array of items. The inner vector is
/// in call order; `Deref<Target = [T]>` keeps call sites reading like a slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOrMany<T>(pub Vec<T>);

impl<T> Default for OneOrMany<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> OneOrMany<T> {
    /// Consume the wrapper and return the items in call order.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> Deref for OneOrMany<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> IntoIterator for OneOrMany<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Deserializer for a one-or-many field: one item, an array of items, or a
/// string containing either. A string that is not JSON is one bare item when
/// the item type supports it (`cells` names); otherwise it is refused as
/// malformed JSON text.
pub(crate) fn deserialize_opt_one_or_many<'de, D, T>(
    deserializer: D,
) -> Result<Option<OneOrMany<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: OneOrManyItem,
{
    decode::<T>(Value::deserialize(deserializer)?)
        .map(|items| Some(OneOrMany(items)))
        .map_err(D::Error::custom)
}

fn decode<T: OneOrManyItem>(value: Value) -> Result<Vec<T>, String> {
    let accepted = accepted::<T>();
    match value {
        Value::String(text) => {
            // An item type with a bare-string shorthand (`cells`) treats any
            // string that does not decode to an array or object as one item,
            // so a numeric id still follows the numeric-string addressing
            // rule instead of being frozen into a positional index.
            if let Some(item) = T::parse_bare_string(&text) {
                if let Ok(decoded) = serde_json::from_str::<Value>(&text) {
                    match decoded {
                        Value::Array(_) | Value::Object(_) => {
                            return parse_value::<T>(decoded).map_err(|detail| {
                                format!(
                                    "{accepted}; the string decoded to a value that is not \
                                     accepted: {detail}"
                                )
                            });
                        }
                        Value::String(inner) => {
                            if let Some(inner_item) = T::parse_bare_string(&inner) {
                                return inner_item.map(|item| vec![item]).map_err(|detail| {
                                    format!(
                                        "{accepted}; the single value is not {}: {detail}",
                                        T::ITEM
                                    )
                                });
                            }
                        }
                        _ => {}
                    }
                }
                return item.map(|item| vec![item]).map_err(|detail| {
                    format!("{accepted}; the single value is not {}: {detail}", T::ITEM)
                });
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(decoded) => parse_value::<T>(decoded).map_err(|detail| {
                    format!(
                        "{accepted}; the string decoded to a value that is not accepted: {detail}"
                    )
                }),
                Err(error) => Err(format!(
                    "{accepted}; the string is not valid JSON ({error})"
                )),
            }
        }
        Value::Null => Err(format!(
            "{accepted}; got null, which is not accepted (omit an optional field to use its \
             default)"
        )),
        value => parse_value::<T>(value).map_err(|detail| format!("{accepted}; {detail}")),
    }
}

fn parse_value<T: OneOrManyItem>(value: Value) -> Result<Vec<T>, String> {
    match value {
        Value::Array(items) => {
            let mut parsed = Vec::with_capacity(items.len());
            for (position, item) in items.into_iter().enumerate() {
                match T::parse_item(item) {
                    Ok(item) => parsed.push(item),
                    Err(detail) => {
                        return Err(format!(
                            "array item {position} is not {}: {detail}",
                            T::ITEM
                        ));
                    }
                }
            }
            Ok(parsed)
        }
        Value::Null => Err("got null, which is not an item or an array".to_string()),
        item => T::parse_item(item)
            .map(|item| vec![item])
            .map_err(|detail| format!("the single value is not {}: {detail}", T::ITEM)),
    }
}

fn accepted<T: OneOrManyItem>() -> String {
    format!(
        "`{}` must be {} or an array of them (or a string containing that JSON value); example: {}",
        T::FIELD,
        T::ITEM,
        T::EXAMPLE
    )
}

/// The advertised schema for a one-or-many field: the item, an array of
/// items, or a string containing either JSON value.
pub(crate) struct OneOrManySchema<T>(PhantomData<T>);

impl<T: OneOrManyItem> schemars::JsonSchema for OneOrManySchema<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("OneOrMany{}", T::schema_name()).into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let item = T::item_schema(generator);
        schemars::json_schema!({
            "anyOf": [
                item.clone(),
                {"type": "array", "items": item},
                {"type": "string"}
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use tpmcp_test_support::{Must, MustErr};

    use super::deserialize_opt_one_or_many;
    use super::*;

    #[derive(Debug, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
    struct Item {
        value: u32,
    }

    impl OneOrManyItem for Item {
        const FIELD: &'static str = "items";
        const ITEM: &'static str = "an object like {\"value\": 1}";
        const EXAMPLE: &'static str = "{\"value\": 1} or [{\"value\": 1}]";
    }

    #[derive(Debug, Deserialize)]
    struct Args {
        #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
        items: Option<OneOrMany<Item>>,
    }

    fn args(value: serde_json::Value) -> Args {
        serde_json::from_value(serde_json::json!({"items": value})).must()
    }

    #[test]
    fn a_single_item_is_a_one_element_list() {
        let single = args(serde_json::json!({"value": 3}));
        assert_eq!(single.items.must().into_vec(), vec![Item { value: 3 }]);
        let array = args(serde_json::json!([{"value": 3}]));
        assert_eq!(array.items.must().into_vec(), vec![Item { value: 3 }]);
        let empty = args(serde_json::json!([]));
        assert!(empty.items.must().into_vec().is_empty());
        let absent: Args = serde_json::from_value(serde_json::json!({})).must();
        assert!(absent.items.is_none());
    }

    #[test]
    fn the_string_form_decodes_both_shapes() {
        let single = args(serde_json::json!("{\"value\": 4}"));
        assert_eq!(single.items.must().into_vec(), vec![Item { value: 4 }]);
        let array = args(serde_json::json!("[{\"value\": 4}, {\"value\": 5}]"));
        assert_eq!(
            array.items.must().into_vec(),
            vec![Item { value: 4 }, Item { value: 5 }]
        );
    }

    #[derive(Debug, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
    struct Named(String);

    impl OneOrManyItem for Named {
        const FIELD: &'static str = "cells";
        const ITEM: &'static str = "a name";
        const EXAMPLE: &'static str = "\"train_model\" or [\"train_model\"]";

        fn parse_item(value: serde_json::Value) -> Result<Self, String> {
            match value {
                serde_json::Value::String(text) => Ok(Self(text)),
                other => Err(format!("got {other}, not a name")),
            }
        }

        fn parse_bare_string(text: &str) -> Option<Result<Self, String>> {
            Some(Ok(Self(text.to_string())))
        }
    }

    #[derive(Debug, Deserialize)]
    struct NamedArgs {
        #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
        cells: Option<OneOrMany<Named>>,
    }

    #[test]
    fn a_bare_string_is_one_item_when_the_item_type_allows_it() {
        let bare: NamedArgs =
            serde_json::from_value(serde_json::json!({"cells": "train_model"})).must();
        assert_eq!(
            bare.cells.must().into_vec(),
            vec![Named("train_model".into())]
        );
        let encoded: NamedArgs =
            serde_json::from_value(serde_json::json!({"cells": "[\"train_model\"]"})).must();
        assert_eq!(
            encoded.cells.must().into_vec(),
            vec![Named("train_model".into())]
        );
        // An encoded JSON string loses its quotes; a numeric string stays a
        // name so the addressing fallback can still find a real id.
        let quoted: NamedArgs =
            serde_json::from_value(serde_json::json!({"cells": "\"train_model\""})).must();
        assert_eq!(
            quoted.cells.must().into_vec(),
            vec![Named("train_model".into())]
        );
        let numeric: NamedArgs = serde_json::from_value(serde_json::json!({"cells": "2"})).must();
        assert_eq!(numeric.cells.must().into_vec(), vec![Named("2".into())]);
        // An item type without the shorthand still refuses non-JSON text.
        let error =
            serde_json::from_value::<Args>(serde_json::json!({"items": "value"})).must_err();
        assert!(error.to_string().contains("not valid JSON"), "{error}");
    }

    #[test]
    fn invalid_shapes_name_the_field_and_the_example() {
        for value in [
            serde_json::json!(true),
            serde_json::json!(null),
            serde_json::json!([true]),
            serde_json::json!({}),
            serde_json::json!("{bad"),
        ] {
            let error =
                serde_json::from_value::<Args>(serde_json::json!({"items": value})).must_err();
            let message = error.to_string();
            assert!(
                message.contains("`items` must be") && message.contains("or an array of them"),
                "{message}"
            );
            assert!(message.contains("example:"), "{message}");
        }
    }
}
