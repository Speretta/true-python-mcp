//! Atomic writes: a sibling temp file, fsync, an external-save recheck and a
//! rename that observers never see half-done.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::Error;

use super::lock;
use super::read::read_bytes;
use super::revision::{normalize_revision, revision_of};
use super::sweep;

/// Atomically write `content` to `path` and return the revision of the
/// written content. The parent directory must exist; create paths use
/// [`create`] instead, so a typo'd path never fabricates directories.
///
/// The bytes are written to a sibling temp file, fsynced, then renamed over
/// the target, so observers never see a partially written file.
///
/// Writes follow symlinks, matching reads: `path` is resolved first and the
/// rename lands next to the RESOLVED target. Renaming over the symlink
/// itself would replace the link with a regular file while every read keeps
/// following the old target; after the first edit the user's real file
/// (dotfiles/sync setups) would silently stop receiving updates. Hardlinks
/// cannot be preserved by any rename-based atomic write (the edit lands on a
/// fresh inode); this matches how Jupyter/nbformat itself saves.
///
/// The target's permission bits are copied onto the temp file before the
/// rename (best-effort), so an edit preserves e.g. 0600. Ownership is NOT
/// preserved: the rename installs the temp file, owned by the writing user;
/// if the target had another owner (group-writable directory), the owner
/// changes. Inherent to atomic-rename writes without privileges.
///
/// Durability: the temp file is fsynced before the rename and, on Unix, the
/// parent directory is fsynced after it, so a power loss after a successful
/// return leaves the new directory entry durable on filesystems that honor
/// directory fsync. Windows cannot open a directory as a file this way: the
/// rename is still atomic there, but crash durability of the new entry is
/// not promised. The same contract applies to [`crate::fs::copy_stream`].
pub fn write(path: &Path, content: &str) -> Result<String, Error> {
    let target = resolve_target(path);
    if let Some(parent) = target.parent() {
        sweep::sweep_stale_temps(parent);
    }
    write_via_temp(&target, path, content)?;
    Ok(revision_of(content.as_bytes()))
}

/// The write itself: a fresh temp file, fsync, external-editor recheck,
/// rename, then a best-effort parent-directory sync. `reported` is the
/// caller's spelling of the path, used in errors. The temp is created with
/// `create_new` and removed on every failure path.
pub(super) fn write_via_temp(target: &Path, reported: &Path, content: &str) -> Result<(), Error> {
    let io = |source| Error::io(reported.to_path_buf(), source);
    let (tmp, mut file) = create_temp(target)?;
    let result = (|| {
        preserve_mode(target, &tmp);
        file.write_all(content.as_bytes()).map_err(io)?;
        file.sync_all().map_err(io)?;
        drop(file);
        rename_gate(target);
        recheck_unchanged(target, reported)?;
        fs::rename(&tmp, target).map_err(io)?;
        sync_parent(target);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Test-only rename pause hook: compiled into debug builds only and inert
/// unless `TPMCP_TEST_RENAME_GATE` points at a directory. When set, a write
/// or copy announces itself by creating `<dir>/ready-<pid>` (content: the
/// target path), then waits for `<dir>/go` to appear, polling every 25 ms
/// for at most 120 s. `tests/robustness.rs` uses it to force the hard
/// two-process interleaving: P1 pauses here AFTER passing revision verify
/// but BEFORE the rename, the competitor's request is injected, then P1 is
/// released. Release builds never compile this in.
#[cfg(debug_assertions)]
pub(super) fn rename_gate(target: &Path) {
    use std::time::{Duration, Instant};
    let Some(dir) = std::env::var_os("TPMCP_TEST_RENAME_GATE").map(PathBuf::from) else {
        return;
    };
    let ready = dir.join(format!("ready-{}", std::process::id()));
    let _ = std::fs::write(&ready, target.display().to_string());
    let go = dir.join("go");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !go.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(not(debug_assertions))]
pub(super) fn rename_gate(_target: &Path) {}

/// Final external-editor check immediately before the rename.
///
/// If this flow verified a revision earlier ([`read_verified`] recorded the
/// fingerprint) and the target's `(mtime, size)` changed since, an external
/// program (one that takes neither our lock nor part in the revision
/// protocol) saved mid-call. The stat is only a cheap filter: when it
/// differs we re-read and decide by content, so a bare `touch` or a
/// byte-identical save is not a conflict; anything else aborts with the same
/// [`Error::Conflict`] the revision guard produces. The content check reads
/// raw bytes, so a binary destination is compared without a UTF-8 round-trip.
///
/// This SHRINKS the in-call TOCTOU window from "parse + mutate + serialize"
/// (milliseconds) to "re-stat → rename" (microseconds); it does not close
/// it. A save landing between the re-stat and the rename is still lost, and
/// an identical-size save inside the filesystem's timestamp granularity is
/// undetectable. Create flows verified nothing and skip the check.
pub(super) fn recheck_unchanged(target: &Path, reported: &Path) -> Result<(), Error> {
    let Some(stamp) = lock::take_stamp(&lock::stamp_key(reported)) else {
        return Ok(()); // create path / unverified flow: nothing to recheck
    };
    if stamp.target != target {
        return Err(Error::Retargeted {
            path: reported.to_path_buf(),
            was: stamp.target,
            now: target.to_path_buf(),
        });
    }
    // Re-resolve at the recheck: a retarget can land after `write`/`copy`
    // resolved the target and before the rename. The write is still aimed at
    // the old resolution, but the user's intent (the path) now names another
    // file, so refusing is the only answer that cannot surprise them.
    let current_target = resolve_target(reported);
    if stamp.target != current_target {
        return Err(Error::Retargeted {
            path: reported.to_path_buf(),
            was: stamp.target,
            now: current_target,
        });
    }
    let Some(verified) = stamp.stat else {
        return Ok(()); // fingerprint unavailable at verify time
    };
    if stat_fingerprint(target) == Some(verified) {
        return Ok(());
    }
    let current = read_bytes(target)?;
    let current = revision_of(&current);
    if current == stamp.revision {
        return Ok(()); // timestamp-only change: content is what we verified
    }
    Err(Error::Conflict {
        path: reported.to_path_buf(),
        expected: stamp.revision,
        current,
    })
}

/// `(mtime, size)` fingerprint of `path`, or `None` when unavailable.
pub(super) fn stat_fingerprint(path: &Path) -> Option<lock::FileStat> {
    let meta = fs::metadata(path).ok()?;
    Some(lock::FileStat(meta.modified().ok()?, meta.len()))
}

/// Like [`write`](self::write), but creates missing parent directories first. Only the
/// create-mode tools (`notebook_create`, `py_write` without a revision) may
/// call this; generic writes must not fabricate directories from a typo'd
/// path.
pub fn create(path: &Path, content: &str) -> Result<String, Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| Error::io(parent.to_path_buf(), source))?;
    }
    write(path, content)
}

