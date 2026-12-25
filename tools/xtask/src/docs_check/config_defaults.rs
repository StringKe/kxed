//! 同一个配置键会同时出现在配置参考、plugin README 与教程的键表里，缺省值各写一份时改一处漏一处，读者就看到互相矛盾的值。
//! 只比较以行内代码开头的缺省值；「空」「必填」这类散文说明不是可比对的值。

use super::config_keys::normalized;
use super::markdown::{Cell, Table, outline};
use super::{Tracked, read, sources};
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

/// 独立示例目录（`examples/`）可声明面向本地演示的自定义配置默认值（如 Mailpit 端口），不与官方配置表比对。
pub(super) fn is_checked_document(document: &str) -> bool {
    !super::patch_retirement::is_history(document) && !document.starts_with("examples/")
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut stated = Vec::new();
    for document in tracked
        .markdown()
        .filter(|document| is_checked_document(document))
    {
        stated.extend(defaults(document, &read(root, document)?));
    }
    let mut coded = Vec::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        coded.extend(coded_defaults(path, &read(root, path)?));
    }
    let mut failures = check(&stated);
    failures.extend(check_code(&stated, &coded));
    Ok(failures)
}

/// 文档键表与代码 `defaults()` 都写出字面量缺省值的键必须一致；代码里经常量或函数算出的值不比对。
pub fn check_code(stated: &[Stated], coded: &[Stated]) -> Vec<String> {
    let mut failures = Vec::new();
    for entry in stated {
        let Some(code) = coded.iter().find(|code| code.key == entry.key) else {
            continue;
        };
        if comparable(&entry.value) != comparable(&code.value) {
            failures.push(format!(
                "{}:{}: `{}` is documented as `{}` but defaults() in {}:{} returns `{}`; correct the document or the code",
                entry.document,
                entry.line,
                entry.key,
                entry.value,
                code.document,
                code.line,
                code.value
            ));
        }
    }
    failures
}

fn comparable(value: &str) -> String {
    let numeric = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '_');
    if numeric {
        value.replace([',', '_'], "")
    } else {
        value.to_owned()
    }
}

/// 只收恰好一个 `const NAMESPACE` 的文件里 `fn defaults()` 的第一个 `json!({ .. })`，嵌套对象拼成点号路径；
/// 字面量之外的值（常量、函数调用、数组）跳过。
pub fn coded_defaults(path: &str, source: &str) -> Vec<Stated> {
    let code: String = source
        .lines()
        .map(|line| {
            if line.trim_start().starts_with("//") {
                "\n".to_owned()
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let namespaces: Vec<&str> = code
        .match_indices(NAMESPACE)
        .filter_map(|(at, _)| code[at + NAMESPACE.len()..].split('"').next())
        .collect();
    let [namespace] = namespaces.as_slice() else {
        return Vec::new();
    };
    let Some(body) = code.find(DEFAULTS).map(|at| at + DEFAULTS.len()) else {
        return Vec::new();
    };
    let end = code[body..].find("fn ").map_or(code.len(), |at| body + at);
    let Some(open) = code[body..end]
        .find("json!({")
        .map(|at| body + at + "json!(".len())
    else {
        return Vec::new();
    };
    let mut scanner = Scanner {
        code: code.as_bytes(),
        at: open,
        found: Vec::new(),
    };
    scanner.object(namespace);
    scanner
        .found
        .into_iter()
        .map(|(key, value, at)| Stated {
            key,
            document: path.to_owned(),
            line: code[..at].matches('\n').count() + 1,
            value,
        })
        .collect()
}

const NAMESPACE: &str = "const NAMESPACE: &'static str = \"";
const DEFAULTS: &str = "fn defaults()";

struct Scanner<'a> {
    code: &'a [u8],
    at: usize,
    found: Vec<(String, String, usize)>,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.code.get(self.at).copied()
    }

    fn skip(&mut self, bytes: &[u8]) {
        while self.peek().is_some_and(|byte| bytes.contains(&byte)) {
            self.at += 1;
        }
    }

    /// 从 `{` 开始读到配对的 `}` 之后；写法不认识时停在原处，已读到的键照常保留。
    fn object(&mut self, prefix: &str) -> Option<()> {
        self.at += 1;
        loop {
            self.skip(b" \t\r\n,");
            match self.peek()? {
                b'}' => {
                    self.at += 1;
                    return Some(());
                }
                b'"' => {}
                _ => return None,
            }
            let start = self.at;
            let name = self.string()?;
            self.skip(b" \t\r\n");
            (self.peek()? == b':').then_some(())?;
            self.at += 1;
            self.skip(b" \t\r\n");
            let key = format!("{prefix}.{name}");
            match self.peek()? {
                b'{' => self.object(&key)?,
                b'"' => {
                    let value = self.string()?;
                    self.found.push((key, value, start));
                }
                _ => {
                    let value = self.other()?;
                    if let Some(value) = literal(&value) {
                        self.found.push((key, value, start));
                    }
                }
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        let start = self.at + 1;
        let end = start + self.code[start..].iter().position(|byte| *byte == b'"')?;
        self.at = end + 1;
        String::from_utf8(self.code[start..end].to_vec()).ok()
    }

    /// 读到同层的 `,` 或 `}` 为止，括号与字符串内的分隔符不算。
    fn other(&mut self) -> Option<String> {
        let start = self.at;
        let mut depth = 0usize;
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => {
                    self.string()?;
                    continue;
                }
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth > 0 => depth -= 1,
                b',' | b'}' if depth == 0 => break,
                _ => {}
            }
            self.at += 1;
        }
        String::from_utf8(self.code[start..self.at].to_vec()).ok()
    }
}

fn literal(value: &str) -> Option<String> {
    let value = value.trim();
    let number = value.strip_prefix('-').unwrap_or(value);
    let numeric = !number.is_empty()
        && number.starts_with(|c: char| c.is_ascii_digit())
        && number
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '.');
    (numeric || matches!(value, "true" | "false" | "null")).then(|| value.replace('_', ""))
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
            "{}:{}: `{key}` has different defaults across key tables ({}); keep the owner's value (the plugin README for plugin keys, docs/reference/CONFIGURATION.md for framework keys) and correct the other tables",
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
