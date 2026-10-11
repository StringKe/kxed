//! 同一个配置键会同时出现在配置参考、plugin README 与教程的键表里，缺省值各写一份时改一处漏一处，读者就看到互相矛盾的值。
//! 只比较以行内代码开头的缺省值；「空」「必填」这类散文说明不是可比对的值。

use super::config_keys::normalized;
use super::markdown::{outline, Cell, Table};
use super::patch_retirement::HISTORY;
use super::{read, Tracked};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// 行内代码之后紧跟这些字符时，这段代码才是整格的缺省值，而不是一句说明的开头。
const TERMINATORS: &[char] = &['，', '；', '。', '（'];

pub struct Stated {
    pub key: String,
    pub document: String,
    pub line: usize,
    pub value: String,
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut stated = Vec::new();
    for document in tracked
        .markdown()
        .filter(|document| !HISTORY.iter().any(|history| document.starts_with(history)))
    {
        stated.extend(defaults(document, &read(root, document)?));
    }
    Ok(check(&stated))
}

pub fn defaults(document: &str, source: &str) -> Vec<Stated> {
    let mut found = Vec::new();
    for table in outline(source).tables {
        let Some(column) = default_column(&table) else {
            continue;
        };
        for row in &table.rows {
            let key = row.cells.first().and_then(sole_key);
            let value = row.cells.get(column).and_then(leading_value);
            if let (Some(key), Some(value)) = (key, value) {
                found.push(Stated {
                    key,
                    document: document.to_owned(),
                    line: row.line,
                    value,
                });
            }
        }
    }
    found
}

pub fn check(stated: &[Stated]) -> Vec<String> {
    let mut by_key: BTreeMap<&str, Vec<&Stated>> = BTreeMap::new();
    for entry in stated {
        by_key.entry(entry.key.as_str()).or_default().push(entry);
    }
    let mut failures = Vec::new();
    for (key, entries) in by_key {
        let values: BTreeSet<&str> = entries.iter().map(|entry| entry.value.as_str()).collect();
        if values.len() < 2 {
            continue;
        }
        let places: Vec<String> = entries
            .iter()
            .map(|entry| format!("{}:{} `{}`", entry.document, entry.line, entry.value))
            .collect();
        let first = entries[0];
        failures.push(format!(
            "{}:{}: `{key}` has different defaults across key tables ({}); keep the owner's value (the plugin README for plugin keys, docs/CONFIGURATION.md for framework keys) and correct the other tables",
            first.document,
            first.line,
            places.join(", ")
        ));
    }
    failures
}

fn default_column(table: &Table) -> Option<usize> {
    let first = table.head.first()?;
    if !(first.text.to_lowercase().contains("key") || first.text.contains('键')) {
        return None;
    }
    let is_default = |cell: &Cell| {
        let text = cell.text.to_lowercase();
        text.contains("default") || text.contains("默认") || text.contains("缺省")
    };
    let position = table.head.iter().skip(1).position(is_default);
    position.map(|index| index + 1)
}

/// 第一格只写了一个带点号的键时才认作键行，「`a`、`b`」这种多键行的缺省值对不上单个键。
fn sole_key(cell: &Cell) -> Option<String> {
    let [code] = cell.code.as_slice() else {
        return None;
    };
    if cell.text.trim() == code.as_str() && code.contains('.') {
        Some(normalized(code))
    } else {
        None
    }
}

fn leading_value(cell: &Cell) -> Option<String> {
    let code = cell.code.first()?;
    let rest = cell.text.trim_start().strip_prefix(code.as_str())?;
    if !(rest.is_empty() || rest.starts_with(TERMINATORS)) {
        return None;
    }
    let unquoted = code
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'));
    Some(unquoted.unwrap_or(code.as_str()).to_owned())
}
