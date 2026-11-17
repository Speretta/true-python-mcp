//! Streaming copy, move and delete behavior: byte round-trips, guards,
//! aliases, parent handling and reported revisions.

use std::fs;
use tpmcp_test_support::{Must, MustErr};

use super::super::read::MAX_FILE_SIZE;
use super::super::*;
use super::temp_dir;

#[test]
fn copy_stream_roundtrips_bytes_and_revision() {
    let dir = temp_dir("stream");
    let source = dir.join("blob.bin");
    let dest = dir.join("copy.bin");
    // Binary payload: copy_stream moves raw bytes, not UTF-8 text.
    let payload: Vec<u8> = (0_u32..4096).flat_map(|n| n.to_be_bytes()).collect();
    fs::write(&source, &payload).must();

    let (revision, bytes) = copy_stream(&source, &dest, None).must();

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(revision, revision_of(&payload));
    assert_eq!(fs::read(&dest).must(), payload);
    fs::remove_dir_all(&dir).must();
}

#[test]
fn copy_stream_holds_the_revision_guard_when_given_one() {
    let dir = temp_dir("stream-guard");
    let source = dir.join("blob.bin");
    let dest = dir.join("copy.bin");
    fs::write(&source, b"new bytes").must();
    fs::write(&dest, b"old bytes").must();

    // A stale revision refuses the overwrite and leaves `dest` untouched —
    // the same conflict contract as `write`.
    let stale = revision_of(b"something else");
    assert_eq!(
        copy_stream(&source, &dest, Some(&stale)).must_err().kind(),
        "conflict"
    );
    assert_eq!(fs::read(&dest).must(), b"old bytes");

    // The current revision copies through. Without a revision the copy is
    // unconditional (`cp` semantics) — covered by the roundtrip test above.
    let current = revision_of(b"old bytes");
    assert!(copy_stream(&source, &dest, Some(&current)).is_ok());
    assert_eq!(fs::read(&dest).must(), b"new bytes");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn copy_stream_rejects_missing_non_regular_and_oversized_sources() {
    let dir = temp_dir("stream-errors");
    assert_eq!(
        copy_stream(&dir.join("nope.bin"), &dir.join("out.bin"), None)
            .must_err()
            .kind(),
        "not_found"
    );
    assert_eq!(
        copy_stream(&dir, &dir.join("out.bin"), None)
            .must_err()
            .kind(),
        "invalid_input"
    );
    let huge = dir.join("huge.bin");
    let file = fs::File::create(&huge).must();
    file.set_len(MAX_FILE_SIZE + 1).must();
    drop(file);
    assert_eq!(
        copy_stream(&huge, &dir.join("out.bin"), None)
            .must_err()
            .kind(),
        "too_large"
    );
    fs::remove_dir_all(&dir).must();
}

#[test]
fn copy_stream_does_not_fabricate_missing_parents() {
    let dir = temp_dir("stream-parent");
    let source = dir.join("blob.bin");
    fs::write(&source, b"x").must();
    let missing = dir.join("no").join("such").join("dir.bin");
    assert_eq!(
        copy_stream(&source, &missing, None).must_err().kind(),
        "io_error"
    );
    fs::remove_dir_all(&dir).must();
}

/// Cross-directory copies are the cross-volume case without needing two
/// mounts: the temp file lives next to `dest` (so the final rename is local
/// and atomic) and no `cp`/`mv` process is involved. Both directories end
/// with exactly their expected entry, so a temp leak would fail here.
#[test]
fn copy_across_parent_directories_keeps_the_temp_next_to_dest() {
    let dir = temp_dir("stream-cross-dir");
    let source_dir = dir.join("source");
    let dest_dir = dir.join("dest");
    fs::create_dir(&source_dir).must();
    fs::create_dir(&dest_dir).must();
    let source = source_dir.join("blob.bin");
    let dest = dest_dir.join("copy.bin");
    fs::write(&source, b"cross-directory bytes").must();

    let (_revision, bytes) = copy_stream(&source, &dest, None).must();

    assert_eq!(bytes, 21);
    assert_eq!(fs::read(&dest).must(), b"cross-directory bytes");
    assert_eq!(fs::read(&source).must(), b"cross-directory bytes");
    let names = |path: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(path)
            .must()
            .map(|entry| entry.must().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&source_dir), ["blob.bin"]);
    assert_eq!(names(&dest_dir), ["copy.bin"]);
    fs::remove_dir_all(&dir).must();
}

/// A copy or move onto the same file is refused before any byte is written:
/// the old path copied the file over itself and then removed the only copy.
#[test]
fn copy_and_move_onto_the_same_file_are_refused() {
    let dir = temp_dir("same-file");
    let path = dir.join("only.bin");
    let payload = b"the only copy";
    fs::write(&path, payload).must();

    assert_eq!(
        copy_stream(&path, &path, None).must_err().kind(),
        "invalid_input"
    );
    assert_eq!(
        move_stream(&path, &path, None).must_err().kind(),
        "invalid_input"
    );
    assert_eq!(fs::read(&path).must(), payload, "bytes must survive");

    // A different spelling of the same path is the same file too.
    let spelled = dir.join(".").join("only.bin");
    assert_eq!(
        move_stream(&path, &spelled, None).must_err().kind(),
        "invalid_input"
    );
    assert_eq!(fs::read(&path).must(), payload);
    fs::remove_dir_all(&dir).must();
}

