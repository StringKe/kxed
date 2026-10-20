use super::fault_matrix::{check, row_anchors, Evidence};
use super::Tracked;
use std::collections::BTreeSet;

const KNOWN_ISSUES: &str = "| 项目 | 状态 |\n|---|---|\n| <a id=\"tidb-clock\"></a>TiDB 时钟跳变 | UNKNOWN |\n\n### 缺少验证证据\n";
const CASE_FILE: &str = "capabilities/task/tests/storage_sql/clock.rs";
const EDITED_FILE: &str = "capabilities/task/tests/storage_sql/edited.rs";

fn tracked() -> Tracked {
    Tracked::new([
        "docs/verification/2026-10-14-aaaa1111-r50.md".to_owned(),
        "docs/verification/README.md".to_owned(),
        CASE_FILE.to_owned(),
        EDITED_FILE.to_owned(),
    ])
}

/// `EDITED_FILE` 在 `bbbb2222` 之后有提交改动；`eeee5555` 不是提交。
fn found_in_row(label: &str, cells: &str) -> Vec<String> {
    let matrix = format!("| 故障 | 做法 |\n| --- | --- |\n| 停机 | `docker stop` |\n\n| 能力 | 故障 | PostgreSQL | TiDB |\n| --- | --- | --- | --- |\n| {label} | 时钟跳变 | {cells} |\n");
    let records = |path: &str| {
        (path == "docs/verification/2026-10-14-aaaa1111-r50.md")
            .then(|| "代码身份 `bbbb2222`，轮次运行在 `cccc3333` 上，`eeee5555` 不可达".to_owned())
    };
    let changed = |revision: &str, paths: &[String]| -> Result<Vec<String>, String> {
        match revision {
            "eeee5555" => Err("fatal: bad revision 'eeee5555'".to_owned()),
            "bbbb2222" => Ok(paths
                .iter()
                .filter(|path| *path == EDITED_FILE)
                .cloned()
                .collect()),
            _ => Ok(Vec::new()),
        }
    };
    let cases = |name: &str| -> Result<Vec<String>, String> {
        Ok(match name {
            "a_jump_keeps_the_lease" => vec![EDITED_FILE.to_owned()],
            "a_jump_is_rejected" => vec![CASE_FILE.to_owned()],
            _ => Vec::new(),
        })
    };
    let evidence = Evidence {
        records: &records,
        changed: &changed,
        cases: &cases,
    };
    check(&matrix, &tracked(), &row_anchors(KNOWN_ISSUES), &evidence)
}

fn found(cells: &str) -> Vec<String> {
    found_in_row("Task", cells)
}

#[test]
fn row_anchors_come_from_ids_inside_table_cells() {
    assert_eq!(
        row_anchors(KNOWN_ISSUES),
        BTreeSet::from(["tidb-clock".to_owned()])
    );
}

#[test]
fn linked_pass_linked_unknown_and_not_applicable_are_accepted() {
    let cells = "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`bbbb2222`，gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#tidb-clock)";
    assert_eq!(found(cells), Vec::<String>::new());
    assert_eq!(found("不适用 | 不适用"), Vec::<String>::new());
}

/// 记录的文件名不能代替运行的 revision：同一份记录里的场景可能跑在别的提交上。
#[test]
fn a_pass_must_name_the_revision_it_ran_on() {
    for pass in [
        "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)",
        "[PASS](verification/2026-10-14-aaaa1111-r50.md)（gate 的 test 步，`cache` 轮次）",
    ] {
        let failures = found(&format!("{pass} | 不适用"));
        assert_eq!(failures.len(), 1, "{pass}: {failures:?}");
        assert!(
            failures[0].contains("must name the revision its run used"),
            "{failures:?}"
        );
    }
}

/// 括号里的 revision 必须出现在所链记录里，否则读者点进记录找不到它。
#[test]
fn a_pass_revision_must_appear_in_the_linked_record() {
    let failures =
        found("[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`dddd4444`） | 不适用");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("`dddd4444`, which"), "{failures:?}");
    let both = "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`bbbb2222`，轮次在 `cccc3333`） | 不适用";
    assert_eq!(found(both), Vec::<String>::new());
}

