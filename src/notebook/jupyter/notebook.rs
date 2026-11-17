//! The format-neutral [`Notebook`] contract for Jupyter notebooks.

use serde_json::Value;

use super::super::{Cell, Finding, Notebook, check_index, check_insert_index, check_move_index};
use super::JupyterNotebook;
use super::check;
use crate::error::Error;

impl Notebook for JupyterNotebook {
    fn format_label(&self) -> String {
        format!("nbformat 4.{}", self.nbformat_minor())
    }

    fn cells(&self) -> &[Cell] {
        &self.cells
    }

    fn set_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        check_index(self.cells.len(), index)?;
        self.cells[index].set_source_text(text);
        Ok(())
    }

    fn insert(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        check_insert_index(self.cells.len(), index)?;
        let with_id = self.nbformat_minor() >= 5;
        self.cells
            .insert(index, Self::new_cell(cell_type, source, with_id));
        Ok(())
    }

    fn delete(&mut self, index: usize) -> Result<Cell, Error> {
        check_index(self.cells.len(), index)?;
        Ok(self.cells.remove(index))
    }

    fn move_cell(&mut self, from: usize, to: usize) -> Result<(), Error> {
        check_index(self.cells.len(), from)?;
        check_move_index(self.cells.len(), to)?;
        let cell = self.cells.remove(from);
        self.cells.insert(to, cell);
        Ok(())
    }

    fn move_cells(&mut self, indices: &[usize], dest: usize) -> Result<(), Error> {
        for &index in indices {
            check_index(self.cells.len(), index)?;
        }
        let post_len = self.cells.len() - indices.len();
        if dest > post_len {
            return Err(Error::invalid_input(format!(
                "destination index {dest} out of bounds: the notebook has {post_len} cells after moving {} cells",
                indices.len()
            )));
        }
        let mut moved = Vec::with_capacity(indices.len());
        for &index in indices.iter().rev() {
            moved.push(self.cells.remove(index));
        }
        moved.reverse();
        for (offset, cell) in moved.into_iter().enumerate() {
            self.cells.insert(dest + offset, cell);
        }
        Ok(())
    }

    fn set_type(&mut self, index: usize, cell_type: &str) -> Result<(), Error> {
        check_index(self.cells.len(), index)?;
        let cell = &mut self.cells[index];
        let was_code = cell.is_code();
        cell.cell_type = cell_type.to_string();
        match (was_code, cell.is_code()) {
            (false, true) => {
                cell.extra
                    .entry("outputs".to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                cell.extra
                    .entry("execution_count".to_string())
                    .or_insert(Value::Null);
                // A code cell has no `attachments` field in the nbformat
                // schema; keeping it would make check report
                // `unexpected-field`. The conversion discloses the drop.
                cell.extra.remove("attachments");
            }
            (true, false) => {
                cell.extra.remove("outputs");
                cell.extra.remove("execution_count");
            }
            _ => {}
        }
        Ok(())
    }

    fn clear_outputs(&mut self, index: Option<usize>) -> Result<Vec<usize>, Error> {
        match index {
            Some(index) => {
                check_index(self.cells.len(), index)?;
                if !self.cells[index].is_code() {
                    return Err(Error::invalid_input(format!(
                        "cell {index} is {}, only code cells have outputs",
                        self.cells[index].cell_type
                    )));
                }
                clear_cell(&mut self.cells[index]);
                Ok(vec![index])
            }
            None => {
                // One pass: clear each code cell and record its index.
                let mut cleared = Vec::new();
                for (index, cell) in self.cells.iter_mut().enumerate() {
                    if cell.is_code() {
                        clear_cell(cell);
                        cleared.push(index);
                    }
                }
                Ok(cleared)
            }
        }
    }

    fn serialize(&self) -> String {
        self.to_string_canonical()
    }

    fn check(&self) -> Vec<Finding> {
        check::check(self)
    }
}

fn clear_cell(cell: &mut Cell) {
    cell.extra
        .insert("outputs".into(), Value::Array(Vec::new()));
    cell.extra.insert("execution_count".into(), Value::Null);
}
