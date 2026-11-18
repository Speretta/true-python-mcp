//! The shared surgical-edit implementation behind `cell_edit` and `py_edit`.

use crate::error::Error;

/// What kind of text an edit targets. The distinction only shapes the
/// diagnosis when `old_string` is not found: a notebook cell source is the
/// body only, stripped of the block header and the file indentation, so an
/// old_string copied from a whole block can never match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    /// A plain text file: the source is the whole file.
    File,
    /// A notebook cell body, stored dedented.
    CellBody,
}

/// Options for [`apply_edit`]. A struct, not positional flags: a call site
/// that reads `false` cannot say what it means.
#[derive(Debug, Clone, Copy)]
pub struct EditOptions<'a> {
    /// Replace every occurrence instead of requiring uniqueness.
    pub replace_all: bool,
    /// Names the edited region in error messages ("cell 3", "file").
    pub context: &'a str,
    /// The text kind, shaping the not-found preview.
    pub mode: EditMode,
}

/// How a stale caller revision is handled by `cell_edit`.
///
/// This is a server-wide policy (the flag and the environment variable), not
/// a per-call argument: a per-call mode would cost schema bytes on every
/// request. Every other mutating tool keeps the exact-revision contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum OnStale {
    /// Re-read once and apply the edit onto the current file when the cell is
    /// addressed by a Jupyter id or marimo name and the anchor still matches.
    #[default]
    Rebase,
    /// Refuse every stale revision, like the other mutating tools. The audit
    /// and compatibility mode.
    Conflict,
}

impl OnStale {
    /// The effective policy: the explicit flag wins, then `TPMCP_ON_STALE`,
    /// then [`OnStale::Rebase`]. An unrecognized environment value is a
    /// startup error, so a typo in an audit setting can never silently turn
    /// rebasing back on.
    pub fn resolve(flag: Option<Self>) -> Result<Self, String> {
        if let Some(mode) = flag {
            return Ok(mode);
        }
        let Ok(value) = std::env::var("TPMCP_ON_STALE") else {
            return Ok(Self::default());
        };
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "rebase" => Ok(Self::Rebase),
            "conflict" => Ok(Self::Conflict),
            other => Err(format!(
                "invalid TPMCP_ON_STALE {other:?}: expected \"rebase\" or \"conflict\""
            )),
        }
    }
}

/// The state of `old_string` in the target source, before any mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    /// Exactly one occurrence, or any occurrence when `replace_all` is set.
    Matched,
    /// No occurrence. `detail` starts with a newline and carries the mode's
    /// note plus the numbered preview, so every caller renders the same
    /// diagnosis.
    NotFound { detail: String },
    /// More than one occurrence and `replace_all` is not set.
    Ambiguous { occurrences: usize },
}

/// The argument checks both edit tools share: an empty `old_string` matches
/// at every boundary, and an identical old/new pair is a no-op request that
/// must not take the write path.
pub fn check_edit_request(old_string: &str, new_string: &str, context: &str) -> Result<(), Error> {
    if old_string.is_empty() {
        return Err(Error::invalid_input(format!(
            "old_string must not be empty in {context}: an empty match occurs at every \
             position and replace_all would rewrite the whole region; pass the text to \
             replace, or use cell_set_source / py_write to replace the entire content"
        )));
    }
    if old_string == new_string {
        return Err(Error::invalid_input(
            "old_string and new_string are identical",
        ));
    }
    Ok(())
}

/// Classify `old_string` against `source`. The caller has already passed
/// [`check_edit_request`].
pub fn classify_anchor(
    source: &str,
    old_string: &str,
    replace_all: bool,
    mode: EditMode,
) -> Anchor {
    let occurrences = source.matches(old_string).count();
    if occurrences == 0 {
        let note = match mode {
            EditMode::File => "",
            EditMode::CellBody => {
                "\nnote: a notebook cell stores its body only, without the block header or the \
                 file indentation; an old_string copied from a whole @app.cell / @app.function \
                 block carries text this cell does not contain. To rename a marimo cell, use \
                 cell_update with name"
            }
        };
        return Anchor::NotFound {
            detail: format!("{note}\n{}", preview(source)),
        };
    }
    if occurrences > 1 && !replace_all {
        return Anchor::Ambiguous { occurrences };
    }
    Anchor::Matched
}

/// Apply a classified anchor: every occurrence with `replace_all`, the first
/// one otherwise.
pub fn replace_anchor(
    source: &str,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
) -> String {
    if replace_all {
        source.replace(old_string, new_string)
    } else {
        source.replacen(old_string, new_string, 1)
    }
}

/// Shared logic of the surgical edit tools (`cell_edit`, `py_edit`):
/// identical-string rejection, uniqueness enforcement, and the replacement.
pub fn apply_edit(
    source: &str,
    old_string: &str,
    new_string: &str,
    options: EditOptions<'_>,
) -> Result<String, Error> {
    let EditOptions {
        replace_all,
        context,
        mode,
    } = options;
    check_edit_request(old_string, new_string, context)?;
    match classify_anchor(source, old_string, replace_all, mode) {
        Anchor::Matched => Ok(replace_anchor(source, old_string, new_string, replace_all)),
        Anchor::NotFound { detail } => Err(Error::invalid_input(format!(
            "old_string not found in {context}{detail}"
        ))),
        Anchor::Ambiguous { occurrences } => Err(Error::invalid_input(format!(
            "old_string occurs {occurrences} times in {context}; add more context \
             or set replace_all=true"
        ))),
    }
}

/// A small numbered preview of `source` for a not-found edit: the first
/// lines, each truncated, plus a count of the rest. Empty source says so.
fn preview(source: &str) -> String {
    const MAX_LINES: usize = 8;
    const MAX_CHARS: usize = 120;
    let lines: Vec<&str> = source.lines().collect();
    if lines.is_empty() {
        return "the target is empty".to_string();
    }
    let mut out = String::from("target content:");
    for (offset, line) in lines.iter().take(MAX_LINES).enumerate() {
        let truncated = if line.chars().count() > MAX_CHARS {
            let cut: String = line.chars().take(MAX_CHARS).collect();
            format!("{cut}...")
        } else {
            (*line).to_string()
        };
        out.push_str(&format!("\n{:>3} | {truncated}", offset + 1));
    }
    if lines.len() > MAX_LINES {
        out.push_str(&format!("\n... {} more line(s)", lines.len() - MAX_LINES));
    }
    out
}
