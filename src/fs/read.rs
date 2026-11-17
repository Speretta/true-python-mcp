//! Reading text and raw bytes under the shared size cap.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::error::Error;

use super::lock;
use super::revision::{Snapshot, normalize_revision, revision_of};
use super::write::{resolve_target, stat_fingerprint};

/// Files larger than this are rejected to keep reads and diffs token-safe.
pub(super) const MAX_FILE_SIZE: u64 = 32 * 1024 * 1024;

/// Read a text file into a [`Snapshot`].
pub fn read(path: &Path) -> Result<Snapshot, Error> {
    let bytes = read_bytes(path)?;
    let content = String::from_utf8(bytes).map_err(|_| Error::NotUtf8 {
        path: path.to_path_buf(),
    })?;
    let revision = revision_of(content.as_bytes());
    Ok(Snapshot { content, revision })
}

/// A read that did not require a caller revision: the snapshot plus the
/// pre-read fingerprint and resolved target the pre-rename recheck needs.
///
/// The fields are private outside this module so a caller cannot invent a
/// stamp: it must go through [`read_stamped`] and [`record_stamp`], which
/// keeps the fingerprint's read-before-bytes order intact.
#[derive(Debug)]
pub struct StampedRead {
    /// The bytes read, with their content revision.
    pub snapshot: Snapshot,
    /// `(mtime, size)` taken BEFORE the bytes were read.
    stat: Option<lock::FileStat>,
    /// The file the path resolved to at read time.
    target: PathBuf,
}

/// Read a text file without judging the caller's revision, capturing the
/// stat fingerprint BEFORE the read. The single read yields the content and
/// its revision; the caller decides whether a stale revision is acceptable
/// and, when it writes the result, records this stamp first so the
/// pre-rename recheck sees an external save landing mid-call.
///
/// `cell_edit` is the only user: it needs one read to compare revisions AND
/// validate the text anchor, and it must record the revision it actually
/// applied onto. Every other mutating flow uses [`read_verified`].
pub fn read_stamped(path: &Path) -> Result<StampedRead, Error> {
    let target = resolve_target(path);
    let stat = stat_fingerprint(path);
    let snapshot = read(path)?;
    Ok(StampedRead {
        snapshot,
        stat,
        target,
    })
}

/// Record the verified stamp that [`crate::fs::write`] consumes before its
/// rename, from a [`read_stamped`] read. Same conflict contract as
/// [`read_verified`], but the accepted revision is the one the read saw, not
/// a caller-supplied token.
pub fn record_stamp(path: &Path, read: &StampedRead) {
    lock::record_verified(
        &lock::stamp_key(path),
        lock::VerifiedStamp {
            stat: read.stat,
            revision: read.snapshot.revision.clone(),
            target: read.target.clone(),
        },
    );
}

/// Read a text file and verify it matches the caller-supplied `revision`.
///
/// On mismatch returns [`Error::Conflict`] carrying the current revision so
/// the caller can re-read and retry.
///
/// On success the file's stat fingerprint is recorded for the pre-rename
/// recheck in [`write`]. The fingerprint is taken BEFORE the bytes are
/// read: an external save landing during the read shows up as a revision
/// mismatch here, and one landing after the read shows up at write time.
pub fn read_verified(path: &Path, revision: &str) -> Result<Snapshot, Error> {
    let expected = normalize_revision(path, revision)?;
    let target = resolve_target(path);
    let stat = stat_fingerprint(path);
    let snapshot = read(path)?;
    if snapshot.revision != expected {
        return Err(Error::Conflict {
            path: path.to_path_buf(),
            expected,
            current: snapshot.revision,
        });
    }
    lock::record_verified(
        &lock::stamp_key(path),
        lock::VerifiedStamp {
            stat,
            revision: snapshot.revision.clone(),
            target,
        },
    );
    Ok(snapshot)
}

/// Validate `path` as a readable, size-capped regular file and open it for
/// streaming. Shared by [`read_bytes`] and [`copy_stream`] so the size cap
/// and regular-file check are enforced identically. The returned handle makes
/// the stat→read TOCTOU window explicit; callers re-check the actual byte
/// count as they consume the stream.
pub(super) fn open_source(path: &Path) -> Result<(u64, fs::File), Error> {
    let meta = fs::metadata(path).map_err(|source| match source.kind() {
        std::io::ErrorKind::NotFound => Error::NotFound {
            path: path.to_path_buf(),
        },
        _ => Error::io(path.to_path_buf(), source),
    })?;
    if !meta.is_file() {
        return Err(Error::invalid_input(format!(
            "not a regular file: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_FILE_SIZE {
        return Err(Error::TooLarge {
            path: path.to_path_buf(),
            max_mib: MAX_FILE_SIZE / (1024 * 1024),
        });
    }
    let file = fs::File::open(path).map_err(|source| Error::io(path.to_path_buf(), source))?;
    Ok((meta.len(), file))
}

pub(super) fn read_bytes(path: &Path) -> Result<Vec<u8>, Error> {
    let (_, file) = open_source(path)?;
    read_gate(path);
    // Cap the read at MAX + 1: a file that grows past the limit after the
    // stat is stopped at the limit plus one byte instead of being buffered
    // whole and rejected afterwards. The extra byte is what proves the cap
    // was crossed.
    let mut bytes = Vec::new();
    file.take(MAX_FILE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| Error::io(path.to_path_buf(), source))?;
    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(Error::TooLarge {
            path: path.to_path_buf(),
            max_mib: MAX_FILE_SIZE / (1024 * 1024),
        });
    }
    Ok(bytes)
}

/// Test-only pause between `open_source`'s stat and the capped read,
/// compiled into debug builds only and inert unless `TPMCP_TEST_READ_GATE`
/// points at a directory. The growing-file test extends the file in that
/// window and releases `<dir>/go`.
#[cfg(debug_assertions)]
fn read_gate(path: &Path) {
    use std::time::{Duration, Instant};
    let Some(dir) = std::env::var_os("TPMCP_TEST_READ_GATE").map(PathBuf::from) else {
        return;
    };
    let ready = dir.join(format!("read-ready-{}", std::process::id()));
    let _ = std::fs::write(&ready, path.display().to_string());
    let go = dir.join("go");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !go.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(not(debug_assertions))]
fn read_gate(_path: &Path) {}
