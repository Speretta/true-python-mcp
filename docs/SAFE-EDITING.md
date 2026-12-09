# Safe editing with revisions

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

## Batch failure modes

`cell_edit.edits` and `cell_set_source.updates` apply entries in memory in
call order under one lock and write at most once. A batch always needs the
current revision: there is no rebase, so a stale start revision is a
`conflict` in every mode, and a stale single `cell_edit` edit keeps its own
rebase policy only outside a batch. `on_error` decides what a failure writes:

| Mode | On the first failure | Default |
| --- | --- | --- |
| `atomic` | Write nothing. `cell_edit` stops at the failing entry because later anchors may depend on earlier edits; `cell_set_source` validates every entry and reports each invalid one. | `updates` |
| `prefix` | Write the entries before the failure; report the failing index and the not-attempted entries. | |
| `continue` | Attempt every entry against the evolving notebook and write the valid ones. Only independent entries are safe; dependent edits need `prefix` or `atomic`. | `edits` |

`dry_run: true` suppresses the write under any of the three modes; it is not
an `on_error` value. If nothing was written and at least one entry failed, the
call is an error result; otherwise a partial batch is a success with `ok:
false` carrying `applied`, `validated`, `failed` and `not_attempted`. `applied`
is the written pass and includes no-op entries marked `no_op: true`; `no_op`
means the cell source was already identical and no bytes changed for that
entry, and the summary counts them. A dry run or an atomic failure lists the
validated entries under `validated` and writes nothing. The single-cell forms
reject `on_error` and `dry_run`. A batch `cell_edit` never answers
`already_applied`: with the exact revision a missing `old_string` is
`anchor_not_found`, reported with the batch entry index and an in-memory
target note, never as the file's content.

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
[COMPARISON.md](../COMPARISON.md).

Two tpmcp processes never overwrite each other: they take a cross-process
lock, and every write re-checks the file a moment before it lands. An
editor outside tpmcp takes no lock. A save from it that lands during the
final rename can still slip through; every longer race is detected and
refused.
