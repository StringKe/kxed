use super::verification_index::{missing, unindexed, INDEX};
use std::collections::BTreeSet;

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
