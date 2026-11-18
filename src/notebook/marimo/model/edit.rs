//! marimo cell mutations: metadata, duplication and restore.

use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use super::super::check::header::HeaderSignature;
use super::super::create::{new_app_cell, reject_block_wrapper};
use super::{Kind, MarimoNotebook};
use crate::error::Error;
use crate::notebook::{
    Cell, DuplicateOutcome, RenameOutcome, RestoreOutcome, check_index, check_insert_index,
};

/// Module-level names a marimo cell may not take: `app` is the `marimo.App`
/// binding, `marimo` the import, and `setup` the label the setup cell has in
/// function definitions. A `def` under any of them shadows a name the file
/// itself relies on.
const RESERVED_CELL_NAMES: [&str; 3] = ["app", "marimo", "setup"];

/// The form the Python parser stores for an identifier: CPython applies NFKC
/// normalization to every identifier (`ａｐｐ` becomes `app`), so a name must
/// be validated, compared and written in that form. Comparing the raw string
/// would let a compatibility spelling pass a reserved-name or duplicate check
/// while the file stored the folded name, and the tool would then report a
/// name the file does not carry.
pub(super) fn normalized_cell_name(name: &str) -> String {
    name.nfkc().collect()
}

/// Check a name the caller is choosing now, already NFKC-normalized: it must
/// form a Python function definition, must not be the anonymous `_` / `__`
/// slot or a dunder tpmcp does not create, and must not be one of the
/// module's own bindings.
fn check_new_cell_name(name: &str) -> Result<(), Error> {
    validate_definition(name)?;
    if name == "_" || name == "__" {
        return Err(Error::invalid_input(format!(
            "cell name {name:?} is marimo's anonymous placeholder; pass an empty name to clear \
             a cell's name or pick a real name"
        )));
    }
    if name.starts_with("__") {
        return Err(Error::invalid_input(format!(
            "cell name {name:?} starts with `__`: this call accepts no dunder name; restore a \
             deleted cell to keep one"
        )));
    }
    if RESERVED_CELL_NAMES.contains(&name) {
        return Err(Error::invalid_input(format!(
            "cell name {name:?} is reserved in a marimo module (app, marimo and setup are the \
             module's own bindings); pick another name"
        )));
    }
    Ok(())
}

/// The name a restore payload carries, split into the spelling the `def` line
/// needs and the name every read reports.
///
/// The two differ only for a compatibility spelling whose NFKC form is a
/// Python keyword: `def ｃｌａｓｓ()` is valid Python and stores `class`, while
/// writing the normalized `def class()` would not parse.
pub(super) struct RestoredName {
    /// The `def` name bytes to write.
    pub(super) header: String,
    /// The NFKC form, which is what the parser reports and tools address.
    pub(super) stored: String,
}

/// The name a restore payload carries. The caller is not choosing a new name
/// here, so the previous version's acceptance test applies unchanged: a valid
/// Python identifier that parses as a function definition. Only `_` / `__`
/// (marimo's anonymous slot) is dropped, and reserved module names and dunder
/// prefixes, legal in an older payload, are written back.
pub(super) fn restore_cell_name(name: &str) -> Result<Option<RestoredName>, Error> {
    // The test every version has applied to a payload name: lexical validity
    // plus a parseable definition. `is_identifier` alone would accept a
    // keyword written with compatibility characters, so the parse stays.
    if !ruff_python_stdlib::identifiers::is_identifier(name)
        || ruff_python_parser::parse_module(&format!("def {name}(): pass\n")).is_err()
    {
        return Err(Error::invalid_input(format!(
            "the deleted cell's name {name:?} is not a valid Python function name, so the cell \
             cannot be rebuilt with it"
        )));
    }
    let stored = normalized_cell_name(name);
    if stored == "_" || stored == "__" {
        return Ok(None);
    }
    // The normalized spelling is written when it is a valid identifier. When
    // it is a keyword (a full-width `ｃｌａｓｓ` stores `class`), the payload's
    // spelling is the only one that parses; a read still reports the NFKC
    // name.
    let header = if ruff_python_stdlib::identifiers::is_identifier(&stored) {
        stored.clone()
    } else {
        name.to_string()
    };
    Ok(Some(RestoredName { header, stored }))
}

