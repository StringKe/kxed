use super::section_refs::check;

#[test]
fn a_section_number_after_a_link_without_an_anchor_fails() {
    let source = "见 [`SPEC.md`](SPEC.md) 第 13 节。\n\n见 [`PLUGIN.md`](../PLUGIN.md)，第 1 节五分钟能跑通。\n\nsee [`PLUGIN.md`](../../PLUGIN.md) section 6.\n\n| 主题 | 位置 |\n|---|---|\n| 转发 | [`LIVECELL.md`](LIVECELL.md) 第 8.2 节 |\n";
    assert_eq!(
        check("docs/X.md", source),
        [
            "docs/X.md:1: the reference to section 13 links SPEC.md without its heading anchor; write [.. 第 13 节](SPEC.md#<anchor>)",
            "docs/X.md:3: the reference to section 1 links ../PLUGIN.md without its heading anchor; write [.. 第 1 节](../PLUGIN.md#<anchor>)",
            "docs/X.md:5: the reference to section 6 links ../../PLUGIN.md without its heading anchor; write [.. 第 6 节](../../PLUGIN.md#<anchor>)",
            "docs/X.md:9: the reference to section 8.2 links LIVECELL.md without its heading anchor; write [.. 第 8.2 节](LIVECELL.md#<anchor>)",
        ]
    );
}

#[test]
fn anchored_links_other_targets_and_plain_numbers_pass() {
    let source = "见 [`SPEC.md` 第 13 节](SPEC.md#13-生命周期) 与 [SPEC](SPEC.md) 的生命周期。\n\n[外部](https://example.com/a.md) 第 2 节，[本节](#x) 第 3 节，[图](a.png) 第 4 节，[`DESIGN.md`](DESIGN.md) 第一节，[SPEC](SPEC.md) 第 5 步。\n\n```text\n[`SPEC.md`](SPEC.md) 第 7 节\n```\n";
    assert!(check("docs/X.md", source).is_empty());
}
