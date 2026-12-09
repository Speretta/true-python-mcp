# Changelog

Notable changes, newest first. `scripts/release.sh` adds a section for each
release.

## [Unreleased]

### Added

- `notebook_read` markdown previews cap each brief/outline line at 4,000
  bytes (the outline keeps its 80-byte navigation cap) and mark a cut with
  `… truncated (N bytes; use detail="full")`. JSON brief returns one `source`
  string capped at 4,000 bytes and sets `source_truncated: true` whenever it
  cut, including an exact-boundary cut and a multibyte boundary.
  `detail="full"` remains uncapped. `with_outputs="full"` now returns the
  whole output payload when `output_limit` is omitted; an explicit
  `output_limit` caps output payloads in markdown and JSON and says so.
  There is no hidden output byte cap. `cell_insert` and
  `cell_update` can assign or rename Jupyter cell ids (nbformat 4.5:
  1-64 ASCII letters, digits, `-` or `_`, unique; outputs and metadata are
  preserved on rename), and a marimo notebook refuses an id with a pointer
  at `name`. `notebook_search` gains `cell` (index/id/name) to locate or
  restrict one cell, and reports `failed_cells` even when a query filters
  every failed cell out; `failed_matches` counts failed matches before the
  `cell`/`cell_type` filters, and markdown distinguishes a failed cell hidden
  by the filter from a query with no failed match. A capped JSON output text
  payload becomes a string with `truncated: true` on that output. `format:"md"` is accepted as
  an alias for markdown, and every mutating tool, including
  `notebook_convert` dry runs, now returns
  `{ok, summary, path, revision}` in `structuredContent` for markdown as
  well as its human text. A regression suite covers the two-cell
  `cell_move.cells` block move preserving ids, order, source, outputs and
  metadata.

- `cell_edit` and `cell_set_source` take a batch form: `edits` for surgical
  replacements and `updates` for whole-cell replacements, each one object or
  an array. `on_error` chooses what a failure writes: `atomic` (nothing;
  `cell_edit` stops at the first failure, `cell_set_source` reports every
  invalid entry), or `prefix` (the entries before the failure), or
  `continue` (every valid entry). `dry_run: true` suppresses the write under
  any mode. Defaults are `continue` for edits and `atomic` for updates; a
  batch needs the current revision and never rebases. The `cells` fields of
  `cell_delete`, `cell_insert`, `cell_move`, `cell_update`, `notebook_create`
  and `ruff_format` now accept one reference/cell object or an array, and
  every one-or-many field still accepts a JSON string containing either
  form. A single-cell form rejects `on_error`/`dry_run`, and a batch answer
  separates written `applied` entries from in-memory `validated` ones.

- `notebook_convert` copies or moves a notebook to Jupyter, marimo, or
  markdown. `mode="copy"` is the default and keeps the source; a same-format
  copy is byte-exact, a cross-format conversion reports what the target
  cannot carry. `mode="move"` requires `source_revision`, verifies the
  written target with the `notebook_check` structural checks, re-checks the
  source revision, and removes the source only after those gates pass and
  the conversion is lossless or `allow_lossy=true`. An existing target is
  refused, and `dry_run` writes nothing.

- `notebook_read(detail="diff")` compares cell sources with a baseline
  recorded by the first or last read of this server process
  (`base="initial"`, `"last_read"`, or the initial or most recent read
  revision). The cache retains only those two snapshots; an intermediate
  revision is refused. Cells are
  matched by Jupyter id or marimo name, so a move is not reported as a
  rewrite; `matched_by` says `id`, `name`, or `index`. JSON reads expose
  `source_bytes`, `ends_with_newline` and `eol` per
  cell.
- `cell_set_source(restore_initial=true)` restores one cell to the exact
  source bytes recorded by the first read in this session, trailing newline
  included. A cell added after the first read is refused, and an id-less file
  matched by index reports `matched_by: "index"`.
- `cell_move` warns when the moved block defines a name that remaining
  Jupyter code cells still reference, naming the outside cells and lines.
  marimo resolves references by graph, so it stays quiet. The scan is
  advisory and heuristic: module-level bindings and `Name` loads include
  `+=` and `del` targets, but function-parameter shadowing can over-warn,
  `global`, `except ... as`, PEP 695, and walrus-in-comprehension bindings can
  be missed, and a later local binding can suppress an earlier reference.
- `cell_edit` and `cell_set_source` add a format note when a written Jupyter
  code cell is not a ruff format fixed point, naming the cell and suggesting
  `notebook_check` or `ruff_format` with `cells=[N]`.
