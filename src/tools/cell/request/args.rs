//! Argument structs for the cell-level editing tools, re-exported unchanged by
//! [`super`] so the tool surface is identical. Split out of `cell/mod.rs` to
//! keep each file under the 500-line house limit.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::batch_args::{CellEditEntry, CellSourceUpdate};
use super::resolve::CellRef;
use crate::render::Format;
use crate::tools::notebook::NewCell;
use crate::tools::{
    CellType, IndexSchema, JsonNullableObjectSchema, NonEmptyTextSchema, OnError, OnErrorSchema,
    OneOrMany, OneOrManySchema, SignedIndexSchema, deserialize_index, deserialize_opt_index,
    deserialize_opt_json_or_string_null_as_none, deserialize_opt_one_or_many,
    deserialize_opt_signed_index, excerpt,
};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellEditArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    #[serde(default)]
    pub cell: Option<CellRef>,
    #[serde(default)]
    #[schemars(with = "NonEmptyTextSchema")]
    pub old_string: Option<String>,
    #[serde(default)]
    pub new_string: Option<String>,
    #[serde(default)]
    pub replace_all: bool,
    /// Batch form; one item or an array; a single item is treated as one element.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellEditEntry>")]
    pub edits: Option<OneOrMany<CellEditEntry>>,
    #[serde(default)]
    #[schemars(with = "OnErrorSchema")]
    pub on_error: Option<OnError>,
    #[serde(default)]
    pub dry_run: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellSetSourceArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    #[serde(default)]
    pub cell: Option<CellRef>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub start_line: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub end_line: Option<usize>,
    #[serde(default)]
    pub restore_initial: bool,
    /// Batch form; one item or an array; a single item is treated as one element. Whole cells only; duplicate targets refused.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellSourceUpdate>")]
    pub updates: Option<OneOrMany<CellSourceUpdate>>,
    #[serde(default)]
    #[schemars(with = "OnErrorSchema")]
    pub on_error: Option<OnError>,
    #[serde(default)]
    pub dry_run: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellInsertArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// 0-based insertion position; default: append. Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub index: Option<usize>,
    /// Cells to insert in order; one item or an array; a single item is treated as one element. Mutually exclusive with the single-cell form.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<NewCell>")]
    pub cells: Option<OneOrMany<NewCell>>,
    /// Type of the new cell. Mutually exclusive with cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Initial source (may be empty). Mutually exclusive with source_file.
    #[serde(default)]
    pub source: Option<String>,
    /// Read the initial source from this file instead; mutually exclusive with source.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellDeleteArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Cells to delete; one item or an array; a single item is treated as one element. Mutually exclusive with source_contains.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// FULL-source substring (Markdown and strings included); deletes every matching cell; not exact equality. Mutually exclusive with cells; dry_run=true previews.
    #[serde(default)]
    pub source_contains: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// confirm=true for source_contains.
    #[serde(default)]
    pub confirm: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

/// One deleted-cell payload, exactly as `cell_delete` emits it.
///
/// Strict on purpose: a `notebook_read` cell object has nearly the same top
/// level, with `id`, `execution_count`, `outputs`, `line_count` and the
/// marimo name beside `cell_type` and `source`. Accepting it would drop those
/// fields silently and restore a cell with empty outputs and metadata, so an
/// unknown field is refused by name and the schema advertises
/// `additionalProperties: false` to match the runtime.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeletedCell {
    /// Index when deleted (0-based). Integer or decimal string.
    #[serde(default, deserialize_with = "deserialize_index")]
    #[schemars(with = "IndexSchema")]
    pub index: usize,
    /// The cell's type.
    pub cell_type: CellType,
    /// The cell's full source text.
    pub source: String,
    /// Format extras: Jupyter id/metadata/outputs/execution_count/attachments;
    /// marimo kind/name.
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

