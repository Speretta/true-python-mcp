//! Cell addressing shared by the cell tools.
//!
//! A call targets a cell by a 0-based index (negative counts from the end),
//! or by a stable reference that survives reordering: the cell's `id` in a
//! Jupyter 4.5+ file, or its name (`def name():`) in a marimo file. An
//! explicit id or name always wins. A numeric string that matches neither is
//! read as an index, because fresh marimo cells have no id or name and models
//! routinely quote the only reference that exists. The fallback keeps a
//! notebook whose real id is `"1"` unambiguous: the id wins.
//!
//! A file that carries neither ids (Jupyter < 4.5) nor names (unnamed marimo
//! cells) answers with an error naming that fact rather than guessing.

use serde::Deserialize;

use crate::error::Error;
use crate::notebook::Cell;
use crate::tools::{JsonShape, OneOrManyItem, excerpt};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
#[schemars(untagged)]
pub enum CellRef {
    Index(isize),
    Name(String),
}

/// Resolves a batch of references to sorted, de-duplicated cell indexes:
/// every reference resolves against `cells` as they are now, then the list
/// is sorted and a repeated index is refused. `cell_delete` and
/// `cell_update` share this contract; it lives here with the rest of cell
/// addressing.
pub(crate) fn resolve_indices(cells: &[Cell], references: &[CellRef]) -> Result<Vec<usize>, Error> {
    let mut indices = Vec::with_capacity(references.len());
    for reference in references {
        indices.push(resolve_index(cells, reference)?);
    }
    indices.sort_unstable();
    if let Some(pair) = indices.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(Error::invalid_input(format!(
            "cell {} is listed twice",
            pair[0]
        )));
    }
    Ok(indices)
}

/// Resolves `reference` to a cell index in `cells`. Errors name what was
/// looked for and what the file can support: an unknown id/name, an ambiguous
/// one (two cells sharing it), a file whose cells carry no ids or names at
/// all, or an out-of-range index.
pub(crate) fn resolve_index(cells: &[Cell], reference: &CellRef) -> Result<usize, Error> {
    match reference {
        CellRef::Index(index) => resolve_signed_index(cells, *index, format!("cell index {index}")),
        CellRef::Name(name) => {
            let matches: Vec<usize> = cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.id() == Some(name) || cell.marimo_name() == Some(name))
                .map(|(index, _)| index)
                .collect();
            match matches.as_slice() {
                [only] => Ok(*only),
                [] => {
                    // Fresh marimo cells have no id or name, and a model that
                    // quotes the only reference it has means the index. Try
                    // it only after the id/name lookup missed, so a real id
                    // such as "1" still wins.
                    if let Ok(index) = name.parse::<isize>() {
                        return resolve_signed_index(
                            cells,
                            index,
                            format!(
                                "cell index {index} (from the numeric string {name:?}; numeric \
                                 strings are accepted when no id or name matches)"
                            ),
                        );
                    }
                    Err(Error::invalid_input(format!(
                        "no cell with id or name {name:?}; {}",
                        if cells
                            .iter()
                            .any(|cell| { cell.id().is_some() || cell.marimo_name().is_some() })
                        {
                            "use one of the ids/names this notebook has, or the index"
                        } else {
                            "this notebook's cells carry no ids or names — use the index"
                        }
                    )))
                }
                many => {
                    let indices: Vec<String> = many.iter().map(|index| index.to_string()).collect();
                    Err(Error::invalid_input(format!(
                        "{name:?} is ambiguous: {} cells match (indices {}); use the index",
                        many.len(),
                        indices.join(", ")
                    )))
                }
            }
        }
    }
}

/// The `cells` field accepts a JSON array of references or a string
/// containing that array. Element shapes are validated here so a float, a
/// boolean or a null gets the accepted form instead of serde's opaque
/// untagged-enum message.
impl JsonShape for Vec<CellRef> {
    const FIELD: &'static str = "cells";
    const EXPECTED: &'static str = "a JSON array of cell references (a 0-based integer \
        index, a Jupyter id, or a marimo name; a negative integer counts from the end)";
    const EXAMPLE: &'static str = "[2] or [\"d07cd600\"]";

