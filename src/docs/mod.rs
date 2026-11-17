//! The `py_docs` symbol resolver: resolve a dotted Python symbol
//! (`json.dumps`, `typing.Any`, `print`) to its kind, rendered signature,
//! structured parameters, return type and docstring, fully local, using ty's
//! IDE support on top of the hand-assembled [`crate::ty::TyDb`].
//!
//! Resolution is *anchor = environment*: `src_root` selects the search paths
//! (reusing `TyDb`'s discovery, so a first-party module shadows the installed
//! package exactly as `sys.path` would). The first segment is an import (or a
//! builtin, resolved through the same fallback), and the remaining segments are
//! walked as attributes on the inferred receiver type. The synthetic module
//! ends in a call (`json.dumps()`) so `call_signature_details` can split the
//! signature into structured parameters; a bare reference would expose only the
//! whole signature as one rendered string.
//!
//! ty never returns a single guess, so a symbol with several definitions is
//! deduplicated and ranked (not-stub before stub, not-reexported before
//! re-exported, reachable before unreachable, then kind, then source order) and
//! the first is reported. The `disambiguation` marker records *how* ty split
//! the symbol:
//!
//! - `unique`: exactly one definition, one signature;
//! - `overloads`: one callable with `@overload`s (one `signatures[]` entry per
//!   overload);
//! - `union`: a union of callables, one signature per element;
//! - `multiple`: several genuinely-distinct definitions (all listed in
//!   `candidates`);
//! - `reexport`: the terminal definition is itself a re-exported import;
//! - `stub_mapped`: reserved for Phase 2b stub→source mapping (not yet
//!   produced).
//!
//! A dotted path is walked hop by hop and the `resolution` trace carries one
//! entry per segment, so a dead-end is reported at the failing segment with its
//! receiver type, never a silent wrong answer.

mod extract;
mod resolve;
mod symbol;

pub(crate) use resolve::resolve_module_members_inner;
pub use resolve::{DocModule, DocModuleMember, resolve_module_members};
pub(crate) use symbol::resolve_symbol_inner;
pub use symbol::{DocCandidate, DocParam, DocSymbol, resolve_symbol, resolve_symbol_with_python};
