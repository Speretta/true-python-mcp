//! Read and atomic-write behavior: round-trips, symlinks, modes, encoding and
//! the size cap.

use std::fs;
use tpmcp_test_support::{Must, MustErr, fail};

use crate::error::Error;

use super::super::read::MAX_FILE_SIZE;
use super::super::*;
use super::temp_dir;

#[test]
fn write_then_read_roundtrips() {
    let dir = temp_dir("roundtrip");
    let path = dir.join("sub/dir/a.py");
    // create() fabricates the missing parents; plain write() must not.
    assert_eq!(write(&path, "print('hi')\n").must_err().kind(), "io_error");
    let revision = create(&path, "print('hi')\n").must();
    assert_eq!(revision, revision_of(b"print('hi')\n"));
    assert_eq!(revision.strip_prefix("b3:").must().len(), 16);
    assert!(revision.starts_with("b3:"));

    let snapshot = read(&path).must();
    assert_eq!(snapshot.content, "print('hi')\n");
    assert_eq!(snapshot.revision, revision);

    // exists() sees entries read() cannot: files, dirs, dangling links.
    assert!(exists(&path));
    assert!(exists(&dir));
    assert!(!exists(&dir.join("nope.py")));
    fs::remove_dir_all(&dir).must();
}

#[cfg(unix)]
#[test]
fn write_follows_symlink_and_keeps_the_link() {
    let dir = temp_dir("symlink");
    let target = dir.join("real.txt");
    write(&target, "first").must();
    let link = dir.join("link.txt");
    std::os::unix::fs::symlink(&target, &link).must();

    write(&link, "second").must();

    // The link survives and the resolved target received the bytes.
    assert!(
        std::fs::symlink_metadata(&link)
            .must()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&target).must(), "second");
    assert_eq!(read(&link).must().content, "second");
    fs::remove_dir_all(&dir).must();
}

#[cfg(unix)]
#[test]
fn write_preserves_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("mode");
    let path = dir.join("secret.py");
    write(&path, "x = 1\n").must();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).must();

    write(&path, "x = 2\n").must();

    let mode = fs::metadata(&path).must().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "edit must not widen permissions");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn read_verified_detects_conflict() {
    let dir = temp_dir("conflict");
    let path = dir.join("a.txt");
    write(&path, "one").must();
    let current = read(&path).must().revision;

    assert!(read_verified(&path, &current).is_ok());
    let error = read_verified(&path, "0000000000000000").must_err();
    match error {
        Error::Conflict { current, .. } => {
            assert!(current.starts_with("b3:"));
            assert_eq!(current.strip_prefix("b3:").must().len(), 16);
        }
        other => fail(format!("expected conflict, got {other:?}")),
    }
    fs::remove_dir_all(&dir).must();
}

/// The canonical token is `b3:` plus 16 lowercase hex; a legacy bare
/// 16-hex token is accepted for compatibility, and a host SHA-256
/// fingerprint is refused with the typed foreign-scheme error.
#[test]
fn revision_tokens_are_b3_and_reject_foreign_schemes() {
    let dir = temp_dir("tokens");
    let path = dir.join("a.txt");
    write(&path, "one").must();
    let canonical = read(&path).must().revision;
    let body = canonical.strip_prefix("b3:").must_msg("b3 prefix");
    assert_eq!(body.len(), 16);
    assert!(
        body.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "lowercase hex: {body}"
    );

    // Legacy bare token: accepted, normalized to the canonical form.
    assert_eq!(normalize_revision(&path, body).must(), canonical);
    assert_eq!(normalize_revision(&path, &canonical).must(), canonical);
    assert_eq!(
        normalize_revision(&path, canonical.as_str()).must(),
        canonical
    );

    // A host read's SHA-256 fingerprint is a foreign scheme, not a conflict.
    let sha384 = canonical.strip_prefix("b3:").must().repeat(4);
    for foreign in [
        sha384.clone(),
        format!("sha256:{sha384}"),
        "SHA256:anything".to_string(),
    ] {
        let error = normalize_revision(&path, &foreign).must_err();
        assert_eq!(error.kind(), "foreign_revision");
        assert!(
            error.to_string().contains("b3:<16 lowercase hex>"),
            "{error}"
        );
        assert!(error.to_string().contains("notebook_read"), "{error}");
    }

    // Malformed tokens are their own error, not a revision conflict.
    for malformed in ["b3:", "b3:xyz", "nope", "b3:00000000000000000"] {
        let error = normalize_revision(&path, malformed).must_err();
        assert_eq!(error.kind(), "invalid_revision", "{malformed}");
    }
    fs::remove_dir_all(&dir).must();
}

#[test]
fn read_missing_file_is_not_found() {
    let dir = temp_dir("missing");
    let error = read(&dir.join("nope.py")).must_err();
    assert_eq!(error.kind(), "not_found");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn read_rejects_non_utf8_and_directories() {
    let dir = temp_dir("binary");
    let path = dir.join("blob.bin");
    fs::write(&path, [0xff_u8, 0xfe, 0x00]).must();
    assert_eq!(read(&path).must_err().kind(), "not_utf8");
    assert_eq!(read(&dir).must_err().kind(), "invalid_input");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn read_rejects_oversized_files() {
    let dir = temp_dir("large");
    let path = dir.join("big.py");
    // Sparse file: costs no disk blocks but reports a huge length.
    let file = fs::File::create(&path).must();
    file.set_len(MAX_FILE_SIZE + 1).must();
    drop(file);
    assert_eq!(read(&path).must_err().kind(), "too_large");
    fs::remove_dir_all(&dir).must();
}
