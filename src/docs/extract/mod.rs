//! Docstring extraction: doctest prompts and the CPython source fallback.

mod doctest;
mod enrich;

pub(crate) use doctest::extract_doctests;
pub(crate) use enrich::resolve_docstring;
