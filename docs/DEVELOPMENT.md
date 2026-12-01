# Development

## Everyday commands

```sh
cargo nextest run
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/).
Turn the message check on once per clone:

```sh
git config core.hooksPath .githooks
```

Release process and ground-truth test setup: [CONTRIBUTING.md](../CONTRIBUTING.md).
What is inside each release: [CHANGELOG.md](../CHANGELOG.md).

## Packaging

The published crate is build/install-only. `tests/` is excluded from the
package, so neither integration tests nor their fixtures ship, and `cargo
test` from an unpacked `.crate` is not supported. The full suite runs from a
repository checkout with `cargo nextest run`; CI does the same. Cargo still
prints `ignoring test ... not included in the published package` notices while
packaging because test auto-discovery stays enabled for the repository; those
notices are expected and are not a packaging failure.

## Continuous integration

Every push to `main` and every pull request runs `.github/workflows/ci.yml`
with four jobs:

- `check` runs fmt, clippy (`-D warnings`) and the full test suite against a
  live ground-truth venv (latest nbformat and marimo), then a release build.
- `audit` runs `cargo audit --deny warnings` with the written allowlist in
  `.cargo/audit.toml`; a new advisory blocks the run.
- `windows` runs the same suite on Windows; two release targets ship there.
- `msrv` runs `cargo check` with the declared minimum Rust (1.98).

Three more workflows:

- `.github/workflows/release.yml` fires on a version tag; the test suite must
  pass before any binary is built or published.
- `.github/workflows/nightly.yml` stresses the property suite nightly (65536
  cases, debug and release) and commits any new counterexample seed.
- `.github/workflows/bench.yml` is dispatched manually to refresh the
  comparison measurements in the README.

The property tests are three-layered. A deterministic matrix
(`tests/adversarial.rs`) enumerates the known degenerate shapes. CI replays
the property tests with a date-derived seed. The nightly run discovers new
shapes at random; every find is persisted as a regression seed and replayed
deterministically everywhere.

The shared cargo cache lives in `.github/actions/`. A pre-push git hook
(`git config core.hooksPath .githooks`) blocks the push when a direct
dependency is outdated (`cargo outdated`, the manual ruff/ty train excepted)
or a new advisory appears (`cargo audit`, reviewed exceptions in
`.cargo/audit.toml`); bypass deliberately with `git push --no-verify`.
