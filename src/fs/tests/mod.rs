//! Unit tests for the filesystem primitives (`crate::fs`).

use std::fs;
use std::path::PathBuf;
use tpmcp_test_support::Must;

mod read_write;
mod recheck;
mod transfer;

fn temp_dir(tag: &str) -> PathBuf {
    let unique = blake3::hash(tag.as_bytes()).to_hex()[..8].to_string();
    let dir =
        std::env::temp_dir().join(format!("tpmcp-test-{}-{tag}-{unique}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).must();
    dir
}
