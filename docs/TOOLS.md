# Tool reference

tpmcp exposes 18 tools by default; `--file-tools` adds 6 file tools.

Every tool answers in markdown (default; `"format": "md"` is an alias) or
JSON (`"format": "json"`). Mutating tools also return a compact
`{ok, summary, path, revision}` envelope in `structuredContent` when they
answer in markdown, so automation can chain the revision without asking for
JSON.

## Cell references

A cell reference is a 0-based index (negative counts from the end), a Jupyter
id, or a marimo name. A numeric string is read as an index when no id or name
matches, so `"2"` works on a fresh marimo cell while a real id `"2"` still
wins. A marimo markdown cell takes raw Markdown text: choose the markdown cell
type and pass the text. Do not write `mo.md(...)`; tpmcp adds the wrapper. For
a value computed at run time use a code cell whose source is `mo.md(f"...")`.
A range that covers the entire cell body is a whole-cell replacement and
normalizes a pasted `mo.md(...)` wrapper; a partial range is a literal patch
and preserves its text. Every `cells` field and both batch fields accept one
item or an array; a single item is treated as one element.

## Batch edits

`cell_edit` and `cell_set_source` accept a batch form: `edits` for surgical
replacements, `updates` for whole-cell replacements. Both take one item or an
array; a single item is treated as one element, and a JSON string containing
either form is also accepted. A batch needs the current revision and never
rebases. `cell_edit.edits` entries run in array order against the evolving
notebook, so several entries may target one cell and a later anchor sees the
earlier edits; `cell_set_source.updates` replaces whole cells only, needs
exactly one of `source` and `source_file` per entry, refuses a duplicate target
(last-wins would be ambiguous), and treats a source identical to the current
cell as a `no_op` success.

| `on_error` | What a failure writes | Default |
| --- | --- | --- |
| `atomic` | Nothing. `cell_edit` stops at the first failure because later anchors may depend on earlier edits; `cell_set_source` validates every entry and reports every invalid one. | `cell_set_source.updates` |
| `prefix` | The entries before the first failure; the answer names the failing index and the not-attempted entries. | |
| `continue` | Every valid entry, applied against the evolving notebook. Only safe for independent entries; dependent edits must use `prefix` or `atomic`. | `cell_edit.edits` |

`dry_run: true` suppresses the write under any of the three modes; it is not
an `on_error` value. A dry run does not run the ruff format check.

The batch answer carries `mode` (`atomic`, `prefix`, or `continue`), `applied`
(entries actually written, with batch index, resolved cell and diff;
`cell_set_source` adds bytes before/after and `no_op`), `validated` (entries
that passed in memory when nothing was written, without diffs), `failed`,
`not_attempted`, the revision, `written`, and `dry_run`. `applied` includes a
no-op entry when the batch wrote; `no_op: true` means the cell already held
that source and no bytes changed for it, and the summary reports the count.
`ok` means every entry succeeded; a partial batch is a transport success with
`ok: false`. If nothing was written and at least one entry failed, the call is
an error result. The single-cell forms reject `on_error` and `dry_run`.

## Tools

