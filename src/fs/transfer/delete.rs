//! Deleting a file and reporting exactly what was removed.

use std::fs;
use std::path::Path;
#[cfg(debug_assertions)]
use std::path::PathBuf;

use crate::error::Error;

use super::super::lock::{self, with_file_lock};
use super::super::read::read_bytes;
use super::super::revision::{normalize_revision, revision_of};
use super::super::write::{recheck_unchanged, resolve_target, stat_fingerprint};

/// Deletes `path` and returns the revision of the bytes it removed, so the
/// caller can say exactly what was deleted. `expected_revision` is the
/// conflict guard: with it, the file must still hash to that revision (the
/// check is binary-safe, like [`super::copy_stream`]'s) or nothing is deleted and
/// the call fails with [`Error::Conflict`]; without it the delete is
/// unconditional, the `rm` semantics a delete primitive is expected to have.
///
/// The guarded path takes the stat fingerprint BEFORE the bytes are read,
/// verifies the revision, records both, then rechecks the fingerprint just
/// before the unlink (via the same verified stamp [`write`] uses), so an
/// external save landing between the check and the removal loses instead of
/// having its bytes deleted unseen.
pub fn delete(path: &Path, expected_revision: Option<&str>) -> Result<String, Error> {
    let expected = expected_revision
        .map(|revision| normalize_revision(path, revision))
        .transpose()?;
    with_file_lock(path, || {
        // Resolve once at the start of the flow: the revision, the stamp and
        // the unlink must all name the same file even if a symlink is
        // retargeted mid-call.
        let target = resolve_target(path);
        // The stat fingerprint is taken BEFORE the bytes are read, exactly
        // like `read_verified`: an external replace between the read and the
        // stat used to record the NEW file's fingerprint next to the OLD
        // bytes' revision, so the pre-unlink recheck passed and deleted a file
        // nobody had verified.
        let stat = stat_fingerprint(path);
        delete_gate(path);
        let bytes = read_bytes(path)?;
        let current = revision_of(&bytes);
        if let Some(revision) = expected {
            if current != revision {
                return Err(Error::Conflict {
                    path: path.to_path_buf(),
                    expected: revision,
                    current,
                });
            }
            lock::record_verified(
                &lock::stamp_key(path),
                lock::VerifiedStamp {
                    stat,
                    revision: current.clone(),
                    target: target.clone(),
                },
            );
            recheck_unchanged(&target, path)?;
        }
        fs::remove_file(path).map_err(|error| Error::io(path.to_path_buf(), error))?;
        Ok(current)
    })
}

/// Test-only pause between the stat and the read in [`delete`], compiled into
/// debug builds only and inert unless `TPMCP_TEST_DELETE_GATE` points at a
/// directory. The cross-process race test replaces the file in that window
/// and releases `<dir>/go`.
#[cfg(debug_assertions)]
fn delete_gate(path: &Path) {
    use std::time::{Duration, Instant};
    let Some(dir) = std::env::var_os("TPMCP_TEST_DELETE_GATE").map(PathBuf::from) else {
        return;
    };
    let ready = dir.join(format!("delete-ready-{}", std::process::id()));
    let _ = std::fs::write(&ready, path.display().to_string());
    let go = dir.join("go");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !go.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(not(debug_assertions))]
fn delete_gate(_path: &Path) {}
