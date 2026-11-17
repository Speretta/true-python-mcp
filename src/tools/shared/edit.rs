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
    let occurrences = source.matches(old_string).count();
    if occurrences == 0 {
        let note = match mode {
            EditMode::File => "",
            EditMode::CellBody => {
                "\nnote: a notebook cell stores its body only, without the block header or the \
                 file indentation; an old_string copied from a whole @app.cell / @app.function \
                 block carries text this cell does not contain"
            }
        };
        return Err(Error::invalid_input(format!(
            "old_string not found in {context}{note}\n{}",
            preview(source)
        )));
    }
    if occurrences > 1 && !replace_all {
        return Err(Error::invalid_input(format!(
            "old_string occurs {occurrences} times in {context}; add more context \
             or set replace_all=true"
        )));
    }
    Ok(if replace_all {
        source.replace(old_string, new_string)
    } else {
        source.replacen(old_string, new_string, 1)
    })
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
