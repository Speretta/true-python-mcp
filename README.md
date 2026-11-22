# tpmcp

[![CI](https://github.com/Speretta/true-python-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Speretta/true-python-mcp/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Release](https://img.shields.io/github/v/tag/Speretta/true-python-mcp)](https://github.com/Speretta/true-python-mcp/tags)

*An MCP server for Python: safe notebook editing and built-in ruff
lint/format, for notebooks and plain `.py` files alike. One Rust binary,
nothing else to install.*

It does two jobs:

1. **Edit notebooks without breaking them.** Jupyter (`.ipynb`) and marimo
   (`.py`) files keep their exact layout. Change one line and the git diff
   shows one line. Notebooks are hard for AI tools: a `.ipynb` file is one
   big JSON document, and many notebook MCP servers run a hidden Jupyter
   kernel that can fight with the editor you have open, like VS Code. tpmcp
   starts no kernel and runs no code. It treats the notebook as a plain
   file and changes only the bytes you asked it to change.
2. **Lint and format any Python file.** ruff is compiled into the binary, so
   `ruff_check` and `ruff_format` work on every `.py`, `.pyi`, and `.ipynb`
   in your project. Nothing to install, nothing to configure.

## At a glance

- One binary; no runtime dependencies, no kernel, no background process
- Jupyter `.ipynb` and marimo `.py`, detected automatically
- Marimo files tpmcp creates load on marimo 0.2.0 and newer (measured through 0.25.2)
- Byte-exact edits: your diff shows only what you changed
- Revision guard: stale writes are refused, not silently applied
- ruff lint and format for any `.py`, not just notebooks
- 17 tools, plus 6 file tools with `--file-tools` (`py_read`/`py_write`/`py_edit` for Python files, `file_copy`/`file_move`/`file_delete` for any file)

## Memory footprint

| Server | Idle RAM | After profile + docs | Processes idle/after | Ready in | Image size |
|---|---|---|---|---|---|
| [tpmcp (this project)](https://github.com/Speretta/true-python-mcp) | 1.6 MiB | 13.1 MiB | 1/1 | 0.1 s | 16 MB |
| [datalayer/jupyter-mcp-server](https://github.com/datalayer/jupyter-mcp-server) | 268.7 MiB | 330.5 MiB | 3/4 | 3.9 s | 183 MB |
| [block/mcp-jupyter](https://github.com/block/mcp-jupyter) | 139.7 MiB | 194.2 MiB | 2/3 | 3.1 s | 166 MB |
| [jbeno/cursor-notebook-mcp](https://github.com/jbeno/cursor-notebook-mcp) | 62.0 MiB | 72.9 MiB | 1/1 | 0.6 s | 80 MB |
| [jupyter-ai-contrib/nb-cli](https://github.com/jupyter-ai-contrib/nb-cli) | 0.4 MiB (no resident process) | 1.8 MiB (no resident process) | 1/1 | 0.1 s | 78 MB |
| [marimo built-in MCP](https://github.com/marimo-team/marimo) | 89.4 MiB | 89.6 MiB | 2/2 | 2.2 s | 130 MB |
| [Anselmoo/mcp-server-analyzer](https://github.com/Anselmoo/mcp-server-analyzer) | 70.8 MiB | 71.0 MiB | 1/1 | 1.8 s | 90 MB |
| [pydantic/mcp-run-python (retired upstream)](https://github.com/pydantic/mcp-run-python) | 76.1 MiB | 214.1 MiB | 2/2 | 2.9 s | 111 MB |
| [yzfly/mcp-python-interpreter](https://github.com/yzfly/mcp-python-interpreter) | 44.5 MiB | 44.8 MiB | 1/1 | 0.5 s | 71 MB |

Measured 2026-10-30 by the [Bench workflow](.github/workflows/bench.yml) (Linux 7.0.0-1017-azure, docker 29.4.2): median of 3-3 runs per stack (normal mode), each stack in its own minimal Docker container on the same machine. Full method, per-component memory, latency and conflict tables: [COMPARISON.md](COMPARISON.md).

_Idle RAM_ and _After profile + docs_ are container cgroup totals, not process RSS. The cgroup figure excludes file-backed pages, so `ps` reports higher. tpmcp's profile additionally runs its docs lookups (`py_docs`, `py_module_members`), which the other stacks record as skips; [COMPARISON.md](COMPARISON.md) splits its memory table at those steps so the shared profile stays directly comparable.

## See it work

Your AI fixes a typo in one cell. The git diff shows one line:

```diff
-    print("hello wrold")
+    print("hello world")
```

Nothing else changes. Outputs, cell order, and metadata stay exactly as they
are. Without tpmcp, the same edit often rewrites the whole file.

Full walkthroughs live in [examples/](examples/): every tool call and every
answer, captured from the real server.

## Quickstart

**1. Build it.** You need Rust 1.97 or newer; the finished binary needs
nothing:

```sh
git clone https://github.com/Speretta/true-python-mcp.git
cd true-python-mcp
cargo build --release
```

(`cargo install --path .` also works: it copies the binary into
`~/.cargo/bin`.)

Prebuilt binaries are on the [releases
page](https://github.com/Speretta/true-python-mcp/releases). The Linux
`gnu` builds link the glibc of the image they were built on; if your
distro is older than that image and the binary refuses to start, use the
`musl` build instead (fully static, runs anywhere), or build from source
above. To read a binary's floor:
`objdump -T tpmcp | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1`.

The binary is the product. The `tpmcp` library API behind it is internal
and may change in any release.

**2. Connect your AI tool.** Add this to its MCP config (for example
`opencode.json`, `claude_desktop_config.json`, or `.cursor/mcp.json`):

```json
{
  "mcpServers": {
    "tpmcp": { "command": "/path/to/target/release/tpmcp" }
  }
}
```

If your tool has no file tools of its own (like plain Claude Desktop), add
`"args": ["--file-tools"]` to also get `py_read`, `py_write`, `py_edit`,
`file_copy`, `file_move`, and `file_delete`.

**3. Try it.** Ask your AI: *"Read the cells of demo.ipynb, then fix the typo
in cell 2."* In a plain Python project: *"Lint main.py with ruff and apply the
safe fixes."*

## Tools

Every tool answers in markdown (default) or JSON (`"format": "json"`).

A cell reference is a 0-based index (negative counts from the end), a Jupyter
id, or a marimo name. A numeric string is read as an index when no id or name
matches, so `"2"` works on a fresh marimo cell while a real id `"2"` still
wins. A marimo markdown cell takes raw Markdown text: choose the markdown cell
type and pass the text. Do not write `mo.md(...)`; tpmcp adds the wrapper. For
a value computed at run time use a code cell whose source is `mo.md(f"...")`.
A range that covers the entire cell body is a whole-cell replacement and
normalizes a pasted `mo.md(...)` wrapper; a partial range is a literal patch
and preserves its text.

| Tool | What it does |
| --- | --- |
| `notebook_read` | Shows the cells of a notebook: as an outline, with line numbers, or with outputs; validation and lint findings can ride along. A file that is not a notebook (a `.md` export, a corrupt `.ipynb`) comes back as raw numbered text under a fallback marker instead of an error. |
| `notebook_search` | Finds cells without reading the notebook: a text in cell sources and/or stored outputs, or just the cells that failed when the notebook ran, with the error and a capped traceback. |
| `notebook_create` | Creates a new notebook (`.ipynb` or marimo `.py`), or converts an existing one (`from_path`; `.md` exports to markdown). With `source_revision` it relocates a same-format notebook byte-for-byte and deletes the source; a conversion to another format keeps the source because the bytes differ. |
| `cell_edit` | Replaces a piece of text inside one cell. If the revision is stale but `old_string` still matches and the cell is addressed by its Jupyter id or marimo name, the edit is rebased onto the current file (`rebased: true`); an index ref is refused, because a racing index may point at a different cell. Repeating an applied edit answers `already_applied` without writing. |
| `cell_set_source` | Replaces a whole cell, or a line range in it. |
| `cell_insert` | Adds a new cell (a fresh id and empty outputs/metadata); use `cell_move` to move an existing cell with its identity intact. |
| `cell_delete` | Deletes cells permanently, either by explicit `cells` references or by one literal `source_contains` filter over every cell's full source (Markdown notes and string values included; outputs are not scanned). The two forms are mutually exclusive; an empty filter or no match is an error. A source delete needs `confirm: true`, and `dry_run: true` reports `would_delete` without writing. Both formats carry the full restore payload for every deleted cell: source plus id, metadata, outputs, execution_count and attachments (marimo: kind/name). The markdown answer embeds it in one fenced JSON block (the same `deleted` array the JSON answer returns) and keeps a header, brief source and outputs summary; pass one `deleted` entry to `cell_restore`. |
| `cell_restore` | Puts a deleted cell back from exactly one `cell_delete` entry. Jupyter rebuilds every field (attachments included on markdown and raw cells) and reuses the id when it is still free; restoring a cell already present is a no-op, and an id taken by another cell reports `taken_id` and inserts a copy under a fresh id unless an identical cell already exists. A payload without `extra` restores a cell with empty outputs and metadata. marimo rebuilds an app code/markdown cell from the source and keeps its name (an identical cell under that name is the same no-op, a different one is refused, as is a setup/function/class block). Where no id can match (nbformat < 4.5, an id-less payload, an anonymous marimo cell) a retried restore duplicates and the answer warns. |
| `cell_move` | Moves one cell or a block (`cells`) to a post-removal `to` index or an `after_id`/`before_id` anchor, preserving id, source, outputs, execution_count, metadata and attachments. |
| `cell_duplicate` | Copies a cell right after itself with a new id; source, metadata and attachments come along, outputs and the execution count only with `with_outputs: true`. A marimo copy keeps the cell's name, so two cells share it and addressing by that name is ambiguous until one is renamed with `cell_update.name`. |
| `cell_update` | Changes cell properties in one call: type (code/markdown/raw), metadata (Jupyter only; the previous value comes back in the answer), cleared outputs, and/or a marimo cell name (an empty name clears it; exactly one cell, and only the `def` line changes). A type conversion discloses dropped outputs/attachments. |
| `notebook_check` | Finds problems without changing anything: a broken notebook structure, merge conflict marks, marimo graph errors (two cells defining the same name, a cycle) or two cells sharing a cell name (a warning: addressing one of them by name is ambiguous). A separate report-only style section checks each code cell with the ruff formatter (nearest project config), reports the cell index and the exact diff for every cell it would change, and reports style unavailable rather than guessing when the formatter cannot check a cell. It never formats, writes or changes the revision. JSON adds a `style` object with `status`, `checked_cells`, `issue_count`, `issues` and `unavailable`. |
| `ruff_check` | Finds problems in any `.py`, `.pyi`, or `.ipynb` file (uses the nearest project ruff/pyproject config, falling back to the global user config). With `fix: true` it repairs the safe ones. |
| `ruff_format` | Formats any `.py`, `.pyi`, or `.ipynb` file. Pass `cells` to format selected notebook cells in isolation (the per-cell fixed point a standalone checker validates). With `check: true` it only shows what would change. |
| `ty_check` | Type-checks any `.py`, `.pyi`, or `.ipynb` against annotations and imports (Astral's ty, compiled in; no interpreter, no subprocess). Pass `python` to check against a specific venv; otherwise auto-discovers it. Notebook diagnostics carry a 0-based `cell` index. Per-rule severities come from the project's `ty.toml` `[rules]` or `pyproject.toml` `[tool.ty.rules]` (`ignore`/`warn`/`error`); the answer names the config that applied and anything in it tpmcp did not honor. |
| `py_docs` | Resolve a library symbol (function/method/class/attribute) to its signature, return type, parameters and docstring; fully local, no interpreter, no external API; pass `python` to target a specific venv. |
| `py_module_members` | List a module's public members with one-line signatures and docstrings. |
| `py_read` / `py_write` / `py_edit` | Read, write, and edit plain Python files (only with `--file-tools`). `py_write` can take `from_path` instead of `content`. |
| `file_copy` | Copy a file byte-for-byte through tpmcp by path, without round-tripping the content through the agent's context (only with `--file-tools`): the `cp` for hosts without a shell or copy tool. Use it to place a source file before streaming its content into a cell with `source_file`. Takes an optional `revision` to refuse clobbering anything but that exact `dest`; without one it overwrites unconditionally, like `cp`. Refuses a source and dest that name the same file. |
| `file_move` | The `mv` counterpart (only with `--file-tools`): the same verified copy, then the source is removed. The removal runs only after the copy is verified, so a failed move never loses bytes; if only the removal fails, the answer says so and `dest` stands. Refuses a source and dest that name the same file. |
| `file_delete` | The `rm` counterpart (only with `--file-tools`). Takes an optional `revision` to refuse deleting anything but that exact file; without one it deletes unconditionally, like `rm`. Returns the revision of the bytes it removed. It reads the file first (to report that revision and honor the revision guard), so it refuses a file over the 32 MiB read cap or one that is not readable text; it is not a bare unlink. |

`cell_delete` puts the restore payload block before the human summary, so a
cap that drops the tail keeps the machine-readable part. The markdown answer
is not capped: deleting a cell with a 100 KB output produces an answer of
about 100 KB. `format=json` returns the same `deleted` array without the human
summary.

Notebook outputs, execution counts, and metadata keep their values, and
only the cell you edit changes. One boundary to know: a file in Jupyter's
standard layout round-trips byte-for-byte. A file in an unusual layout
(Windows line endings, two-space indent, exotic number spellings)
normalizes once on the first tpmcp write; later writes are byte-identical.

## Docs lookups

Both docs tools resolve against your installed code and work offline. context7 is a remote doc-snippet search: a different category, useful for the opposite cases.

| | tpmcp docs | context7 | read the source |
|---|:---:|:---:|:---:|
| Exact signature (installed code) | ✅ | ❌ | ✅ |
| Docstring, params, return | ✅ | ❌ | ✅ |
| Whole module surface (1 call) | ✅ | ❌ | ❌ |
| Docs for a library you don't have | ❌ | ✅ | ❌ |
| Web usage/setup examples | ❌ | ✅ | ❌ |
| Runtime-defined names (`andes.rl`) | ❌ | ❌ | ✅ |
| Offline | ✅ | ❌ | ✅ |
| **Latency (median)** | **25 ms / 5 ms** | **1.2 s / 1.4 s** | n/a |

Generated by the [Bench workflow](.github/workflows/bench.yml) from the same runs as the memory table; `n/a` = not measured. Use context7 for usage examples and for libraries you do not have installed; use `py_docs` for the exact API of the code in front of you. Full method and limits: [COMPARISON.md](COMPARISON.md).

## Safe editing with revisions

A file can change while the AI is working on it. tpmcp keeps that safe:

- Every read returns a short code called the **revision**.
- Revisions are content hashes of the file, not per-session state: stdio is
  one process per client and every process derives the same value from the
  same bytes. Use the revision returned by the last mutation; do not reuse an
  older one.
- A revision is `b3:` followed by 16 lowercase hex characters: BLAKE3
  truncated to 64 bits. An older bare 16-hex token is still accepted. A
  64-hex or `sha256:` value is a host read tool's SHA-256 fingerprint and is
  refused with a `foreign_revision` error: re-read with `notebook_read` or
  `py_read` (or `ruff_format` with `check: true`) and pass the `b3:` token it
  returns.
- Every change must send that code back.
- If the file changed in between, the tool refuses the change and sends the
  new code. Then you read again and retry.

One opt-in exception: `file_copy`, `file_move` and `file_delete` take the
revision optionally. Without it they overwrite `dest` unconditionally (like
`cp`/`mv`) or delete unconditionally (like `rm`) and are marked destructive;
with it, they follow the same refusal rule as every other write.

`cell_edit` is the one write that can recover from a stale revision. It takes
one read of the file, compares the revision, parses the notebook, and checks
`old_string` in that same snapshot. Nothing is written when a check fails, and
the default `on_stale = rebase` decides by three facts: the revision, the
anchor, and the cell reference.

- Stale revision, `old_string` still matches once, cell addressed by its
  Jupyter id or marimo name: the edit is applied onto the current file. The
  answer carries `rebased: true` with `base_revision` and
  `previous_revision`.
- Stale revision, cell addressed by an index: `rebase_needs_stable_ref`. A
  racing index may now point at a different cell, so the edit is not applied.
  Re-read and retry by id or name; if the notebook has no cell ids, re-read
  and retry with the current revision. A single sequential call whose
  revision matches may still use an index.
- Stale revision with `replace_all`: `rebase_unsafe_replace_all`, because the
  match count may have changed.
- `old_string` missing or repeated: `anchor_not_found` / `anchor_ambiguous`.
  The message names both revisions and the current cell text. A fresh
  revision with a missing anchor is also `anchor_not_found`.
- Stale revision, `old_string` gone but `new_string` already present:
  `already_applied: true`, with no write and no revision change. A fresh
  revision is never treated as already applied: the caller's snapshot is the
  current file, so a missing anchor is a real miss.

For an audit or a comparison run, `--on-stale=conflict` (or
`TPMCP_ON_STALE=conflict`) refuses any stale edit whose `old_string` still
matches, with the `conflict` kind and both revision fields. The anchor checks
run first, so a missing or repeated `old_string` keeps `anchor_not_found` /
`anchor_ambiguous`, and a stale repeat still answers `already_applied`
without a write. Every other mutating tool always requires the exact
revision.

When tpmcp runs beside a shell, shell `mv` is allowed; use tpmcp for
structured notebook and JSON edits, because editing those files as text loses
the byte-exact serialization. The file tools use `std::fs` directly, with no
`sh`, `cp`, or `mv` process, and their temp file lands next to `dest`, so a
copy across volumes works the same on every platform.

Reads are capped at 32 MiB. `file_delete` reads the file first so it can
report the revision of the bytes it removed; a larger or unreadable file is
refused rather than unlinked.

The shell alternative ([nb-cli](https://github.com/jupyter-ai-contrib/nb-cli))
was measured against this contract: it applies stale writes silently (the
user's edit is lost in every conflict race we ran). Tools that never guard
writes cannot say this sentence. The full comparison, including the CLI's real
advantages (no resident process, code execution), is in
[COMPARISON.md](COMPARISON.md).

Two tpmcp processes never overwrite each other: they take a cross-process
lock, and every write re-checks the file a moment before it lands. An
editor outside tpmcp takes no lock. A save from it that lands during the
final rename can still slip through; every longer race is detected and
refused.

## What tpmcp does not do

- It does not run Python code. It never starts a kernel or a background
  server, so there is nothing to fight with your editor.
- marimo `setup`, `function`, and `class_definition` blocks are read-only.
  You can see them, but not edit them.
- SQL cells in marimo are not checked for graph errors yet.
- It honors only the rules section of ty's configuration (`ty.toml`
  `[rules]`, `pyproject.toml` `[tool.ty.rules]`). Other sections
  (`environment`, `src`, ...) are named and ignored: the environment comes
  from `python` and the checked file's tree instead. The config is also
  discovered from the checked file's directory, where the `ty` CLI looks
  from its working directory.

## Development

```sh
cargo nextest run
cargo clippy --all-targets
cargo fmt
```

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/).
Turn the message check on once per clone:

```sh
git config core.hooksPath .githooks
```

Release process and ground-truth test setup: [CONTRIBUTING.md](CONTRIBUTING.md).
What is inside each release: [CHANGELOG.md](CHANGELOG.md).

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
- `msrv` runs `cargo check` with the declared minimum Rust (1.97).

Three more workflows:

- `.github/workflows/release.yml` fires on a version tag; the test suite must
  pass before any binary is built or published.
- `.github/workflows/nightly.yml` stresses the property suite nightly (65536
  cases, debug and release) and commits any new counterexample seed.
- `.github/workflows/bench.yml` is dispatched manually to refresh the
  comparison measurements in this README.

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

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

The marimo test files under `tests/data/marimo/` come from the
[marimo project](https://github.com/marimo-team/marimo) (Apache-2.0).
See the `NOTICE` file in that folder.
