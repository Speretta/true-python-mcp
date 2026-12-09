# tpmcp

[![CI](https://github.com/Speretta/true-python-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Speretta/true-python-mcp/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Release](https://img.shields.io/github/v/tag/Speretta/true-python-mcp)](https://github.com/Speretta/true-python-mcp/tags)

*An MCP server for Python: safe notebook editing and built-in ruff
lint/format, for notebooks and plain `.py` files alike. One Rust binary,
nothing else to install.*

tpmcp edits Jupyter `.ipynb` and marimo `.py` files as plain files. It starts
no kernel and runs no code, so it cannot fight the editor you have open. A
one-line change stays a one-line diff; outputs, execution counts, and metadata
are preserved. ruff and ty are compiled in, so lint, format, and type checks
work offline on any Python file.

## At a glance

- One binary; no runtime dependencies, no kernel, no background process
- Jupyter `.ipynb` and marimo `.py`, detected automatically
- Marimo files tpmcp creates load on marimo 0.2.0 and newer (measured through 0.26.0)
- Byte-exact edits: your diff shows only what you changed
- Session snapshots: diff against the first read and restore a cell to its exact bytes
- Revision guard: stale writes are refused, not silently applied
- ruff lint and format for any `.py`, not just notebooks
- 18 tools, plus 6 file tools with `--file-tools`

## Quickstart

**1. Build it.** You need Rust 1.98 or newer; the finished binary needs
nothing:

```sh
git clone https://github.com/Speretta/true-python-mcp.git
cd true-python-mcp
cargo build --release
```

Prebuilt binaries are on the
[releases page](https://github.com/Speretta/true-python-mcp/releases).
Platform notes, the glibc floor, and `cargo install`:
[docs/QUICKSTART.md](docs/QUICKSTART.md).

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

Every tool answers in markdown (default) or JSON (`"format": "json"`). A cell
reference is a 0-based index, a Jupyter id, or a marimo name; the full cell
and range rules are in [docs/TOOLS.md](docs/TOOLS.md).

| Family | Tools | What it covers |
| --- | --- | --- |
| Inspect | `notebook_read`, `notebook_search`, `notebook_check` | Read, search, and validate; diff against the first read; fallback for non-notebooks; report-only style and session findings. |
| Edit | `notebook_create`, `cell_edit`, `cell_set_source`, `cell_insert`, `cell_delete`, `cell_restore`, `cell_move`, `cell_duplicate`, `cell_update` | Create a notebook from cells, edit, insert, delete with restore payloads, move with outside-reference warnings, duplicate, and update cell properties; restore a cell to its first-read bytes. |
| Convert | `notebook_convert` | Copy or move a notebook to Jupyter, marimo, or markdown; default `copy` keeps the source, `move` removes it only after the target verifies. |
| Analyze | `ruff_check`, `ruff_format`, `ty_check`, `py_docs`, `py_module_members` | ruff lint/format, ty type checks, and local symbol/module docs. |
| Files (`--file-tools`) | `py_read`, `py_write`, `py_edit`, `file_copy`, `file_move`, `file_delete` | Read, write, and edit Python files; copy, move, and delete files by path. |

Full descriptions, the `cell_delete` restore payload, and the marimo markdown
rules: [docs/TOOLS.md](docs/TOOLS.md).

## Safe editing with revisions

Every read returns a short `b3:` revision. Every write must send it back; if
the file changed in between, the write is refused with the new revision
instead of being applied silently. `cell_edit` can rebase a stale edit when
the cell is addressed by a stable id or marimo name and the anchor still
matches; an index reference is refused because a racing index may point at a
different cell. `--on-stale=conflict` turns that recovery off for audits.

The full contract, including `foreign_revision`, `already_applied`, the
`cell_edit` error kinds, and the cross-process lock:
[docs/SAFE-EDITING.md](docs/SAFE-EDITING.md).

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

## See it work

Your AI fixes a typo in one cell; the git diff shows one line:

```diff
-    print("hello wrold")
+    print("hello world")
```

Outputs, cell order, and metadata stay exactly as they are. Every request and
answer is captured from the real server in [examples/](examples/).

## What tpmcp does not do

- It does not run Python: no kernel, no background server.
- marimo `setup`, `function`, and `class_definition` blocks are read-only.
- It honors only ty's `[rules]` configuration; other ty sections are named and ignored.

The full list, including SQL graph checks and the ty config details:
[docs/SCOPE.md](docs/SCOPE.md).

## Development

```sh
cargo nextest run
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Set `git config core.hooksPath .githooks` once per clone. Release process,
packaging, CI jobs, property tests, and the pre-push gate:
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Contribution rules:
[CONTRIBUTING.md](CONTRIBUTING.md). Release contents:
[CHANGELOG.md](CHANGELOG.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

The marimo test files under `tests/data/marimo/` come from the
[marimo project](https://github.com/marimo-team/marimo) (Apache-2.0).
See the `NOTICE` file in that folder.