- `notebook_check` adds a report-only session section listing the cells
  changed, added or removed since the first read, with source diffs and no
  write.

### Breaking changes

- `NewCell`, `CellInsertArgs`, `CellUpdateArgs`, `NotebookSearchArgs`,
  `render::search::Search` and `render::search::SearchSpec` gain public
  fields (`id`, `cell`, `failed_cells`, and `failed_matches`). Deserialized
  tool calls are additive: an existing call that omits them keeps its
  meaning. A downstream Rust struct literal must add the new fields.

- `CellEditArgs` and `CellSetSourceArgs` gain `edits`/`updates`, `on_error`
  and `dry_run`, and the single-form fields (`cell`, `old_string`,
  `new_string`, `source`, `source_file`, `start_line`, `end_line`,
  `restore_initial`) become optional at the wire level. `CellInsertArgs`,
  `CellDeleteArgs`, `CellMoveArgs` and `CellUpdateArgs` change their public
  `cells` field type from `Option<Vec<T>>` to `Option<OneOrMany<T>>`.
  `NotebookCreateArgs` and `RuffFormatArgs` change it the same way. The new
  public types are `OneOrMany<T>`, `OnError`, `CellEditEntry` and
  `CellSourceUpdate`; a downstream struct literal must add the new fields and
  wrap the optionals. Deserialized tool arguments stay compatible: the array
  and JSON-string forms are unchanged, every `cells` field still takes an
  array, and a single item is the new additive spelling. The advertised tool
  count is unchanged.

- `notebook_create` is create-only: `from_path`, `source_revision`, and the
  `.md` export target are removed. Use `notebook_convert` for every
  conversion or move. The default tool surface is now 18 tools.

- `NotebookReadArgs` gains `base` and `CellSetSourceArgs` gains
  `restore_initial`, both optional properties on the tool surface but new
  public struct fields; a downstream struct literal must add them.
  `render::Detail` gains `Diff`, so a downstream exhaustive match must add an
  arm. Deserialized tool arguments are unaffected.
- `CellUpdateArgs` gains the public `name` field (`Option<String>`), so a
  downstream struct literal must add it; deserialized tool arguments are
  unaffected. The `cell_update` tool surface only gains an optional property.
  `RenameOutcome` and `AnyNotebook::rename_cell` are additive.

### Fixed

- `cell_delete`'s default markdown answer now embeds the full restore payload
  in one fenced JSON block: the same `deleted` array the JSON answer returns,
  so `cell_restore` works without switching format. The block comes first so a
  cap that drops the tail keeps it; the human summary follows and stays brief.
  The metadata summary is gone (the payload carries it). A cell source
  containing a backtick fence grows its own fence instead of closing the block
  early, and notebook-derived header values (cell type, id, name, MIME and
  stream names) are sanitized so a file cannot forge a second block.

## [0.3.3] - 2026-11-12

**Pre-1.0 surface release.** The patch number is a project decision, not a
semver claim: this release carries breaking changes to the revision token,
the Rust API and several tool answers. They are all listed under "Breaking
changes" below, so a client or a crate consumer can find them in one place.

### Breaking changes

- Revisions are `b3:` tokens: every read and mutation returns `b3:` followed by
  16 lowercase hex characters (BLAKE3 truncated to 64 bits). A legacy bare
  16-hex token is still accepted, so an older client keeps working; a 64-hex
  or `sha256:` value from a host read tool is rejected with the new
  `foreign_revision` error naming the expected form and the tools that return
  it, instead of a false "the file changed" conflict. A client that parses the
  revision shape must accept the prefix.
- The public `Error` enum gains `InvalidRevision`, `ForeignRevision` and
  `Retargeted`. A downstream exhaustive `match` on `tpmcp::error::Error` must
  add three arms; the `kind()` codes are `invalid_revision`,
  `foreign_revision` and `retargeted`.
- `Tpmcp::new` takes `ToolSet` (`Notebook` or `NotebookAndFiles`) instead of a
  `file_tools: bool`.
- `tools::apply_edit` takes `EditOptions` (`replace_all`, `context`,
  `EditMode`) instead of three positional values.
- `notebook::TypeDrop` gains the public `execution_count` field, and the
  public `Notebook` trait gains `move_cells`; an external implementor must add
  the method.
- `cell_move` takes `from`/`to` as optional parameters (`cells` and the
  `after_id`/`before_id` anchors are new); a caller that always sent both
  keeps working.