impl DeletedCell {
    /// The placeholder carried while `CellRestoreArgs::payload_error` holds
    /// the refusal. The handler returns that error before the file is opened,
    /// so these fields are never read.
    fn rejected() -> Self {
        Self {
            index: 0,
            cell_type: CellType::Code,
            source: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// The typed form of the arguments; the custom [`Deserialize`] below fills
/// `payload_error` instead of turning a bad `cell` object into an opaque serde
/// failure, so the tool answers with `invalid_input` and a message naming the
/// offending fields.
#[derive(Debug, schemars::JsonSchema)]
pub struct CellRestoreArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// One deleted entry, a JSON string containing it, or the
    /// `{"deleted":[entry]}` envelope.
    #[schemars(with = "RestorePayloadSchema")]
    pub cell: DeletedCell,
    /// 0-based insertion index; default the recorded index, clamped. Integer
    /// or decimal string.
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    #[schemars(with = "Option<IndexSchema>")]
    pub index: Option<usize>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
    /// A `cell` payload rejected before the call: the handler returns it as
    /// `invalid_input` and never touches the file. Not an argument: it is
    /// hidden from the schema and filled only by the custom [`Deserialize`].
    #[schemars(skip)]
    payload_error: Option<String>,
}

impl CellRestoreArgs {
    /// The payload rejection recorded during deserialization, if any.
    pub(crate) fn payload_error(&self) -> Option<&str> {
        self.payload_error.as_deref()
    }
}

#[derive(Deserialize)]
struct CellRestoreArgsRaw {
    path: PathBuf,
    cell: Value,
    #[serde(default, deserialize_with = "deserialize_opt_index")]
    index: Option<usize>,
    revision: String,
    #[serde(default)]
    format: Format,
}

impl<'de> Deserialize<'de> for CellRestoreArgs {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = CellRestoreArgsRaw::deserialize(deserializer)?;
        let (cell, payload_error) = match normalize_restore_payload(raw.cell) {
            Ok(value) => {
                // Collect the unexpected names before the payload is consumed:
                // the error message names every one, and serde's own message
                // stops at the first.
                let unexpected = unexpected_payload_fields(&value);
                match serde_json::from_value::<DeletedCell>(value) {
                    Ok(cell) => (cell, None),
                    Err(error) => (
                        DeletedCell::rejected(),
                        Some(cell_payload_error(&unexpected, &error)),
                    ),
                }
            }
            Err(message) => (DeletedCell::rejected(), Some(message)),
        };
        Ok(Self {
            path: raw.path,
            cell,
            index: raw.index,
            revision: raw.revision,
            format: raw.format,
            payload_error,
        })
    }
}

/// The shared recovery sentence for a refused restore payload: the exact
/// accepted forms and one concrete corrected call.
const RESTORE_FIX: &str = "Pass one entry of the `deleted` array from cell_delete \
    (format=\"json\") as `cell`, a string containing that entry, or the \
    {\"deleted\":[entry]} envelope cell_delete prints; include the entry's `extra` object. \
    Example: {\"cell\": {\"index\": 2, \"cell_type\": \"code\", \"source\": \"x = 1\\n\", \
    \"extra\": {}}}. Nothing was written";

/// Decode the one extra accepted envelope/serialization form, then hand the
/// plain entry to the strict `DeletedCell` validation. A decoded value of the
/// wrong type is refused here with the accepted forms and a concrete example;
/// it is never coerced.
fn normalize_restore_payload(raw: Value) -> Result<Value, String> {
    let value = match raw {
        Value::String(text) => serde_json::from_str::<Value>(&text).map_err(|error| {
            format!(
                "the `cell` payload is a JSON string but not valid JSON ({error}). {RESTORE_FIX}"
            )
        })?,
        value => value,
    };
    if !value.is_object() {
        return Err(format!(
            "the `cell` payload decoded to {}, not a cell_delete entry object. {RESTORE_FIX}",
            excerpt(&value)
        ));
    }
    if let Value::Object(map) = &value
        && map.contains_key("deleted")
    {
        if map.len() != 1 {
            return Err(format!(
                "the `cell` payload has `deleted` plus other field(s), so it is not the \
                 cell_delete envelope. {RESTORE_FIX}"
            ));
        }
        let Value::Array(entries) = &map["deleted"] else {
            return Err(format!(
                "the `cell` payload's `deleted` is {}, not an array with exactly one entry. \
                 {RESTORE_FIX}",
                excerpt(&map["deleted"])
            ));
        };
        if entries.len() != 1 {
            return Err(format!(
                "the `cell` payload's `deleted` has {} entries; pass exactly one, or pass one \
                 entry itself. {RESTORE_FIX}",
                entries.len()
            ));
        }
        return Ok(entries[0].clone());
    }
    Ok(value)
}

/// The top-level field names of a `cell` object that a `cell_delete` entry
/// does not have. Empty for a non-object payload.
fn unexpected_payload_fields(value: &Value) -> Vec<String> {
    const KNOWN: [&str; 4] = ["index", "cell_type", "source", "extra"];
    match value {
        Value::Object(map) => map
            .keys()
            .filter(|key| !KNOWN.contains(&key.as_str()))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// The message for a `cell` object that is not a `cell_delete` entry. The
/// unexpected field names were collected from the object itself so the answer
/// names every one (serde's own message stops at the first) and points at the
/// tool that produces the right payload.
fn cell_payload_error(unexpected: &[String], error: &serde_json::Error) -> String {
    let fix = RESTORE_FIX;
    if unexpected.is_empty() {
        return format!("the `cell` payload is not a cell_delete entry ({error}). {fix}");
    }
    let names = unexpected
        .iter()
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "the `cell` payload has unknown field(s), unexpected for a cell_delete entry: {names}. \
         A cell_delete entry carries id, metadata, outputs, execution_count and attachments \
         inside `extra`; a notebook_read cell object exposes id, execution_count, outputs, \
         line_count and name at the top level. {fix}"
    )
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CellMoveArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Move this one cell. Mutually exclusive with `cells`.
    #[serde(default)]
    pub from: Option<CellRef>,
    /// Move this block in its current order; one item or an array; a single item is treated as one element. Not with `from`.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// 0-based after removing the moved cells; negative from the end.
    /// Integer or decimal string. Mutually exclusive with the anchors.
    #[serde(default, deserialize_with = "deserialize_opt_signed_index")]
    #[schemars(with = "Option<SignedIndexSchema>")]
    pub to: Option<isize>,
    /// Insert after this cell (resolved before the move). Mutually exclusive
    /// with `to` and `before_id`.
    #[serde(default)]
    pub after_id: Option<CellRef>,
    /// Insert before this cell (resolved before the move). Mutually exclusive
    /// with `to` and `after_id`.
    #[serde(default)]
    pub before_id: Option<CellRef>,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellDuplicateArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cell: 2 (0-based index; negative from the end), "d07cd600"
    /// (Jupyter id), or a marimo name; "2" is an index when no id or name matches.
    pub cell: CellRef,
    /// Also copy stored outputs and the execution count (Jupyter only).
    #[serde(default)]
    pub with_outputs: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

// Unknown fields are rejected on purpose: a typo like "cell" for "cells"
// must not silently mean "every code cell".
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellUpdateArgs {
    /// Path to the notebook file.
    pub path: PathBuf,
    /// Which cells to update; one item or an array; a single item is treated as one element. Omit to target every code cell.
    #[serde(default, deserialize_with = "deserialize_opt_one_or_many")]
    #[schemars(with = "OneOrManySchema<CellRef>")]
    pub cells: Option<OneOrMany<CellRef>>,
    /// New cell type for the targeted cells.
    #[serde(default)]
    pub cell_type: Option<CellType>,
    /// Complete new metadata object; the previous value is returned. Omit the
    /// field or pass null to leave metadata unchanged. Jupyter only.
    #[serde(
        default,
        deserialize_with = "deserialize_opt_json_or_string_null_as_none"
    )]
    #[schemars(with = "JsonNullableObjectSchema")]
    pub metadata: Option<Map<String, Value>>,
    /// Clear the outputs of the targeted cells. Jupyter only.
    #[serde(default)]
    pub clear_outputs: bool,
    /// New marimo cell name (`def name(...)`); "" clears it to `def _()`.
    /// Needs exactly one cell in `cells`. Stored NFKC-normalized (the form
    /// Python reports); the answer names any change. Jupyter has ids, not names.
    #[serde(default)]
    pub name: Option<String>,
    /// Allow a markdown/raw to code conversion that drops attachments.
    #[serde(default)]
    pub drop_attachments: bool,
    /// Current revision (from a read or the last mutation).
    pub revision: String,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

/// The advertised `cell` schema: a strict deleted-cell entry, a JSON string
/// containing either accepted object, or the `{"deleted":[entry]}` envelope.
/// The DeletedCell definition stays strict (`additionalProperties: false`), so
/// a notebook_read cell object is still advertised as invalid.
pub(crate) struct RestorePayloadSchema;

impl schemars::JsonSchema for RestorePayloadSchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RestorePayload".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let entry = generator.subschema_for::<DeletedCell>();
        schemars::json_schema!({
            "anyOf": [
                entry.clone(),
                {"type": "string"},
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["deleted"],
                    "properties": {
                        "deleted": {
                            "type": "array",
                            "items": entry,
                            "minItems": 1,
                            "maxItems": 1
                        }
                    }
                }
            ]
        })
    }
}
