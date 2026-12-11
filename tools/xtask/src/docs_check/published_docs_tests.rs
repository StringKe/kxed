use super::published_docs::{
    ascii_diagrams, borrowed_names, collect_pages, is_example_readme, is_published_doc,
};
use super::Tracked;

const DOCUMENT: &str = "docs/guide/01-start.md";

#[test]
fn a_framework_name_fails_at_its_line_in_any_case() {
    let failures = borrowed_names(DOCUMENT, "# 起步\n\n写法类似 laravel 的路由。\n");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/guide/01-start.md:3:"),
        "{failures:?}"
    );
    assert!(failures[0].contains("Laravel"), "{failures:?}");
}

#[test]
fn multi_word_and_punctuated_names_fail() {
    for line in [
        "对照 Ant Design 的间距",
        "像 Flux UI 一样",
        "同 socket.io 的房间",
        "类似 vue-element-admin。",
    ] {
        assert_eq!(borrowed_names(DOCUMENT, line).len(), 1, "{line}");
    }
}

#[test]
fn horizon_fails_only_as_a_proper_noun() {
    assert_eq!(borrowed_names(DOCUMENT, "类似 Horizon 的面板").len(), 1);
    assert!(borrowed_names(DOCUMENT, "`tasks.scheduled.horizon` 是调度 horizon").is_empty());
}

#[test]
fn ordinary_words_containing_a_name_pass() {
    let source =
        "horizontal 排布，HTML element，spring 配置，guardrails，Elements UI，Phoenixes。\n";
    assert!(borrowed_names(DOCUMENT, source).is_empty());
}

#[test]
fn a_connector_line_in_a_plain_block_fails_at_its_file_line() {
    let source = "# 流程\n\n```\nclient\n  |\n  v\nserver\n```\n";
    let failures = ascii_diagrams(DOCUMENT, source);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/guide/01-start.md:5:"),
        "{failures:?}"
    );
}

#[test]
fn box_edges_and_arrows_in_a_text_block_fail() {
    let source = "```text\n+-----+\n| a   |+-> b\n+-----+\n```\n";
    assert_eq!(ascii_diagrams(DOCUMENT, source).len(), 3);
}

#[test]
fn trees_shell_output_and_mermaid_pass() {
    let tree = "```\nsrc/\n├── main.rs\n└── lib.rs\n```\n";
    assert!(ascii_diagrams(DOCUMENT, tree).is_empty());
    let shell = "```console\n  |\n  v\n+---+\n```\n";
    assert!(ascii_diagrams(DOCUMENT, shell).is_empty());
    let mermaid = "```mermaid\nflowchart TD\n  a[\"A\"] --> b[\"B\"]\n```\n";
    assert!(ascii_diagrams(DOCUMENT, mermaid).is_empty());
}

#[test]
fn ascii_tree_branches_in_a_plain_block_fail() {
    let source = "```\nsrc\n|-- main.rs\n`-- lib.rs\n+-- util.rs\n```\n";
    let failures = ascii_diagrams(DOCUMENT, source);
    assert_eq!(failures.len(), 3, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/guide/01-start.md:3:"),
        "{failures:?}"
    );
}

#[test]
fn a_chain_of_arrows_on_one_line_fails() {
    let source = "```text\na -> b -> c\nx <- y <- z\nm <- n -> o\n```\n";
    assert_eq!(ascii_diagrams(DOCUMENT, source).len(), 3);
}

#[test]
fn a_single_arrow_or_one_double_arrow_passes() {
    let source = "```\na -> b\nc <- d\ne <-> f\n```\n";
    assert!(ascii_diagrams(DOCUMENT, source).is_empty());
}

#[test]
fn branches_and_arrow_chains_in_console_and_code_blocks_pass() {
    let console = "```console\n|-- main.rs\na -> b -> c\n```\n";
    assert!(ascii_diagrams(DOCUMENT, console).is_empty());
    let rust = "```rust\nlet f: fn() -> u8 = || -> u8 { 1 };\n```\n";
    assert!(ascii_diagrams(DOCUMENT, rust).is_empty());
}

#[test]
fn only_direct_example_readmes_are_published_pages() {
    assert!(is_example_readme("examples/hello/README.md"));
    assert!(!is_example_readme("examples/README.md"));
    assert!(!is_example_readme("examples/hello/docs/README.md"));
    assert!(!is_example_readme("plugins/auth/README.md"));
}

#[test]
fn published_doc_discovery_does_not_depend_on_site_nav() {
    let tracked = Tracked::new([
        "README.md".to_owned(),
        "SECURITY.md".to_owned(),
        "CHANGELOG.md".to_owned(),
        "CLAUDE.md".to_owned(),
        ".claude/skills/add-plugin/SKILL.md".to_owned(),
        "docs/GUIDE.md".to_owned(),
        "docs/guide/01-start.md".to_owned(),
        "docs/guide/01-start.rs".to_owned(),
        "crates/kxed/README.md".to_owned(),
        "crates/plugins/docs/AUTH.md".to_owned(),
        "crates/livecell/assets/vendor/README.md".to_owned(),
        "crates/plugins/tests/ip/data/README.md".to_owned(),
        "deploy/k8s/README.md".to_owned(),
        "desktop/README.md".to_owned(),
        "packages/game-framework-core/README.md".to_owned(),
        "examples/README.md".to_owned(),
        "examples/hello/README.md".to_owned(),
        "examples/hello/docs/README.md".to_owned(),
        "third_party/foo/README.md".to_owned(),
    ]);
    assert_eq!(
        collect_pages(&tracked),
        [
            "README.md",
            "SECURITY.md",
            "crates/kxed/README.md",
            "crates/plugins/docs/AUTH.md",
            "deploy/k8s/README.md",
            "desktop/README.md",
            "docs/GUIDE.md",
            "docs/guide/01-start.md",
            "examples/README.md",
            "examples/hello/README.md",
            "packages/game-framework-core/README.md",
        ]
    );
    assert!(!is_published_doc("CHANGELOG.md"));
    assert!(!is_published_doc("docs/guide/01-start.rs"));
    assert!(!is_published_doc(
        "crates/plugins/assets/openapi/vendor/README.md"
    ));
}
