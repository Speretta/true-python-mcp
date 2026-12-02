//! Outside-reference detection for `cell_move`.
//!
//! Moving a definition away from the cell that uses it changes what a
//! top-to-bottom Jupyter run does, while the file still looks valid. The move
//! answer therefore names the moved block and every remaining code cell whose
//! source references a name the block defines.
//!
//! The scan is deliberately conservative: a name is a definition only when it
//! is bound at module level (assignment, function/class, import), and a
//! reference is a `Name` load in another cell that the cell does not itself
//! bind. Parsing or walking failures skip the cell instead of failing the
//! move: this is advisory evidence, never a block.

use std::collections::BTreeSet;

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Expr, ExprContext, Stmt};
use ruff_python_parser::parse_module;
use ruff_source_file::LineIndex;
use ruff_text_size::Ranged;

use crate::notebook::{AnyNotebook, Notebook};

/// One reference to a moved definition, outside the moved block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reference {
    /// 0-based index in the notebook after the move.
    pub cell: usize,
    /// 1-based line inside that cell.
    pub line: usize,
    pub name: String,
}

/// Names the moved block defines and the remaining code cells reference.
///
/// `dest` is the moved block's first index after the move and `count` its
/// length, so the moved range is `dest..dest + count`. Markdown and other
/// non-code cells define and reference nothing. A cell that does not parse
/// contributes no names; the move still succeeds.
pub(super) fn outside_references(
    notebook: &AnyNotebook,
    dest: usize,
    count: usize,
) -> Vec<Reference> {
    // marimo resolves references by cell graph, not source order, so a move
    // cannot break a definition/use pair there; the warning would only add
    // noise to every shared name.
    if !matches!(notebook, AnyNotebook::Jupyter(_)) {
        return Vec::new();
    }
    let cells = notebook.cells();
    let end = dest.saturating_add(count);
    let mut defined: BTreeSet<String> = BTreeSet::new();
    for cell in cells.iter().take(end.min(cells.len())).skip(dest) {
        if cell.is_code() {
            let source = cell.source_text();
            defined.extend(module_names(&source).0);
        }
    }
    if defined.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<Reference> = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        if (dest..end).contains(&index) || !cell.is_code() {
            continue;
        }
        let source = cell.source_text();
        let (local_defs, references) = module_names(&source);
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for (name, line) in references {
            if !defined.contains(&name) || local_defs.contains(&name) || !seen.insert(name.clone())
            {
                continue;
            }
            found.push(Reference {
                cell: index,
                line,
                name,
            });
        }
    }
    found
}

/// The module-level bindings and the `Name` loads of one code cell.
///
/// Bindings are `Name` stores at depth zero plus function/class/import names;
/// a store inside a function, class, lambda or comprehension body is local
/// and never a module binding. References include every `Name` load at any
/// depth (a function body can reference a module global); the caller filters
/// names the same cell binds.
fn module_names(source: &str) -> (BTreeSet<String>, Vec<(String, usize)>) {
    let Ok(parsed) = parse_module(source) else {
        return (BTreeSet::new(), Vec::new());
    };
    let index = LineIndex::from_source_text(source);
    let mut visitor = Names {
        depth: 0,
        defs: BTreeSet::new(),
        refs: Vec::new(),
        index,
    };
    // The AST walk recurses once per nesting level; ruff's parser is guarded,
    // ours must be too (deeply nested but valid Python is otherwise a
    // process-killing stack overflow on the small worker stacks).
    crate::stack::guarded_walk(source.len(), || {
        for stmt in parsed.syntax().body.iter() {
            visitor.visit_stmt(stmt);
        }
    });
    (visitor.defs, visitor.refs)
}

struct Names {
    depth: usize,
    defs: BTreeSet<String>,
    refs: Vec<(String, usize)>,
    index: LineIndex,
}

impl Names {
    fn line_of(&self, expr: &Expr) -> usize {
        self.index.line_index(expr.range().start()).get()
    }

    fn bind_alias(&mut self, alias: &ruff_python_ast::Alias) {
        if let Some(name) = alias.asname.as_ref() {
            self.defs.insert(name.as_str().to_string());
            return;
        }
        let root = alias.name.as_str().split('.').next().unwrap_or("");
        if root != "*" {
            self.defs.insert(root.to_string());
        }
    }

