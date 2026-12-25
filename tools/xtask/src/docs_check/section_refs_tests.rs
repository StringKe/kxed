use super::section_refs::{Sections, check};

const SPEC: &str =
    "# SPEC\n\n## 1. 产品定义\n\n### 1.1 能力边界\n\n## 7. Task\n\n### 7.10 载荷编码\n";
const BENCH: &str = "# BENCH\n\n### 3.5 Resident 多进程门禁\n";

fn run(document: &str, source: &str) -> Vec<String> {
    let mut sections = Sections::preloaded(&[
        ("docs/reference/SPEC.md", SPEC),
        ("benchmark/docs/BENCH.md", BENCH),
        ("crates/core/docs/PLUGIN.md", "## 1. 五分钟\n"),
    ]);
    check(document, source, &mut sections).unwrap()
}

#[test]
fn a_section_number_after_a_link_without_an_anchor_fails() {
    let source = "见 [`SPEC.md`](SPEC.md) 第 13 节。\n\n见 [`PLUGIN.md`](../PLUGIN.md)，第 1 节五分钟能跑通。\n\nsee [`PLUGIN.md`](../../PLUGIN.md) section 6.\n\n| 主题 | 位置 |\n|---|---|\n| 转发 | [`LIVECELL.md`](LIVECELL.md) 第 8.2 节 |\n\nsee [`PLUGIN.md`](../../PLUGIN.md); its section 1 gets a Plugin running.\n\n见 [`SPEC.md`](SPEC.md)；第 2 节。\n";
    assert_eq!(
        run("docs/X.md", source),
        [
            "docs/X.md:1: the reference to section 13 links SPEC.md without its heading anchor; write [.. 第 13 节](SPEC.md#<anchor>)",
            "docs/X.md:3: the reference to section 1 links ../PLUGIN.md without its heading anchor; write [.. 第 1 节](../PLUGIN.md#<anchor>)",
            "docs/X.md:5: the reference to section 6 links ../../PLUGIN.md without its heading anchor; write [.. 第 6 节](../../PLUGIN.md#<anchor>)",
            "docs/X.md:9: the reference to section 8.2 links LIVECELL.md without its heading anchor; write [.. 第 8.2 节](LIVECELL.md#<anchor>)",
            "docs/X.md:11: the reference to section 1 links ../../PLUGIN.md without its heading anchor; write [.. 第 1 节](../../PLUGIN.md#<anchor>)",
            "docs/X.md:13: the reference to section 2 links SPEC.md without its heading anchor; write [.. 第 2 节](SPEC.md#<anchor>)",
        ]
    );
}

#[test]
fn anchored_links_other_targets_and_plain_numbers_pass() {
    let source = "见 [`SPEC.md` 第 13 节](SPEC.md#13-生命周期) 与 [SPEC](SPEC.md) 的生命周期。\n\n[外部](https://example.com/a.md) 第 2 节，[本节](#x) 第 3 节，[图](a.png) 第 4 节，[`DESIGN.md`](DESIGN.md) 第一节，[SPEC](SPEC.md) 第 5 步。\n\n```text\n[`SPEC.md`](SPEC.md) 第 7 节\n```\n";
    assert!(run("docs/X.md", source).is_empty());
}

#[test]
fn a_plain_reference_to_an_existing_section_passes() {
    let source = "见 SPEC 第 1.1 节与 `benchmark/docs/BENCH.md` 第 3.5 节，`SPEC.md` 的第 7.10 节。\n\nSee SPEC section 7.10.\n\n本文第 9 节，API 第 3 节，UNKNOWN 第 4 节。\n\n```text\nSPEC 第 99 节\n```\n";
    assert!(run("docs/guide/X.md", source).is_empty());
    assert!(
        run(
            ".claude/rules/x.md",
            "见 `benchmark/docs/BENCH.md` 第 3.5 节。\n"
        )
        .is_empty()
    );
}

#[test]
fn a_short_name_resolves_to_the_unique_module_document() {
    let source = "见 PLUGIN 第 1 节与 BENCH 第 3.5 节。\n\n见 PLUGIN 第 9 节。\n";
    assert_eq!(
        run("crates/kxed/src/lib.md", source),
        [
            "crates/kxed/src/lib.md:3: PLUGIN 第 9 节 refers to crates/core/docs/PLUGIN.md, which has no heading numbered 9; fix the number or link the heading anchor"
        ]
    );
}

#[test]
fn a_short_name_shared_by_two_module_documents_is_not_guessed() {
    let mut sections =
        Sections::preloaded(&[("a/docs/X.md", "## 1. a\n"), ("b/docs/X.md", "## 1. b\n")]);
    assert!(
        check("docs/Y.md", "见 X 第 7 节。\n", &mut sections)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_plain_reference_to_a_missing_section_fails() {
    let source = "见 SPEC 第 7.1 节。\n\n| 门禁 | 位置 |\n|---|---|\n| 多进程 | `benchmark/docs/BENCH.md` 第 3.10 节 |\n\nSee SPEC section 2.\n";
    assert_eq!(
        run("CONTRIBUTING.md", source),
        [
            "CONTRIBUTING.md:1: SPEC 第 7.1 节 refers to docs/reference/SPEC.md, which has no heading numbered 7.1; fix the number or link the heading anchor",
            "CONTRIBUTING.md:5: benchmark/docs/BENCH.md 第 3.10 节 refers to benchmark/docs/BENCH.md, which has no heading numbered 3.10; fix the number or link the heading anchor",
            "CONTRIBUTING.md:7: SPEC 第 2 节 refers to docs/reference/SPEC.md, which has no heading numbered 2; fix the number or link the heading anchor",
        ]
    );
}
