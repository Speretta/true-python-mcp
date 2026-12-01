//! The format-neutral [`Notebook`] contract for marimo files.

use crate::error::Error;
use crate::notebook::{Cell, Finding, Notebook, check_index, check_insert_index, check_move_index};

use super::super::check;
use super::super::create::{
    new_app_cell, reject_block_wrapper, strip_hide_code, to_markdown_header,
};
use super::super::parse::indent;
use super::{CellMeta, Kind, MarimoNotebook, MdInfo, Segment};

impl Notebook for MarimoNotebook {
    fn format_label(&self) -> String {
        match &self.version {
            Some(version) => format!("marimo {version}"),
            None => "marimo".to_string(),
        }
    }

    fn cells(&self) -> &[Cell] {
        &self.cells
    }

    fn set_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        check_index(self.cells.len(), index)?;
        if !self.metas[index].kind.editable() {
            return Err(Error::invalid_input(
                if matches!(self.metas[index].kind, Kind::Broken) {
                    format!(
                        "cell {index} has a syntax error and is read-only; \
                     repair its Python syntax to edit it here"
                    )
                } else {
                    format!(
                        "cell {index} is a marimo {} block; editing it is not supported",
                        self.metas[index].kind.label()
                    )
                },
            ));
        }
        if self.metas[index].md.is_none() {
            // A pasted whole block would nest inside the generated one.
            reject_block_wrapper(text)
                .map_err(|error| Error::invalid_input(format!("cell {index}: {error}")))?;
        }
        let before = self.cells[index].source_text().into_owned();
        if self.metas[index].md.is_none() {
            // Python bodies remember which lines lacked the fixed indent; the
            // memory must follow the edit. Markdown sources are re-wrapped
            // wholesale and need none.
            let memory = indent::remap_indent_memory(
                &before,
                self.metas[index].indent_memory.as_deref(),
                text,
            );
            self.metas[index].indent_memory = memory;
        }
        self.cells[index].set_source_text(text);
        self.metas[index].edited = true;
        if self.metas[index].md.is_some() {
            // marimo 0.26.0 strips the bare return from a markdown cell; an
            // edit regenerates the block, so drop the parsed return.
            self.metas[index].return_suffix = Some(String::new());
        }
        // The edit refreshes the return and signature the way marimo's
        // serializer would write them (see `create::canonicalize_after_edit`),
        // so the file never carries a stale-return or stale-signature finding.
        self.canonicalize_after_edit(index, Some(&before));
        Ok(())
    }

    fn set_new_source(&mut self, index: usize, text: &str) -> Result<(), Error> {
        check_index(self.cells.len(), index)?;
        let text = if self.metas[index].md.is_some() {
            super::super::create::normalize_markdown_source(text)
                .map_err(|error| Error::invalid_input(format!("cell {index}: {error}")))?
        } else {
            text.to_owned()
        };
        self.set_source(index, &text)
    }

    fn insert(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        if !matches!(cell_type, "code" | "markdown") {
            return Err(Error::invalid_input(format!(
                "marimo notebooks do not support {cell_type} cells"
            )));
        }
        check_insert_index(self.cells.len(), index)?;
        let (cell, meta) = if cell_type == "markdown" {
            self.new_markdown_cell(source, None)
        } else {
            reject_block_wrapper(source)?;
            new_app_cell(source, None)
        };
        self.insert_cell(index, cell, meta);
        // A fresh cell carries marimo's canonical return and signature (see
        // `create::canonicalize_after_edit`), like every built notebook.
        self.canonicalize_after_edit(index, None);
        Ok(())
    }

    fn insert_new(&mut self, index: usize, cell_type: &str, source: &str) -> Result<(), Error> {
        if cell_type == "markdown" {
            let source = super::super::create::normalize_markdown_source(source)?;
            self.insert(index, cell_type, &source)
        } else {
            self.insert(index, cell_type, source)
        }
    }

    fn delete(&mut self, index: usize) -> Result<Cell, Error> {
        check_index(self.cells.len(), index)?;
        Ok(self.remove_cell(index).0)
    }

    fn move_cell(&mut self, from: usize, to: usize) -> Result<(), Error> {
        check_index(self.cells.len(), from)?;
        if from == to {
            return Ok(());
        }
        // Checked before the removal so a refused move leaves the notebook
        // untouched; the shared check reports the pre-move cell count.
        check_move_index(self.cells.len(), to)?;
        let (cell, meta) = self.remove_cell(from);
        self.insert_cell(to, cell, meta);
        Ok(())
    }

    fn move_cells(&mut self, indices: &[usize], dest: usize) -> Result<(), Error> {
        for &index in indices {
            check_index(self.cells.len(), index)?;
        }
        let post_len = self.cells.len() - indices.len();
        if dest > post_len {
            return Err(Error::invalid_input(format!(
                "destination index {dest} out of bounds: the notebook has {post_len} cells after \
                 moving {} cells",
                indices.len()
            )));
        }
        let mut moved: Vec<(Cell, CellMeta)> = indices
            .iter()
            .rev()
            .map(|&index| self.remove_cell(index))
            .collect();
        moved.reverse();
        for (offset, (cell, meta)) in moved.into_iter().enumerate() {
            self.insert_cell(dest + offset, cell, meta);
        }
        Ok(())
    }

    fn set_type(&mut self, index: usize, cell_type: &str) -> Result<(), Error> {
        check_index(self.cells.len(), index)?;
        if !matches!(self.metas[index].kind, Kind::AppCell) {
            return Err(Error::invalid_input(format!(
                "cell {index} is a marimo {} block; its type cannot be changed",
                self.metas[index].kind.label()
            )));
        }
        match cell_type {
            "code" => {
                if self.metas[index].md.is_some() {
                    // The source (markdown text) becomes the Python source;
                    // the stale signature is regenerated by marimo on save.
                    self.metas[index].md = None;
                    self.metas[index].header = strip_hide_code(&self.metas[index].header);
                    self.cells[index].cell_type = "code".to_string();
                    self.metas[index].edited = true;
                }
            }
            "markdown" => {
                if self.metas[index].md.is_none() {
                    // Existing text is preserved byte-for-byte; only a
                    // caller-supplied new body is normalized. The signature
                    // keeps the markdown cell's only ref (`mo`), unless setup
                    // provides it.
                    let needs_mo = !self.setup_defines("mo");
                    let meta = &mut self.metas[index];
                    meta.header = to_markdown_header(&meta.header, needs_mo);
                    meta.md = Some(MdInfo {
                        tag: "r".to_string(),
                        comments: String::new(),
                    });
                    // marimo 0.26.0 strips the bare return from a markdown
                    // cell (no defs, no trailing newline in the call).
                    meta.return_suffix = Some(String::new());
                    meta.edited = true;
                    self.cells[index].cell_type = "markdown".to_string();
                }
            }
            other => {
                return Err(Error::invalid_input(format!(
                    "marimo cells are code or markdown; cannot convert to {other}"
                )));
            }
        }
        Ok(())
    }

    fn clear_outputs(&mut self, _index: Option<usize>) -> Result<Vec<usize>, Error> {
        Err(Error::invalid_input(
            "marimo notebooks do not store outputs",
        ))
    }

    fn check(&self) -> Vec<Finding> {
        check::check(self)
    }

    fn serialize(&self) -> String {
        // The literal segments plus every cell's captured block length: a
        // close bound on the output (edited cells regenerate at roughly
        // their block's size), so the buffer allocates once.
        let capacity = self
            .segments
            .iter()
            .map(|segment| match segment {
                Segment::Lit(text) => text.len(),
                Segment::Cell => 0,
            })
            .sum::<usize>()
            + self
                .metas
                .iter()
                .map(|meta| meta.block.len())
                .sum::<usize>();
        let mut out = String::with_capacity(capacity);
        let mut cell = 0;
        for segment in &self.segments {
            match segment {
                Segment::Lit(text) => out.push_str(text),
                Segment::Cell => {
                    out.push_str(&self.cell_bytes(cell));
                    cell += 1;
                }
            }
        }
        out
    }
}