    /// Walk a nested body (function/class/lambda/comprehension) with the
    /// depth raised, so its stores are local.
    fn nested(&mut self, body: impl FnOnce(&mut Self)) {
        self.depth += 1;
        body(self);
        self.depth -= 1;
    }

    /// Visit parameter annotations and defaults in the enclosing scope. The
    /// parameter names are local, so they are not bindings here.
    fn visit_parameters(&mut self, parameters: &ruff_python_ast::Parameters) {
        for argument in parameters
            .posonlyargs
            .iter()
            .chain(parameters.args.iter())
            .chain(parameters.kwonlyargs.iter())
        {
            if let Some(annotation) = &argument.parameter.annotation {
                self.visit_expr(annotation);
            }
            if let Some(default) = &argument.default {
                self.visit_expr(default);
            }
        }
        if let Some(vararg) = &parameters.vararg
            && let Some(annotation) = &vararg.annotation
        {
            self.visit_expr(annotation);
        }
        if let Some(kwarg) = &parameters.kwarg
            && let Some(annotation) = &kwarg.annotation
        {
            self.visit_expr(annotation);
        }
    }
}

impl<'a> Visitor<'a> for Names {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                if self.depth == 0 {
                    self.defs.insert(function.name.as_str().to_string());
                }
                // Decorators, annotations and defaults evaluate in the
                // enclosing scope; the body opens a new one.
                for decorator in function.decorator_list.iter() {
                    self.visit_expr(&decorator.expression);
                }
                self.visit_parameters(&function.parameters);
                if let Some(returns) = &function.returns {
                    self.visit_expr(returns);
                }
                self.nested(|names| {
                    for inner in function.body.iter() {
                        names.visit_stmt(inner);
                    }
                });
            }
            Stmt::ClassDef(class) => {
                if self.depth == 0 {
                    self.defs.insert(class.name.as_str().to_string());
                }
                for decorator in class.decorator_list.iter() {
                    self.visit_expr(&decorator.expression);
                }
                for base in class.bases() {
                    self.visit_expr(base);
                }
                for keyword in class.keywords() {
                    self.visit_expr(&keyword.value);
                }
                self.nested(|names| {
                    for inner in class.body.iter() {
                        names.visit_stmt(inner);
                    }
                });
            }
            Stmt::Import(import) => {
                if self.depth == 0 {
                    for alias in import.names.iter() {
                        self.bind_alias(alias);
                    }
                }
            }
            Stmt::ImportFrom(import) => {
                if self.depth == 0 {
                    for alias in import.names.iter() {
                        self.bind_alias(alias);
                    }
                }
            }
            Stmt::TypeAlias(alias) => {
                if self.depth == 0
                    && let Expr::Name(name) = &*alias.name
                {
                    self.defs.insert(name.id.as_str().to_string());
                }
                self.visit_expr(&alias.value);
            }
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Name(name) => match name.ctx {
                ExprContext::Store if self.depth == 0 => {
                    self.defs.insert(name.id.as_str().to_string());
                }
                ExprContext::Load => {
                    self.refs
                        .push((name.id.as_str().to_string(), self.line_of(expr)));
                }
                _ => {}
            },
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.visit_parameters(parameters);
                }
                self.nested(|names| names.visit_expr(&lambda.body));
            }
            Expr::ListComp(comp) => self.nested(|names| {
                for generator in comp.generators.iter() {
                    names.visit_comprehension(generator);
                }
                names.visit_expr(&comp.elt);
            }),
            Expr::SetComp(comp) => self.nested(|names| {
                for generator in comp.generators.iter() {
                    names.visit_comprehension(generator);
                }
                names.visit_expr(&comp.elt);
            }),
            Expr::Generator(comp) => self.nested(|names| {
                for generator in comp.generators.iter() {
                    names.visit_comprehension(generator);
                }
                names.visit_expr(&comp.elt);
            }),
            Expr::DictComp(comp) => self.nested(|names| {
                for generator in comp.generators.iter() {
                    names.visit_comprehension(generator);
                }
                if let Some(key) = &comp.key {
                    names.visit_expr(key);
                }
                names.visit_expr(&comp.value);
            }),
            _ => walk_expr(self, expr),
        }
    }
}