    fn parse(value: serde_json::Value) -> Result<Self, String> {
        let serde_json::Value::Array(items) = value else {
            return Err(format!(
                "got {}, which is not a JSON array",
                excerpt(&value)
            ));
        };
        let mut references = Vec::with_capacity(items.len());
        for (position, item) in items.into_iter().enumerate() {
            let acceptable = match &item {
                serde_json::Value::Number(number) => number.as_i64().is_some(),
                serde_json::Value::String(_) => true,
                _ => false,
            };
            if !acceptable {
                return Err(format!(
                    "array item {position} is {}, but each item must be a 0-based integer \
                     index, a Jupyter id, or a marimo name",
                    excerpt(&item)
                ));
            }
            match serde_json::from_value::<CellRef>(item) {
                Ok(reference) => references.push(reference),
                Err(error) => {
                    return Err(format!(
                        "array item {position} is not a cell reference ({error}); use a \
                         0-based integer index, a Jupyter id, or a marimo name"
                    ));
                }
            }
        }
        Ok(references)
    }
}

/// One reference for the one-or-many `cells` fields: a single integer or
/// string is one element, an array is many.
impl OneOrManyItem for CellRef {
    const FIELD: &'static str = "cells";
    const ITEM: &'static str = "a cell reference (a 0-based integer index, a Jupyter id, or a marimo name; a negative integer counts from the end)";
    const EXAMPLE: &'static str = "2 or [2, \"d07cd600\"]";

    fn parse_item(value: serde_json::Value) -> Result<Self, String> {
        let acceptable = match &value {
            serde_json::Value::Number(number) => number.as_i64().is_some(),
            serde_json::Value::String(_) => true,
            _ => false,
        };
        if !acceptable {
            return Err(format!(
                "got {}, but a cell reference is a 0-based integer index, a Jupyter id, or a \
                 marimo name",
                excerpt(&value)
            ));
        }
        serde_json::from_value(value).map_err(|error| format!("not a cell reference ({error})"))
    }

    fn parse_bare_string(text: &str) -> Option<Result<Self, String>> {
        Some(Ok(Self::Name(text.to_string())))
    }
}

/// Whether `reference` reached `index` through a stable identifier: a
/// Jupyter cell id or a marimo cell name. A numeric string that fell back to
/// an index is positional, because no id or name matched it.
pub(crate) fn is_stable_ref(cells: &[Cell], reference: &CellRef, index: usize) -> bool {
    match reference {
        CellRef::Index(_) => false,
        CellRef::Name(name) => cells.get(index).is_some_and(|cell| {
            cell.id() == Some(name.as_str()) || cell.marimo_name() == Some(name.as_str())
        }),
    }
}

fn resolve_signed_index(cells: &[Cell], index: isize, label: String) -> Result<usize, Error> {
    let resolved = if index < 0 {
        cells.len() as isize + index
    } else {
        index
    };
    if resolved < 0 || resolved as usize >= cells.len() {
        return Err(Error::invalid_input(format!(
            "{label} out of bounds: the notebook has {} cell(s)",
            cells.len()
        )));
    }
    Ok(resolved as usize)
}

#[cfg(test)]
mod tests {
    use tpmcp_test_support::{Must, MustErr};

    use super::*;

    fn cell(id: Option<&str>, name: Option<&str>) -> Cell {
        let mut cell = Cell::from_text("code", "x = 1\n");
        if let Some(id) = id {
            cell.extra.insert("id".into(), id.into());
        }
        if let Some(name) = name {
            cell.extra.insert(
                "marimo".into(),
                serde_json::json!({"kind": "cell", "name": name}),
            );
        }
        cell
    }

    #[test]
    fn indices_count_from_both_ends() {
        let cells = vec![cell(None, None), cell(None, None), cell(None, None)];
        assert_eq!(resolve_index(&cells, &CellRef::Index(0)).must(), 0);
        assert_eq!(resolve_index(&cells, &CellRef::Index(2)).must(), 2);
        assert_eq!(resolve_index(&cells, &CellRef::Index(-1)).must(), 2);
        assert_eq!(resolve_index(&cells, &CellRef::Index(-3)).must(), 0);
        assert!(resolve_index(&cells, &CellRef::Index(3)).is_err());
        assert!(resolve_index(&cells, &CellRef::Index(-4)).is_err());
    }