/// Why a restored cell's name is hazardous, and what follows. A reserved
/// module binding shadows `app`, `marimo` or `setup`, so a later `@app.cell`
/// (or the run guard) raises at load. A name whose NFKC form cannot be a
/// definition (a full-width `ｃｌａｓｓ` stores the keyword `class`) can only
/// be written with the payload's spelling, so a tool that rewrites the `def`
/// line would produce unparseable Python. `None` for a normal name.
pub(crate) fn name_hazard(raw: &str, stored: &str) -> Option<String> {
    if RESERVED_CELL_NAMES.contains(&stored) {
        return Some(format!(
            "the payload's name `{stored}` is a marimo module binding; the restored cell shadows \
             it, so a later @app.cell (or the run guard) raises at load. Rename the cell \
             (cell_update.name) if the file must run"
        ));
    }
    if ruff_python_stdlib::identifiers::is_identifier(stored) {
        return None;
    }
    let kind = if ruff_python_stdlib::keyword::is_keyword(stored) {
        "a Python keyword"
    } else {
        "not a valid Python identifier"
    };
    Some(format!(
        "the payload's name {raw:?} normalizes to `{stored}`, {kind}, so the def line keeps the \
         payload's spelling. cell_duplicate drops the name on a copy; rename the cell before \
         rewriting its def line"
    ))
}

/// Whether a name may be copied onto a second cell. A marimo module binding
/// would shadow `app`/`marimo`/`setup` (and a later `@app.cell` then raises),
/// and a name whose normalized form is not a valid identifier cannot be
/// written as a `def` line. Such a copy is made anonymous instead.
fn copyable_cell_name(name: &str) -> bool {
    !RESERVED_CELL_NAMES.contains(&name) && ruff_python_stdlib::identifiers::is_identifier(name)
}

/// The parser's definition check shared by both name paths: an identifier and
/// not a keyword. `is_identifier` rejects Python's keywords too, which covers
/// `None`, `True` and `False`: `def None():` is a syntax error.
fn validate_definition(name: &str) -> Result<(), Error> {
    if ruff_python_stdlib::identifiers::is_identifier(name) {
        return Ok(());
    }
    Err(Error::invalid_input(format!(
        "cell name {name:?} cannot form a Python function definition: it must be an \
         identifier and not a keyword (None, True and False included). Pick a name"
    )))
}

impl MarimoNotebook {
    pub fn set_metadata(
        &mut self,
        _index: usize,
        _metadata: Map<String, Value>,
    ) -> Result<Value, Error> {
        Err(Error::invalid_input(
            "marimo cell configuration lives in code (the @app.cell decorator arguments), \
             not in a metadata object; cell_set_metadata supports Jupyter notebooks only",
        ))
    }

    /// Duplicate one app cell immediately after itself. The copy is rebuilt
    /// from the source and keeps the original's header (its `def name(...)`
    /// wrapper, with parameters the copy's refs still justify) and the return
    /// the source carries: a return-only cell is nothing but that header and
    /// its return, so dropping either would duplicate an empty cell. A name
    /// that is a marimo module binding or that a `def` line cannot carry (a
    /// restored full-width `ｃｌａｓｓ` stores `class`) is dropped from the
    /// copy, so the copy is anonymous and the file never gains a def line
    /// that shadows `app` or cannot parse. The answer reports the drop. A
    /// setup/function/class block is refused: duplicating its body would
    /// change what it is.
    pub(crate) fn duplicate_cell(
        &mut self,
        index: usize,
        with_outputs: bool,
    ) -> Result<DuplicateOutcome, Error> {
        check_index(self.cells.len(), index)?;
        if with_outputs {
            return Err(Error::invalid_input(
                "marimo notebooks store no outputs; with_outputs applies to Jupyter only",
            ));
        }
        if !matches!(self.metas[index].kind, Kind::AppCell) {
            return Err(Error::invalid_input(format!(
                "cell {index} is a marimo {} block; only an app cell can be duplicated",
                self.metas[index].kind.label()
            )));
        }
        let source = self.cells[index].source_text().to_string();
        // A restored legacy name can be a module binding or a name a `def`
        // line cannot carry; the copy is anonymous instead of writing a line
        // that shadows `app` or cannot parse. The tool reports the drop.
        let name = self.cells[index]
            .marimo_name()
            .filter(|name| copyable_cell_name(name))
            .map(str::to_string);
        let (cell, meta) = if self.cells[index].is_markdown() {
            self.new_markdown_cell(&source, name.as_deref())
        } else {
            new_app_cell(&source, name.as_deref())
        };
        let at = index + 1;
        self.insert_cell(at, cell, meta);
        self.canonicalize_after_edit(at, None);
        Ok(DuplicateOutcome {
            index: at,
            id: None,
        })
    }

