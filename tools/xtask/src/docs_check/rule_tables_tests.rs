use super::registry::{RULES, Rule};
use super::rule_tables::{check, modules, registered};
use std::collections::BTreeSet;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

fn set(list: &[&str]) -> BTreeSet<String> {
    names(list).into_iter().collect()
}

const TABLE: &str = "# 文档\n\n| 规则 | 源文件（`docs_check/` 下） |\n| --- | --- |\n| 链接与锚点 | `links.rs`、`slug.rs` |\n| 目录树 | `layout.rs` |\n";

#[test]
fn the_entry_shared_helpers_and_tests_are_not_rule_modules() {
    let files = names(&[
        "mod.rs",
        "markdown.rs",
        "tracked.rs",
        "tests.rs",
        "references_tests.rs",
        "links_tests.rs",
        "links.rs",
        "layout.rs",
    ]);
    assert_eq!(modules(&files), set(&["links.rs", "layout.rs"]));
}

#[test]
fn a_table_listing_every_rule_module_passes() {
    let modules = set(&["links.rs", "slug.rs", "layout.rs"]);
    assert_eq!(
        check("docs/maintainers/WRITING.md", "源文件", TABLE, &modules),
        Vec::<String>::new()
    );
}

#[test]
fn an_unlisted_module_and_a_stale_row_both_fail() {
    let modules = set(&["links.rs", "layout.rs", "command_names.rs"]);
    let failures = check("docs/maintainers/WRITING.md", "源文件", TABLE, &modules);
    assert_eq!(failures.len(), 2, "{failures:#?}");
    assert!(
        failures[0].starts_with("docs/maintainers/WRITING.md:5: ")
            && failures[0].contains("command_names.rs"),
        "{failures:#?}"
    );
    assert!(failures[1].contains("lists `slug.rs`"), "{failures:#?}");
}

#[test]
fn the_column_is_found_by_its_header_wherever_it_sits() {
    let source =
        "| 约定 | 规则模块 | 判定 |\n|---|---|---|\n| 链接 | `links.rs` | 引用的 `mod.rs` 不算 |\n";
    let failures = check("CONTRIBUTING.md", "规则模块", source, &set(&["links.rs"]));
    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn a_document_without_the_table_fails() {
    let modules = set(&["links.rs"]);
    let failures = check("CONTRIBUTING.md", "规则模块", "# 贡献\n\n正文\n", &modules);
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("has no table"), "{failures:#?}");
}

#[test]
fn the_printed_rule_list_must_cover_exactly_the_rule_modules() {
    let rules = [
        Rule {
            modules: &["links.rs", "slug.rs"],
            text: "links resolve",
        },
        Rule {
            modules: &["retired.rs"],
            text: "a rule whose module is gone",
        },
    ];
    let failures = registered(&rules, &set(&["links.rs", "slug.rs", "layout.rs"]));
    assert_eq!(failures.len(), 2, "{failures:#?}");
    assert!(
        failures[0].contains("layout.rs has no entry in RULES"),
        "{failures:#?}"
    );
    assert!(failures[1].contains("names `retired.rs`"), "{failures:#?}");
}

#[test]
fn every_printed_rule_names_a_module_and_a_judgement() {
    assert!(
        RULES
            .iter()
            .all(|rule| !rule.modules.is_empty() && !rule.text.is_empty())
    );
}
