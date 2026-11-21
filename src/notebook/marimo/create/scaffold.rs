//! The empty-file scaffold: the header, the run guard, the `mo` import fixup
//! markdown cells need, and the PEP 723 inline metadata a created file carries.

use super::super::{MarimoNotebook, Segment};
use crate::error::Error;
use crate::notebook::Notebook;

/// Version stamped into newly created marimo files. Inert metadata: marimo
/// never validates it and refreshes it on its next save, so a stale value
/// cannot affect compatibility. Bump only for cosmetic freshness.
pub const MARIMO_VERSION: &str = "0.25.2";

/// The import markdown cells need: every `mo.md(...)` cell takes `mo` as a
/// graph reference, and marimo's own converter adds this cell when a file
/// gains markdown cells without a definition of `mo`.
/// The scaffold import marimo's converter (and [`MarimoNotebook::ensure_mo_definition`])
/// injects for markdown cells: its body shape identifies the scaffold cell.
pub(in crate::notebook::marimo) const MO_IMPORT: &str = "import marimo as mo";

impl MarimoNotebook {
    /// A new empty marimo notebook (header + run guard, no cells). When
    /// `dependencies` or `requires_python` is supplied, a PEP 723
    /// `# /// script` block is emitted above `import marimo`.
    pub(crate) fn create(dependencies: Option<&[String]>, requires_python: Option<&str>) -> Self {
        let header = pep723_header(dependencies, requires_python).unwrap_or_default();
        let head = format!(
            "{header}import marimo\n\n__generated_with = \"{MARIMO_VERSION}\"\napp = marimo.App()\n"
        );
        Self {
            cells: Vec::new(),
            metas: Vec::new(),
            segments: vec![
                Segment::Lit(head),
                // The header literal ends with a newline, so the gap to the
                // run guard is two newlines (two blank lines), the spacing
                // marimo writes between its header and the first block.
                Segment::Lit("\n\n".to_string()),
                Segment::Lit("if __name__ == \"__main__\":\n    app.run()\n".to_string()),
            ],
            version: Some(MARIMO_VERSION.to_string()),
            recovery_view: false,
        }
    }

    /// The after-mutation fixups: when the mutation at `index` introduced a
    /// markdown cell, make sure the file defines `mo`, the same scaffold
    /// marimo's own converter adds, and disclose the scaffold cell in the
    /// result. A no-op otherwise.
    pub(crate) fn finalize_mutation(&mut self, index: usize) -> Result<Vec<String>, Error> {
        if !self.cells[index].is_markdown() {
            return Ok(Vec::new());
        }
        Ok(self.ensure_mo_definition()?.into_iter().collect())
    }

    /// Inject the `import marimo as mo` cell that marimo's own converter adds:
    /// markdown cells call `mo.md(...)`, and a file where no cell binds `mo`
    /// fails with a NameError in the marimo runtime even though it parses and
    /// compiles. Returns the warning announcing the added cell, or `None`
    /// when nothing was needed.
    pub(crate) fn ensure_mo_definition(&mut self) -> Result<Option<String>, Error> {
        // The same predicate check.rs's missing-mo finding guards on, so the
        // auto-fix repairs exactly the notebooks the check flags.
        if self.has_markdown_cell() && !self.defines("mo") {
            self.insert(0, "code", MO_IMPORT)?;
            return Ok(Some(format!(
                "added a first cell `{MO_IMPORT}`: markdown cells need a definition of `mo` \
                 to run in marimo"
            )));
        }
        Ok(None)
    }
}

/// The PEP 723 inline-metadata header a created marimo file carries when the
/// caller supplies `dependencies` or `requires_python`. Emitted above
/// `import marimo`, matching marimo's own serializer (`tomlkit.dumps` wrapped
/// in the `# /// script` markers): a double-quoted `requires-python`, a
/// single-line double-quoted `dependencies` array, the closing marker, and the
/// one blank line marimo writes between the header and the import. `None`
/// when neither is supplied, so the default scaffold stays byte-identical.
fn pep723_header(dependencies: Option<&[String]>, requires_python: Option<&str>) -> Option<String> {
    if dependencies.is_none() && requires_python.is_none() {
        return None;
    }
    let mut lines = vec!["# /// script".to_string()];
    if let Some(python) = requires_python {
        lines.push(format!("# requires-python = {}", toml_string(python)));
    }
    if let Some(deps) = dependencies {
        let quoted: Vec<String> = deps.iter().map(|dep| toml_string(dep)).collect();
        lines.push(format!("# dependencies = [{}]", quoted.join(", ")));
    }
    lines.push("# ///".to_string());
    Some(format!("{}\n\n", lines.join("\n")))
}

/// Quote a value for a double-quoted TOML basic string: escape `\` and `"`,
/// the only escapes a PEP 723 dependency spec or version range can contain.
fn toml_string(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}
