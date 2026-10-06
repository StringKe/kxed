//! full-backend 默认要求 JWT，只有「安全边界」表里无凭据一列为「允许」的入口公开。
//! 示例 README 里请求其余路径的 curl 不带 `authorization` 头时，照抄只会得到 401。

use super::markdown::outline;
use std::collections::BTreeMap;

pub const FULL_BACKEND: &str = "examples/full-backend/README.md";
const PACKAGE: &str = "kxed-example-full-backend";
const SECTION: &str = "安全边界";
const ALLOWED: &str = "允许";

pub fn applies(document: &str, source: &str) -> bool {
    document == FULL_BACKEND
        || document.starts_with("examples/")
            && document.ends_with("/README.md")
            && document.matches('/').count() == 2
            && source.contains(PACKAGE)
}

/// 「安全边界」表里无凭据可访问的入口；`/x/*` 表示前缀。
pub fn public_paths(full_backend: &str) -> Result<Vec<String>, String> {
    let outline = outline(full_backend);
    let table = outline
        .tables
        .iter()
        .find(|table| table.section.trim() == SECTION)
        .ok_or_else(|| format!("{FULL_BACKEND} has no table under {SECTION}"))?;
    Ok(table
        .rows
        .iter()
        .filter(|row| {
            row.cells
                .get(1)
                .is_some_and(|cell| cell.text.trim() == ALLOWED)
        })
        .flat_map(|row| row.cells[0].code.clone())
        .collect())
}

pub fn check(document: &str, source: &str, public: &[String]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut variables = BTreeMap::new();
    for fence in outline(source).fences {
        if !matches!(
            fence.info.split([' ', ',']).next(),
            Some("bash" | "sh" | "shell" | "zsh")
        ) {
            continue;
        }
        for (offset, command) in logical_lines(&fence.body) {
            if let Some((name, value)) = assignment(&command) {
                variables.insert(name.to_owned(), value.to_owned());
            }
            for invocation in command.split("curl ").skip(1) {
                let invocation = invocation.split(['|', ';', ')']).next().unwrap_or_default();
                let words = words(invocation);
                let protected: Vec<&str> = words
                    .iter()
                    .filter_map(|word| url_path(word))
                    .filter(|path| !is_public(path, public))
                    .collect();
                if protected.is_empty() || authorized(&words, &variables) {
                    continue;
                }
                failures.push(format!(
                    "{document}:{}: curl to {} has no authorization header",
                    fence.line + 1 + offset,
                    protected.join(", ")
                ));
            }
        }
    }
    failures
}

/// 合并 `\` 续行，返回（相对代码块首行的行偏移, 命令）。
fn logical_lines(body: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut current: Option<(usize, String)> = None;
    for (index, line) in body.lines().enumerate() {
        let (start, mut text) = current.take().unwrap_or((index, String::new()));
        let continued = line.trim_end().ends_with('\\');
        text.push_str(line.trim_end().trim_end_matches('\\'));
        text.push(' ');
        if continued {
            current = Some((start, text));
        } else {
            lines.push((start, text));
        }
    }
    lines.extend(current);
    lines
}

fn assignment(command: &str) -> Option<(&str, &str)> {
    let (name, value) = command.trim().split_once('=')?;
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    valid.then(|| (name, value.trim().trim_matches(['"', '\''])))
}

/// 按空白切词并去掉引号；引号内的空白不切开。
fn words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let (mut current, mut quote) = (String::new(), None);
    for character in command.chars() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, _) if character.is_whitespace() => {
                words.extend((!current.is_empty()).then(|| std::mem::take(&mut current)))
            }
            _ => current.push(character),
        }
    }
    words.extend((!current.is_empty()).then_some(current));
    words
}

fn url_path(word: &str) -> Option<&str> {
    let rest = word
        .strip_prefix("http://")
        .or_else(|| word.strip_prefix("https://"))?;
    let path = rest.find('/').map_or("/", |start| &rest[start..]);
    Some(path.split(['?', '#']).next().unwrap_or("/"))
}

fn is_public(path: &str, public: &[String]) -> bool {
    public.iter().any(|entry| match entry.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => path == entry,
    })
}

fn authorized(words: &[String], variables: &BTreeMap<String, String>) -> bool {
    words
        .windows(2)
        .filter(|pair| matches!(pair[0].as_str(), "-H" | "--header"))
        .any(|pair| {
            let value = pair[1].trim();
            let value = match value.strip_prefix('$') {
                Some(name) => variables
                    .get(name.trim_matches(['{', '}']))
                    .map_or("", String::as_str),
                None => value,
            };
            value.to_ascii_lowercase().starts_with("authorization:")
        })
}
