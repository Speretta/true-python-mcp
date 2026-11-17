//! Shared-model unit tests that live with the Jupyter format.

use crate::notebook::SourceText;

#[test]
fn split_canonical_matches_nbformat() {
    assert_eq!(SourceText::split_canonical(""), Vec::<String>::new());
    assert_eq!(SourceText::split_canonical("a\nb"), ["a\n", "b"]);
    assert_eq!(SourceText::split_canonical("a\nb\n"), ["a\n", "b\n"]);
    assert_eq!(SourceText::split_canonical("a\r\nb"), ["a\r\n", "b"]);
    assert_eq!(SourceText::split_canonical("a"), ["a"]);
}
