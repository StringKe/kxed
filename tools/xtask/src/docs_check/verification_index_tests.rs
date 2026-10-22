use super::verification_counts::{check as counts_check, expected};
use super::verification_index::{
    long_rows, misplaced_consumer_runs, missing, stale, unindexed, INDEX, ROW_LIMIT,
};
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
    let matrix = format!("| 能力 | Redis | Valkey |\n| --- | --- | --- |\n| Task（`task-kv`） | [PASS](verification/{FIRST})（`aaaa1111`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/{SECOND}#结果) |\n\n| 能力 | 放置 | 证据 |\n| --- | --- | --- |\n| Fly 集群（`cargo xtask fly-cluster host`） | docker | [PASS](verification/{THIRD}#结果) |\n| 浏览器（`browser-regression` 的 `a save answered with 503`） | Chrome | [PASS](verification/{SECOND}) |\n");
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

/// 按后端分列的格子留在旧记录时，同一格要写出那次的 revision 并链到说明没重跑的已知问题行。
#[test]
fn a_per_backend_cell_behind_a_newer_run_links_it_or_states_its_revision() {
    let matrix = format!("| 能力 | 故障 | PostgreSQL | MySQL |\n| --- | --- | --- | --- |\n| Task（`task-kv`） | 冻结 | [PASS](verification/{SECOND}) | [PASS](verification/{FIRST}) |\n| Task（`task-kv`） | 黑洞 | 不适用 | [PASS](verification/{FIRST})（`aaaa1111`） |\n");
    let failure = |line: usize| {
        format!("docs/FAULT-MATRIX.md:{line}: the MySQL cell links `verification/{FIRST}` for `task-kv`, but docs/verification/{SECOND} is newer and passes `task-kv`; link it if it ran on MySQL, otherwise write the linked run's revision in backticks and link the docs/KNOWN-ISSUES.md row that says why MySQL was not rerun")
    };
    assert_eq!(stale(&matrix, &index(), &texts()), [failure(3), failure(4)]);
}

/// 首列写 LEAK 的复跑只重跑个别用例，不算更新的一次步骤运行。
#[test]
fn a_leak_rerun_of_single_cases_is_not_a_newer_run_of_the_step() {
    let mut records = texts();
    records.insert(
        THIRD.to_owned(),
        "| 步骤 | 结论 |\n| --- | --- |\n| 待复跑 LEAK：`task-kv` 的两条 | PASS |\n".to_owned(),
    );
    let matrix = format!(
        "| 能力 | Redis |\n| --- | --- |\n| Task（`task-kv`） | [PASS](verification/{SECOND}) |\n"
    );
    assert_eq!(stale(&matrix, &index(), &records), Vec::<String>::new());
}

#[test]
fn an_index_row_over_the_limit_is_reported_and_one_at_the_limit_passes() {
    let at = "字".repeat(ROW_LIMIT - 9);
    let over = "字".repeat(ROW_LIMIT - 8);
    let target = "x".repeat(900);
    let index = format!("| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [甲]({FIRST}) | `aaaa1111` | {at} |\n| [乙]({SECOND}#{target}) | `bbbb2222` | {over} |\n");
    assert_eq!(
        long_rows(&index),
        [format!("{INDEX}:4: an index row of {} characters; keep rows within {ROW_LIMIT} to the revision, the topic and the PASS, FAIL and UNKNOWN counts, and leave the detail to the record", ROW_LIMIT + 1)]
    );
}

#[test]
fn readme_consumer_runs_belong_to_their_own_section() {
    let consumer = "2026-10-22-aaaa1111-verify-all-readme-consumer.md";
    let index = format!("## verify-all 运行\n\n| 记录 | 范围 |\n| --- | --- |\n| [完整]({FIRST}) | gate |\n| [局部]({consumer}) | readme-consumer |\n\n## readme-consumer 局部运行\n\n| 记录 | 范围 |\n| --- | --- |\n| [局部]({consumer}) | readme-consumer |\n");
    assert_eq!(
        misplaced_consumer_runs(&index),
        [format!("{INDEX}:6: lists the readme-consumer run `{consumer}` under `verify-all 运行`; move it to the section whose title names readme-consumer")]
    );
}

fn counted_index(section: &str, cell: &str) -> String {
    format!("## {section}\n\n| 日期 | 代码身份 | 结果计数 |\n| --- | --- | --- |\n| [甲]({FIRST}) | `aaaa1111` | {cell} |\n")
}

fn counted_records(record: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(FIRST.to_owned(), record.to_owned())])
}

#[test]
fn the_count_cell_equals_the_statuses_counted_in_the_record() {
    let record = "## gate\n\n| 步骤 | 结论 |\n| --- | --- |\n| fmt | PASS |\n| test | FAIL -> PASS：首跑 |\n| a | UNKNOWN |\n| b | UNKNOWN -> PASS |\n| c | SKIP |\n| d | **FAIL** |\n";
    assert_eq!(expected(record), "PASS 3，FAIL 1，UNKNOWN 1");
    let records = counted_records(record);
    assert!(counts_check(
        &counted_index("收口", "PASS 3，FAIL 1，UNKNOWN 1"),
        &records
    )
    .is_empty());
    let found = counts_check(
        &counted_index("收口", "PASS 4，FAIL 1，UNKNOWN 1"),
        &records,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("write exactly `PASS 3，FAIL 1，UNKNOWN 1`, counted from the status in the second column of the tables in that record"), "{found:?}");
    let prose = counts_check(&counted_index("收口", "gate 全部 PASS"), &records);
    assert_eq!(prose.len(), 1, "{prose:?}");
}

#[test]
fn only_runs_with_a_gate_or_release_stage_belong_under_verify_all() {
    let staged = "## release\n\n| 步骤 | 结论 |\n| --- | --- |\n| a | PASS |\n";
    let unstaged = "## deploy\n\n| 步骤 | 结论 |\n| --- | --- |\n| a | PASS |\n";
    let cell = "PASS 1，FAIL 0，UNKNOWN 0";
    let index = counted_index("verify-all 运行", cell);
    assert!(counts_check(&index, &counted_records(staged)).is_empty());
    let found = counts_check(&index, &counted_records(unstaged));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("has no gate or release stage"),
        "{found:?}"
    );
    assert!(counts_check(
        &counted_index("其他 verify-all 局部运行", cell),
        &counted_records(unstaged)
    )
    .is_empty());
}
