# Quickstart

## Build it

You need Rust 1.98 or newer; the finished binary needs nothing:

```sh
git clone https://github.com/Speretta/true-python-mcp.git
cd true-python-mcp
cargo build --release
```

`cargo install --path .` also works: it copies the binary into
`~/.cargo/bin`.

Prebuilt binaries are on the
[releases page](https://github.com/Speretta/true-python-mcp/releases). The
Linux `gnu` builds link the glibc of the image they were built on; if your
distro is older than that image and the binary refuses to start, use the
`musl` build instead (fully static, runs anywhere), or build from source
above. To read a binary's floor:

```sh
objdump -T tpmcp | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1
```

The binary is the product. The `tpmcp` library API behind it is internal and
may change in any release.

## Connect your AI tool

Add this to its MCP config (for example `opencode.json`,
`claude_desktop_config.json`, or `.cursor/mcp.json`):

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

## Try it

Ask your AI: *"Read the cells of demo.ipynb, then fix the typo in cell 2."*
In a plain Python project: *"Lint main.py with ruff and apply the safe
fixes."*

Full walkthroughs with real requests, answers, and diffs:
[examples/](../examples/).