    /// Name or rename one app cell: `name` is the new name, and an empty
    /// string clears it back to marimo's anonymous `def _()`. The name is
    /// NFKC-normalized first, the form the Python parser stores, so a
    /// compatibility spelling cannot pass the reserved-name or duplicate
    /// check while the file carries the folded name; the tool reports the
    /// stored spelling when it differs from the request. Only the `def` name
    /// changes: the decorator lines and their arguments, `async`, the
    /// parameter list text and the return annotation stay byte-identical,
    /// and the captured block is spliced so an unedited cell keeps its body
    /// bytes too. Both name carriers move together: `Cell.extra["marimo"]
    /// ["name"]` (addressing and reads) and `CellMeta::header` (the file). A
    /// cell that already has the requested name is a no-op the tool reports
    /// without a write.
    pub(crate) fn rename_cell(&mut self, index: usize, name: &str) -> Result<RenameOutcome, Error> {
        check_index(self.cells.len(), index)?;
        if !matches!(self.metas[index].kind, Kind::AppCell) {
            return Err(Error::invalid_input(format!(
                "cell {index} is a marimo {} block; only an app cell can be named",
                self.metas[index].kind.label()
            )));
        }
        let previous_name = self.cells[index].marimo_name().map(str::to_string);
        let requested = (!name.is_empty()).then(|| normalized_cell_name(name));
        if previous_name.as_deref() == requested.as_deref() {
            return Ok(RenameOutcome {
                index,
                previous_name,
                name: requested,
                renamed: false,
                header: self.metas[index].header.clone(),
            });
        }
        if let Some(new_name) = &requested {
            check_new_cell_name(new_name)?;
            if let Some(holder) = self.name_holder(new_name, Some(index)) {
                return Err(Error::invalid_input(format!(
                    "cell {holder} already uses the name {new_name:?}; a name addresses one cell, \
                     so pick a name no other cell has"
                )));
            }
        }
        let def_name = requested.as_deref().unwrap_or("_");
        let renamed_header = HeaderSignature::rename_def(&self.metas[index].header, def_name)
            .ok_or_else(|| {
                Error::invalid_input(format!(
                    "cell {index}'s header is not a function definition this tool can rename; \
                     repair its signature and retry"
                ))
            })?;
        let meta = &mut self.metas[index];
        if !meta.edited && meta.block.starts_with(meta.header.as_str()) {
            // An unedited cell serializes from its captured bytes; splice the
            // name there too, so the rename cannot re-indent the body or
            // normalize a markdown cell's wrapper.
            let tail = meta.block[meta.header.len()..].to_string();
            meta.block = format!("{renamed_header}{tail}");
        } else {
            meta.edited = true;
        }
        meta.header = renamed_header.clone();
        set_marimo_name(&mut self.cells[index], requested.as_deref());
        Ok(RenameOutcome {
            index,
            previous_name,
            name: requested,
            renamed: true,
            header: renamed_header,
        })
    }

    /// The index of a cell that already carries `name`, other than `except`.
    pub(super) fn name_holder(&self, name: &str, except: Option<usize>) -> Option<usize> {
        self.cells
            .iter()
            .enumerate()
            .find(|(index, cell)| Some(*index) != except && cell.marimo_name() == Some(name))
            .map(|(index, _)| index)
    }

