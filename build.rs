//! Embed the package version and, when building from a Git checkout, the
//! short commit hash (plus `.dirty` for a dirty tree) as `TPMCP_VERSION`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().to_owned())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let package_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let commit = git(&["rev-parse", "--short=7", "HEAD"]);
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|status| !status.is_empty());

    let version = match commit {
        Some(commit) if !commit.is_empty() => {
            if dirty {
                format!("{package_version}+git.{commit}.dirty")
            } else {
                format!("{package_version}+git.{commit}")
            }
        }
        _ => package_version,
    };
    println!("cargo:rustc-env=TPMCP_VERSION={version}");

    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
}