- `notebook_create(from_path, source_revision)` relocates a same-format
  notebook byte-for-byte and deletes the source. A conversion to another
  format is no longer treated as a move: its bytes differ, so the source is
  kept and the answer reports `source_removed: false` with the reason.
- `cell_delete` answers with the full restore payload (source plus id,
  metadata, outputs, execution_count, attachments) instead of source and a
  short extra list, and `cell_restore` is the tool that consumes it. The JSON
  answer is the machine-usable payload; the markdown answer renders the
  source, id, execution count, an outputs summary and the metadata object (or
  its keys when large).
- `cell_update` refuses a markdown/raw to code conversion that would drop
  attachments unless `drop_attachments: true` is passed; the opt-in answer
  reports the count. A conversion never loses the field silently.
- `ruff_format` with `cells` formats only code cells: a selected markdown or
  raw cell is skipped and reported in `skipped_non_code_cells`, and the
  top-level status can be `skipped_non_code`.
- `cell_edit`/`py_edit` reject an empty `old_string` (previously it could
  rewrite every character boundary with `replace_all`).
- `file_copy`/`file_move` refuse a source and dest that name the same file.
- `cell_insert` refuses a marimo body that already starts with a block
  wrapper (`@app.cell`, `@app.function`, `@app.class_definition`,
  `with app.setup`); `notebook_check` flags a nested wrapper.
- `cell_edit` rebases a stale revision by default. When the cell is addressed
  by a Jupyter id or marimo name and `old_string` still matches once, the edit
  is applied onto the current file and the answer reports `rebased: true`
  with `base_revision` and `previous_revision`. A stale index ref,
  `replace_all`, a missing anchor and a repeated anchor are refused with
  typed errors: `rebase_needs_stable_ref`, `rebase_unsafe_replace_all`,
  `anchor_not_found` and `anchor_ambiguous`. The old `invalid_input` kind no
  longer covers an anchor miss, and `--on-stale=conflict` (or
  `TPMCP_ON_STALE=conflict`) restores the exact-revision behavior.
- The public `Error` enum gains `AnchorNotFound`, `AnchorAmbiguous`,
  `RebaseNeedsStableRef`, `RebaseUnsafeReplaceAll` and `StaleEditRefused`. A
  downstream exhaustive `match` must add five arms; the `kind()` codes are
  `anchor_not_found`, `anchor_ambiguous`, `rebase_needs_stable_ref`,
  `rebase_unsafe_replace_all`, and `conflict` for `StaleEditRefused`. New
  public items: `tools::OnStale`, `tools::Anchor`,
  `tools::check_edit_request`, `tools::classify_anchor`,
  `tools::replace_anchor`, `Tpmcp::with_on_stale`, `fs::StampedRead`,
  `fs::read_stamped` and `fs::record_stamp`.
- `cell_restore` payloads are strict. `notebook::DeletedCell` refuses an
  unknown top-level field, and the `tools/list` schema for the `cell`
  argument advertises `additionalProperties: false` to match. A payload copied
  from `notebook_read` (whose `id`, `execution_count`, `outputs`, `line_count`
  and `name` sit at the top level) is refused with `invalid_input` naming
  every offending field, instead of silently restoring a cell with empty
  outputs and metadata.
- The public `notebook::RestoreOutcome` gains `already_present`,
  `existing_index`, `taken_id` and `idempotent`, so an external struct
  literal must add them. `cell_restore`'s JSON answer gains `idempotent` and,
  when a repeat cannot be recognized, a `warning` string.
- `tools::CellRestoreArgs` gains a private `payload_error` field, so an
  external struct literal no longer compiles; construct it through
  `Deserialize` (as the tool does). The field records a refused `cell` object
  so the tool can answer `invalid_input` with the offending field names before
  opening the file.

### Added

- `cell_edit` automatic rebase: one read checks the current revision and the
  anchor against the same snapshot, and a stale edit by id or name rebases
  when the anchor still matches. Repeating an applied edit answers
  `already_applied: true` without a write. `--on-stale=conflict` and
  `TPMCP_ON_STALE=conflict` keep the strict exact-revision mode for audits.
- `cell_restore` restores a deleted cell's full payload: Jupyter keeps source,
  metadata, outputs, execution_count and attachments (markdown and raw cells),
  reuses the deleted id when it is free and reports the fresh id otherwise;
  marimo rebuilds an app code/markdown cell from the source and keeps the cell
  name, so a named cell keeps its `def name()`.
- `cell_duplicate` copies a cell after itself with a new id; outputs and the
  execution count are copied only with `with_outputs: true`.
