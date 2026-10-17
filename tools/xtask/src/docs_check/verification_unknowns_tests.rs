use super::verification_unknowns::{applies, check};
use super::Tracked;
use std::collections::BTreeSet;

const DOCUMENT: &str = "docs/verification/2026-10-15-bbbb2222-r51.md";
const LATER: &str = "docs/verification/2026-10-16-cccc3333-r52.md";
const SAME_DAY: &str = "docs/verification/2026-10-15-dddd4444-r51-fix.md";
const EARLIER: &str = "docs/verification/2026-10-14-eeee5555-r50.md";

fn checked(source: &str) -> Vec<String> {
    let tracked = Tracked::new([
        DOCUMENT.to_owned(),
        LATER.to_owned(),
        SAME_DAY.to_owned(),
        EARLIER.to_owned(),
    ]);
    check(
        DOCUMENT,
        source,
        &tracked,
        &BTreeSet::from(["first-backend-rounds".to_owned()]),
    )
}

/// `rows` 落在第 13 行起的「未运行」表里。
fn found(rows: &str) -> Vec<String> {
    checked(&format!("# 记录\n\n## 结果\n\n| 命令 | 结果 |\n| --- | --- |\n| gate | PASS |\n\n## 未运行\n\n| 项 | 状态 | 原因 |\n| --- | --- | --- |\n{rows}"))
}

/// `rows` 落在第 7 行起的「结果」表里。
fn found_in_results(rows: &str) -> Vec<String> {
    checked(&format!(
        "# 记录\n\n## 结果\n\n| 命令 | 结果 | 说明 |\n| --- | --- | --- |\n{rows}"
    ))
}

#[test]
fn an_unknown_row_links_its_known_issues_row() {
    let linked = "| mysql 上的 auth | UNKNOWN | 按第一个后端运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |\n";
    assert_eq!(found(linked), Vec::<String>::new());
    let skipped = "| redis 上的 cache | SKIP | 不受影响 |\n";
    assert_eq!(found(skipped), Vec::<String>::new());
}

#[test]
fn an_unknown_row_without_a_row_anchor_is_reported() {
    for reason in [
        "按第一个后端运行",
        "见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#缺少验证证据)",
        "见 [第 49 轮记录](2026-10-14-d74d980b-r49-wave-r.md)",
    ] {
        let failures = found(&format!("| tidb 上的 auth | UNKNOWN | {reason} |\n"));
        assert_eq!(failures.len(), 1, "{reason}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:13: an UNKNOWN row")),
            "{failures:?}"
        );
    }
}

#[test]
fn a_resolved_row_links_the_record_that_ran_it() {
    let resolved = "| 事务重放 | UNKNOWN -> PASS | 之后补了用例，见 [第 52 轮记录](2026-10-16-cccc3333-r52.md#结果) |\n";
    assert_eq!(found(resolved), Vec::<String>::new());
    let section =
        "| 事务重放 | UNKNOWN -> PASS（`aaaa1111`） | 复核时补跑，见 [复跑结果](#复跑结果) |\n";
    assert_eq!(found(section), Vec::<String>::new());
    let unlinked = "| 事务重放 | UNKNOWN -> PASS | 之后补了用例 |\n";
    let failures = found(unlinked);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("the later record"), "{failures:?}");
}

/// 页内链接只有指向写补跑的节，或同一格写出补跑提交时才算证据。
#[test]
fn a_resolved_row_linking_this_record_names_the_rerun() {
    for accepted in [
        "| 事务重放 | UNKNOWN -> PASS | 复核时补跑，见 [复跑结果](#复跑结果) |\n",
        "| 事务重放 | UNKNOWN -> PASS | 见 [补跑](#%E8%A1%A5%E8%B7%91) |\n",
        "| 事务重放 | UNKNOWN -> PASS（`aaaa1111`） | 见 [逐条处理](#逐条处理) 第 4 条 |\n",
    ] {
        assert_eq!(found(accepted), Vec::<String>::new(), "{accepted}");
    }
    for rejected in [
        "| 事务重放 | UNKNOWN -> PASS | 见 [结果](#结果) |\n",
        "| 事务重放 | UNKNOWN -> PASS | `aaaa1111` 补了用例，见 [结果](#结果) |\n",
    ] {
        let failures = found(rejected);
        assert_eq!(failures.len(), 1, "{rejected}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:13: an `UNKNOWN -> PASS` row")),
            "{failures:?}"
        );
    }
}