    #[test]
    fn ids_and_names_resolve() {
        let cells = vec![
            cell(Some("abc123"), None),
            cell(None, Some("train_model")),
            cell(None, None),
        ];
        assert_eq!(
            resolve_index(&cells, &CellRef::Name("abc123".into())).must(),
            0
        );
        assert_eq!(
            resolve_index(&cells, &CellRef::Name("train_model".into())).must(),
            1
        );
    }

    #[test]
    fn batches_resolve_sorted_and_refuse_repeats() {
        let cells = vec![
            cell(Some("abc123"), None),
            cell(None, Some("train_model")),
            cell(None, None),
        ];
        // Resolution order does not matter: the answer is sorted.
        let indices =
            resolve_indices(&cells, &[CellRef::Index(2), CellRef::Name("abc123".into())]).must();
        assert_eq!(indices, vec![0, 2]);
        // An empty batch is the caller's decision (cell_delete refuses it
        // with its own message); the resolver itself has nothing to say.
        assert_eq!(resolve_indices(&cells, &[]).must(), Vec::<usize>::new());
        // Two references naming the same cell are refused, with the index.
        let error = resolve_indices(
            &cells,
            &[CellRef::Index(1), CellRef::Name("train_model".into())],
        )
        .must_err();
        assert!(
            error.to_string().contains("cell 1 is listed twice"),
            "{error}"
        );
    }

    #[test]
    fn unknown_and_ambiguous_references_are_named_errors() {
        // Two cells sharing one id (a corrupt file) must not guess.
        let cells = vec![cell(Some("dup"), None), cell(Some("dup"), None)];
        let error = resolve_index(&cells, &CellRef::Name("nope".into())).must_err();
        assert!(
            error.to_string().contains("no cell with id or name"),
            "{error}"
        );
        let error = resolve_index(&cells, &CellRef::Name("dup".into())).must_err();
        assert!(error.to_string().contains("ambiguous"), "{error}");

        let bare = vec![cell(None, None)];
        let error = resolve_index(&bare, &CellRef::Name("x".into())).must_err();
        assert!(
            error.to_string().contains("carry no ids or names"),
            "{error}"
        );

        // A numeric string that is out of range says it was read as an
        // index; the fallback is explicit, not a silent miss.
        let error = resolve_index(&bare, &CellRef::Name("7".into())).must_err();
        assert!(error.to_string().contains("out of bounds"), "{error}");
        assert!(error.to_string().contains("numeric string"), "{error}");
    }

    #[test]
    fn numeric_strings_resolve_as_indices_when_no_id_matches() {
        let cells = vec![cell(None, None), cell(None, None), cell(None, None)];
        assert_eq!(resolve_index(&cells, &CellRef::Name("0".into())).must(), 0);
        assert_eq!(resolve_index(&cells, &CellRef::Name("2".into())).must(), 2);
        assert_eq!(resolve_index(&cells, &CellRef::Name("-1".into())).must(), 2);
        assert!(resolve_index(&cells, &CellRef::Name("3".into())).is_err());
    }

    #[test]
    fn stable_references_are_ids_and_names_only() {
        let cells = vec![
            cell(Some("abc123"), None),
            cell(None, Some("train_model")),
            cell(None, None),
        ];
        assert!(!is_stable_ref(&cells, &CellRef::Index(0), 0));
        assert!(is_stable_ref(&cells, &CellRef::Name("abc123".into()), 0));
        assert!(is_stable_ref(
            &cells,
            &CellRef::Name("train_model".into()),
            1
        ));
        // A numeric string that resolves through the index fallback is
        // positional, even though the reference is a Name.
        assert!(!is_stable_ref(&cells, &CellRef::Name("2".into()), 2));
        // A numeric string that really is an id stays stable.
        let numeric_id = vec![cell(Some("2"), None)];
        assert!(is_stable_ref(&numeric_id, &CellRef::Name("2".into()), 0));
    }

    #[test]
    fn a_real_id_wins_over_a_numeric_string() {
        let cells = vec![cell(Some("1"), None), cell(None, None)];
        assert_eq!(resolve_index(&cells, &CellRef::Name("1".into())).must(), 0);
        let named = vec![cell(None, None), cell(None, Some("1"))];
        assert_eq!(resolve_index(&named, &CellRef::Name("1".into())).must(), 1);
    }
}
