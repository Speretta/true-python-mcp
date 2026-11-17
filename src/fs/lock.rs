//! Per-path locking: an in-process mutex plus a cross-process OS advisory
//! lock, both held across the whole verified-write flow.
//!
//! [`with_file_lock`] serializes every mutation of one file:
//!
//! 1. The in-process mutex (fast path) serializes pipelined tool calls of
//!    this server instance: rmcp spawns each request as an independent
//!    task, so two `cell_edit`s on one file can genuinely overlap.
//! 2. An OS advisory lock (`flock`/`LockFileEx` via the `fd-lock` crate, no
//!    unsafe here) serializes separate tpmcp processes: two AI clients
//!    each spawn their own server, and without this both could pass
//!    `read_verified` at revision A and the second rename would silently
//!    destroy the first writer's update.
//!
//! ## Why the OS lock is NOT on the notebook file itself
//!
//! Our atomic write renames a temp file over the target, and rename swaps
//! the inode behind the path. A `flock` on the notebook's own inode does not
//! exclude a competitor that opens the path *after* the rename: P1 locks
//! inode i1 and writes; P2 opens the path, now inode i2, locks i2 without
//! blocking, verifies and renames: both processes are past-verify at once
//! and one update is lost. The lock object must therefore have a *stable
//! name that is never renamed*. Two candidates:
//!
//! - A sidecar next to the notebook (`nb.ipynb.lock`): pollutes the user's
//!   project directory and git status, and cannot be created at all when
//!   the notebook's directory is read-only; both realistic for an editing
//!   tool.
//! - A per-canonical-path lock file under the user cache dir (**chosen**):
//!   `$XDG_CACHE_HOME|~/.cache` (Unix), `~/Library/Caches` (macOS),
//!   `%LOCALAPPDATA%` (Windows), `tpmcp/locks/<blake3(key)>.lock`. The
//!   project tree stays clean, locking works for read-only directories, and
//!   keying by canonical path makes every spelling of the same file share
//!   one lock, the same key the in-process mutex uses. `TPMCP_LOCK_DIR`
//!   (absolute) overrides the directory; the test suites and CI use it to
//!   stay out of the real cache.
//!
//! Lock files are empty and are never deleted: unlinking a lock file
//! reintroduces an open-vs-unlink race between processes (P2 could lock a
//! fresh inode while P1 holds the unlinked old one). They cost one inode
//! per edited file in the cache dir.
//!
//! If the lock file cannot be opened or locked (no `$HOME`/`LOCALAPPDATA`,
//! exotic sandbox), we warn and continue with in-process locking only,
//! degrading to the previous behavior rather than failing every write.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::SystemTime;

use crate::error::Error;

/// Run `f` while holding both locks for `path` (see the module docs),
/// serializing tpmcp's mutations of the same file across concurrent tool
/// calls *and* concurrent tpmcp processes.
pub fn with_file_lock<T>(path: &Path, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    with_file_locks(std::slice::from_ref(&path), f)
}