- `cell_move` moves a block (`cells`) in one call, to a post-removal `to`
  index or an `after_id`/`before_id` anchor, and returns the final range.
- `ruff_format` takes a `cells` filter (0-based index or Jupyter id) and
  formats selected code cells in isolation, so each is a standalone
  `ruff format --check` fixed point.
- `cell_set_source` reports old/new byte length, the trailing-newline change
  and a first/last-line preview; it never adds a newline.
- `notebook_create` with a same-format `source_revision` is a byte-exact
  relocation, including non-canonical `.ipynb` layouts.
- `notebook_check` reports `nested-block-wrapper` and `dead-inner-def` for a
  marimo body that still carries its block header.
- `--file-tools` help lists `file_delete` too, and a test pins the list.

### Fixed

- `file_move(a, a)` no longer deletes the file: the copy and move primitives
  refuse a same-file pair.
- `cell_edit`/`py_edit` reject an empty `old_string` before any write.
- A move locks the source and the dest for the whole copy-then-remove flow,
  so a concurrent source edit is never deleted unseen.
- `delete` takes the stat fingerprint before reading, so an external replace
  between read and stat cannot have the unverified new file deleted.
- A symlink retarget no longer bypasses the verified stamp; the resolved
  target is recorded and compared.
- The pre-rename recheck of a binary copy compares raw bytes, not UTF-8.
- `ty_check` accepts a bare relative filename at the workspace root.
- A code cell that ran with no stored outputs reports its execution-count drop
  on conversion to markdown.
- A markdown/raw to code conversion no longer drops attachments by default:
  the call is refused, and only `drop_attachments: true` proceeds.
- marimo batch insert and batch type conversion keep their indexes when the
  `mo` scaffold is inserted at index 0.
- A marimo source that already carries a block wrapper is refused instead of
  nested; `notebook_check` flags a hand-written one, and a not-found cell edit
  shows the dedented body.
- A per-cell format with nothing to change returns the current revision and
  does not rewrite the file, so a no-op does not normalize a non-canonical
  notebook.
- An aborted flow's verified fingerprint is cleared under the stable stamp
  key, so a symlinked path cannot carry it into the next flow and conflict on
  an unrelated external change.
- `read_bytes` stops at the 32 MiB cap plus one byte instead of buffering a
  growing file whole; temp files use a random name and `create_new` (O_EXCL),
  so a pre-created symlink is never followed; the parent directory is fsynced
  after a rename on Unix (Windows crash durability of the rename is not
  promised).
- A marimo block cell (setup/function/class) is refused by `cell_duplicate`,
  because its body-only source cannot be rebuilt as the same kind.
- `cell_restore` keeps a named marimo app cell's name and `def name()`
  wrapper instead of silently renaming it to `def _():`; a name already used
  by a different cell is refused, because a second `def name()` is a marimo
  multiple-definitions error. A raw Jupyter cell's attachments are kept on
  restore, like markdown's; a repeat restore of the same marimo payload is now
  the no-op below instead of a refusal.
- `notebook_create` with `source_revision` creates a missing target directory
  before the byte-exact copy, matching the create/convert path instead of
  failing with ENOENT.
- The benchmark driver accepts a revision token at end-of-string, so a
  response without a trailing newline still chains.
- `cell_restore` is idempotent wherever the payload carries an identity a
  repeat can match. A second restore of a cell already present is a no-op that
  reports `already_present` and the existing index without inserting or
  writing, including when the payload's id was taken by a different cell: the
  copy the first restore inserted under a fresh id is matched by its stored
  form, so no second copy appears. A marimo cell whose name is already in use
  answers that same no-op when its body matches the payload, instead of
  refusing its own earlier copy.
- `cell_restore` warns when a repeat has no identity to match (nbformat <
  4.5, a payload without a usable id, an anonymous marimo cell): a retried
  restore inserts a second copy, so the answer carries `idempotent: false` and
  a `warning` line saying so.

### Changed

- `cell_delete` and `cell_insert` descriptions now say what move, insert,
  duplicate, delete and restore actually preserve; the marimo `cell_duplicate`
  description names the multiple-definitions consequence of copying a cell
  that defines names.
- The 01/03/04/05/07/08 walkthroughs were re-run against 0.3.3: example 07
  uses `notebook_search` and the `cells` delete argument, and the other five
  show the current summaries and byte-diff lines.
- The server instruction and README state the optional revision of the file
  tools, the 32 MiB read cap and `file_delete`'s read-before-unlink behavior.
