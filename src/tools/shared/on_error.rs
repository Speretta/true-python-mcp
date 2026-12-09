//! Batch failure modes shared by `cell_edit.edits` and
//! `cell_set_source.updates`.
//!
//! A batch is applied in memory in order and written at most once. The mode
//! decides what a failed entry writes: `atomic` writes nothing, `prefix`
//! writes the entries before the failure, `continue` writes every valid
//! entry. `dry_run` is the independent write-suppression flag.

use serde::Deserialize;

/// The `on_error` value a batch call sends. `dry_run` is not a mode: the
/// separate `dry_run` boolean suppresses the write under any of the three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    Atomic,
    Prefix,
    Continue,
}

/// The three modes that decide what a failed batch entry writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchMode {
    Atomic,
    Prefix,
    Continue,
}

impl BatchMode {
    /// The wire name, echoed in the batch response.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Atomic => "atomic",
            Self::Prefix => "prefix",
            Self::Continue => "continue",
        }
    }
}

/// The compact advertised schema for `on_error`: a three-value string enum.
/// The mode semantics live in the field descriptions and docs/TOOLS.md.
pub(crate) struct OnErrorSchema;

impl schemars::JsonSchema for OnErrorSchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "OnError".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "enum": ["atomic", "prefix", "continue"]
        })
    }
}

/// Resolve `on_error` and the independent `dry_run` flag into the effective
/// write policy and whether the call writes. `default` is the tool's
/// documented default (`continue` for edits, `atomic` for whole-cell updates).
pub(crate) fn resolve_batch(
    on_error: Option<OnError>,
    dry_run: bool,
    default: BatchMode,
) -> (BatchMode, bool) {
    let mode = match on_error {
        None => default,
        Some(OnError::Atomic) => BatchMode::Atomic,
        Some(OnError::Prefix) => BatchMode::Prefix,
        Some(OnError::Continue) => BatchMode::Continue,
    };
    (mode, dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_modes_keep_the_dry_run_flag() {
        assert_eq!(
            resolve_batch(None, false, BatchMode::Continue),
            (BatchMode::Continue, false)
        );
        assert_eq!(
            resolve_batch(Some(OnError::Atomic), false, BatchMode::Continue),
            (BatchMode::Atomic, false)
        );
        assert_eq!(
            resolve_batch(Some(OnError::Prefix), true, BatchMode::Atomic),
            (BatchMode::Prefix, true)
        );
    }

    #[test]
    fn defaults_follow_the_tool() {
        assert_eq!(
            resolve_batch(None, false, BatchMode::Atomic),
            (BatchMode::Atomic, false)
        );
        assert_eq!(
            resolve_batch(Some(OnError::Continue), false, BatchMode::Atomic),
            (BatchMode::Continue, false)
        );
    }
}