#[test]
fn unsettled_rows_outside_the_not_run_table_link_a_row_anchor() {
    let anchor = "[KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds)";
    for (state, note) in [
        ("UNKNOWN", "没有跑完"),
        ("PASS", "6231 个 PASS，一条用例报一次 LEAK"),
        ("FAIL", "来源未定"),
        ("FAIL", "连续两次失败"),
    ] {
        let failures = found_in_results(&format!("| gate | {state} | {note} |\n"));
        assert_eq!(failures.len(), 1, "{state} {note}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:7: ")),
            "{failures:?}"
        );
        let linked = format!("| gate | {state} | {note}，登记在 {anchor} |\n");
        assert_eq!(found_in_results(&linked), Vec::<String>::new(), "{linked}");
    }
}

#[test]
fn a_fixed_failure_or_one_fixed_by_a_later_record_is_accepted() {
    for fixed in [
        "| docs-check | FAIL -> PASS | `fc272f66` 拆段后 PASS |\n",
        "| redis-sentinel | FAIL -> PASS | 复跑 PASS，下一次运行见 [第 52 轮记录](2026-10-16-cccc3333-r52.md) |\n",
        "| autoreload | FAIL -> PASS | 复跑 PASS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |\n",
    ] {
        assert_eq!(found_in_results(fixed), Vec::<String>::new(), "{fixed}");
    }
    let later =
        "| redis-sentinel | FAIL | 修复与复跑见 [第 52 轮记录](2026-10-16-cccc3333-r52.md) |\n";
    assert_eq!(found_in_results(later), Vec::<String>::new());
}

/// 只写归因、不给修复提交或登记的 `FAIL -> PASS` 与没写结论的 FAIL 一样要求链接。
#[test]
fn a_fail_then_pass_row_without_a_fix_or_registration_is_reported() {
    let attributed = "| autoreload | FAIL -> PASS | 首跑时本机负载高，复跑 PASS |\n";
    let failures = found_in_results(attributed);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with(&format!("{DOCUMENT}:7: a `FAIL -> PASS` must")),
        "{failures:?}"
    );
}

/// 汇总格中间的 FAIL 同样要结论：修复提交或链接写在同一格，另一格里的哈希不算。
#[test]
fn a_fail_in_the_middle_of_a_summary_cell_is_checked() {
    for unsupported in [
        "| gate 全部步骤 | clippy FAIL -> PASS，其余 PASS | 见下文 |\n",
        "| gate 全部步骤 | clippy FAIL -> PASS，其余 PASS | 在 `fc272f66` 上运行 |\n",
        "| 受影响的轮次 | PASS；`cache` 首跑 FAIL，启动后 PASS | 见下文 |\n",
        "| 同上：task-sql | 5 次中 2 次FAIL | 见下文 |\n",
    ] {
        let failures = found_in_results(unsupported);
        assert_eq!(failures.len(), 1, "{unsupported}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:7: a ")),
            "{failures:?}"
        );
    }
    for supported in [
        "| gate 全部步骤 | clippy FAIL -> PASS（`fc272f66`），其余 PASS | 见下文 |\n",
        "| gate 全部步骤 | test FAIL -> PASS，见 [第 52 轮记录](2026-10-16-cccc3333-r52.md)；其余 PASS | |\n",
        "| 受影响的轮次 | PASS；`cache` 首跑 FAIL，启动后 PASS | 登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |\n",
        "| 同上：task-sql | 5 次中 2 次 FAIL | 见 [第 52 轮记录](2026-10-16-cccc3333-r52.md) |\n",
    ] {
        assert_eq!(found_in_results(supported), Vec::<String>::new(), "{supported}");
    }
}

/// 计数为零、行内代码里引用的 `FAIL` 与更长的标识符都不是失败结论。
#[test]
fn counts_quotes_and_longer_words_are_not_failures() {
    for row in [
        "| 结论 | 局部运行：PASS 1，FAIL 0，UNKNOWN 0，SKIP 8 | |\n",
        "| Q3 evidence | 规则改为 `FAIL -> PASS` 要求修复提交 | 本记录 |\n",
        "| 断言 | `FAILED` 与 FAILURES 都不出现 | |\n",
    ] {
        assert_eq!(found_in_results(row), Vec::<String>::new(), "{row}");
    }
}

#[test]
fn every_not_run_table_needs_a_status_column() {
    let source =
        "# 记录\n\n## 复核后仍未运行\n\n| 项 | 原因 |\n| --- | --- |\n| AWS | 没有机器 |\n";
    let failures = checked(source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("needs a `状态` column"),
        "{failures:?}"
    );
}