- CI runs `cargo audit --deny warnings` (allowlist in `.cargo/audit.toml`),
  declares `permissions: contents: read`, drops persisted checkout
  credentials, and pins the uv installer, nextest tarballs and cargo-audit
  with sha256 checks.
- The comparison driver accepts the `b3:` revision token (it read the bare
  16-hex body before), so the conflict scenarios still chain.
- rmcp is 3.9.0. The zip 9 upgrade is blocked by the pinned ruff/ty train
  (`zip ^8.0`); `RUSTSEC-2026-0367`/`0368`/`0369`/`0429` are allowlisted with
  the evidence that no zip extraction runs on user input.
- The `cell_restore` description states the machine contract the runtime now
  enforces: exactly one `cell_delete` entry, the already-present no-op, a
  `taken_id` and the fresh-id copy when no identical cell exists, the empty
  outputs/metadata a payload without `extra` restores, and the
  duplicate-on-retry scope for a target without cell ids.

## [0.3.2] - 2026-10-31

**Tool surface.** `cell_set_type`, `cell_set_metadata` and `cell_clear_outputs`
are merged into `cell_update` (type, metadata and cleared outputs in one call);
`notebook_search` is new (content search in sources and stored outputs, plus the
failed-cell lookup); `notebook_read` no longer takes `query` (it moved to
`notebook_search`). Cells are addressed by 0-based index (negative counts from
the end), Jupyter id or marimo cell name, and `cell_insert` / `cell_delete` take
several cells at once. Pre-1.0 surface change.

### Added

- render the workflow probe table
- redesign the tool surface around homogeneous chunks
- render the nb-cli rows and per-call peak RSS
- drive nb-cli through a CLI shell adapter
- make the docs comparison a checkmark matrix
- fall back to raw text when a file is not a notebook
- turn a from_path create into a move with source_revision
- add file_delete

### Fixed

- keep cells when a degraded file re-segments
- measure the post-redesign tool shapes
- show recorded op outcomes in the renderer

### Changed

- stop claiming the nightly bot commit is re-verified by CI
- refresh comparison measurements [skip ci]
- persist new property regression seeds
- drop the em-dashes from the CI comments
- build only the property target in the nightly release stress
- refresh the lock to rmcp 3.8.0
- deduplicate batch resolution
- split the stdlib layout out of the database assembly
- split the logical-line model into its own module
- move the display vocabulary behind the model
- split the conversion, ty and docs suites by theme
- split the wire suite by tool family
- fold edit fixups into the mutations, one hook left
- delegate refusals and format notes to the formats
- move conversion behind the notebook facade
- own the lint policy, leave ruff glue
- own the concatenated-source engine view
- decode nbformat outputs in the format module
- share finding constructors and bounds wording
- scope marimo edit stability to same-view re-parses
- de-duplicate the nb-cli coverage and fix its aged claims
- put nb-cli on the record
- persist new property regression seeds
- refresh comparison measurements [skip ci]
- pin ubuntu-26.04 and move actions/cache to v5
- fix the release race and the Windows cache tax

## [0.3.1] - 2026-10-26

### Added

- render the docs comparison table, de-AI generated prose
- teach the long-cell streaming workflow
- rename stream_copy to file_copy and add file_move
- teach the code-writing contract in instructions and tool nudges
- honor ty.toml [rules] and [tool.ty.rules]
- split the memory profile at the docs lookups
- expire idle databases after ten minutes

### Changed

- bring toml to its current release
- pin the lazy-submodule non-resolution
- pin engine work to sticky per-tree worker threads
- fuzz the Jupyter edit contract like marimo's
- refresh comparison measurements [skip ci]

## [0.3.0] - 2026-10-26

### Added

- give stream_copy an opt-in revision guard
- canonicalize cell returns/signatures after every edit
- support PEP 723 script headers in marimo files
- stream large cell/file content from a path
- flag markdown cells referencing mo with no definition

### Fixed

- say when a CPython source could not be read
- make the marimo filter instance-level where it can be
- refuse to format a marimo notebook instead of mangling it
- stop reporting the header's names as undefined in marimo cells
- rejoin a leading dangling decorator with its cell block
- guard the database drop on every checkout exit path
- keep a regenerated cell block valid Python
- read bare CR as a line terminator like Python does
- treat a failed source read as a cache miss
- guard the db drop on the panic-unwind path
- lint marimo cells individually to drop scaffold false positives

### Changed