/// Run `f` while holding the locks for every path in `paths`. A mutation that
/// touches two files (a move locks the source it removes and the dest it
/// writes) must hold both for the whole flow; a single-path lock would let a
/// competing edit land on the source between the copy and the removal and be
/// silently deleted.
///
/// Keys are sorted before acquisition, so every caller that locks one pair
/// takes the same global order and two moves in opposite argument order
/// cannot deadlock. Duplicate keys are collapsed: a caller that names one
/// file twice takes its lock once.
pub fn with_file_locks<T>(
    paths: &[&Path],
    f: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let mut keys: Vec<PathBuf> = paths.iter().map(|path| lock_key(path)).collect();
    keys.sort_unstable();
    keys.dedup();

    // In-process mutexes first, in the same sorted order as the OS locks.
    let mutexes: Vec<Arc<Mutex<()>>> = keys.iter().map(|key| mutex_for(key)).collect();
    let _in_process: Vec<_> = mutexes
        .iter()
        .map(|mutex| {
            // A poisoned mutex only means a previous holder panicked; the
            // atomic write design keeps the file itself consistent.
            mutex
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
        .collect();
    // Start with clean fingerprints: a previous flow that aborted between
    // verify and write must not leak its stamp into this flow's pre-rename
    // recheck. Cleared under the mutexes, so only the holder can clear. The
    // stamp key deliberately does NOT follow the final symlink (see
    // [`stamp_key`]), so clear by path, not by the lock key.
    for path in paths {
        clear_stamp(&stamp_key(path));
    }
    let mut os_locks: Vec<fd_lock::RwLock<File>> = keys
        .iter()
        .filter_map(|key| open_lock_file(key).map(fd_lock::RwLock::new))
        .collect();
    let _cross_process: Vec<_> = os_locks.iter_mut().filter_map(write_lock).collect();
    f()
}

/// `(mtime, size)` fingerprint of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStat(pub SystemTime, pub u64);

/// What the file looked like when `read_verified` accepted the caller's
/// revision, plus that revision. `fs::write` consumes the stamp for a
/// final re-stat before the rename (see `recheck_unchanged` in `fs`): an
/// external editor that saves mid-call turns the write into the same
/// Conflict the revision guard produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedStamp {
    /// `None` when the stat was unavailable at verify time; the recheck
    /// then stays permissive.
    pub stat: Option<FileStat>,
    pub revision: String,
    /// The file the path resolved to when the revision was verified. A
    /// symlink retarget between verify and write changes the resolution; the
    /// recheck refuses the write instead of treating the new target as a
    /// fresh create.
    pub target: PathBuf,
}

/// Record the fingerprint `read_verified` accepted for `key`.
pub fn record_verified(key: &Path, stamp: VerifiedStamp) {
    stamp_table()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.to_path_buf(), stamp);
}

/// Remove and return the stamp recorded for `key`; the verified flow's
/// write consumes it.
pub fn take_stamp(key: &Path) -> Option<VerifiedStamp> {
    stamp_table()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(key)
}

fn clear_stamp(key: &Path) {
    take_stamp(key);
}

fn stamp_table() -> &'static RwLock<HashMap<PathBuf, VerifiedStamp>> {
    // Poison recovery (same policy as the lock table): the map only holds
    // independent entries, so a poisoned table is still a valid table.
    static TABLE: OnceLock<RwLock<HashMap<PathBuf, VerifiedStamp>>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Blocking write lock on the sidecar lock file. On failure we warn and
/// fall back to in-process locking rather than failing the user's write.
/// A blocking `flock` can in principle be interrupted (EINTR), but tpmcp
/// installs no signal handlers on its worker threads. A terminal Ctrl-C
/// kills the process by default disposition before the syscall returns,
/// so the reachable failures are environmental (missing cache dir,
/// sandboxing) and degrading with a loud warning is the useful behavior.
fn write_lock(lock: &mut fd_lock::RwLock<File>) -> Option<fd_lock::RwLockWriteGuard<'_, File>> {
    match lock.write() {
        Ok(guard) => Some(guard),
        Err(source) => {
            tracing::warn!(
                "cannot take the cross-process file lock, continuing with \
                 in-process locking only: {source}"
            );
            None
        }
    }
}

