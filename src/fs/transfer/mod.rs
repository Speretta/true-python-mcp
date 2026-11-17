//! Streaming copies, moves and deletes for opaque byte payloads.

mod delete;

pub use delete::delete;

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;

use crate::error::Error;

use super::read::{MAX_FILE_SIZE, open_source};
use super::revision::token_from_hex;
use super::sweep;
use super::write::{
    create_temp, preserve_mode, recheck_unchanged, rename_gate, resolve_target, sync_parent,
    verify_revision,
};

/// Stream-copy `source` to `dest` byte-for-byte, honoring the same size cap
/// as every other read. The bytes move in fixed-size chunks, never buffered
/// whole, and the destination lands atomically via a sibling temp file +
/// rename, so an observer never sees a half-written `dest`.
///
/// Unlike [`write`], the content need not be UTF-8: this is the primitive
/// for moving opaque payloads (blobs, binaries) into place without
/// round-tripping them through the LLM's context. Returns the `dest`
/// revision (over the raw bytes) and the number of bytes copied.
///
/// `expected_revision` is the conflict guard, and it is optional on purpose:
/// without it the copy overwrites `dest` unconditionally, the `cp` semantics
/// a copy primitive is expected to have. With it, `dest` must still hash to
/// that revision (of any existing bytes; the check is binary-safe) or the
/// copy is refused with [`Error::Conflict`], exactly like [`write`].
///
/// Writes follow symlinks exactly like [`write`]: `dest` is resolved first
/// and the rename lands next to the resolved target. The parent directory
/// must exist; like [`write`], this never fabricates directories from a
/// typo'd path.
///
/// Cross-platform: the temp file is created next to `dest`, never next to
/// `source`, so the final rename stays on one filesystem even when the two
/// paths are on different volumes. No shell, `cp`, or `mv` process is
/// involved on any platform (Windows included). Same-file detection uses
/// canonical paths everywhere (which normalizes case on a case-insensitive
/// filesystem) and device/inode identity on Unix.
pub fn copy_stream(
    source: &Path,
    dest: &Path,
    expected_revision: Option<&str>,
) -> Result<(String, u64), Error> {
    if same_file(source, dest) {
        return Err(Error::invalid_input(format!(
            "source and dest are the same file: {}; copying it over itself would replace \
             the bytes with themselves and a move would then delete it",
            source.display()
        )));
    }
    let target = resolve_target(dest);
    if let Some(revision) = expected_revision {
        verify_revision(&target, dest, revision)?;
    }
    if let Some(parent) = target.parent() {
        sweep::sweep_stale_temps(parent);
    }
    let (tmp, writer) = create_temp(&target)?;
    match copy_via_temp(source, &tmp, writer, &target, dest) {
        Ok(result) => Ok(result),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error)
        }
    }
}

/// [`copy_stream`] followed by removing `source`, the `mv` semantics a host
/// without a shell or move tool needs. The removal runs only after the copy
/// is verified (the rename landed, the bytes were hashed), so a failed move
/// never loses data. When only the removal fails, the copy stands and the
/// note says so: `dest` is already correct, and the honest report is
/// "copied, the source remains" rather than an error that hides the copy.
/// Returns the `dest` revision, the bytes moved, and that note (`None` when
/// the source is gone.
pub fn move_stream(
    source: &Path,
    dest: &Path,
    expected_revision: Option<&str>,
) -> Result<(String, u64, Option<String>), Error> {
    let (revision, bytes) = copy_stream(source, dest, expected_revision)?;
    let note = match fs::remove_file(source) {
        Ok(()) => None,
        Err(error) => Some(format!(
            "the copy to {} succeeded but {} could not be removed: {error}",
            dest.display(),
            source.display()
        )),
    };
    Ok((revision, bytes, note))
}

/// The copy itself: open the source, stream it into the temp file while
/// hashing, then rename. `reported` is the caller's spelling of `dest`,
/// used in errors. The source's permission bits are not propagated: `dest`
/// is a fresh file owned by the copying user, matching [`write`].
fn copy_via_temp(
    source: &Path,
    tmp: &Path,
    mut writer: fs::File,
    target: &Path,
    reported: &Path,
) -> Result<(String, u64), Error> {
    let (_, mut reader) = open_source(source)?;
    let io = |err| Error::io(reported.to_path_buf(), err);
    preserve_mode(target, tmp);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut copied: u64 = 0;
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|err| Error::io(source.to_path_buf(), err))?;
        if count == 0 {
            break;
        }
        copied += count as u64;
        // The metadata check in `open_source` is TOCTOU: re-check the running
        // count so a file grown past the cap mid-copy is still rejected.
        if copied > MAX_FILE_SIZE {
            return Err(Error::TooLarge {
                path: source.to_path_buf(),
                max_mib: MAX_FILE_SIZE / (1024 * 1024),
            });
        }
        hasher.update(&buffer[..count]);
        writer.write_all(&buffer[..count]).map_err(io)?;
    }
    writer.sync_all().map_err(io)?;
    // The verified stamp (when the caller supplied a revision) is rechecked
    // here: an external save landing between the check and this rename must
    // lose, exactly as in [`write`].
    rename_gate(target);
    recheck_unchanged(target, reported)?;
    fs::rename(tmp, target).map_err(io)?;
    sync_parent(target);
    let revision = token_from_hex(hasher.finalize().to_hex().as_str());
    Ok((revision, copied))
}

/// Whether `left` and `right` name the same file: one canonical path (which
/// resolves symlinks, `.` components and relative spellings) or, on Unix, one
/// device and inode (hardlinks). [`copy_stream`] refuses such a pair up front:
/// `copy_stream(a, a)` would write the file over itself and [`move_stream`]
/// would then remove the only copy. Windows compares canonical paths only;
/// hardlink detection there would need file-id metadata the stable std API
/// does not expose.
fn same_file(left: &Path, right: &Path) -> bool {
    if let (Ok(left), Ok(right)) = (fs::canonicalize(left), fs::canonicalize(right))
        && left == right
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(left), Ok(right)) = (fs::metadata(left), fs::metadata(right))
            && left.dev() == right.dev()
            && left.ino() == right.ino()
        {
            return true;
        }
    }
    false
}
