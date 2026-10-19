use super::known_issues::{check, unknown_links};
use std::collections::BTreeSet;

fn unknown(source: &str) -> Vec<String> {
    let rows = BTreeSet::from(["vm-suspend".to_owned()]);
    unknown_links("docs/X.md", source, &rows)
}

#[test]
fn an_unknown_sentence_linking_a_row_anchor_is_accepted() {
    let linked = "验证状态为 `UNKNOWN`，见 [已知问题](KNOWN-ISSUES.md#vm-suspend)。\n";
    assert_eq!(unknown(linked), Vec::<String>::new());
    let elsewhere = "UNKNOWN，见 [说明](OTHER.md#节标题)。\n\n没有结论的句子链到 [节](KNOWN-ISSUES.md#缺少验证证据)。\n";
    assert_eq!(unknown(elsewhere), Vec::<String>::new());
}

#[test]
fn an_unknown_sentence_linking_a_section_is_reported() {
    for source in [
        "验证状态为 UNKNOWN，见 [已知问题](../docs/KNOWN-ISSUES.md#缺少验证证据)。\n",
        "- 状态 `UNKNOWN`，见 [已知问题](KNOWN-ISSUES.md#%E7%BC%BA%E5%B0%91)\n",
        "| 项 | 状态 |\n| --- | --- |\n| 甲 | UNKNOWN，见 [登记](KNOWN-ISSUES.md#节) |\n",
    ] {
        let failures = unknown(source);
        assert_eq!(failures.len(), 1, "{source}: {failures:?}");
        assert!(failures[0].starts_with("docs/X.md:"), "{failures:?}");
    }
}

const HEAD: &str = "## 缺少验证证据\n\n| 项目 | 状态 |\n|---|---|\n";

#[test]
fn every_row_with_a_unique_anchor_is_accepted() {
    let rows = "| <a id=\"tidb-clock\"></a>TiDB 时钟跳变 | UNKNOWN |\n| <a id=\"redis-clock\"></a>Redis 时钟跳变 | UNKNOWN |\n";
    assert_eq!(check(&format!("{HEAD}{rows}")), Vec::<String>::new());
}

#[test]
fn a_row_without_an_anchor_is_reported() {
    let rows =
        "| <a id=\"tidb-clock\"></a>TiDB 时钟跳变 | UNKNOWN |\n| Redis 时钟跳变 | UNKNOWN |\n";
    let failures = check(&format!("{HEAD}{rows}"));
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/KNOWN-ISSUES.md:6: a table row needs a row anchor"),
        "{failures:?}"
    );
}

#[test]
fn an_anchor_repeating_a_row_or_a_heading_is_reported() {
    let rows = "| <a id=\"tidb-clock\"></a>TiDB 时钟跳变 | UNKNOWN |\n| <a id=\"tidb-clock\"></a>TiDB 冻结 | UNKNOWN |\n| <a id=\"缺少验证证据\"></a>节名 | UNKNOWN |\n";
    let failures = check(&format!("{HEAD}{rows}"));
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains(":6: row anchor `tidb-clock`"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains(":7: row anchor `缺少验证证据`"),
        "{failures:?}"
    );
}
