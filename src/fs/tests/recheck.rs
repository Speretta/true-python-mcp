//! The external-save recheck and verified-stamp lifecycle around a write or
//! delete.

use std::fs;
use tpmcp_test_support::{Must, MustErr, fail};

use crate::error::Error;

use super::super::write::recheck_unchanged;
use super::super::*;
use super::temp_dir;

#[test]
fn replace_line_range_keeps_foreign_endings_outside_the_range() {
    // LF majority (2 LF-only vs 1 CRLF): new lines get LF and the
    // untouched lines keep their exact terminators.
    assert_eq!(
        replace_line_range("a\r\nb\nc\n", 2, 2, &["x"]).must(),
        "a\r\nx\nc\n"
    );
    // CRLF majority: new lines get CRLF, untouched endings stay as-is.
    assert_eq!(
        replace_line_range("a\r\nb\r\nc\n", 2, 2, &["x"]).must(),
        "a\r\nx\r\nc\n"
    );
    // detect_eol counts the majority; it no longer fires on "anywhere".
    assert_eq!(detect_eol("a\r\nb\nc\n"), "\n");
    assert_eq!(detect_eol("a\r\nb\r\nc\n"), "\r\n");
    assert_eq!(detect_eol("no eol at all"), "\n");
}

#[test]
fn write_conflicts_when_external_save_lands_after_verify() {
    let dir = temp_dir("recheck");
    let path = dir.join("a.txt");
    write(&path, "one").must();
    let revision = read(&path).must().revision;
    read_verified(&path, &revision).must(); // records the fingerprint
    std::fs::write(&path, "external").must(); // external editor saves

    let error = write(&path, "two").must_err();
    match error {
        Error::Conflict {
            expected, current, ..
        } => {
            assert_eq!(expected, revision);
            assert_eq!(current, revision_of(b"external"));
        }
        other => fail(format!("expected conflict, got {other:?}")),
    }
    // The refused write renamed nothing: the external bytes survive.
    assert_eq!(std::fs::read_to_string(&path).must(), "external");
    fs::remove_dir_all(&dir).must();
}

/// The single-read flow behind `cell_edit`: the snapshot carries the
/// CURRENT revision, and the recorded stamp guards the write against a save
/// that lands after the read.
#[test]
fn stamped_read_records_the_current_revision_and_guards_the_write() {
    let dir = temp_dir("stamped");
    let path = dir.join("a.txt");
    write(&path, "one").must();

    let read_back = read_stamped(&path).must();
    let current = read_back.snapshot.revision.clone();
    assert_eq!(current, revision_of(b"one"));
    record_stamp(&path, &read_back);
    std::fs::write(&path, "external").must(); // external editor saves

    let error = write(&path, "two").must_err();
    match error {
        Error::Conflict {
            expected, current, ..
        } => {
            assert_eq!(
                expected,
                revision_of(b"one"),
                "the stamp is the read revision"
            );
            assert_eq!(current, revision_of(b"external"));
        }
        other => fail(format!("expected conflict, got {other:?}")),
    }
    assert_eq!(std::fs::read_to_string(&path).must(), "external");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn write_proceeds_when_external_save_keeps_content_identical() {
    let dir = temp_dir("recheck-same");
    let path = dir.join("a.txt");
    write(&path, "same").must();
    let revision = read(&path).must().revision;
    read_verified(&path, &revision).must();
    // An external save of identical bytes changes the stat, not the
    // content: the stat filter fires, the content check clears it.
    std::fs::write(&path, "same").must();

    assert_eq!(write(&path, "next").must(), revision_of(b"next"));
    assert_eq!(read(&path).must().content, "next");
    fs::remove_dir_all(&dir).must();
}

/// The pre-rename content recheck is binary-safe: a binary destination whose
/// stat changed but whose bytes did not used to fail with `not_utf8` at the
/// `read` call; changed bytes must be a conflict, not a UTF-8 error.
#[test]
fn recheck_compares_binary_destinations_by_bytes() {
    let dir = temp_dir("recheck-binary");
    let path = dir.join("blob.bin");
    let payload = [0xff_u8, 0xfe, 0x00, 0x01];
    fs::write(&path, payload).must();
    let canonical = fs::canonicalize(&path).must();
    let revision = revision_of(&payload);
    // A fingerprint that cannot match forces the content branch.
    let stale_stat = Some(lock::FileStat(std::time::UNIX_EPOCH, 0));

    lock::record_verified(
        &lock::stamp_key(&canonical),
        lock::VerifiedStamp {
            stat: stale_stat,
            revision: revision.clone(),
            target: canonical.clone(),
        },
    );
    assert!(
        recheck_unchanged(&canonical, &canonical).is_ok(),
        "identical binary bytes with a changed stat are not a conflict"
    );

    lock::record_verified(
        &lock::stamp_key(&canonical),
        lock::VerifiedStamp {
            stat: stale_stat,
            revision: revision_of(b"other bytes"),
            target: canonical.clone(),
        },
    );
    let error = recheck_unchanged(&canonical, &canonical).must_err();
    assert_eq!(error.kind(), "conflict", "not not_utf8: {error}");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn stamps_are_consumed_and_never_leak_across_flows() {
    let dir = temp_dir("stamps");
    let path = dir.join("a.txt");
    write(&path, "one").must();

    // A verified write consumes its stamp: a second plain write without a
    // new read_verified does not recheck.
    let revision = read(&path).must().revision;
    read_verified(&path, &revision).must();
    write(&path, "two").must();
    std::fs::write(&path, "external").must();
    assert!(write(&path, "three").is_ok(), "no stamp, no recheck");

    // An aborted flow's fingerprint (verified, never written) is dropped at
    // the next lock acquisition instead of poisoning the new flow.
    let current = read(&path).must().revision;
    read_verified(&path, &current).must();
    std::fs::write(&path, "external2").must(); // file moves on
    let result = with_file_lock(&path, || write(&path, "four"));
    assert!(result.is_ok(), "stale stamp must not leak into a new flow");
    assert_eq!(read(&path).must().content, "four");
    fs::remove_dir_all(&dir).must();
}

/// A stamp recorded through a symlink is keyed by the stable spelling, so
/// the next flow must clear it. Clearing by `lock_key` (the canonical
/// target) would miss it, and an unverified write after an aborted flow
/// would consume the stale fingerprint and conflict on an unrelated change.
#[cfg(unix)]
#[test]
fn symlink_stamps_do_not_leak_into_a_new_flow() {
    let dir = temp_dir("stamps-symlink");
    let target = dir.join("real.txt");
    let link = dir.join("link.txt");
    fs::write(&target, "one").must();
    std::os::unix::fs::symlink(&target, &link).must();

    let revision = read(&link).must().revision;
    read_verified(&link, &revision).must();
    // An external program moves the file on while this flow is abandoned.
    fs::write(&target, "external").must();

    let result = with_file_lock(&link, || write(&link, "four"));
    assert!(
        result.is_ok(),
        "the aborted flow's stamp must not leak into the new flow: {result:?}"
    );
    assert_eq!(read(&target).must().content, "four");
    fs::remove_dir_all(&dir).must();
}