/// Identity used to key every lock (in-process mutex, OS lock file) of
/// `path`.
///
/// Keyed by canonical path so `./a.ipynb` and `/abs/a.ipynb` share one
/// lock. For a file that does not exist yet, canonicalizing the whole path
/// fails, so canonicalize the *parent* instead (this resolves symlinked
/// directories) and re-attach the file name: two spellings of the same
/// future file still share one lock. The `absolute` fallback only applies
/// when even the parent is missing; create paths then fabricate the
/// directory, and rename atomicity still guarantees a whole file.
pub fn lock_key(path: &Path) -> PathBuf {
    if let Ok(key) = std::fs::canonicalize(path) {
        return key;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(parent) = std::fs::canonicalize(parent)
    {
        return parent.join(name);
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Key for the verified stamp: the caller's path with its parent resolved,
/// WITHOUT following the final component.
///
/// [`lock_key`] canonicalizes the whole path, so a symlink retarget changes
/// it. The stamp must stay findable after a retarget, otherwise the write
/// looks up the new target, finds no stamp, and treats the flow as a create
/// that needs no verification. Keying by the stable spelling (parent plus
/// file name) keeps the stamp visible; the verified target stored inside it
/// then catches the retarget itself.
pub(crate) fn stamp_key(path: &Path) -> PathBuf {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(parent) = std::fs::canonicalize(parent)
    {
        return parent.join(name);
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn open_lock_file(key: &Path) -> Option<File> {
    let dir = lock_dir()?;
    // Hash the key so any path (length, separators, non-UTF-8) maps to a
    // safe fixed-size file name; blake3 makes cross-path collisions
    // irrelevant in practice.
    let digest = blake3::hash(key.as_os_str().as_encoded_bytes()).to_hex();
    let path = dir.join(format!("{}.lock", &digest[..32]));
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        // Never truncate: the file's content is irrelevant (it is only a
        // stable lock target), and concurrent processes may hold it open.
        .truncate(false)
        .open(&path)
    {
        Ok(file) => Some(file),
        Err(source) => {
            tracing::warn!(
                "cannot open cross-process lock file {}: {source}",
                path.display()
            );
            None
        }
    }
}

fn lock_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        // Override for tests and CI: keeps the suites from minting permanent
        // lock files in the developer's real cache dir. Same absolute-path
        // filter as the platform dirs below.
        let dir = match env_dir("TPMCP_LOCK_DIR") {
            Some(dir) => dir,
            None => cache_dir()?.join("tpmcp").join("locks"),
        };
        match std::fs::create_dir_all(&dir) {
            Ok(()) => Some(dir),
            Err(source) => {
                tracing::warn!("cannot create lock dir {}: {source}", dir.display());
                None
            }
        }
    })
    .clone()
}

/// Per-user cache directory. Deliberately no temp-dir fallback: a
/// world-writable shared directory would let another local user pre-create
/// the lock file and lock tpmcp out (denial of service). A missing
/// `$HOME`/`%LOCALAPPDATA%` degrades to in-process-only locking instead.
#[cfg(all(unix, not(target_os = "macos")))]
fn cache_dir() -> Option<PathBuf> {
    env_dir("XDG_CACHE_HOME").or_else(|| env_dir("HOME").map(|home| home.join(".cache")))
}

#[cfg(target_os = "macos")]
fn cache_dir() -> Option<PathBuf> {
    env_dir("HOME").map(|home| home.join("Library").join("Caches"))
}

#[cfg(windows)]
fn cache_dir() -> Option<PathBuf> {
    env_dir("LOCALAPPDATA")
        .or_else(|| env_dir("USERPROFILE").map(|home| home.join("AppData").join("Local")))
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|value| value.is_absolute())
}

/// One mutex per locked path, never removed: entries live for the process
/// lifetime (bounded by the distinct files one session edits) and each costs
/// one small allocation alongside the OS lock file that already persists.
fn lock_table() -> &'static RwLock<HashMap<PathBuf, Arc<Mutex<()>>>> {
    static TABLE: OnceLock<RwLock<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn mutex_for(key: &Path) -> Arc<Mutex<()>> {
    // Poison recovery (same policy as with_file_lock): only map
    // get/entry/or_default and Arc clones run under the table lock, none of
    // which can leave the table inconsistent, so a poisoned table is still a
    // valid table and recovery is safe.
    if let Some(mutex) = lock_table()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(key)
    {
        return mutex.clone();
    }
    let mut table = lock_table()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    table.entry(key.to_path_buf()).or_default().clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpmcp_test_support::Must;

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = blake3::hash(tag.as_bytes()).to_hex()[..8].to_string();
        let dir = std::env::temp_dir().join(format!(
            "tpmcp-test-{}-lock-{tag}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).must();
        dir
    }

    #[test]
    fn lock_key_unifies_spellings_of_one_file() {
        let dir = temp_dir("key");
        let file = dir.join("a.ipynb");
        std::fs::write(&file, b"x").must();
        let canonical = std::fs::canonicalize(&dir).must();
        // Existing file: canonical path, same as the parent-canonical form.
        assert_eq!(lock_key(&file), canonical.join("a.ipynb"));
        // Missing file: parent-canonical + file name, so two spellings of
        // the same future file share one lock (create races).
        let missing = canonical.join("future.ipynb");
        assert_eq!(lock_key(&missing), missing);
        let odd_spelling = canonical.join(".").join("future.ipynb");
        assert_eq!(lock_key(&odd_spelling), missing);
        std::fs::remove_dir_all(&dir).must();
    }

    #[test]
    fn file_lock_serializes_mutations() {
        let dir = temp_dir("serial");
        let path = dir.join("counter.txt");
        std::fs::write(&path, b"0").must();

        let counter = Arc::new(Mutex::new(0));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let (path, counter) = (&path, &counter);
                scope.spawn(move || {
                    for _ in 0..25 {
                        with_file_lock(path, || {
                            let value: i32 =
                                std::fs::read_to_string(path).must().trim().parse().must();
                            *counter.lock().must() += 1;
                            std::fs::write(path, (value + 1).to_string()).must();
                            Ok(())
                        })
                        .must();
                    }
                });
            }
        });

        assert_eq!(std::fs::read_to_string(&path).must(), "100");
        assert_eq!(*counter.lock().must(), 100);
        std::fs::remove_dir_all(&dir).must();
    }

    #[test]
    fn os_lock_file_excludes_second_attempt_while_held() {
        // Two independent lock acquisitions on the same key (like two
        // processes) must exclude: while the first write guard lives, a
        // try_write on a second handle of the same lock file must fail.
        let dir = temp_dir("oslock");
        let key = dir.join("nb.ipynb");
        std::fs::write(&key, b"x").must();
        let canonical = lock_key(&key);
        let first = open_lock_file(&canonical).must_msg("lock file opens");
        let second = open_lock_file(&canonical).must_msg("lock file reopens");
        let mut first = fd_lock::RwLock::new(first);
        let mut second = fd_lock::RwLock::new(second);
        let _guard = first.write().must();
        assert!(second.try_write().is_err(), "flock must exclude");
        drop(_guard);
        assert!(second.try_write().is_ok(), "released lock is takeable");
        std::fs::remove_dir_all(&dir).must();
    }

    /// `with_file_locks` sorts its keys, so two callers that name the same
    /// pair in opposite argument orders take the locks in one global order
    /// and cannot deadlock. The threads are detached and observed through a
    /// flag: a regression fails the test instead of hanging the suite on the
    /// scope join.
    #[test]
    fn multi_path_locks_use_one_deterministic_order() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let dir = temp_dir("multi-order");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, b"a").must();
        std::fs::write(&b, b"b").must();
        let a = std::sync::Arc::new(a);
        let b = std::sync::Arc::new(b);
        let both_done = std::sync::Arc::new(AtomicBool::new(false));

        let (holding_tx, holding_rx) = std::sync::mpsc::channel();
        let first = {
            let (a, b) = (a.clone(), b.clone());
            std::thread::spawn(move || {
                with_file_locks(&[&a, &b], || {
                    holding_tx.send(()).must();
                    std::thread::sleep(Duration::from_millis(100));
                    Ok(())
                })
                .must();
            })
        };
        holding_rx
            .recv_timeout(Duration::from_secs(5))
            .must_msg("first flow acquires both locks");

        let second = {
            let (a, b, both_done) = (a.clone(), b.clone(), both_done.clone());
            std::thread::spawn(move || {
                // Reverse argument order: without the sort this waits on the
                // key the first flow holds second, while still holding the
                // key the first flow waits for.
                with_file_locks(&[&b, &a], || {
                    both_done.store(true, Ordering::SeqCst);
                    Ok(())
                })
                .must();
            })
        };

        let deadline = Instant::now() + Duration::from_secs(5);
        while !both_done.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        first.join().must();
        assert!(
            both_done.load(Ordering::SeqCst),
            "opposite argument orders must not deadlock; keys are sorted"
        );
        let _ = second.join();
        std::fs::remove_dir_all(&dir).must();
    }
}
