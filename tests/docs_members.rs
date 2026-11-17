//! `py_module_members` and lazy-package resolution: member enumeration,
//! unknown modules, class bases and the Python-anchor path over the wire.
//! Sibling of tests/docs.rs.

use tpmcp_test_support::{Must, MustErr, Server, fail, scaffold_venv_pkg, temp_dir};

const BIN: &str = env!("CARGO_BIN_EXE_tpmcp");

use std::path::Path;

use serde_json::json;
use tpmcp::docs::{resolve_module_members, resolve_symbol};

/// A package whose submodules are fabricated at runtime (PEP 562
/// `__getattr__`, the shape `andes.rl` has: the submodule only appears on
/// first use). Nothing about `lazypkg.lazy_mod` exists statically.
const LAZY_PKG: &str = r#""""Fabricate submodules at runtime, like a lazy loader."""
import sys
import types


def __getattr__(name):
    module = types.ModuleType(f"{__name__}.{name}")
    module.LazyEnv = type("LazyEnv", (), {})
    sys.modules[f"{__name__}.{name}"] = module
    return module
"#;

/// Write the lazy package scaffold under `dir`.
fn scaffold_lazy_pkg(dir: &Path) {
    std::fs::create_dir_all(dir.join("lazypkg")).must();
    std::fs::write(dir.join("lazypkg").join("__init__.py"), LAZY_PKG).must();
}

/// A lazily fabricated submodule has no static definition: `py_docs` must
/// fail with the `did not resolve` error naming the failing segment, never
/// invent a signature for what the lazy loader would return at runtime.
#[test]
fn lazy_submodule_does_not_resolve() {
    let dir = temp_dir("docs-lazy");
    scaffold_lazy_pkg(&dir);
    let error = resolve_symbol("lazypkg.lazy_mod.LazyEnv", Some(&dir)).must_err();
    assert_eq!(error.kind(), "analysis_error");
    let message = error.to_string();
    assert!(message.contains("did not resolve"), "{message}");
    assert!(message.contains("segment `lazy_mod`"), "{message}");
    std::fs::remove_dir_all(&dir).must();
}

/// The same dead end over the wire: `py_docs` is an honest tool error that
/// names the segment that failed, not a panic and not a guessed symbol.
#[test]
fn py_docs_lazy_submodule_fails_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let dir = temp_dir("docs-lazy-wire");
    scaffold_lazy_pkg(&dir);
    let (err, text, sc) = server.call(
        "py_docs",
        json!({
            "symbol": "lazypkg.lazy_mod.LazyEnv",
            "path": dir.to_str().must(),
            "format": "json"
        }),
    );
    assert!(err, "a lazy submodule must be an error, got: {text}");
    assert!(text.contains("did not resolve"), "{text}");
    assert!(text.contains("segment `lazy_mod`"), "{text}");
    assert_eq!(sc["error"], "analysis_error");
    std::fs::remove_dir_all(&dir).must();
}

/// `py_module_members` on the same lazy package lists only what exists
/// statically: the fabricated submodule must not appear as a member, so the
/// listing can never promise a symbol the resolver then fails on.
#[test]
fn lazy_submodule_members_are_not_invented() {
    let dir = temp_dir("docs-lazy-members");
    scaffold_lazy_pkg(&dir);
    let module = resolve_module_members("lazypkg", Some(&dir), None).must();
    assert_eq!(module.resolved_name, "lazypkg");
    let names: Vec<&str> = module.members.iter().map(|m| m.name.as_str()).collect();
    assert!(
        !names.contains(&"lazy_mod"),
        "the lazy submodule is fabricated at runtime, not a member: {names:?}"
    );
    std::fs::remove_dir_all(&dir).must();
}