- bring every dependency to its current release
- run cargo fmt over the lookup-state test
- Merge origin/main: the nightly's persisted regression seed
- state the candidate dedup as a choice, not a limit
- name the seed-persistence rule explicitly
- state the lifetime bound of the process caches
- own the unshared settings directly instead of through Arc
- state why the candidate dedup stays a scan
- build one line index per file, not per diagnostic
- check builtin names per name instead of building the list
- analyze cell bodies once per check
- persist new property regression seeds
- Merge branch 'feat/marimo-cell-lint'
- Merge branch 'feat/autonomous-return'
- Merge branch 'feat/stream-cell-source'
- Merge branch 'feat/pep723-header'

## [0.2.2] - 2026-10-21

### Added

- report a class's superclasses in py_docs
- enrich docstrings from the real CPython source
- add py_module_members, a read-only ty-backed module member listing
- deepen py_docs resolution, overloads, constructors and ranking
- expose py_docs, a ty-backed read-only symbol docs tool
- add a ty-backed symbol resolver for py_docs

### Fixed

- dedup candidates by definition identity and harden signature string parsing

### Changed

- note missing docstrings instead of a silent None
- document py_docs and py_module_members in the README
- rename fake_venv test helper to scaffold_venv
- split ty, docs and cell into submodules under 500 lines
- cover nested paths, overloads and constructors in py_docs
- cover py_docs resolution over the wire

## [0.2.1] - 2026-10-21

`ty_check` now resolves the project's virtual environment and ruff honors the
global user config: type-checking targets the discovered venv (VIRTUAL_ENV,
CONDA_PREFIX, a `.venv`/`venv` ancestor walk, or an explicit `python`
parameter) and its Python version; ruff falls back to the global user config
when no project config exists.

### Added

- target ty checks at the discovered environment's python version
- honor the ruff global user config with project precedence
- discover venv ancestors and add python param to ty_check

### Changed

- document the ty_check python param and ruff global config
- pin ty venv discovery and python param
- pin notebook_create notebook_format override
- pin cell_set_type raw-to-code conversion
- pin notebook_read with_outputs rendering
- cache the ty discovery result across checks
- persist nightly regression seeds even when the stress fails
- re-level example 07 and note the unexemplified file tools
- add a notebook cleanup and restructure walkthrough
- add a fresh notebook_create walkthrough
- add a ruff-on-a-notebook example walkthrough
- pin cell_move errors and cell_clear_outputs shapes
- pin ty_check on a marimo .py as plain Python
- cover apply_edit's branch cases
- pin ruff fix and format on a notebook over the wire
- pin the py_read/py_write/py_edit file tools over the wire
- pin cross-file type resolution in ty_check
- run cargo audit in CI
- wait for ci.yml before publishing a release

## [0.2.0] - 2026-10-20

The embedded `ty_check` type checker roughly doubles the binary (17.9 MiB →
36.9 MiB, +115%): Astral's ty and its semantic index are compiled in.

### Added

- map .ipynb diagnostics to cells
- add the ty_check tool for .py/.pyi files

### Fixed

- guard the ty database drop against deep-AST recursion
- reject non-python paths in ty_check
- refuse oversize sources in ty_check
- type-check notebooks in memory, not via a temp file
- parse the sampler THREADS column and clarify the cgroup headline
- normalize only the header version in the oracle
- make the pre-push gate fail-closed and match the house idiom
- normalize ground-truth CRLF to LF in run_python

### Changed

- pin ty_check over the wire
- add a ty_check example walkthrough
- add proptest property harness for the ty checker
- pin ty_check against deep-AST recursion
- install the pinned ty binary for the ground-truth oracle
- pin ty_check fixtures against the real ty CLI
- capitalize the notebook tool titles
- name the type-check entry points and tighten visibility
- list ty_check in the tools table
- add the ty type-checker dependency train
- re-verify persisted nightly seeds on the bot commit
- gate releases on the Windows test suite too
- note that an empty marimo file reports has_errors
- point the ruff-train runbook at the hook, not dependabot
- bump the ruff train to 0.17.1 / 0.0.18
- bump rmcp to 3.6.0
- decouple the marimo version stamp from byte-exactness
- gate pushes locally instead of dependabot and CI
- bump tokio to 1.54.0
- compare convert output modulo host line endings
- fold the shared cargo cache into one composite action
- scan dependencies for known advisories with cargo-audit
- seed the property suite per UTC day
- enumerate a deterministic adversarial matrix
- track the latest nextest and float the ground-truth venv

## [0.1.4] - 2026-10-19

### Added

- add cell_set_metadata for Jupyter cell metadata
- convert notebooks with notebook_create from_path
- add outline, query and diagnostics to notebook_read

