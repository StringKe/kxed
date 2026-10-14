use super::known_issues::check;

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
