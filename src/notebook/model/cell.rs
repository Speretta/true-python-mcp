//! The shared cell and source model: one cell shape for every notebook
//! format, with the source stored in the form the file used.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeMap;

use serde_json::Value;

/// One notebook cell. `extra` carries the format-specific fields verbatim
/// (Jupyter: `id`/`metadata`/`outputs`/`execution_count`; marimo: its own
/// kind/name/config), and source edits never touch it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub cell_type: String,
    pub source: SourceText,
    pub extra: BTreeMap<String, Value>,
}

impl Cell {
    /// A cell of `cell_type` whose source is the canonical line split of
    /// `text`, with no format extras.
    pub fn from_text(cell_type: impl Into<String>, text: &str) -> Self {
        Self {
            cell_type: cell_type.into(),
            source: SourceText::from_lines(SourceText::split_canonical(text)),
            extra: BTreeMap::new(),
        }
    }

    pub fn is_code(&self) -> bool {
        self.cell_type == "code"
    }

    pub fn is_markdown(&self) -> bool {
        self.cell_type == "markdown"
    }

    /// The cell's full source text (see [`SourceText::text`]).
    pub fn source_text(&self) -> Cow<'_, str> {
        self.source.text()
    }

    /// Replace the source, normalizing it to canonical lines.
    pub fn set_source_text(&mut self, text: &str) {
        self.source = SourceText::from_lines(SourceText::split_canonical(text));
    }

    /// Jupyter cell id (nbformat 4.5+), when present.
    pub fn id(&self) -> Option<&str> {
        self.extra.get("id").and_then(Value::as_str)
    }

    /// Jupyter execution count; `None` when absent or null (never run).
    pub fn execution_count(&self) -> Option<u64> {
        self.extra.get("execution_count").and_then(Value::as_u64)
    }

    /// Jupyter's `execution_count` field verbatim (`null` until the cell
    /// has run), for the JSON view that echoes it untyped.
    pub fn raw_execution_count(&self) -> Option<&Value> {
        self.extra.get("execution_count")
    }

    /// Jupyter cell outputs; empty for non-code cells and for marimo.
    pub fn outputs(&self) -> &[Value] {
        self.extra
            .get("outputs")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// marimo block kind (`cell`, `setup`, `function`, `class`, `unparsable`,
    /// `broken`); `None` for Jupyter cells.
    pub fn marimo_kind(&self) -> Option<&str> {
        self.extra
            .get("marimo")
            .and_then(|marimo| marimo.get("kind"))
            .and_then(Value::as_str)
    }

    /// The cell's name in a marimo file (`def name():`), `None` for unnamed
    /// cells and Jupyter files. Like Jupyter's `id`, a name is a stable
    /// reference that survives reordering.
    pub fn marimo_name(&self) -> Option<&str> {
        self.extra
            .get("marimo")
            .and_then(|marimo| marimo.get("name"))
            .and_then(Value::as_str)
    }

    /// The cell's stable reference: the Jupyter id when present, else the
    /// marimo cell name. Like either alone, it survives reordering.
    pub fn stable_ref(&self) -> Option<&str> {
        self.id().or_else(|| self.marimo_name())
    }

    /// The block label shown next to the cell type when the cell is not the
    /// plain kind of its format (`None` for Jupyter cells and for a plain
    /// marimo app cell).
    pub fn block_label(&self) -> Option<&str> {
        self.marimo_kind().filter(|kind| *kind != "cell")
    }
}

/// Cell source in the representation the file used. Jupyter files store
/// either a single string or an array of lines; other formats use `Lines`.
#[derive(Debug, Clone)]
pub enum SourceText {
    Str(String),
    Lines {
        /// The lines exactly as the file stored them (terminators intact), so
        /// serialization reproduces the original bytes.
        lines: Vec<String>,
        /// The concatenation of `lines`, cached on first read so [`SourceText::text`]
        /// is a borrow rather than a fresh allocation on every call.
        joined: OnceCell<String>,
    },
}

impl SourceText {
    /// The full source text: borrowed when stored as a single string,
    /// concatenated (and cached) when stored as lines.
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Str(text) => Cow::Borrowed(text),
            Self::Lines { lines, joined } => {
                Cow::Borrowed(joined.get_or_init(|| lines.concat()).as_str())
            }
        }
    }

    /// A [`SourceText::Lines`] whose joined text is computed lazily on first
    /// [`SourceText::text`](Self::text). `lines` is immutable after construction — every
    /// mutation replaces the whole [`SourceText`] — so the cache never goes
    /// stale.
    pub fn from_lines(lines: Vec<String>) -> Self {
        Self::Lines {
            lines,
            joined: OnceCell::new(),
        }
    }

    /// Split after every `\n` (CRLF stays attached to its line), dropping a
    /// trailing empty chunk; nbformat's canonical line form.
    pub fn split_canonical(text: &str) -> Vec<String> {
        text.split_inclusive('\n').map(String::from).collect()
    }
}

impl PartialEq for SourceText {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Str(left), Self::Str(right)) => left == right,
            // Ignore the `joined` cache: it is derived from `lines`, so two
            // equal sources may still differ in whether it has been filled.
            (Self::Lines { lines: left, .. }, Self::Lines { lines: right, .. }) => left == right,
            _ => false,
        }
    }
}
