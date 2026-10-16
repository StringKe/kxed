use super::record::{insert_index, INDEX_SECTION};
use super::tests::{record, run};
use super::Phase;
use crate::support::evidence::Verdict;

const README: &str = "# 验收记录\n\n说明。\n\n## 状态词汇\n\n| 词 | 含义 |\n| --- | --- |\n| PASS | 已测通过 |\n\n## verify-all 运行\n\n| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [old](old.md) | `x` | y |\n\n## 收口与门禁\n\n| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [gate](gate.md) | `g` | z |\n";

#[test]
fn the_index_gets_one_row_at_the_top_of_the_verify_all_section_and_nothing_else_changes() {
    let run = run(vec![(
        Phase::Gate,
        vec![
            record("fmt", Verdict::Pass),
            record("test", Verdict::Unknown),
        ],
    )]);
    let updated = insert_index(README, &run).unwrap();
    let lines: Vec<&str> = updated.lines().collect();
    let separator = lines
        .iter()
        .position(|line| *line == INDEX_SECTION)
        .unwrap()
        + 3;
    assert_eq!(lines[separator], "| --- | --- | --- |");
    assert_eq!(lines[separator + 1], "| [2026-10-06 本机 01234567 verify-all](2026-10-06-01234567-verify-all.md) | `01234567` | verify-all 完整运行：PASS 1，FAIL 0，UNKNOWN 1，SKIP 0；未通过：gate test |");
    assert_eq!(lines[separator + 2], "| [old](old.md) | `x` | y |");
    assert_eq!(
        updated.replace(&format!("{}\n", lines[separator + 1]), ""),
        README
    );
    assert_eq!(
        insert_index(&updated, &run).unwrap(),
        updated,
        "a rerun does not add a second row"
    );
}

#[test]
fn an_index_without_a_verify_all_table_is_rejected_instead_of_filling_another_section() {
    let run = run(Vec::new());
    assert!(insert_index("# no table\n", &run).is_err());
    let other_sections = "## 收口与门禁\n\n| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n";
    assert!(insert_index(other_sections, &run).is_err());
    let empty_section = format!("{INDEX_SECTION}\n\n说明。\n\n{other_sections}");
    assert!(
        insert_index(&empty_section, &run).is_err(),
        "the table of a later section is not the verify-all table"
    );
}
