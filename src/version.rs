//! Build identity exposed by `--version` and the MCP `serverInfo` payload.

/// The package version, plus `+git.<short-sha>` when built from a Git checkout.
pub const VERSION: &str = env!("TPMCP_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_starts_with_the_package_version() {
        assert!(VERSION.starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn git_suffix_is_semver_build_metadata() {
        if let Some((_, suffix)) = VERSION.split_once('+') {
            assert!(suffix.starts_with("git."));
            assert!(!suffix.contains(' '));
        }
    }
}