#[test]
fn a_pass_without_an_existing_record_is_reported() {
    for pass in [
        "PASS",
        "[PASS](verification/2026-10-01-missing.md)",
        "[PASS](verification/README.md)",
        "[PASS](BENCH.md)",
    ] {
        let failures = found(&format!("{pass} | 不适用"));
        assert_eq!(failures.len(), 1, "{pass}: {failures:?}");
        assert!(
            failures[0].starts_with("docs/FAULT-MATRIX.md:7: a PASS cell"),
            "{failures:?}"
        );
    }
}

#[test]
fn an_unknown_must_link_a_row_anchor_not_a_section() {
    for unknown in [
        "UNKNOWN",
        "[UNKNOWN](KNOWN-ISSUES.md#缺少验证证据)",
        "[UNKNOWN](KNOWN-ISSUES.md#missing-row)",
    ] {
        let failures = found(&format!("不适用 | {unknown}"));
        assert_eq!(failures.len(), 1, "{unknown}: {failures:?}");
        assert!(
            failures[0].contains("an UNKNOWN cell must link a row anchor"),
            "{failures:?}"
        );
    }
}

const PASS_AT_B: &str = "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`bbbb2222`）";

#[test]
fn a_pass_whose_named_case_file_is_unchanged_since_its_revision_is_accepted() {
    let label = format!("Task（`{CASE_FILE}`）");
    assert_eq!(
        found_in_row(&label, &format!("{PASS_AT_B} | 不适用")),
        Vec::<String>::new()
    );
    let rounds = "Task（`task-sql` 的 `paused_` 与 `a_jump_is_rejected`）";
    assert_eq!(
        found_in_row(rounds, &format!("{PASS_AT_B} | 不适用")),
        Vec::<String>::new()
    );
}

/// 改名或删掉的用例、只写文件名的用例文件都核对不了改动，PASS 格不能因此跳过核对。
#[test]
fn a_pass_naming_a_case_or_file_that_cannot_be_found_is_reported() {
    for (label, expected) in [
        (
            "Task（`a_jump_is_rejected` 与 `an_unknown_case_name`）",
            "no tracked Rust file defines `fn an_unknown_case_name`",
        ),
        (
            "Task（`clock.rs`）",
            "`clock.rs`, which is not a tracked file",
        ),
    ] {
        let failures = found_in_row(label, &format!("{PASS_AT_B} | 不适用"));
        assert_eq!(failures.len(), 1, "{label}: {failures:?}");
        assert!(failures[0].contains(expected), "{failures:?}");
    }
}

/// 用例改写之后那次运行跑的是旧用例体，PASS 不再证明当前用例。
#[test]
fn a_pass_whose_named_case_file_changed_after_its_revision_is_reported() {
    for label in [
        format!("Task（`{EDITED_FILE}`）"),
        "Task（`a_jump_keeps_the_lease`）".to_owned(),
    ] {
        let failures = found_in_row(&label, &format!("{PASS_AT_B} | 不适用"));
        assert_eq!(failures.len(), 1, "{label}: {failures:?}");
        assert!(
            failures[0].contains(&format!("`{EDITED_FILE}` changed in a later commit"))
                && failures[0].contains("rerun the case"),
            "{failures:?}"
        );
    }
    let later = "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`cccc3333`）";
    let label = format!("Task（`{EDITED_FILE}`）");
    assert_eq!(
        found_in_row(&label, &format!("{later} | 不适用")),
        Vec::<String>::new()
    );
}

#[test]
fn a_case_file_named_inside_the_pass_cell_is_checked_too() {
    let cell = format!(
        "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`bbbb2222`，`{EDITED_FILE}`）"
    );
    let failures = found(&format!("{cell} | 不适用"));
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("changed in a later commit"),
        "{failures:?}"
    );
}

#[test]
fn a_revision_that_cannot_be_compared_is_reported() {
    let cell = "[PASS](verification/2026-10-14-aaaa1111-r50.md#结果)（`eeee5555`）";
    let failures = found_in_row(
        &format!("Task（`{CASE_FILE}`）"),
        &format!("{cell} | 不适用"),
    );
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("cannot be compared with HEAD"),
        "{failures:?}"
    );
}

#[test]
fn free_text_cells_are_reported() {
    let failures = found("只有应用层一行 | 同上");
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures
        .iter()
        .all(|failure| failure.contains("write a linked PASS")));
}