/// 作为补跑或修复证据的记录日期不能早于本记录，同一天的记录照常算数。
#[test]
fn a_record_dated_before_this_one_is_not_evidence() {
    for accepted in [
        "| 事务重放 | UNKNOWN -> PASS | 见 [当天的修正记录](2026-10-15-dddd4444-r51-fix.md#结果) |\n",
        "| redis-sentinel | FAIL | 修复与复跑见 [当天的修正记录](2026-10-15-dddd4444-r51-fix.md) |\n",
    ] {
        assert_eq!(found(accepted), Vec::<String>::new(), "{accepted}");
    }
    for (rejected, problem) in [
        (
            "| 事务重放 | UNKNOWN -> PASS | 见 [第 50 轮记录](2026-10-14-eeee5555-r50.md#结果) |\n",
            "an `UNKNOWN -> PASS` row",
        ),
        (
            "| redis-sentinel | FAIL | 修复见 [第 50 轮记录](2026-10-14-eeee5555-r50.md) |\n",
            "a FAIL without `-> PASS`",
        ),
        (
            "| redis-sentinel | FAIL -> PASS | 复跑见 [第 50 轮记录](2026-10-14-eeee5555-r50.md) |\n",
            "a `FAIL -> PASS` must",
        ),
    ] {
        let failures = found(rejected);
        assert_eq!(failures.len(), 1, "{rejected}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:13: {problem}")),
            "{failures:?}"
        );
    }
}

/// PASS 行里写出间歇超出预算是一次没登记的失败，不写 FAIL 词元也要链到行锚点。
#[test]
fn a_pass_row_reporting_a_run_over_budget_links_its_row_anchor() {
    for prose in [
        "7 次里 3 次只差一条，morph p99 为 10.8ms，预算 4ms",
        "`runtime.js` 超出 118,784 B 预算",
        "体积超限，预算 120 KiB",
        "morph 比值 9.1 倍，高于 8 倍预算，复跑后通过",
        "段落 885 字，超过 600 字上限",
        "p99 大于 4ms 的上限",
    ] {
        let failures = found_in_results(&format!("| browser-regression | PASS | {prose} |\n"));
        assert_eq!(failures.len(), 1, "{prose}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!(
                "{DOCUMENT}:7: a PASS row reporting a run over budget"
            )),
            "{failures:?}"
        );
    }
    for accepted in [
        "| browser-regression | PASS | 只差一条，预算 4ms，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |\n",
        "| browser-regression | PASS | 体积 129,014 B，预算 137,000 B |\n",
        "| browser-regression | PASS | 只差一条用例名的说明 |\n",
        "| browser-regression | PASS | 引文 `超出预算 4ms` 不是本次结论 |\n",
        "| 修正 | `runtime.js` 超出 118,784 B 预算 | 预算调到 122,880 B |\n",
        "| gate | PASS；FAIL -> PASS：超出体积预算 4 KiB，修正并入 `aaaa1111` | 67 个 |\n",
        "| browser-regression | PASS | 比值 5.8 倍，不超过 8 倍上限；没有超过 4ms 预算 |\n",
        "| browser-regression | PASS | p99 高于基线 3%。上限是 10% |\n",
        "| 改动超上限 | PASS | 填成 60,000 个字符后弹出「这次提交超过了服务器单次可接收的上限」 |\n",
    ] {
        assert_eq!(found_in_results(accepted), Vec::<String>::new(), "{accepted}");
    }
}

/// 表格之外的段落与列表项同样按句判定超出预算，写出 PASS 的才算一次结论。
#[test]
fn a_paragraph_reporting_a_pass_over_budget_links_its_row_anchor() {
    for prose in [
        "morph 比值 9.1 倍，高于 8 倍预算，复跑后 PASS。",
        "- 体积 141,200 B 超过 141,000 B 预算，重跑 PASS",
    ] {
        let failures = checked(&format!("# 记录\n\n{prose}\n"));
        assert_eq!(failures.len(), 1, "{prose}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!(
                "{DOCUMENT}:3: a paragraph naming PASS and a run over budget"
            )),
            "{failures:?}"
        );
    }
    for accepted in [
        "morph 比值 9.1 倍，高于 8 倍预算，复跑后 PASS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds)。",
        "原预算 137,000 B 下占 94.2%，超过 92% 取值线，按同一规则重设为 141,000 B。",
        "比值 5.8 倍，不超过 8 倍上限，连跑 6 次 PASS。",
        "```text\n超过 8 倍预算 PASS\n```",
    ] {
        let source = format!("# 记录\n\n{accepted}\n");
        assert_eq!(checked(&source), Vec::<String>::new(), "{accepted}");
    }
}

#[test]
fn records_before_round_49_and_the_index_are_exempt() {
    assert!(applies("2026-10-14-8fd2a6ca-r50.md"));
    assert!(applies("2026-10-15-bbbb2222-r51.md"));
    assert!(applies("2026-10-14-d74d980b-r49-wave-r.md"));
    assert!(applies("2026-10-13-071d8120-r49-wave-b.md"));
    assert!(!applies("2026-10-12-3ac7bfa3-r43-closeout.md"));
    assert!(!applies("README.md"));
}
