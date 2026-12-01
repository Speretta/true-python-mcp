# Scope and limits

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
