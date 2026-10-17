use super::verification_index::{missing, stale, unindexed, INDEX};
use std::collections::{BTreeMap, BTreeSet};

const FIRST: &str = "2026-10-16-aaaa1111-naming-h.md";
const SECOND: &str = "2026-10-17-bbbb2222-naming-i.md";

fn records() -> BTreeSet<String> {
    BTreeSet::from([FIRST.to_owned(), SECOND.to_owned()])
}

#[test]
fn every_record_is_linked_from_the_index() {
    let index = format!("# 验收记录\n\n| 日期 | 代码身份 |\n| --- | --- |\n| [第 h 批]({FIRST}#结果) | `aaaa1111` |\n| [第 i 批](./{SECOND}) | `bbbb2222` |\n");
    assert_eq!(unindexed(&index, &records()), Vec::<String>::new());
}

#[test]
fn a_record_missing_from_the_index_is_reported() {
    let index = format!(
        "# 验收记录\n\n- [第 h 批]({FIRST})\n- 第 i 批见 `{SECOND}`\n- [规范](../BENCH.md)\n"
    );
    assert_eq!(
        unindexed(&index, &records()),
        [format!("{INDEX}: docs/verification/{SECOND} is not linked from the index; add a row for it under the section of its kind")]
    );
}

#[test]
fn the_fault_matrix_links_only_existing_records() {
    let matrix = format!("# 故障矩阵\n\n| 能力 | N=1 |\n| --- | --- |\n| Task | [PASS](verification/{SECOND}#%E7%BB%93%E6%9E%9C) |\n| Fly 集群 | [PASS](verification/2026-10-15-cccc3333-naming-g.md#结果) |\n| Cache | [UNKNOWN](KNOWN-ISSUES.md#first-backend-rounds) |\n");
    assert_eq!(
        missing(&matrix, &records()),
        ["docs/FAULT-MATRIX.md:6: links `verification/2026-10-15-cccc3333-naming-g.md`, which is not a record under docs/verification"]
    );
}

const THIRD: &str = "2026-10-17-cccc0000-naming-j.md";

/// 三份记录：第 j 批与第 i 批同一天，索引里第 j 批排在上面，所以更新。
fn texts() -> BTreeMap<String, String> {
    BTreeMap::from([
        (FIRST.to_owned(), "| 步骤 | 结论 |\n| --- | --- |\n| `cargo xtask fly-cluster` | PASS |\n".to_owned()),
        (SECOND.to_owned(), "| 步骤 | 结论 |\n| --- | --- |\n| `cargo xtask fly-cluster` | PASS：host 段 |\n| `--only task-kv` | PASS |\n| browser-regression | PASS |\n".to_owned()),
        (THIRD.to_owned(), "| 步骤 | 结论 |\n| --- | --- |\n| `cargo xtask fly-cluster` | PASS |\n| browser-regression 首跑 | FAIL -> PASS |\n| 汇总 | `task-kv` PASS |\n".to_owned()),
    ])
}

fn index() -> String {
    format!("| 记录 |\n| --- |\n| [j]({THIRD}) |\n| [i]({SECOND}) |\n| [h]({FIRST}) |\n")
}

#[test]
fn evidence_cells_that_link_the_newest_passing_record_pass() {
    let matrix = format!("| 能力 | Redis |\n| --- | --- |\n| Task（`task-kv`） | [PASS](verification/{FIRST}) |\n\n| 能力 | 放置 | 证据 |\n| --- | --- | --- |\n| Fly 集群（`cargo xtask fly-cluster host`） | docker | [PASS](verification/{THIRD}#结果) |\n| 浏览器（`browser-regression` 的 `a save answered with 503`） | Chrome | [PASS](verification/{SECOND}) |\n");
    assert_eq!(stale(&matrix, &index(), &texts()), Vec::<String>::new());
}

#[test]
fn an_evidence_cell_behind_a_newer_passing_record_fails() {
    let matrix = format!("| 能力 | 放置 | 证据 |\n| --- | --- | --- |\n| Fly 集群（`cargo xtask fly-cluster host`） | docker | [PASS](verification/{SECOND}#结果) |\n| Fly 集群（`fly-cluster partition`） | docker | [PASS](verification/{FIRST}) |\n");
    assert_eq!(
        stale(&matrix, &index(), &texts()),
        [
            format!("docs/FAULT-MATRIX.md:3: links `verification/{SECOND}` for `fly-cluster`, but docs/verification/{THIRD} is newer and passes `fly-cluster`; link the newest record"),
            format!("docs/FAULT-MATRIX.md:4: links `verification/{FIRST}` for `fly-cluster`, but docs/verification/{THIRD} is newer and passes `fly-cluster`; link the newest record"),
        ]
    );
}
