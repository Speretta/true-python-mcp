//! Content-addressed revision tokens: `b3:` plus a truncated BLAKE3 hex digest.

use std::path::Path;

use crate::error::Error;

/// A file's UTF-8 content together with its revision hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub content: String,
    pub revision: String,
}

/// Compute the revision token of a byte slice: `b3:` plus the first 16 hex
/// chars of BLAKE3 (a 64-bit truncation).
pub fn revision_of(bytes: &[u8]) -> String {
    token_from_hex(blake3::hash(bytes).to_hex().as_str())
}

/// Turn a BLAKE3 hex digest into the canonical revision token.
pub(super) fn token_from_hex(hex: &str) -> String {
    format!("b3:{}", &hex[..16])
}

/// Parse a caller-supplied revision into the canonical `b3:<16 hex>` token.
///
/// The canonical form is emitted everywhere; a legacy bare 16-hex token is
/// accepted for one transition so an older client keeps working. A `sha256:`
/// prefix or a bare 64-hex value is a host read tool's SHA-256 fingerprint:
/// it can never equal a tpmcp revision, so the error says so and names the
/// tools that return the right token instead of pretending the file changed.
pub fn normalize_revision(path: &Path, reported: &str) -> Result<String, Error> {
    let value = reported.trim();
    if let Some(hex) = value.strip_prefix("b3:") {
        return if is_revision_hex(hex) {
            Ok(value.to_string())
        } else {
            Err(Error::InvalidRevision {
                value: value.to_string(),
            })
        };
    }
    if value
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sha256:"))
        || (value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(Error::ForeignRevision {
            path: path.to_path_buf(),
            value: value.to_string(),
        });
    }
    if is_revision_hex(value) {
        return Ok(token_from_hex(value));
    }
    Err(Error::InvalidRevision {
        value: value.to_string(),
    })
}

/// Whether `value` is exactly 16 lowercase hex characters, the canonical
/// revision body.
fn is_revision_hex(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
