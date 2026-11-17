//! Adversarial property tests for the parse/serialize core, complementary
//! to the corpus-pinned frozen suites (roundtrip.rs, check.rs): structured
//! generators (arbitrary notebook JSON, mutations of real fixtures,
//! synthetic marimo scaffolds) plus raw bytes for the rejection paths.
//! Counterexamples shrink and persist under
//! `tests/property.proptest-regressions`.
//!
//! The seven properties are the model's byte-level contracts:
//! 1. Jupyter canonical form is idempotent: anything that parses serializes
//!    to a canonical form that re-parses and re-serializes identically.
//! 2. marimo serialization is the identity for every recognized file,
//!    including scanner-fallback files with broken cells.
//! 3. Editing a marimo file never corrupts it: a refused edit leaves the
//!    bytes untouched; an accepted edit yields a file that parses again
//!    with every unedited cell's source preserved.
//! 4. Editing a Jupyter notebook never corrupts it: the file parses again,
//!    the cell count survives, every unedited cell keeps its full JSON
//!    identity (source, outputs, execution_count, metadata, ids), and the
//!    edited cell round-trips exactly the source it was given.
//! 5. `check()` never panics on any recognized notebook.
//! 6. Format detection and parsing of arbitrary bytes and text never panic.
//! 7. `ty_check` never panics on arbitrary bounded bytes.
//!
//! The synthetic marimo alphabet deliberately omits the characters that
//! spell scaffolding keywords (`@`, `(`, letters beyond a/B), so generated
//! bodies stress escapes, EOLs and UTF-8 boundaries without being able to
//! forge new cell boundaries; realistic keyword content comes from the
//! fixture-mutation generator instead.

use tpmcp_test_support::{Must, temp_dir};

#[path = "property/generators.rs"]
mod generators;

use generators::{
    CASES, arb_fixture_mutation, arb_marimo_text, arb_notebook_text, arb_raw_text,
    arb_synthetic_marimo, arb_text, config, jupyter_fingerprint,
};

use proptest::prelude::*;
use proptest::test_runner::{TestCaseError, TestRunner};
use tpmcp::notebook::{AnyNotebook, JupyterNotebook, Notebook, open};

use std::path::Path;
use std::sync::OnceLock;

proptest! {
    #![proptest_config(config(CASES))]

    /// Property 1: the canonical form is a fixpoint — canonical output
    /// always re-parses and re-serializes to identical bytes.
    #[test]
    fn jupyter_canonical_form_is_idempotent(
        text in prop_oneof![3 => arb_notebook_text(), 1 => arb_fixture_mutation()]
    ) {
        if let Ok(notebook) = JupyterNotebook::parse(&text) {
            let canonical = notebook.to_string_canonical();
            let reparsed = JupyterNotebook::parse(&canonical)
                .must_msg("canonical output must always re-parse");
            prop_assert_eq!(&reparsed.to_string_canonical(), &canonical);
        }
    }

    /// Property 2: a recognized marimo file round-trips byte-for-byte, and
    /// our own output is always recognized again.
    #[test]
    fn marimo_serialize_is_the_identity(text in arb_marimo_text()) {
        if let Ok(AnyNotebook::Marimo(notebook)) = open(&text) {
            let serialized = notebook.serialize();
            prop_assert_eq!(
                &serialized,
                &text,
                "recognized marimo input must round-trip byte-for-byte"
            );
            prop_assert!(
                matches!(open(&serialized), Ok(AnyNotebook::Marimo(_))),
                "serialized output must be recognized as marimo again"
            );
        }
    }

    /// Property 3: an edit either is refused with the bytes untouched, or
    /// yields a file that parses again with every unedited cell's source
    /// preserved. When the input needed the recovery scanner (a
    /// tokenizer-level syntax error), a regenerated block can make the file
    /// tokenize again and re-segment the view, exactly like marimo's own
    /// `scanner.py` (line-based fallback on tokenizer failure, tokenized
    /// boundaries otherwise); such a view flip is only required to be
    /// byte-stable, while a structured-view input must keep its cells.
    #[test]
    fn marimo_edits_never_corrupt_untouched_cells(
        (text, index, body) in (arb_marimo_text(), any::<usize>(), arb_text(60))
    ) {
        let Ok(AnyNotebook::Marimo(mut notebook)) = open(&text) else {
            return Ok(());
        };
        let recovery_view = notebook.is_recovery_view();
        let count = notebook.cells().len();
        if count == 0 {
            return Ok(());
        }
        let index = index % count;
        let before: Vec<String> = notebook
            .cells()
            .iter()
            .map(|cell| cell.source_text().into_owned())
            .collect();
        if notebook.set_source(index, &body).is_err() {
            // A refused edit (read-only block) must leave the file untouched.
            prop_assert_eq!(&notebook.serialize(), &text);
            return Ok(());
        }
        let serialized = notebook.serialize();
        let Ok(AnyNotebook::Marimo(reopened)) = open(&serialized) else {
            prop_assert!(
                false,
                "an edited marimo file must still parse as marimo:\n{}",
                serialized
            );
            return Ok(());
        };
        if reopened.cells().len() != count {
            prop_assert!(
                recovery_view,
                "cell count must survive an edit of a structured-view input"
            );
            prop_assert_eq!(
                &reopened.serialize(),
                &serialized,
                "a recovery-view re-segmentation must still be byte-stable"
            );
            return Ok(());
        }
        let after: Vec<String> = reopened
            .cells()
            .iter()
            .map(|cell| cell.source_text().into_owned())
            .collect();
        for (position, (old, new)) in before.iter().zip(&after).enumerate() {
            if position != index {
                prop_assert_eq!(new, old, "cell {} was not edited but changed", position);
            }
        }
    }

    /// Property 4: an edit to a Jupyter notebook either is refused or yields
    /// a file that parses again with the cell count intact, every unedited
    /// cell keeping its FULL JSON identity — source, outputs,
    /// execution_count, metadata, ids — and the edited cell round-tripping
    /// exactly the source it was given. The marimo twin (property 3) checks
    /// sources only; a notebook's cells carry much more to protect.
    #[test]
    fn jupyter_edits_never_corrupt_untouched_cells(
        (text, index, body) in (arb_notebook_text(), any::<usize>(), arb_text(60))
    ) {
        let Ok(mut notebook) = JupyterNotebook::parse(&text) else {
            return Ok(());
        };
        let count = notebook.cells().len();
        if count == 0 {
            return Ok(());
        }
        let index = index % count;
        let before = jupyter_fingerprint(&notebook);
        if notebook.set_source(index, &body).is_err() {
            // A refused edit must leave the notebook itself untouched.
            prop_assert_eq!(jupyter_fingerprint(&notebook), before, "a refused edit changed cells");
            return Ok(());
        }
        let serialized = notebook.serialize();
        let Ok(reopened) = JupyterNotebook::parse(&serialized) else {
            prop_assert!(
                false,
                "an edited .ipynb must still parse as a notebook:\n{serialized}"
            );
            return Ok(());
        };
        prop_assert_eq!(
            reopened.cells().len(),
            count,
            "cell count must survive an edit"
        );
        let after = jupyter_fingerprint(&reopened);
        for (position, (old, new)) in before.iter().zip(&after).enumerate() {
            if position != index {
                prop_assert_eq!(new, old, "cell {} was not edited but changed", position);
            }
        }
        prop_assert_eq!(
            &after[index].1,
            &body,
            "the edited cell must round-trip its new source"
        );
    }

    /// Property 5: validation turns problems into findings, never panics.
    #[test]
    fn check_never_panics(
        text in prop_oneof![1 => arb_notebook_text(), 2 => arb_marimo_text(), 1 => arb_fixture_mutation()]
    ) {
        if let Ok(notebook) = open(&text) {
            let _ = notebook.check();
        }
    }

    /// Property 6: format detection and parsing of arbitrary bytes and text
    /// always decide cleanly — Ok or Err, never a panic.
    #[test]
    fn open_never_panics(text in arb_raw_text()) {
        let _ = open(&text);
    }
}

