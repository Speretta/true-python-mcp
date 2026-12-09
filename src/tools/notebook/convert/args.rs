//! Arguments for `notebook_convert` plus the two small enums the schema
//! advertises: the target format and the copy/move mode.

use std::path::PathBuf;

use serde::Deserialize;

use crate::render::Format;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ConvertTarget {
    Jupyter,
    Marimo,
    Markdown,
}

impl ConvertTarget {
    /// Infer the target from a `.ipynb`, `.py` or `.md` extension.
    pub(super) fn from_extension(path: &std::path::Path) -> Option<Self> {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("ipynb") => Some(Self::Jupyter),
            Some("py") => Some(Self::Marimo),
            Some("md") => Some(Self::Markdown),
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Jupyter => "jupyter",
            Self::Marimo => "marimo",
            Self::Markdown => "markdown",
        }
    }

    pub(super) fn notebook_format(self) -> Option<crate::notebook::Format> {
        match self {
            Self::Jupyter => Some(crate::notebook::Format::Jupyter),
            Self::Marimo => Some(crate::notebook::Format::Marimo),
            Self::Markdown => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ConvertMode {
    #[default]
    Copy,
    Move,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotebookConvertArgs {
    pub from_path: PathBuf,
    /// Target path; must not exist. The extension picks the format.
    pub path: PathBuf,
    /// Target format; inferred from the path extension; a conflict is an error.
    #[serde(default)]
    pub to: Option<ConvertTarget>,
    /// "copy" (default) keeps the source; "move" removes it after verification.
    #[serde(default)]
    pub mode: ConvertMode,
    /// Revision of from_path; required for move, optional read guard for copy.
    #[serde(default)]
    pub source_revision: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default = "default_true")]
    pub verify: bool,
    #[serde(default)]
    pub allow_lossy: bool,
    /// "markdown" (default) or "json".
    #[serde(default)]
    pub format: Format,
}

fn default_true() -> bool {
    true
}
