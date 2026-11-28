use super::snippets::{check, documents, included};
use super::Tracked;
use std::collections::BTreeSet;

const DOCUMENT: &str = "plugins/demo/README.md";

fn wired() -> BTreeSet<String> {
    BTreeSet::from([DOCUMENT.to_owned()])
}

#[test]
fn compiled_blocks_pass_only_in_a_document_that_a_lib_rs_includes() {
    let source = "# demo\n\n```rust\nfn main() {}\n```\n\n```rust,no_run\nfn main() {}\n```\n";
    assert!(check(DOCUMENT, source, &wired()).is_empty());
    let failures = check(DOCUMENT, source, &BTreeSet::new());
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("plugins/demo/README.md:3:"),
        "{failures:?}"
    );
}

#[test]
fn an_ignored_block_needs_a_reason_on_the_line_above_its_fence() {
    let reasoned = "text\n\n<!-- 不编译：引用上文定义的 MailPlugin -->\n```rust,ignore\nimpl Plugin for MailPlugin {}\n```\n";
    assert!(check(DOCUMENT, reasoned, &BTreeSet::new()).is_empty());
    let bare = "text\n\n```rust,ignore\nx\n```\n";
    let failures = check(DOCUMENT, bare, &BTreeSet::new());
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("plugins/demo/README.md:3:"),
        "{failures:?}"
    );
    let empty = "<!-- 不编译： -->\n```ignore\nx\n```\n";
    assert_eq!(check(DOCUMENT, empty, &BTreeSet::new()).len(), 1);
    let separated = "<!-- 不编译：片段 -->\n\n```rust,ignore\nx\n```\n";
    assert_eq!(check(DOCUMENT, separated, &BTreeSet::new()).len(), 1);
}

#[test]
fn unlabeled_fences_and_unknown_attributes_fail_while_other_languages_pass() {
    let unlabeled = "```\nlet x = 1;\n```\n";
    assert_eq!(check(DOCUMENT, unlabeled, &wired()).len(), 1);
    let unknown = "```rust,ignore(片段)\nx\n```\n";
    let failures = check(DOCUMENT, unknown, &wired());
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("unknown rustdoc attribute")),
        "{failures:?}"
    );
    let error_code = "```rust,compile_fail,E0061\nfn main() {}\n```\n";
    assert!(check(DOCUMENT, error_code, &wired()).is_empty());
    let not_a_code = "```rust,compile_fail,E61\nfn main() {}\n```\n";
    assert_eq!(check(DOCUMENT, not_a_code, &wired()).len(), 1);
    let others = "```toml\n[package]\n```\n\n```text\nplain\n```\n\n    indented prose\n";
    assert!(check(DOCUMENT, others, &BTreeSet::new()).is_empty());
}

#[test]
fn a_demo_marker_is_not_an_unknown_attribute_but_an_ignored_demo_still_needs_its_reason() {
    let reasoned = "<!-- 不编译：摘自 examples/site/src/demos/a.rs -->\n```rust,ignore demo=sdui/buttons\nx\n```\n";
    assert!(check(DOCUMENT, reasoned, &BTreeSet::new()).is_empty());
    let compiled = "```rust demo=sdui/buttons\nfn main() {}\n```\n";
    assert!(check(DOCUMENT, compiled, &wired()).is_empty());
    let bare = "```rust,ignore demo=sdui/buttons\nx\n```\n";
    assert_eq!(check(DOCUMENT, bare, &BTreeSet::new()).len(), 1);
    let empty_name = "```rust demo=\nfn main() {}\n```\n";
    assert_eq!(check(DOCUMENT, empty_name, &wired()).len(), 1);
}

#[test]
fn doc_includes_resolve_relative_to_the_lib_rs_and_skip_comments() {
    let sources = [
        ("crates/kxed/src/lib.rs".to_owned(), "#[cfg(doctest)]\n#[doc = include_str!(\"../../../docs/PLUGIN.md\")]\nmod plugin_guide {}\n// #[doc = include_str!(\"../NOTES.md\")]\n".to_owned()),
        ("capabilities/resident/src/lib.rs".to_owned(), "#![doc = include_str!(\"../README.md\")]\nconst A: &str = include_str!(\"../data.md\");\n".to_owned()),
    ];
    assert_eq!(
        included(&sources),
        BTreeSet::from([
            "capabilities/resident/README.md".to_owned(),
            "docs/PLUGIN.md".to_owned()
        ])
    );
}

#[test]
fn the_scope_is_every_contract_in_docs_and_markdown_next_to_a_cargo_manifest() {
    let tracked = Tracked::new(
        [
            "docs/PLUGIN.md",
            "docs/SPEC.md",
            "docs/LIVECELL-COMPONENT.md",
            "docs/guide/01-start.md",
            "docs/layout.txt",
            "plugins/README.md",
            "plugins/cache/Cargo.toml",
            "plugins/cache/README.md",
            "capabilities/task/Cargo.toml",
            "capabilities/task/docs/STORAGE.md",
            "plugins/livecell/sdui/Cargo.toml",
            "plugins/livecell/sdui/README.md",
            "plugins/livecell/sdui/assets/vendor/README.md",
            "plugins/livecell/sdui/docs/SDUI.md",
            "plugins/livecell/fly/Cargo.toml",
            "plugins/livecell/fly/docs/FLY-GUIDE.md",
            "plugins/docs/notes.md",
            "examples/hello/Cargo.toml",
            "examples/hello/README.md",
        ]
        .map(str::to_owned),
    );
    let mut scope = documents(&tracked);
    scope.sort();
    assert_eq!(
        scope,
        [
            "capabilities/task/docs/STORAGE.md",
            "docs/LIVECELL-COMPONENT.md",
            "docs/PLUGIN.md",
            "docs/SPEC.md",
            "examples/hello/README.md",
            "plugins/cache/README.md",
            "plugins/livecell/sdui/README.md",
            "plugins/livecell/sdui/docs/SDUI.md"
        ]
    );
}
