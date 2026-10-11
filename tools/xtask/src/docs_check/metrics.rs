//! 文档里反引号中的 `kxed_*` 指标名必须由生产代码产生；带标签 `{` 或 histogram 后缀的写法指的是某个 family，
//! 这个 family 还要列在 DESIGN 第 18.2 节的总表里，运维从总表就能查到全部 series。
//! 总表写出的标签名还要与生产代码里该 family 的字面格式串一致，看板与告警按总表写的标签才查得到数据。

use super::markdown::outline;
use super::sources::{identifier, is_production};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const DESIGN: &str = "docs/DESIGN.md";
pub const PREFIX: &str = "kxed_";
const SECTION: &str = "18.2";
const SUFFIXES: &[&str] = &["_bucket", "_sum", "_count"];
/// 代码没产生的 `kxed_*` 词只有带标签或带这些 Prometheus 单位后缀时才算指标名；
/// `kxed_audit_posts`、`kxed_task_test` 这类是表名与测试库名。
const UNITS: &[&str] = &[
    "_total", "_seconds", "_bytes", "_bucket", "_sum", "_count", "_info", "_ratio",
];
/// histogram 的桶上界由 renderer 统一追加，不是 family 自己的标签。
const BUCKET_LABEL: &str = "le";

pub type Labels = BTreeMap<String, BTreeSet<String>>;

pub fn skipped(document: &str) -> bool {
    document == "CHANGELOG.md"
        || document.starts_with("docs/verification/")
        || document.starts_with(".local/")
}

fn section_codes(design: &str) -> impl Iterator<Item = String> {
    let tables = outline(design)
        .tables
        .into_iter()
        .filter(|table| table.section.trim_start().starts_with(SECTION));
    tables
        .flat_map(|table| table.rows)
        .flat_map(|row| row.cells)
        .flat_map(|cell| cell.code)
        .filter(|code| code.starts_with(PREFIX))
}

/// DESIGN 第 18.2 节表格里的 family 名。
pub fn design_table(design: &str) -> BTreeSet<String> {
    section_codes(design)
        .map(|code| identifier(&code).to_owned())
        .collect()
}

/// DESIGN 第 18.2 节表格里写了 `{..}` 的 family 与其中的标签名；`{reason="x"}` 只取等号前的名字。
pub fn design_labels(design: &str) -> Labels {
    let mut labels = Labels::new();
    for code in section_codes(design) {
        let name = identifier(&code);
        let Some(inner) = code[name.len()..].strip_prefix('{') else {
            continue;
        };
        let inner = inner.split('}').next().unwrap_or_default();
        let names = inner
            .split(',')
            .filter_map(|part| part.split('=').next())
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_owned);
        labels.entry(name.to_owned()).or_default().extend(names);
    }
    labels
}

/// 非注释行里紧跟 `{` 或 `{{` 写出字面标签名的 family；标签名本身是插值（`{label}=`）的格式串无法静态确定，跳过。
pub fn produced_labels(source: &str) -> Labels {
    let mut labels = Labels::new();
    for line in source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
    {
        let mut previous = ' ';
        for (start, character) in line.char_indices() {
            let boundary = !(previous.is_ascii_alphanumeric() || previous == '_');
            previous = character;
            if !boundary || !line[start..].starts_with(PREFIX) {
                continue;
            }
            let name = identifier(&line[start..]);
            let after = &line[start + name.len()..];
            if !after.starts_with('{') {
                continue;
            }
            let segment = after.split(char::is_whitespace).next().unwrap_or_default();
            let found = literal_labels(segment);
            if !segment.contains("}=") && !found.is_empty() {
                labels.entry(name.to_owned()).or_default().extend(found);
            }
        }
    }
    labels
}

fn literal_labels(segment: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (index, character) in segment.char_indices() {
        if character != '{' && character != ',' {
            continue;
        }
        let rest = &segment[index + 1..];
        let label = identifier(rest);
        if !label.is_empty() && rest[label.len()..].starts_with('=') {
            found.insert(label.to_owned());
        }
    }
    found
}

/// 总表列出的 family 只要生产代码写出了字面标签，两边的标签名集合就必须相同。
pub fn compare(design: &Labels, table: &BTreeSet<String>, produced: &Labels) -> Vec<String> {
    let mut by_family = Labels::new();
    for (name, labels) in produced {
        let mut labels = labels.clone();
        let family = match table.contains(name) {
            true => name.as_str(),
            false => {
                let Some(base) = SUFFIXES.iter().find_map(|suffix| {
                    name.strip_suffix(suffix)
                        .filter(|base| table.contains(*base))
                }) else {
                    continue;
                };
                labels.remove(BUCKET_LABEL);
                base
            }
        };
        by_family
            .entry(family.to_owned())
            .or_default()
            .extend(labels);
    }
    let mut failures = Vec::new();
    for (family, labels) in by_family {
        let documented = design.get(&family).cloned().unwrap_or_default();
        if documented != labels {
            failures.push(format!(
                "{DESIGN} section {SECTION} labels `{family}` with {{{}}}, but the production sources write {{{}}}",
                join(&documented),
                join(&labels)
            ));
        }
    }
    failures
}

fn join(labels: &BTreeSet<String>) -> String {
    labels.iter().cloned().collect::<Vec<_>>().join(",")
}

pub fn labels(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let design = read(root, DESIGN)?;
    let mut produced = Labels::new();
    for path in tracked.files().filter(|path| is_production(path)) {
        for (name, labels) in produced_labels(&read(root, path)?) {
            produced.entry(name).or_default().extend(labels);
        }
    }
    Ok(compare(
        &design_labels(&design),
        &design_table(&design),
        &produced,
    ))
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