/// One stable scratch dir for the ty property: `temp_dir` clears and
/// recreates on every call, which would churn one dir per proptest case.
fn ty_prop_dir() -> &'static Path {
    static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    DIR.get_or_init(|| temp_dir("ty-prop"))
}

proptest! {
    #![proptest_config(config(16))]

    /// Property 7: `ty_check` never panics on arbitrary bounded bytes — the
    /// glue-level containment invariant. ty's own rules are a dependency's
    /// surface and are deliberately NOT asserted; only that the process
    /// survives, on both the plain (.py) and notebook (.ipynb) read paths.
    #[test]
    fn ty_check_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        for name in ["arb.py", "arb.ipynb"] {
            let path = ty_prop_dir().join(name);
            std::fs::write(&path, &text).must();
            let _ = tpmcp::ty::check_path(&path); // Ok or Err — never a panic/abort
        }
    }
}

/// Guard against silent vacuity: the properties only mean something if the
/// generators actually reach both model arms. Synthetic marimo scaffolds
/// must always be recognized (structured parse or scanner fallback), and
/// a healthy share of generated .ipynb documents must parse. (Each check
/// gets a fresh TestRunner: a runner that has completed one run does not
/// execute cases for a second.)
#[test]
fn generators_are_effective() -> Result<(), TestCaseError> {
    TestRunner::new(config(64)).run(&arb_synthetic_marimo(), |text| {
        prop_assert!(
            matches!(open(&text), Ok(AnyNotebook::Marimo(_))),
            "a synthetic scaffold must be recognized as marimo:\n{}",
            text
        );
        Ok(())
    })?;
    let parsed = std::cell::Cell::new(0usize);
    TestRunner::new(ProptestConfig::with_cases(256)).run(&arb_notebook_text(), |text| {
        if JupyterNotebook::parse(&text).is_ok() {
            parsed.set(parsed.get() + 1);
        }
        Ok(())
    })?;
    // ~19% of generated documents parse by construction (adversarial
    // version fields and cell shapes); 256 cases put the expectation near
    // 48, so 16 is a flake-proof floor that still fails hard on a vacuous
    // generator (which yields exactly 0).
    assert!(
        parsed.get() > 16,
        "a healthy share of generated notebooks must parse, got {}",
        parsed.get()
    );
    Ok(())
}
