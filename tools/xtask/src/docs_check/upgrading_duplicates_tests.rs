use super::removed_names::Matcher;
use super::upgrading_duplicates::check;

const NAMES: &[(&str, &str)] = &[
    ("quorum_required", "quorum_size"),
    ("SwitchMode", "LivecellSwitchMode"),
];

fn found(source: &str) -> Vec<String> {
    check(source, &Matcher::new(NAMES).unwrap())
}

#[test]
fn a_migration_row_appended_twice_is_reported() {
    let source = "## stat-names\n\n引入提交：Unreleased\n\n| 改动 | 迁移 |\n|---|---|\n| `quorum_required` 改为 `quorum_size` | 改字段访问 |\n| `stat` 的输出格式不变 | 不需要改 |\n| `PlacementMetricsSnapshot::quorum_required` 改名 `quorum_size` | 改字段访问 |\n";
    assert_eq!(
        found(source),
        ["docs/UPGRADING.md:9: section `stat-names` repeats the migration of `quorum_required` from line 7 with the same 迁移 cell; keep one row"]
    );
}

#[test]
fn the_same_name_with_a_different_migration_is_a_separate_change() {
    let source = "## stat-names\n\n| 改动 | 迁移 |\n|---|---|\n| `/stat` 的 `quorum_required` 改为 `quorum_size` | 读这个键的脚本改用新键 |\n| `PlacementMetricsSnapshot` 的 `quorum_required` 改为 `quorum_size` | 改字段访问 |\n";
    assert_eq!(found(source), Vec::<String>::new());
}

#[test]
fn other_sections_and_tables_without_a_migration_column_are_not_compared() {
    let source = "## first\n\n| 改动 | 迁移 |\n|---|---|\n| `SwitchMode` 改名 | 改类型名 |\n\n## second\n\n| 改动 | 迁移 |\n|---|---|\n| `SwitchMode` 改名 | 改类型名 |\n\n| 改动 | 说明 |\n|---|---|\n| `SwitchMode` 改名 | 改类型名 |\n| `SwitchMode` 改名 | 改类型名 |\n";
    assert_eq!(found(source), Vec::<String>::new());
}

#[test]
fn tables_under_subheadings_belong_to_their_section() {
    let source = "## livecell-switch-mode\n\n| 改动 | 迁移 |\n|---|---|\n| `SwitchMode` 改名 | 改类型名 |\n\n### 宏\n\n| 宏 | 改动 | 迁移 |\n|---|---|---|\n| `#[switch]` | `SwitchMode` 改名 | 改类型名 |\n";
    let failures = found(source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with(
        "docs/UPGRADING.md:11: section `livecell-switch-mode` repeats the migration of `SwitchMode` from line 5"
    ));
}