    /// Restore a cell deleted by `cell_delete`. marimo has no ids, metadata
    /// objects or outputs: an app code or markdown cell is rebuilt from the
    /// payload's source, and a named cell keeps its `def name()` wrapper.
    /// The name is the identity a repeat can match: an identical cell under it
    /// is the earlier restore and answers `already_present`, while a different
    /// cell under the name is refused, because two cells sharing a name make
    /// every call that addresses the cell by name ambiguous (marimo itself
    /// loads such a file). A setup, function, class, unparsable
    /// or broken block is refused because rebuilding its body would silently
    /// change its kind. An anonymous cell has no identity to match, so the
    /// outcome sets `idempotent: false` and the tool warns that a retry adds a
    /// second copy.
    pub(crate) fn restore_cell(
        &mut self,
        index: usize,
        cell_type: &str,
        source: &str,
        extra: std::collections::BTreeMap<String, Value>,
    ) -> Result<RestoreOutcome, Error> {
        if !matches!(cell_type, "code" | "markdown") {
            return Err(Error::invalid_input(format!(
                "marimo notebooks do not support {cell_type} cells"
            )));
        }
        let kind = extra
            .get("marimo")
            .and_then(|marimo| marimo.get("kind"))
            .and_then(Value::as_str);
        if let Some(kind) = kind
            && kind != "cell"
        {
            return Err(Error::invalid_input(format!(
                "the deleted cell was a marimo {kind} block; cell_restore rebuilds app code and \
                 markdown cells only, so a {kind} block cannot be put back faithfully. Re-create \
                 it from the original source"
            )));
        }
        // The cell name is part of the app cell's identity: the payload of a
        // named cell carries it, and dropping it would rename the rebuilt
        // `def foo():` to `def _():`. The payload is not a name the caller is
        // choosing now, so the permissive payload rules apply: every name an
        // older version accepted restores, and only `_` / `__` (the anonymous
        // slot) is dropped. NFKC normalization keeps the stored name equal to
        // what the parser reports.
        let restored = match extra
            .get("marimo")
            .and_then(|marimo| marimo.get("name"))
            .and_then(Value::as_str)
        {
            Some(raw) => restore_cell_name(raw)?,
            None => None,
        };
        // The name a read reports, and the spelling the `def` line needs.
        let name = restored.as_ref().map(|name| name.stored.as_str());
        let header_name = restored.as_ref().map(|name| name.header.as_str());
        // marimo has no ids: a cell's name is the stable reference every
        // tool addresses it by, so two cells under one name make each of
        // those calls ambiguous (marimo itself accepts the file). A repeat
        // restore of the SAME cell must not fail on its own earlier copy:
        // when the cell under that name stores the payload's body, it is
        // that copy and the restore is a no-op. A different cell under the
        // name is refused.
        let dropped_fields: Vec<String> = extra.into_keys().filter(|key| key != "marimo").collect();
        if let Some(name) = name
            && let Some(existing) = self
                .cells
                .iter()
                .position(|cell| cell.marimo_name() == Some(name))
        {
            if self.stored_form_matches(existing, cell_type, source) {
                return Ok(RestoreOutcome {
                    dropped_fields,
                    already_present: true,
                    existing_index: Some(existing),
                    idempotent: true,
                    ..RestoreOutcome::default()
                });
            }
            return Err(Error::invalid_input(format!(
                "a marimo cell named {name:?} already exists (cell {existing}); restoring this \
                 payload would give two cells one name, so every call that addresses a cell by \
                 that name would be ambiguous. Rename or remove the existing cell (cell_update \
                 with name), or adjust the payload's name, then restore"
            )));
        }
        check_insert_index(self.cells.len(), index)?;
        let (mut cell, meta) = if cell_type == "markdown" {
            self.new_markdown_cell(source, header_name)
        } else {
            reject_block_wrapper(source)?;
            new_app_cell(source, header_name)
        };
        if let Some(restored) = &restored {
            // A compatibility spelling whose NFKC form is a keyword writes
            // the spelling in the header but stores the name a read reports.
            set_marimo_name(&mut cell, Some(&restored.stored));
        }
        self.insert_cell(index, cell, meta);
        self.canonicalize_after_edit(index, None);
        Ok(RestoreOutcome {
            dropped_fields,
            // An anonymous cell has no identity: a repeat cannot match it.
            idempotent: name.is_some(),
            ..RestoreOutcome::default()
        })
    }

    /// Whether cell `index` already stores what a restore payload would
    /// rebuild: an app cell of the same type with the same body. The payload's
    /// name found it; the kind check keeps a function or class block that
    /// happens to reuse the name from passing as the app cell.
    fn stored_form_matches(&self, index: usize, cell_type: &str, source: &str) -> bool {
        matches!(self.metas[index].kind, Kind::AppCell)
            && self.cells[index].cell_type == cell_type
            && self.cells[index].source_text().as_ref() == source
    }

    /// marimo stores no outputs: the note a search with an output scope
    /// reports instead of a clean "nothing failed" or "no output matches".
    pub fn outputs_absent_note(&self) -> Option<String> {
        Some(
            "marimo files store no outputs: output-scope matching and only_failed \
             have nothing to look at here"
                .to_string(),
        )
    }
}

/// Set or clear the name carrier in `Cell.extra["marimo"]["name"]` that reads
/// and addressing use. The file carrier is [`super::CellMeta::header`]: a
/// rename updates both, or the in-memory view and the bytes disagree.
fn set_marimo_name(cell: &mut Cell, name: Option<&str>) {
    let mut info = cell
        .extra
        .get("marimo")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match name {
        Some(name) => info.insert("name".into(), Value::String(name.to_string())),
        None => info.remove("name"),
    };
    cell.extra.insert("marimo".into(), Value::Object(info));
}