### Fixed

- keep scanner-fallback cells identical to the structured parse
- reject explicit line ranges on empty files
- scaffold mo when a mutation introduces marimo markdown
- parse JSON floats exactly so writes stop drifting them
- align the cell execution_count check with the nbformat policy
- keep cell separators when deleting broken marimo cells
- build marimo files byte-identical to marimo's own serializer
- cap the JSON outline first line like the markdown one
- run the two-process rename-gate test in debug builds only
- render the search, outline and export views honestly
- report unavailable lint instead of failing notebook_read
- report everything a conversion leaves behind
- define mo in created and converted marimo files with markdown cells

### Changed

- stress the property suite nightly at 65536 cases
- split the windows uv step and pin the ground-truth python
- sync the README with the shipped surface
- rebase before the bench bot pushes
- add the ruff train runbook and the message-evidence policy
- mark the library API unstable in the quickstart
- prepare the crate for crates.io
- split the ruff diagnostics mapping into a submodule
- add issue templates
- add dependabot for cargo and actions
- add a security policy
- test on windows, check the msrv, pin and cache
- gate the release binaries on the test suite
- pin byte-exact fixtures against EOL rewriting
- add proptest property harness for the parse/serialize core
- complete the tool annotation matrix with titles and four hints
- add examples 06 and 07 with their demo fixtures
- pin the notebook_read parameter edges on the wire
- sweep the conversion corpus and run the artifacts under real marimo
- complete the annotations and titles of the two notebook tools
- render the notebook Format enum compactly in schemas
- describe tool side effects and teach the new parameters
- simplify the prose across the markdown surface
- capture per-process thread counts in the sampler
- switch the release profile to fat LTO and one codegen unit
- note the mixed-EOL behavior of inserted marimo lines
- adopt the house style rules
- name diagnostic bindings as domain nouns
- split the marimo suite into core, markdown and graph files
- typed notebook errors, borrowed sources, lazy extras
- unify the wire harness and temp dirs in tests/common
- keep test lock files out of the real cache dir
- trim tokio features and drop the unused ruff_source_file dep
- switch to a current-thread runtime
- run every tool body on a blocking thread
- refresh comparison measurements [skip ci]

## [0.1.3] - 2026-10-18

### Fixed

- drop the early read-based existence check in notebook_create
- guard the ruff walk and format against deep-AST recursion
- re-check the target before rename and sweep stale temp files
- preserve per-line endings outside edited line ranges
- refuse to clobber unreadable files in the create paths
- write through symlinks and preserve the file mode
- hold a cross-process lock across the verified write path
- guard the marimo scope walk and AST drops against stack overflow
- preserve column-zero string lines when regenerating marimo cells
- accurate version-field errors, nbformat-aligned output checks
- fetch the arm64 musl toolchain from a pinned GitHub mirror

### Changed

- split fixture provenance in the marimo NOTICE
- state the byte-exact and overwrite guarantees precisely
- pin the float-spelling boundary of the canonical writer
- spell out single-letter bindings in the wire suite
- move the requested source instead of cloning it
- count cell source lines in a single byte scan
- split output rendering into a private submodule
- build rendered views without per-line temporaries
- name the window and output-summary concepts
- pin write-path robustness against clobbers and races
- build py_read markdown without per-line temporaries
- single-read ruff path and drop redundant deep clones
- resolve ruff settings once per config state
- apply rustfmt to the marimo module and its tests
- rename the scope analyzer's refs to ref_sites
- stop copying unedited marimo cell bytes twice per serialize
- name the markdown dedent margin helpers
- unify the marimo parse state in a Builder
- table-drive the marimo hide_code header surgery
- split the marimo check into a graph build and named finding passes
- apply rustfmt to the touched jupyter sources
- split the per-cell check body into named helpers
- pin the canonical-form boundary with CRLF and exotic-number fixtures
- clear all outputs in a single pass
- emit canonical ipynb bytes straight from the model
- consume the parsed jupyter document instead of cloning it
- point contributors at cargo nextest
- run the test suite with pinned cargo-nextest
- keep local analysis reports out of version control
- refresh comparison measurements [skip ci]
- add dispatchable bench workflow
- add 8-stack memory, latency and conflict benchmark

## [0.1.2] - 2026-10-15

### Changed

- add automatic binary release workflow

## [0.1.1] - 2026-10-15

### Added

- report revisions from read-only ruff calls

### Fixed

- honor the ground-truth python override in scope tests

### Changed