/// `print` has two `@overload`s: one symbol, two signatures, `disambiguation:
/// overloads` — not `multiple`.
#[test]
fn resolves_builtin_print_overloads() {
    let dir = temp_dir("docs-print-overloads");
    let symbol = resolve_symbol("print", Some(&dir)).must();
    assert_eq!(symbol.kind, "function");
    assert_eq!(symbol.disambiguation, "overloads");
    assert_eq!(
        symbol.signatures.len(),
        2,
        "print has two overloads: {:?}",
        symbol.signatures
    );
    assert!(
        symbol.signatures[0].contains("values"),
        "first overload should list *values: {}",
        symbol.signatures[0]
    );
    assert!(
        symbol.signatures[1].contains("flush"),
        "second overload should list flush: {}",
        symbol.signatures[1]
    );
    assert!(
        symbol.candidates.len() == 1,
        "the non-top overload should be listed as a candidate: {:?}",
        symbol.candidates
    );
    std::fs::remove_dir_all(&dir).must();
}

/// A class terminal renders its constructor, so the LLM learns how to
/// instantiate it, while `kind` stays `class`.
#[test]
fn resolves_class_constructor() {
    let dir = temp_dir("docs-deque");
    let symbol = resolve_symbol("collections.deque", Some(&dir)).must();
    assert_eq!(symbol.kind, "class");
    assert_eq!(symbol.disambiguation, "unique");
    assert_eq!(symbol.signatures.len(), 1);
    assert!(
        symbol.signatures[0].starts_with("class deque("),
        "constructor should be rendered as `class deque(...)`: {}",
        symbol.signatures[0]
    );
    assert!(
        symbol.signatures[0].contains("maxlen"),
        "constructor should list maxlen: {}",
        symbol.signatures[0]
    );
    std::fs::remove_dir_all(&dir).must();
}

/// `print` over the wire: JSON carries the two overload signatures, the
/// `overloads` marker, the candidates and the `is_reexported` flag.
#[test]
fn py_docs_print_overloads_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call("py_docs", json!({"symbol": "print", "format": "json"}));
    assert!(!err, "{text}");
    assert_eq!(sc["kind"], "function");
    assert_eq!(sc["disambiguation"], "overloads");
    assert_eq!(sc["is_reexported"], false);
    let signatures = sc["signatures"].as_array().must();
    assert_eq!(signatures.len(), 2, "{sc}");
    assert!(signatures[0].as_str().must().contains("values"));
    let candidates = sc["candidates"].as_array().must();
    assert_eq!(candidates.len(), 1, "{sc}");
    assert_eq!(candidates[0]["kind"], "function");
}

/// `json`'s member listing names the public functions and classes, each with a
/// one-line signature, and a docstring for the documented ones.
#[test]
fn resolves_json_members() {
    let dir = temp_dir("docs-members-json");
    let module = resolve_module_members("json", Some(&dir), None).must();
    assert_eq!(module.resolved_name, "json");
    assert!(!module.truncated, "json has far fewer than the cap");
    assert_eq!(module.members.len(), module.member_count);

    let names: Vec<&str> = module.members.iter().map(|m| m.name.as_str()).collect();
    for expected in ["dumps", "loads", "JSONEncoder"] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }
    let dumps = module.members.iter().find(|m| m.name == "dumps").must();
    assert_eq!(dumps.kind, "function");
    assert!(
        dumps
            .signature
            .as_deref()
            .is_some_and(|s| s.contains("dumps")),
        "dumps should carry a signature: {:?}",
        dumps.signature
    );
    assert!(
        dumps
            .docstring_summary
            .as_deref()
            .is_some_and(|d| d.contains("Serialize")),
        "dumps should carry a docstring summary: {:?}",
        dumps.docstring_summary
    );
    std::fs::remove_dir_all(&dir).must();
}

/// An unknown module is an honest error, not a panic or an empty listing.
#[test]
fn unknown_module_members_is_an_error() {
    let dir = temp_dir("docs-members-unknown");
    let error = resolve_module_members("definitely_not_a_real_module", Some(&dir), None).must_err();
    assert_eq!(error.kind(), "analysis_error");
    assert!(error.to_string().contains("did not resolve"), "{error}");
    std::fs::remove_dir_all(&dir).must();
}

