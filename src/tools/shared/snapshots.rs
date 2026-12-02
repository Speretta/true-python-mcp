//! Process-lifetime notebook snapshots for diff and exact restore.
//!
//! The cache keeps the first read and the last read of each path, so
//! `notebook_read(detail=diff)` can compare against a baseline and
//! `cell_set_source(restore_initial=true)` can put a cell back byte-for-byte.
//! Nothing is persisted: one stdio server is one process, and the cache dies
//! with it.
//!
//! The cache is bounded by path count and total bytes. One path is retained
//! even when its two snapshots exceed the byte cap (the 32 MiB read cap makes
//! that at most 64 MiB); beyond that, the least recently read path is
//! evicted. Eviction only removes a baseline, never a file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::fs::Snapshot;

/// Maximum number of paths remembered at once.
const MAX_PATHS: usize = 8;
/// Total cached bytes before the least recently read path is dropped.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// A cloneable handle to the server's one snapshot cache.
#[derive(Clone, Default)]
pub(crate) struct Snapshots {
    inner: Arc<Mutex<Cache>>,
}

#[derive(Default)]
struct Cache {
    entries: Vec<Entry>,
    bytes: usize,
}

struct Entry {
    path: PathBuf,
    initial: Cached,
    /// `None` when the last read is still the initial snapshot: one copy, not
    /// two, for a notebook that was only read.
    last_read: Option<Cached>,
}

/// One recorded snapshot: the exact file bytes and their revision.
#[derive(Clone)]
pub(crate) struct Cached {
    pub(crate) content: String,
    pub(crate) revision: String,
}

impl Cached {
    fn new(snapshot: &Snapshot) -> Self {
        Self {
            content: snapshot.content.clone(),
            revision: snapshot.revision.clone(),
        }
    }
}

impl Entry {
    fn bytes(&self) -> usize {
        self.initial.content.len()
            + self
                .last_read
                .as_ref()
                .map_or(0, |cached| cached.content.len())
    }
}

impl Snapshots {
    /// Remember one successful read. The first read of a path becomes the
    /// initial baseline; every later read replaces the last-read snapshot.
    pub(crate) fn record(&self, path: &Path, snapshot: &Snapshot) {
        let key = cache_key(path);
        let mut cache = self.lock();
        let position = cache.entries.iter().position(|entry| entry.path == key);
        let mut entry = match position {
            Some(position) => {
                let entry = cache.entries.remove(position);
                cache.bytes = cache.bytes.saturating_sub(entry.bytes());
                entry
            }
            None => Entry {
                path: key,
                initial: Cached::new(snapshot),
                last_read: None,
            },
        };
        if entry.initial.revision == snapshot.revision {
            entry.last_read = None;
        } else {
            entry.last_read = Some(Cached::new(snapshot));
        }
        cache.bytes += entry.bytes();
        cache.entries.push(entry);
        evict(&mut cache);
    }

    /// The first read of `path` in this session, if any.
    pub(crate) fn initial(&self, path: &Path) -> Option<Cached> {
        let cache = self.lock();
        cache
            .entries
            .iter()
            .find(|entry| entry.path == cache_key(path))
            .map(|entry| entry.initial.clone())
    }

    /// Resolve a `detail=diff` baseline: `initial`, `last_read`, or one of
    /// the two recorded revisions.
    pub(crate) fn resolve(&self, path: &Path, base: &str) -> Option<Cached> {
        let cache = self.lock();
        let entry = cache
            .entries
            .iter()
            .find(|entry| entry.path == cache_key(path))?;
        match base {
            "initial" => Some(entry.initial.clone()),
            "last_read" => Some(
                entry
                    .last_read
                    .clone()
                    .unwrap_or_else(|| entry.initial.clone()),
            ),
            revision => {
                if entry.initial.revision == revision {
                    Some(entry.initial.clone())
                } else {
                    entry
                        .last_read
                        .as_ref()
                        .filter(|cached| cached.revision == revision)
                        .cloned()
                }
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Cache> {
        match self.inner.lock() {
            Ok(guard) => guard,
            // A panic in another tool while holding the lock must not turn
            // every later read into a poisoned-cache error: the cache is
            // plain data, so the guard is recovered and used.
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// A stable key for one file: the canonical path when it resolves, the given
/// path otherwise (a create-only call can run before the file exists).
fn cache_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn evict(cache: &mut Cache) {
    while cache.entries.len() > MAX_PATHS || (cache.entries.len() > 1 && cache.bytes > MAX_BYTES) {
        let entry = cache.entries.remove(0);
        cache.bytes = cache.bytes.saturating_sub(entry.bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(content: &str, revision: &str) -> Snapshot {
        Snapshot {
            content: content.to_string(),
            revision: revision.to_string(),
        }
    }

    fn cached(content: &str, revision: &str) -> Cached {
        Cached::new(&snapshot(content, revision))
    }

    #[test]
    fn keeps_at_most_the_path_cap() {
        let cache = Snapshots::default();
        for index in 0..MAX_PATHS + 2 {
            let path = PathBuf::from(format!("/tmp/tpmcp-snapshot-test-{index}"));
            cache.record(&path, &snapshot("x = 1\n", "b3:0000000000000001"));
        }
        {
            let inner = cache.lock();
            assert_eq!(inner.entries.len(), MAX_PATHS);
        }
        // The oldest paths were evicted; the newest survives.
        assert!(
            cache
                .initial(Path::new("/tmp/tpmcp-snapshot-test-0"))
                .is_none()
        );
        assert!(
            cache
                .initial(Path::new("/tmp/tpmcp-snapshot-test-9"))
                .is_some()
        );
    }

    #[test]
    fn the_byte_cap_keeps_one_path() {
        let mut cache = Cache {
            entries: vec![
                Entry {
                    path: PathBuf::from("a"),
                    initial: cached("aaaa", "b3:0000000000000001"),
                    last_read: None,
                },
                Entry {
                    path: PathBuf::from("b"),
                    initial: cached("bbbb", "b3:0000000000000002"),
                    last_read: None,
                },
            ],
            // A single path may exceed the cap; the eviction loop must stop
            // before removing the last entry.
            bytes: MAX_BYTES + 1,
        };
        evict(&mut cache);
        assert_eq!(cache.entries.len(), 1);
    }
}
