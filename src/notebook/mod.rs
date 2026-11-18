//! Notebook document model shared by all supported formats.
//!
//! Each format lives in a sibling module and implements [`Notebook`];
//! [`open`] detects the format from file content and [`create`] builds new
//! documents, both returning [`AnyNotebook`], a statically dispatched enum
//! of the supported formats. Tools and rendering only ever see this API, so
//! adding a format means adding a module, one arm in each of those two
//! functions, and one `AnyNotebook` variant (whose missing match arms the
//! compiler then reports everywhere).

mod any;
mod convert;
mod engine;
mod jupyter;
mod marimo;
mod model;

pub use any::AnyNotebook;
pub use convert::Converted;
pub use engine::{EngineSource, engine_view};
pub use jupyter::JupyterNotebook;
pub use jupyter::TypeDrop;
pub(crate) use jupyter::{CellMap, MimePart, OutputView};
pub use marimo::parse::is_marimo;
pub(crate) use marimo::{LintPolicy, Verdict, name_hazard};
pub use marimo::{MARIMO_VERSION, MarimoNotebook};
pub use model::check_index;
pub use model::{Cell, Finding, Format, Notebook, Severity, SourceText, format_from_extension};
pub use model::{DuplicateOutcome, RenameOutcome, RestoreOutcome};
pub(crate) use model::{check_insert_index, check_move_index};

/// Detect the format and parse.
pub fn open(content: &str) -> Result<AnyNotebook, String> {
    if content.trim_start().starts_with('{') {
        return Ok(AnyNotebook::Jupyter(JupyterNotebook::parse(content)?));
    }
    if marimo::parse::is_marimo(content) {
        return Ok(AnyNotebook::Marimo(marimo::MarimoNotebook::parse(content)?));
    }
    Err("not a recognized notebook: expected .ipynb JSON or a marimo .py file".to_string())
}

pub fn create(format: Format) -> AnyNotebook {
    create_with_dependencies(format, None, None)
}

/// [`create`] for a fresh marimo file with a PEP 723 `# /// script` header:
/// `dependencies` and `requires_python` name the inline script metadata block
/// emitted above `import marimo`. A `None` for either omits that key, and
/// both `None` reproduces the default scaffold. Jupyter targets have no PEP
/// 723 form, so the arguments are ignored there; callers that supplied them
/// for a Jupyter target reject before reaching this function.
pub fn create_with_dependencies(
    format: Format,
    dependencies: Option<&[String]>,
    requires_python: Option<&str>,
) -> AnyNotebook {
    match format {
        Format::Jupyter => AnyNotebook::Jupyter(JupyterNotebook::new()),
        Format::Marimo => AnyNotebook::Marimo(marimo::MarimoNotebook::create(
            dependencies,
            requires_python,
        )),
    }
}
