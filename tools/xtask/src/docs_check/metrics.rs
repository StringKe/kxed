//! 文档里反引号中的 `kxed_*` 指标名必须由生产代码产生；带标签 `{` 或 histogram 后缀的写法指的是某个 family，
//! 这个 family 还要列在 DESIGN 第 18.2 节的总表里，运维从总表就能查到全部 series。

use super::markdown::outline;
use super::sources::identifier;
use std::collections::BTreeSet;

pub const DESIGN: &str = "docs/DESIGN.md";
pub const PREFIX: &str = "kxed_";
const SECTION: &str = "18.2";
const SUFFIXES: &[&str] = &["_bucket", "_sum", "_count"];
/// 代码没产生的 `kxed_*` 词只有带标签或带这些 Prometheus 单位后缀时才算指标名；
/// `kxed_audit_posts`、`kxed_task_test` 这类是表名与测试库名。
const UNITS: &[&str] = &[
    "_total", "_seconds", "_bytes", "_bucket", "_sum", "_count", "_info", "_ratio",
];

pub fn skipped(document: &str) -> bool {
    document == "CHANGELOG.md"
        || document.starts_with("docs/verification/")
        || document.starts_with(".local/")
}

/// DESIGN 第 18.2 节表格里的 family 名。
pub fn design_table(design: &str) -> BTreeSet<String> {
    let tables = outline(design)
        .tables
        .into_iter()
        .filter(|table| table.section.trim_start().starts_with(SECTION));
    tables
        .flat_map(|table| table.rows)
        .flat_map(|row| row.cells)
        .flat_map(|cell| cell.code)
        .filter(|code| code.starts_with(PREFIX))
        .map(|code| identifier(&code).to_owned())
        .collect()
}

pub fn check(
    document: &str,
    source: &str,
    produced: &BTreeSet<String>,
    table: &BTreeSet<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for (line, code) in outline(source).inline_code {
        if !code.starts_with(PREFIX) || code.contains("::") || code.contains('*') {
            continue;
        }
        let name = identifier(&code);
        let labelled = code[name.len()..].starts_with('{');
        let family = SUFFIXES
            .iter()
            .filter(|_| !produced.contains(name))
            .find_map(|suffix| {
                name.strip_suffix(suffix)
                    .filter(|base| produced.contains(*base))
            });
        let base = family.unwrap_or(name);
        let metric_shaped = labelled || UNITS.iter().any(|unit| name.ends_with(unit));
        if !produced.contains(base) && metric_shaped {
            failures.push(format!(
                "{document}:{line}: metric `{name}` is not produced by any production source"
            ));
        } else if (labelled || family.is_some()) && !table.contains(base) {
            failures.push(format!("{document}:{line}: `{code}` names family `{base}`, which is missing from {DESIGN} section {SECTION}"));
        }
    }
    failures
}
