//! The notebook formats tpmcp can create and the extension mapping.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jupyter,
    Marimo,
}

/// Infer the notebook format from a file extension: `.ipynb` is Jupyter,
/// `.py` is marimo.
pub fn format_from_extension(path: &std::path::Path) -> Option<Format> {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("ipynb") => Some(Format::Jupyter),
        Some("py") => Some(Format::Marimo),
        _ => None,
    }
}