#[cfg(unix)]
#[test]
fn copy_and_move_refuse_symlink_and_hardlink_aliases() {
    let dir = temp_dir("same-file-links");
    let real = dir.join("real.bin");
    let payload = b"linked bytes";
    fs::write(&real, payload).must();

    let symlink = dir.join("alias.bin");
    std::os::unix::fs::symlink(&real, &symlink).must();
    assert_eq!(
        move_stream(&symlink, &real, None).must_err().kind(),
        "invalid_input",
        "a symlink and its target are one file"
    );
    assert_eq!(fs::read(&real).must(), payload);

    let hardlink = dir.join("hard.bin");
    fs::hard_link(&real, &hardlink).must();
    assert_eq!(
        copy_stream(&real, &hardlink, None).must_err().kind(),
        "invalid_input",
        "hardlinks are one inode"
    );
    assert_eq!(fs::read(&real).must(), payload);
    fs::remove_dir_all(&dir).must();
}

#[test]
fn move_stream_relocates_the_source() {
    let dir = temp_dir("move");
    let source = dir.join("blob.bin");
    let dest = dir.join("moved.bin");
    let payload: Vec<u8> = (0_u32..4096).flat_map(|n| n.to_be_bytes()).collect();
    fs::write(&source, &payload).must();

    let (revision, bytes, note) = move_stream(&source, &dest, None).must();

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(revision, revision_of(&payload));
    assert_eq!(fs::read(&dest).must(), payload);
    assert!(!source.exists(), "a move removes the source");
    assert!(note.is_none(), "a clean move carries no note: {note:?}");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn move_stream_holds_the_revision_guard_when_given_one() {
    let dir = temp_dir("move-guard");
    let source = dir.join("blob.bin");
    let dest = dir.join("moved.bin");
    fs::write(&source, b"new bytes").must();
    fs::write(&dest, b"old bytes").must();

    // A stale revision refuses the move and leaves BOTH sides untouched: no
    // copy landed and the source is still where it was.
    let stale = revision_of(b"something else");
    assert_eq!(
        move_stream(&source, &dest, Some(&stale)).must_err().kind(),
        "conflict"
    );
    assert_eq!(fs::read(&dest).must(), b"old bytes");
    assert!(source.exists(), "a refused move must not remove the source");

    let current = revision_of(b"old bytes");
    assert!(move_stream(&source, &dest, Some(&current)).is_ok());
    assert_eq!(fs::read(&dest).must(), b"new bytes");
    assert!(!source.exists());
    fs::remove_dir_all(&dir).must();
}

/// A removal that fails must not turn the whole move into a lie: the copy
/// stands, the source remains, and the note names what happened. Pinned on
/// POSIX by making the source's directory read-only after the copy is in
/// place (a read-only directory forbids unlink but not read).
#[cfg(unix)]
#[test]
fn move_stream_says_so_when_only_the_removal_fails() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("move-note");
    let locked = dir.join("locked");
    fs::create_dir(&locked).must();
    let source = locked.join("blob.bin");
    let dest = dir.join("moved.bin");
    fs::write(&source, b"payload").must();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).must();

    let (revision, bytes, note) = move_stream(&source, &dest, None).must();

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).must();
    assert_eq!(bytes, 7);
    assert_eq!(revision, revision_of(b"payload"));
    assert_eq!(fs::read(&dest).must(), b"payload", "the copy stands");
    assert!(source.exists(), "the source could not be removed");
    let note = note.must_msg("a failed removal must carry a note");
    assert!(note.contains("could not be removed"), "{note}");
    assert!(note.contains("blob.bin"), "{note}");
    fs::remove_dir_all(&dir).must();
}

#[test]
fn delete_removes_the_file_and_reports_what_was_deleted() {
    let dir = temp_dir("delete");
    let path = dir.join("blob.bin");
    let payload: Vec<u8> = (0_u32..4096).flat_map(|n| n.to_be_bytes()).collect();
    fs::write(&path, &payload).must();

    let revision = delete(&path, None).must();

    assert_eq!(revision, revision_of(&payload));
    assert!(!path.exists());
    assert_eq!(
        delete(&path, None).must_err().kind(),
        "not_found",
        "deleting twice fails like `rm`"
    );
    fs::remove_dir_all(&dir).must();
}

#[test]
fn delete_holds_the_revision_guard_when_given_one() {
    let dir = temp_dir("delete-guard");
    let path = dir.join("blob.bin");
    fs::write(&path, b"the bytes").must();

    // A stale revision refuses the delete and leaves the file standing.
    let stale = revision_of(b"something else");
    assert_eq!(delete(&path, Some(&stale)).must_err().kind(), "conflict");
    assert!(path.exists(), "a refused delete must keep the file");

    let current = revision_of(b"the bytes");
    assert_eq!(delete(&path, Some(&current)).must(), current);
    assert!(!path.exists());
    fs::remove_dir_all(&dir).must();
}
