//! The header-rebuild unit tests: unparseable headers, emission-order
//! default dropping, parse-back coverage, and the candidate fallback.

use super::{first_parsing, rebuild_header};
use crate::notebook::marimo::check::header::{HeaderSignature, parse_params};
use tpmcp_test_support::Must;

/// A header the parser rejects is kept byte-for-byte: a from-scratch
/// rewrite would silently drop decorators, `async` or annotations, and
/// `notebook_check` reports any resulting signature drift instead.
#[test]
fn unparseable_header_is_kept_verbatim() {
    let broken = "@trace\ndef _(*):\n";
    assert_eq!(rebuild_header(broken, &["a"]), broken);
    let no_def = "@app.cell\n";
    assert_eq!(rebuild_header(no_def, &["a"]), no_def);
}

/// The reviewer's regression: `def _(z=1, /)` plus a body that references
/// the new name `b` used to emit `def _(z=1, /, b)`, because the
/// default-dropping loop ran over the sorted name order instead of the
/// emission order. Python rejects a bare positional after a default, so
/// marimo loaded the cell as unparsable. The rule now runs over the
/// emitted list: the combined positional section (positional-only, then
/// positional-or-keyword) drops every default before its last bare
/// parameter, while keyword-only defaults survive.
#[test]
fn positional_defaults_drop_in_emission_order() {
    let cases: [(&str, &[&str], &str); 10] = [
        (
            "@app.cell\ndef _(z=1, /):\n",
            &["b", "z"],
            "@app.cell\ndef _(z, /, b):\n",
        ),
        (
            "@app.cell\ndef _(a=1, /):\n",
            &["A", "a"],
            "@app.cell\ndef _(a, /, A):\n",
        ),
        (
            "@app.cell\ndef _(a=1, /, b=1):\n",
            &["A", "a", "b"],
            "@app.cell\ndef _(a, /, A, b=1):\n",
        ),
        (
            "@app.cell\ndef _(z=1, /, a=2):\n",
            &["A", "a", "z"],
            "@app.cell\ndef _(z, /, A, a=2):\n",
        ),
        (
            "@app.cell\ndef _(b, /, a=1):\n",
            &["a", "b", "z"],
            "@app.cell\ndef _(b, /, a, z):\n",
        ),
        (
            "@app.cell\ndef _(a=1, /, *args):\n",
            &["A", "B", "Z", "a", "args"],
            "@app.cell\ndef _(a, /, A, B, Z, *args):\n",
        ),
        (
            "@app.cell\ndef _(a=1, /, **kwargs):\n",
            &["A", "a", "kwargs"],
            "@app.cell\ndef _(a, /, A, **kwargs):\n",
        ),
        (
            "@app.cell\ndef _(*, a: int = 1):\n",
            &["a", "extra"],
            "@app.cell\ndef _(*, a: int = 1, extra):\n",
        ),
        (
            "@app.cell\ndef _(a=1, *, b=2):\n",
            &["A", "a", "b"],
            "@app.cell\ndef _(A, a=1, *, b=2):\n",
        ),
        (
            "@app.cell\ndef _(a=1, b=2):\n",
            &["a", "b", "z"],
            "@app.cell\ndef _(a, b, z):\n",
        ),
    ];
    for (header, params, expected) in cases {
        let rebuilt = rebuild_header(header, params);
        assert_eq!(rebuilt, expected, "header {header:?} with {params:?}");
        assert!(
            HeaderSignature::parse(&rebuilt).is_some(),
            "unparseable rebuild {rebuilt:?}"
        );
    }
}

/// Every header the rebuild produces parses, whatever the retained kinds
/// and the name set: the guarantee is that tpmcp never writes a header it
/// cannot re-open. `params` is sorted like the graph summary hands it
/// over, so the new positional names cover the upstream-shifted
/// (uppercase) and downstream cases.
#[test]
fn every_rebuilt_header_parses() {
    let headers = [
        "@app.cell\ndef _():\n",
        "@app.cell\ndef _(a):\n",
        "@app.cell\ndef _(a=1):\n",
        "@app.cell\ndef _(a, /):\n",
        "@app.cell\ndef _(a=1, /):\n",
        "@app.cell\ndef _(b, /, a=1):\n",
        "@app.cell\ndef _(a=1, /, b=2):\n",
        "@app.cell\ndef _(a=1, /, *args):\n",
        "@app.cell\ndef _(a=1, /, **kwargs):\n",
        "@app.cell\ndef _(a, /, b, *args, c=1, **kwargs):\n",
        "@app.cell\ndef _(*args):\n",
        "@app.cell\ndef _(*args, a=1):\n",
        "@app.cell\ndef _(*, a):\n",
        "@app.cell\ndef _(*, a=1):\n",
        "@app.cell\ndef _(*, a: int = 1, b):\n",
        "@app.cell\ndef _(a=1, *, b=2):\n",
        "@app.cell\nasync def _(a=1, /, b=2) -> None:\n",
    ];
    let name_sets: [&[&str]; 7] = [
        &[],
        &["a"],
        &["A"],
        &["A", "B", "Z"],
        &["a", "b"],
        &["A", "a", "b", "args", "kwargs"],
        &["A", "B", "Z", "args", "kwargs", "extra"],
    ];
    for header in headers {
        for names in name_sets {
            let mut params: Vec<&str> = names.to_vec();
            params.sort_unstable();
            let rebuilt = rebuild_header(header, &params);
            assert!(
                HeaderSignature::parse(&rebuilt).is_some(),
                "header {header:?} with {params:?} rebuilt to unparseable {rebuilt:?}"
            );
            let mut bound = parse_params(&rebuilt);
            bound.sort_unstable();
            assert_eq!(bound, params, "rebuilt {rebuilt:?}");
        }
    }
}

/// The safety net itself: a candidate list that does not assemble into a
/// parseable header is skipped, and the caller is told when none does, so
/// [`rebuild_header`] can keep the original header instead of writing a
/// shape the file cannot be re-opened with.
#[test]
fn an_unparseable_candidate_falls_back_to_the_next_shape() {
    let header = "@app.cell\ndef _(x):\n";
    let range = HeaderSignature::parse(header).must().range.clone();
    let rebuilt = first_parsing(header, &range, &[vec!["a=1", "b"], vec!["a", "b"]]).must();
    assert_eq!(rebuilt, "@app.cell\ndef _(a, b):\n");
    assert_eq!(
        first_parsing(header, &range, &[vec!["a=1", "b"]]),
        None,
        "a header no candidate can repair must report None"
    );
}