/// `py_module_members` over the wire: JSON carries the resolved module, the
/// member count and the members with kind + signature.
#[test]
fn py_module_members_json_over_the_wire() {
    let mut server = Server::start(BIN, &[]);

    let (err, text, sc) = server.call(
        "py_module_members",
        json!({"module": "json", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["module"], "json");
    assert_eq!(sc["resolved_name"], "json");
    assert_eq!(sc["truncated"], false);
    let member_count = sc["member_count"].as_u64().must();
    assert!(member_count >= 3, "{sc}");

    let members = sc["members"].as_array().must();
    let names: Vec<&str> = members.iter().map(|m| m["name"].as_str().must()).collect();
    for expected in ["dumps", "loads", "JSONEncoder"] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }
    let dumps = members.iter().find(|m| m["name"] == "dumps").must();
    assert_eq!(dumps["kind"], "function");
    assert!(
        dumps["signature"].as_str().must().contains("dumps"),
        "{}",
        dumps["signature"]
    );

    // An unknown module is an honest tool error (isError), not a panic.
    let (err, text, _) = server.call("py_module_members", json!({"module": "no_such_module_xyz"}));
    assert!(err, "unknown module must be an error, got: {text}");
    assert!(text.contains("did not resolve"), "{text}");
}

/// A class terminal reports its direct superclasses in `bases`.
#[test]
fn resolves_class_bases() {
    let dir = temp_dir("docs-bases");
    let symbol = resolve_symbol("pathlib.Path", Some(&dir)).must();
    assert_eq!(symbol.kind, "class");
    assert!(
        symbol.bases.iter().any(|base| base == "PurePath"),
        "Path should list PurePath among its bases: {:?}",
        symbol.bases
    );
    std::fs::remove_dir_all(&dir).must();
}

/// `bases` reaches the JSON wire for a class terminal.
#[test]
fn py_docs_bases_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let (err, text, sc) = server.call(
        "py_docs",
        json!({"symbol": "pathlib.Path", "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["kind"], "class");
    let bases = sc["bases"]
        .as_array()
        .unwrap_or_else(|| fail(format!("bases missing: {sc}")));
    assert!(
        bases.iter().any(|base| base.as_str() == Some("PurePath")),
        "bases should list PurePath: {bases:?}"
    );
}

/// `py_docs` with `python` pinned to a scaffolded venv resolves a third-party
/// symbol from its site-packages over the wire: the source docstring is used
/// directly (`docstring_source: "source"`), the kind is a function, and the
/// signature names the annotated parameter.
#[test]
fn py_docs_python_anchor_resolves_third_party_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let dir = temp_dir("docs-thirdpkg-py");
    let venv = scaffold_venv_pkg(
        &dir,
        ".venv",
        "thirdpkg",
        "def greet(name: str) -> str:\n    \"\"\"Greet.\"\"\"\n    return name\n",
    );

    let (err, text, sc) = server.call(
        "py_docs",
        json!({"symbol": "thirdpkg.greet", "python": venv.to_str().must(), "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["kind"], "function", "{sc}");
    assert_eq!(sc["docstring_source"], "source", "{sc}");
    let signature = sc["signatures"][0].as_str().must();
    assert!(signature.contains("greet"), "{signature}");
    assert!(signature.contains("name"), "{signature}");
    std::fs::remove_dir_all(&dir).must();
}

/// `py_module_members` with `python` pinned to a scaffolded venv enumerates a
/// third-party module's members over the wire.
#[test]
fn py_module_members_python_anchor_resolves_third_party_over_the_wire() {
    let mut server = Server::start(BIN, &[]);
    let dir = temp_dir("docs-thirdpkg-members");
    let venv = scaffold_venv_pkg(
        &dir,
        ".venv",
        "thirdpkg",
        "def greet(name: str) -> str:\n    \"\"\"Greet.\"\"\"\n    return name\n",
    );

    let (err, text, sc) = server.call(
        "py_module_members",
        json!({"module": "thirdpkg", "python": venv.to_str().must(), "format": "json"}),
    );
    assert!(!err, "{text}");
    assert_eq!(sc["resolved_name"], "thirdpkg", "{sc}");
    let members = sc["members"].as_array().must();
    let greet = members
        .iter()
        .find(|member| member["name"] == "greet")
        .unwrap_or_else(|| fail(format!("greet missing from members: {sc}")));
    assert_eq!(greet["kind"], "function");
    assert!(
        greet["signature"].as_str().must().contains("name"),
        "{}",
        greet["signature"]
    );
    std::fs::remove_dir_all(&dir).must();
}
