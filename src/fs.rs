//! Filesystem primitives: content-addressed revisions, atomic writes and
//! per-path locking.
//!
//! Every mutating tool follows the same protocol:
//!
//! 1. Take the per-path lock ([`with_file_lock`]) so concurrent tpmcp calls
//!    to the same file are serialized, both in-process (pipelined tool calls)
//!    and cross-process (separate tpmcp servers, e.g. two AI clients).
//! 2. Read the file under the caller's revision ([`read_verified`]), or with
//!    [`read_stamped`] when the caller may accept a stale one (`cell_edit`
//!    rebases it onto the current bytes).
//! 3. Mutate the in-memory snapshot.
//! 4. [`write()`] it back atomically (temp file + rename) and return the new
//!    revision.
//!
//! Readers never need the lock: because writes land via `rename`, a reader
//! always observes either the old or the new file, never a partial one.
//!
//! The root only wires the submodules: revisions, reads, atomic writes,
//! streaming transfers, line-range edits, per-path locks and temp sweeping.

mod lines;
pub mod lock;
mod read;
mod revision;
mod sweep;
mod transfer;
mod write;

pub use lines::{detect_eol, join_logical, logical_lines, replace_line_range};
pub use lock::{with_file_lock, with_file_locks};
pub use read::{StampedRead, read, read_stamped, read_verified, record_stamp};
pub use revision::{Snapshot, normalize_revision, revision_of};
pub use transfer::{copy_stream, delete, move_stream};
pub use write::{create, exists, write};

#[cfg(test)]
mod tests;
