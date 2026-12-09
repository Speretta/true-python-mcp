use super::*;

/// A Jupyter notebook whose cells are the given `(cell_type, source)`
/// pairs, in order.
fn build_notebook(cells: &[(&str, &str)]) -> AnyNotebook {
    let mut notebook = crate::notebook::create(crate::notebook::Format::Jupyter);
    for (cell_type, source) in cells {
        let index = notebook.cells().len();
        let inserted = notebook.insert(index, cell_type, source);
        assert!(inserted.is_ok(), "insert failed: {inserted:?}");
    }
    notebook
}

fn cells(specs: &[(&str, &str)]) -> Vec<Cell> {
    specs
        .iter()
        .map(|(cell_type, source)| Cell::from_text(*cell_type, source))
        .collect()
}

/// The title is the first markdown H1, wherever it sits; later H1s and
/// H2 section headings never win.
#[test]
fn document_title_finds_the_first_markdown_h1() {
    let found = document_title(&cells(&[
        ("markdown", "# Churn regression baseline\nBody\n"),
        ("code", "# not a title\n"),
    ]));
    assert_eq!(found, Some((0, "Churn regression baseline".to_string())));

    let found = document_title(&cells(&[
        ("markdown", "Intro without a heading\n"),
        ("code", "value = 1\n"),
        ("markdown", "# Later title\n"),
    ]));
    assert_eq!(found, Some((2, "Later title".to_string())));

    let found = document_title(&cells(&[("markdown", "\n\n  # After blanks\n")]));
    assert_eq!(found, Some((0, "After blanks".to_string())));
}

/// No H1 means no fabricated title: H2-only, a code-cell comment, a
/// four-space indent and an empty heading all yield `None`.
#[test]
fn document_title_ignores_non_h1_shapes() {
    assert_eq!(document_title(&cells(&[("markdown", "## Split\n")])), None);
    assert_eq!(
        document_title(&cells(&[("code", "# comment in code\n")])),
        None
    );
    assert_eq!(
        document_title(&cells(&[("markdown", "    # indented code\n")])),
        None
    );
    assert_eq!(document_title(&cells(&[("markdown", "# \n")])), None);
    assert_eq!(document_title(&[]), None);
}

/// Up to three leading spaces are an ATX heading; a tab is not.
#[test]
fn document_title_allows_three_leading_spaces() {
    let found = document_title(&cells(&[("markdown", "   # Three spaces\n")]));
    assert_eq!(found, Some((0, "Three spaces".to_string())));
    assert_eq!(
        document_title(&cells(&[("markdown", "\t# Tab indent\n")])),
        None
    );
}

/// Non-ASCII title text is kept verbatim.
#[test]
fn document_title_keeps_unicode() {
    let found = document_title(&cells(&[("markdown", "# Café données 中文\n")]));
    assert_eq!(found, Some((0, "Café données 中文".to_string())));
}

/// The markdown read header carries the title and its cell index between
/// `notebook:` and `revision:`.
#[test]
fn notebook_markdown_header_names_title_cell() {
    let notebook = build_notebook(&[
        ("markdown", "# Churn regression baseline\nBody\n"),
        ("markdown", "## Split\n"),
    ]);
    let window = Window::resolve(notebook.cells().len(), None, None);
    let markdown = notebook_markdown(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Outline,
        WithOutputs::None,
        window,
        None,
    );
    assert!(
            markdown.starts_with(
                "notebook: review.ipynb\ntitle: Churn regression baseline (cell 0)\nrevision: b3:0123456789abcdef\n"
            ),
            "{markdown}"
        );
}

/// No title means no `title:` line: the rest of the header is unchanged.
#[test]
fn notebook_markdown_omits_missing_title() {
    let notebook = build_notebook(&[("markdown", "## Split\n")]);
    let window = Window::resolve(notebook.cells().len(), None, None);
    let markdown = notebook_markdown(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Outline,
        WithOutputs::None,
        window,
        None,
    );
    assert!(
        markdown.starts_with("notebook: review.ipynb\nrevision: b3:0123456789abcdef\n"),
        "{markdown}"
    );
    assert!(!markdown.contains("\ntitle: "), "{markdown}");
}

/// The JSON view carries the same title facts, and omits both keys when
/// there is no title.
#[test]
fn notebook_json_adds_title_only_when_present() {
    let notebook = build_notebook(&[("markdown", "# Churn regression baseline\n")]);
    let window = Window::resolve(notebook.cells().len(), None, None);
    let value = notebook_json(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Brief,
        WithOutputs::None,
        window,
        None,
    );
    assert_eq!(value["title"], "Churn regression baseline");
    assert_eq!(value["title_cell"], 0);
    assert_eq!(value["revision"], "b3:0123456789abcdef");

    let notebook = build_notebook(&[("markdown", "## Split\n")]);
    let window = Window::resolve(notebook.cells().len(), None, None);
    let value = notebook_json(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Brief,
        WithOutputs::None,
        window,
        None,
    );
    assert!(value.get("title").is_none(), "{value}");
    assert!(value.get("title_cell").is_none(), "{value}");
}

/// The allocation-free counter must agree with the slice-building
/// original on every edge shape: empty text, unterminated final line,
/// bare and doubled terminators, CRLF.
#[test]
fn logical_line_count_matches_logical_lines() {
    for text in [
        "", "a", "a\n", "a\nb", "a\r\nb\n", "\n", "\n\n", "\r", "\r\n", "a\n\nb\n", "a\r\nb",
    ] {
        assert_eq!(
            logical_line_count(text),
            crate::fs::logical_lines(text).len(),
            "line count mismatch for {text:?}"
        );
    }
}

/// The outline header says the view is first-line-only, and a multi-line
/// body carries an explicit hidden-line marker; brief still shows the body.
#[test]
fn notebook_outline_discloses_hidden_body_lines() {
    let notebook = build_notebook(&[
        (
            "markdown",
            "## Legacy note\n\nREMOVE_AFTER_MIGRATION: hidden body line\n",
        ),
        ("code", "value = 1\n"),
    ]);
    let window = Window::resolve(notebook.cells().len(), None, None);
    let outline = notebook_markdown(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Outline,
        WithOutputs::None,
        window,
        None,
    );
    assert!(
        outline.contains(
            "outline: first source line per cell; bodies omitted; use notebook_search for content anywhere"
        ),
        "{outline}"
    );
    assert!(
        outline.contains("### [0] markdown · 3 lines · ## Legacy note … (+2 lines)"),
        "{outline}"
    );
    assert!(
        outline.contains("### [1] code · 1 lines · value = 1\n"),
        "{outline}"
    );
    assert!(!outline.contains("REMOVE_AFTER_MIGRATION"), "{outline}");

    let brief = notebook_markdown(
        "review.ipynb",
        "b3:0123456789abcdef",
        &notebook,
        Detail::Brief,
        WithOutputs::None,
        window,
        None,
    );
    assert!(!brief.contains("outline:"), "{brief}");
    assert!(brief.contains("REMOVE_AFTER_MIGRATION"), "{brief}");
}