| Tool | What it does |
| --- | --- |
| `notebook_read` | Shows the cells of a notebook: as an outline, with line numbers, or with outputs; validation and lint findings can ride along. `detail="brief"` (default) previews up to 40 source lines in markdown, each capped at 4,000 bytes with an explicit `… truncated (N bytes; use detail="full")` marker; the JSON brief returns one `source` string capped at 4,000 bytes and sets `source_truncated: true` when it cut. `detail="outline"` caps its first-line row; `detail="full"` returns the whole source. `with_outputs="full"` returns whole output payloads unless `output_limit` sets a cap; the cap applies in markdown and JSON, there is no hidden output cap, and a capped JSON text payload becomes a string with `truncated: true` on that output. `detail="diff"` compares cell sources with a baseline from this session (`base="initial"`, `"last_read"`, or the initial or most recent read revision), matching by Jupyter id or marimo name and reporting changed, added and removed cells; `matched_by` is `id`, `name`, or `index`. JSON adds `source_bytes`, `ends_with_newline` and `eol` per cell. A file that is not a notebook (a `.md` export, a corrupt `.ipynb`) comes back as raw numbered text under a fallback marker instead of an error. |
| `notebook_search` | Finds cells without reading the notebook: a text in cell sources and/or stored outputs, or just the cells that failed when the notebook ran, with the error and a capped traceback. `cell` (index, Jupyter id or marimo name) restricts the search to one cell; with no query and no `only_failed` it returns that cell as an identity hit. The answer always reports `failed_cells`, and `failed_matches` counts failed cells matching the query before the `cell`/`cell_type` filters, so a filter that hides a real failure says `N failed cell(s) match the query; 0 in the filtered view` instead of claiming no match. |
| `notebook_create` | Creates a new notebook from `cells` (one object or an array; `.ipynb` or marimo `.py`); `notebook_format` overrides the extension, `dependencies` and `requires_python` add a PEP 723 header to a marimo notebook. It never overwrites and never converts: a `.md` target points at `notebook_convert`. |
| `notebook_convert` | Copies or moves a notebook to another format or path. `to` (or the target extension) picks jupyter `.ipynb`, marimo `.py`, or markdown `.md`; a mismatch is an error. `mode="copy"` (default) writes the target and keeps the source; a same-format copy is byte-exact, a cross-format conversion reports what the target cannot carry in `warnings`. `mode="move"` requires `source_revision`, writes the target, runs the `notebook_check` structural checks on it (`verify`, default true), re-checks the source revision, and removes the source only when verification passed, the revision still matches, and warnings are empty or `allow_lossy=true`; a markdown export is not a verifiable notebook, so removing its source also needs `allow_lossy=true`. Otherwise the source is kept and `source_kept_reason` says why. An existing target is refused; `dry_run` converts in memory and writes nothing. JSON adds `target_format`, `cell_count`, `warnings`, `source_removed`, `verification`, `byte_exact`, and for a dry run `would_remove_source` plus a projected `revision`. |
| `cell_edit` | Replaces a piece of text inside one cell (the single form), or many pieces with `edits` (the batch form, below). If the revision is stale but `old_string` still matches and the cell is addressed by its Jupyter id or marimo name, the single edit is rebased onto the current file (`rebased: true`); an index ref is refused, because a racing index may point at a different cell. Repeating an applied single edit answers `already_applied` without writing. When the written code cell is not a ruff format fixed point, the answer adds a format note naming the cell and `notebook_check` / `ruff_format` with `cells=[N]`. |
| `cell_set_source` | Replaces a whole cell, or a line range in it (the single form), or many whole cells with `updates` (the batch form, below). `restore_initial: true` puts the whole cell back to the exact source bytes recorded by the first read in this session (trailing newline included); a cell added after that read is refused, and an id-less file matched by index says `matched_by: "index"`. A code-cell write that is not a ruff format fixed point carries the same format note as `cell_edit`. |
| `cell_insert` | Adds a new cell (a fresh id and empty outputs/metadata); use `cell_move` to move an existing cell with its identity intact. Assign a meaningful Jupyter id with the single-form `id` or with `id` in each `cells` object: 1-64 ASCII letters, digits, `-` or `_`, unique across the notebook and the batch. An id on a marimo notebook is refused (marimo uses `name`). |
| `cell_delete` | Deletes cells permanently, either by explicit `cells` references or by one literal `source_contains` filter over every cell's full source (Markdown notes and string values included; outputs are not scanned). The two forms are mutually exclusive; an empty filter or no match is an error. A source delete needs `confirm: true`, and `dry_run: true` reports `would_delete` without writing. Both formats carry the full restore payload for every deleted cell: source plus id, metadata, outputs, execution_count and attachments (marimo: kind/name). The markdown answer embeds it in one fenced JSON block (the same `deleted` array the JSON answer returns) and keeps a header, brief source and outputs summary; pass one `deleted` entry to `cell_restore`. |
| `cell_restore` | Puts a deleted cell back from exactly one `cell_delete` entry. Jupyter rebuilds every field (attachments included on markdown and raw cells) and reuses the id when it is still free; restoring a cell already present is a no-op, and an id taken by another cell reports `taken_id` and inserts a copy under a fresh id unless an identical cell already exists. A payload without `extra` restores a cell with empty outputs and metadata. marimo rebuilds an app code/markdown cell from the source and keeps its name (an identical cell under that name is the same no-op, a different one is refused, as is a setup/function/class block). Where no id can match (nbformat < 4.5, an id-less payload, an anonymous marimo cell) a retried restore duplicates and the answer warns. |
| `cell_move` | Moves one cell or a block (`cells`) to a post-removal `to` index or an `after_id`/`before_id` anchor, preserving id, source, outputs, execution_count, metadata and attachments. A block moves together in its current order: `{"cells": ["c34b_md", "c34b_code"], "to": 50}` puts both cells before the cell now at 50. When the moved block defines a name that remaining Jupyter code cells reference, the answer names the moved block and each outside cell and line. The scan is advisory and heuristic: it covers module-level bindings and `Name` loads, including `+=` and `del` targets; function-parameter shadowing can over-warn, and `global`, `except ... as`, PEP 695, and walrus-in-comprehension bindings can be missed, and a later local binding can suppress an earlier reference. |
| `cell_duplicate` | Copies a cell right after itself with a new id; source, metadata and attachments come along, outputs and the execution count only with `with_outputs: true`. A marimo copy keeps the cell's name, so two cells share it and addressing by that name is ambiguous until one is renamed with `cell_update.name`. |
| `cell_update` | Changes cell properties in one call: type (code/markdown/raw), metadata (Jupyter only; the previous value comes back in the answer), cleared outputs, a marimo cell name (an empty name clears it; exactly one cell, and only the `def` line changes), and/or a Jupyter cell id (1-64 ASCII letters, digits, `-` or `_`, unique; exactly one cell; every other field is preserved). A type conversion discloses dropped outputs/attachments; a markdown/raw to code conversion that would drop attachments is refused unless `drop_attachments=true`. |
| `notebook_check` | Finds problems without changing anything: a broken notebook structure, merge conflict marks, marimo graph errors (two cells defining the same name, a cycle) or two cells sharing a cell name (a warning: addressing one of them by name is ambiguous). A separate report-only style section checks each code cell with the ruff formatter (nearest project config), reports the cell index and the exact diff for every cell it would change, and reports style unavailable rather than guessing when the formatter cannot check a cell. A session section lists the cells changed, added or removed since the first `notebook_read` of this server process, with source diffs. It never formats, writes or changes the revision. JSON adds `style` (`status`, `checked_cells`, `issue_count`, `issues`, `unavailable`) and, when a baseline exists, `session_changes`. |
| `ruff_check` | Finds problems in any `.py`, `.pyi`, or `.ipynb` file (uses the nearest project ruff/pyproject config, falling back to the global user config). With `fix: true` it repairs the safe ones. |
| `ruff_format` | Formats any `.py`, `.pyi`, or `.ipynb` file. Pass `cells` (one reference or an array) to format selected notebook cells in isolation (the per-cell fixed point a standalone checker validates). With `check: true` it only shows what would change. |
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

## Session snapshots

`notebook_read` records two in-memory snapshots per notebook for the life of
the server process: the first read (the initial baseline) and the last read.
Nothing is written to disk. The cache keeps at most 8 paths and 32 MiB of
source, evicting the least recently read path first; one path is retained even
when its two snapshots exceed that cap. A new server process starts with an
empty cache, so `detail="diff"` and `restore_initial` need a read in the
current session.

`notebook_read(detail="diff")` defaults to `base="initial"`; `"last_read"`
compares with the state before the current read. A revision base resolves the
initial or the most recent read revision, the two snapshots the cache retains,
and accepts the revision just read as an empty comparison; an intermediate
revision is refused with `invalid_input` rather than silently compared against
a different state. `detail="diff"` does not page: `start`, `limit` and
`diagnostics` are refused rather than silently ignored.

`cell_set_source(restore_initial=true)` refuses a cell that did not exist at
the first read. With cell ids (Jupyter 4.5+) or marimo names, the restore
follows the cell across a move. A file without stable references is matched by
index only when the cell count is unchanged, and the answer reports
`matched_by: "index"`.