- replace regex parsing in git hook and release script with bash builtins
- add captured example walkthroughs
- present plain-Python support in README and package description
- restructure README with quickstart and demo, add CONTRIBUTING
- replace node-based setup actions with shell steps

## [0.1.0] - 2026-10-15

First public release.

### Added

- **MCP server** over stdio (rmcp), single statically linked binary (~23 MB),
  no runtime dependencies. 12 tools by default; `--file-tools` adds
  `py_read`/`py_write`/`py_edit`. Every tool renders markdown (default) or
  JSON; domain errors surface as `isError` results with `structured_content`.
- **Revision-safe mutations**: blake3 content hash (first 16 hex) returned by
  every read and mutation, required by every write; a conflict returns
  `{error: "conflict", current_revision}` for read-and-retry. Per-path locks,
  atomic writes.
- **Jupyter (.ipynb)**:
  - Canonical byte-exact serializer with the nbformat/VS Code layout:
    - 1-space indent;
    - byte-wise sorted keys at every level;
    - raw UTF-8, LF, single trailing newline;
    - inline empty containers;
    - untouched cells keep their original `source` shape, only edited cells normalize.
  - Verified byte-identical against real nbformat 5.11 output on 240+ notebooks from real writers.
  - Schema-subset validation, cross-checked against `nbformat.validate` on every fixture: our Error findings and its verdict always agree. The subset covers:
    - cell types;
    - ids, including duplicates and the nbformat ≥ 4.5 requirement;
    - metadata;
    - outputs per `output_type`, including mime bundles with the `application/*+json` exception;
    - `execution_count`;
    - unknown fields;
    - code-only fields on non-code cells;
    - git conflict markers.
- **marimo (.py)**:
  - Segment-based serializer: unedited cells replay their captured bytes, so parse→serialize is byte-identical to the original. This is strictly stronger than marimo's own save, which renormalizes.
  - AST parse via ruff's parser, with a syntax-error scanner fallback that keeps broken regions byte-preserved, visible, and read-only.
  - `mo.md(constant)` cells surface as markdown cells (extracted, dedented text) and re-wrap byte-identically to marimo's `format_markdown`:
    - prefix tag kept;
    - `"""` quotes;
    - brace doubling for f-strings;
    - `""` escaping.
  - Port of marimo's `ScopedVisitor`, verified against `compile_cell` on a 25-snippet matrix. The port covers:
    - block scopes;
    - closure-capture eviction;
    - cell-local `_` names;
    - `global`;
    - obscured except-handlers;
    - comprehension/walrus binding;
    - SQL-cell detection.
  - Reactive-graph validation, verified against marimo's `check_for_errors`:
    - multiple definitions;
    - cycles via Tarjan SCC;
    - setup-root violations;
    - syntax errors as Errors;
    - stale `return`/signature drift as Info.
  - All ground truth against marimo 0.25.1, including the shipped tutorial corpus.
- **In-process ruff 0.17.0**:
  - Lint (project config respected, safe fixes with `fix: true`) and format for `.py`/`.pyi`/`.ipynb`.
  - Diagnostics mapped to 0-based cell index and cell-relative lines.
  - All ruff linter/formatter imports isolated in `src/ruff.rs`, exact-pinned to one ruff tag (`ruff_linter = 0.17.0`, support crates `= 0.0.17`).
- **`notebook_check`**: unified read-only validation across both formats
  (findings carry severity, cell index, and code; requires no revision and
  returns the current one for chaining into mutations).
- **Quality gates**:
  - Panic-free production code: clippy `unwrap_used`, `expect_used`, and `panic` denied crate-wide. Invariants enforced structurally; for example, the scope analyzer's module block cannot be popped and Tarjan state lives in its work-stack frames.
  - Static dispatch through a closed `AnyNotebook` enum (no `Box<dyn Notebook>`).
  - Every source file under ~500 lines.
  - 88 tests, including live ground-truth cross-checks that announce skips when the venv is absent (`TPMCP_REQUIRE_GROUND_TRUTH=1` enforces).
- **Release tooling**: Conventional-Commits `commit-msg` hook and
  `scripts/release.sh` deriving the semver bump from commits since the last
  tag (patch by default, `Bump: minor` footer for complex features, breaking
  changes gated by confirmation below 1.0), updating Cargo metadata and this
  changelog, committing, and tagging.
- **CI** (GitHub Actions, ubuntu-latest): `fmt --check`,
  `clippy --all-targets -D warnings`, full test suite with a uv-managed
  marimo/nbformat ground-truth venv, and a release build.