/// Whether ANY filesystem entry exists at `path`, including directories,
/// unreadable files and symlinks (even dangling ones). One stat, no read:
/// create-mode tools must refuse to clobber entries that [`crate::fs::read`] cannot
/// see (non-UTF-8, oversized, permission-denied), and a read-based
/// existence test would both destroy them and pay O(bytes) for a yes/no
/// question.
pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Verify a copy target's current bytes match `revision` before overwriting
/// it, binary-safe, unlike [`read_verified`] (a copy target may be any
/// bytes). Same [`Error::Conflict`] contract, and like [`read_verified`] the
/// stat fingerprint is recorded first so [`recheck_unchanged`] catches an
/// external save landing mid-copy.
pub(super) fn verify_revision(path: &Path, reported: &Path, revision: &str) -> Result<(), Error> {
    let expected = normalize_revision(reported, revision)?;
    let stat = stat_fingerprint(path);
    let bytes = read_bytes(path)?;
    let current = revision_of(&bytes);
    if current != expected {
        return Err(Error::Conflict {
            path: reported.to_path_buf(),
            expected,
            current,
        });
    }
    lock::record_verified(
        &lock::stamp_key(reported),
        lock::VerifiedStamp {
            stat,
            revision: current,
            target: path.to_path_buf(),
        },
    );
    Ok(())
}

/// The real file behind `path`: canonicalize resolves every symlink, so an
/// edit through a symlinked path renames over the real target (see
/// [`write`]). Falls back to `path` itself when the file does not exist yet
/// (create paths): there is nothing to resolve, and the create tools refuse
/// to replace any existing entry, including symlinks.
pub(super) fn resolve_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Copy the target's permission bits onto the temp file (best-effort: a
/// platform that cannot do this must not fail the write itself).
pub(super) fn preserve_mode(target: &Path, tmp: &Path) {
    if let Ok(meta) = fs::metadata(target) {
        let _ = fs::set_permissions(tmp, meta.permissions());
    }
}

/// How many colliding temp names a flow tries before refusing. A collision
/// means another tpmcp (or a hostile entry) already owns the name; a random
/// 48-bit suffix makes a genuine collision vanishingly unlikely.
const TEMP_ATTEMPTS: usize = 16;

/// Create a fresh sibling temp file with `create_new` (O_EXCL): an existing
/// entry, including a symlink or a directory, is never followed or reused.
/// Same directory (hence same filesystem), so the final rename is atomic.
pub(super) fn create_temp(target: &Path) -> Result<(PathBuf, fs::File), Error> {
    for attempt in 0..TEMP_ATTEMPTS {
        let tmp = temp_path(target, attempt);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err(Error::io(target.to_path_buf(), source)),
        }
    }
    Err(Error::invalid_input(format!(
        "cannot create a unique temp file next to {}: {TEMP_ATTEMPTS} candidate names already exist; remove the stale entries and retry",
        target.display()
    )))
}

/// Sibling temp file name: a random suffix plus the target name, so a local
/// attacker cannot pre-create the path. `TPMCP_TEST_TEMP_TAG` (debug builds
/// only) makes the name predictable for the symlink-refusal test, with the
/// attempt number appended so a collision retries.
fn temp_path(path: &Path, attempt: usize) -> PathBuf {
    let unique = temp_suffix(attempt);
    let name = format!(
        ".{unique}.{}.tpmcp-tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    path.with_file_name(name)
}

fn temp_suffix(_attempt: usize) -> String {
    #[cfg(debug_assertions)]
    if let Ok(tag) = std::env::var("TPMCP_TEST_TEMP_TAG") {
        return format!("{tag}-{_attempt}");
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let digest = blake3::hash(format!("{}-{nanos}-{count}", std::process::id()).as_bytes())
        .to_hex()
        .to_string();
    digest[..12].to_string()
}

/// Fsync the parent directory after a rename, so the new directory entry is
/// durable on Unix. Windows cannot open a directory as a file this way; the
/// rename is still atomic there, but crash durability of the entry is not
/// promised.
pub(super) fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}
