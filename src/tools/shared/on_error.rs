//! Batch failure modes shared by `cell_edit.edits` and
//! `cell_set_source.updates`.
//!
//! A batch is applied in memory in order and written at most once. The mode
//! decides what a failed entry writes: `atomic` writes nothing, `prefix`
//! writes the entries before the failure, `continue` writes every valid
//! entry. `dry_run` is the same validation pass with the write suppressed.

use serde::Deserialize;

/// The `on_error` value a batch call sends (`dry_run` is shorthand for the
/// tool's default mode with `dry_run=true`; the separate boolean combines
/// with any explicit mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    Atomic,
    Prefix,
    Continue,
    DryRun,
}

/// The compact advertised schema for `on_error`: a four-value string enum.
/// The mode semantics live in the field description and in docs/TOOLS.md.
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
            "enum": ["atomic", "prefix", "continue", "dry_run"]
        })
    }
}

/// The three modes that decide what a failed batch entry writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchMode {
    Atomic,
    Prefix,
    Continue,
}

impl BatchMode {
    /// The wire name, echoed in the batch response.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Atomic => "atomic",
            Self::Prefix => "prefix",
            Self::Continue => "continue",
        }
    }
}

/// Resolve `on_error` and the independent `dry_run` flag into the write
/// policy, whether the call writes, and the mode label the answer echoes.
/// `default` is the tool's documented default (`continue` for edits, `atomic`
/// for whole-cell updates). An explicit `on_error="dry_run"` validates with
/// the default policy and labels the answer `dry_run`.
pub fn resolve_batch(
    on_error: Option<OnError>,
    dry_run: bool,
    default: BatchMode,
) -> (BatchMode, bool, &'static str) {
    match on_error {
        None => (default, dry_run, default.as_str()),
        Some(OnError::DryRun) => (default, true, "dry_run"),
        Some(OnError::Atomic) => (BatchMode::Atomic, dry_run, "atomic"),
        Some(OnError::Prefix) => (BatchMode::Prefix, dry_run, "prefix"),
        Some(OnError::Continue) => (BatchMode::Continue, dry_run, "continue"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_modes_keep_the_dry_run_flag() {
        assert_eq!(
            resolve_batch(None, false, BatchMode::Continue),
            (BatchMode::Continue, false, "continue")
        );
        assert_eq!(
            resolve_batch(Some(OnError::Atomic), false, BatchMode::Continue),
            (BatchMode::Atomic, false, "atomic")
        );
        assert_eq!(
            resolve_batch(Some(OnError::Prefix), true, BatchMode::Atomic),
            (BatchMode::Prefix, true, "prefix")
        );
    }

    #[test]
    fn dry_run_refuses_to_invent_a_fourth_mode() {
        // The shorthand resolves to the tool's default mode, never to a mode
        // that does not exist, and always suppresses the write.
        assert_eq!(
            resolve_batch(Some(OnError::DryRun), false, BatchMode::Continue),
            (BatchMode::Continue, true, "dry_run")
        );
        assert_eq!(
            resolve_batch(Some(OnError::DryRun), false, BatchMode::Atomic),
            (BatchMode::Atomic, true, "dry_run")
        );
    }
}
