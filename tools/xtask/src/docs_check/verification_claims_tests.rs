use super::commits::Reach;
use super::verification_claims::{check, identities, pass_with_fail};
use std::collections::BTreeMap;

const DOCUMENT: &str = "docs/verification/2026-10-18-aaaa1111-naming-k.md";

fn record(code: &str) -> String {
    format!("# 记录\n\n## 代码与环境\n\n| 项 | 值 |\n| --- | --- |\n| 主机 | macOS 27.0 |\n| 代码 | {code} |\n")
}

#[test]
fn the_identity_is_the_labelled_commit_before_the_first_hash() {
    for (code, expected) in [
        (
            "gate 在 `b8b92296` 上运行；收口身份 `ff8eeeae`，只多一句措辞",
            "ff8eeeae",
        ),
        ("首轮在 `60f3df12` 上运行；代码身份 `7ec720c0`", "7ec720c0"),
        ("收口身份 `fafbe8fc`；代码身份 `845ef55f`", "fafbe8fc"),
        (
            "存储修复后为 `d841b260`，binary 来自 `8f9d7de1`",
            "d841b260",
        ),
        ("代码身份写在下一句；`abcd1234` 加文档", "abcd1234"),
    ] {
        assert_eq!(
            identities(&record(code), false),
            [(8, expected.to_owned())],
            "{code}"
        );
    }
    assert_eq!(
        identities(&record("工作区快照，无提交"), false),
        Vec::<(usize, String)>::new()
    );
    let closing = format!(
        "{}| 收口身份 | `ff8eeeae`，`b8b92296` 是 rebase 前的本地提交 |\n",
        record("gate 在 `b8b92296` 上运行")
    );
    assert_eq!(identities(&closing, false), [(9, "ff8eeeae".to_owned())]);
}

#[test]
fn only_the_code_row_of_a_record_and_the_code_identity_column_of_the_index_count() {
    let other = "# 记录\n\n| 项 | 结论 |\n| --- | --- |\n| gate | PASS（`c98c664f`） |\n";
    assert_eq!(identities(other, false), Vec::<(usize, String)>::new());
    let index = "# 验收记录\n\n| 词 | 含义 |\n| --- | --- |\n| `PASS` | 已测通过 |\n\n| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [合入](2026-10-18-aaaa1111-naming-k.md) | `c98c664f`，多数项在 `3d82593a` 上运行 | fly 用例 `bbbb2222` |\n| [收口](2026-10-18-cccc3333-naming-k.md) | 收口身份 `7ec720c0` | gate |\n";
    assert_eq!(
        identities(index, true),
        [(9, "c98c664f".to_owned()), (10, "7ec720c0".to_owned())]
    );
}

#[test]
fn an_identity_outside_head_history_is_reported() {
    let found = [
        (DOCUMENT.to_owned(), 8, "7ec720c0".to_owned()),
        (DOCUMENT.to_owned(), 9, "c98c664f".to_owned()),
        (DOCUMENT.to_owned(), 10, "deadbeef1".to_owned()),
    ];
    let reach = BTreeMap::from([
        ("7ec720c0".to_owned(), Reach::Ancestor),
        ("c98c664f".to_owned(), Reach::Unreachable),
        ("deadbeef1".to_owned(), Reach::NotCommit),
    ]);
    let failures = check(&found, &reach);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with(&format!(
            "{DOCUMENT}:9: the code identity `c98c664f` is not in HEAD's history"
        )),
        "{failures:?}"
    );
    assert!(
        failures[1].starts_with(&format!(
            "{DOCUMENT}:10: the code identity `deadbeef1` names no unique commit"
        )),
        "{failures:?}"
    );
}

#[test]
fn a_pass_summary_that_names_a_first_run_failure_is_reported() {
    let source = |row: &str| format!("# 记录\n\n| 项 | 结论 |\n| --- | --- |\n{row}");
    for mixed in [
        "| gate 全部步骤 | PASS：test 步首跑 1 个 FAIL，单独复跑 10 次为 0，再跑 PASS |\n",
        "| 受影响的轮次 | PASS；`cache` 首跑 FAIL，启动后 PASS |\n",
    ] {
        let failures = pass_with_fail(DOCUMENT, &source(mixed));
        assert_eq!(failures.len(), 1, "{mixed}: {failures:?}");
        assert!(
            failures[0].starts_with(&format!("{DOCUMENT}:5: a cell that starts with PASS")),
            "{failures:?}"
        );
    }
    for written in [
        "| gate 全部步骤 | FAIL -> PASS：test 步首跑 1 个 FAIL，再跑 PASS |\n",
        "| gate 全部步骤 | PASS；`browser-regression` FAIL -> PASS（`aaaa1111`） |\n",
        "| 结论 | PASS 1，FAIL 0，SKIP 8 |\n",
        "| 断言 | PASS：`FAIL` 与 FAILED 都不出现 |\n",
        "| test 首跑 | FAIL |\n",
    ] {
        assert_eq!(
            pass_with_fail(DOCUMENT, &source(written)),
            Vec::<String>::new(),
            "{written}"
        );
    }
}
