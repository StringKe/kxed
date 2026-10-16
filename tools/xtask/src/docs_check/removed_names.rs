//! 删除或改名的公开 API 散在教程、合同、README、告警、看板、脚本、配置与源码注释里，手工清零总会漏；按名单扫描现行
//! Markdown、脚本与配置全文，以及生产 `.rs` 的注释与字符串字面量。历史记录（CHANGELOG、UPGRADING、verification）照旧保留原文，
//! UPGRADING「改后」的代码块会被读者照抄，按现行写法检查，散文与「迁移」列提到旧名字时由 `upgrading_links` 核对。

use super::patch_retirement::HISTORY;
use super::renames::{renames, CURRENT_SECTIONS, REMOVED};
use super::{markdown, read, tracked, upgrading_links, Tracked};
use aho_corasick::AhoCorasick;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const UPGRADING: &str = "docs/UPGRADING.md";
const AFTER: &str = "改后";
/// 整份文本按现行写法检查的脚本、前端源码、看板与配置。
const TEXT_EXTENSIONS: &[&str] = &[".sh", ".ts", ".mjs", ".json", ".toml", ".yaml", ".yml"];
/// 不是本仓库手写的文本：上游补丁、逐字节等于上游发布物的 vendor、打包产物与锁文件。
const GENERATED: &[&str] = &["/assets/", "/vendor/", "-lock."];

/// 一次构建的多模式匹配器：每行只扫一遍，耗时不随名单长度成倍增长。
pub(super) struct Matcher<'a> {
    names: Vec<(&'a str, &'a str)>,
    automaton: AhoCorasick,
}

impl<'a> Matcher<'a> {
    pub(super) fn new(names: &[(&'a str, &'a str)]) -> Result<Self> {
        let automaton = AhoCorasick::new(names.iter().map(|(name, _)| name))?;
        Ok(Self {
            names: names.to_vec(),
            automaton,
        })
    }

    /// 这一行提到的（旧名, 现行写法），按名单顺序，每个名字一次；名字两端是标识符字符时按整词匹配。
    pub(super) fn found(&self, line: &str) -> Vec<(&'a str, &'a str)> {
        let mut hits = BTreeSet::new();
        for found in self.automaton.find_overlapping_iter(line) {
            let index = found.pattern().as_usize();
            if bounded(line, self.names[index].0, found.start(), found.end()) {
                hits.insert(index);
            }
        }
        hits.into_iter().map(|index| self.names[index]).collect()
    }
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut documents = Vec::new();
    for path in tracked.files().filter(|path| is_scanned(path)) {
        let source = read(root, path)?;
        let text = match path.ends_with(".rs") {
            true => comments_and_strings(&source),
            false => source,
        };
        documents.push((path.to_owned(), text));
    }
    let removed: Vec<(&str, &str)> = REMOVED
        .iter()
        .copied()
        .chain(renames().map(|(name, current, _)| (*name, *current)))
        .collect();
    let matcher = Matcher::new(&removed)?;
    let mut failures = Vec::new();
    if tracked.is_file(UPGRADING) {
        let source = read(root, UPGRADING)?;
        documents.push((UPGRADING.to_owned(), after_blocks(&source)));
        let sections: Vec<(&str, &str)> = CURRENT_SECTIONS
            .iter()
            .copied()
            .chain(renames().map(|(name, _, section)| (*name, *section)))
            .collect();
        failures.extend(upgrading_links::check(&source, &matcher, &sections));
    }
    failures.extend(report(&matcher, &documents));
    Ok(failures)
}

/// 现行 Markdown、脚本与配置，以及生产 Rust 源码；历史记录、上游副本与生成文件不扫。
pub(super) fn is_scanned(path: &str) -> bool {
    if HISTORY.iter().any(|history| path.starts_with(history)) || !tracked::is_authored(path) {
        return false;
    }
    let text = TEXT_EXTENSIONS
        .iter()
        .any(|extension| path.ends_with(extension))
        && !GENERATED.iter().any(|part| path.contains(part));
    path.ends_with(".md") || text || is_production_rust(path)
}

/// 只留上一个非空行以「改后」开头的代码块正文，其余行置空，报告里的行号仍是源文件行号。
pub(super) fn after_blocks(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut kept = vec![""; lines.len()];
    for fence in markdown::outline(source).fences {
        let opening = fence.line.saturating_sub(1).min(lines.len());
        let label = lines[..opening]
            .iter()
            .rev()
            .map(|line| line.trim())
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        if !label.starts_with(AFTER) {
            continue;
        }
        let start = (opening + 1).min(lines.len());
        let end = (start + fence.body.lines().count()).min(lines.len());
        kept[start..end].copy_from_slice(&lines[start..end]);
    }
    kept.join("\n")
}

/// xtask 的源码要描述名单本身，测试要构造旧写法，都不是面向应用的文本。
pub(super) fn is_production_rust(path: &str) -> bool {
    const SKIPPED: &[&str] = &["third_party/", "tools/xtask/", "fuzz/"];
    let name = path.rsplit('/').next().unwrap_or(path);
    path.ends_with(".rs")
        && !SKIPPED.iter().any(|prefix| path.starts_with(prefix))
        && !path.starts_with("tests/")
        && !path.contains("/tests/")
        && name != "tests.rs"
        && !name.ends_with("_tests.rs")
}

#[cfg(test)]
pub(super) fn check(
    removed: &[(&str, &str)],
    documents: &[(String, String)],
) -> Result<Vec<String>> {
    Ok(report(&Matcher::new(removed)?, documents))
}

fn report(matcher: &Matcher, documents: &[(String, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (document, source) in documents {
        let lines = source.lines().enumerate();
        for (index, line) in lines.filter(|(_, line)| !line.trim().is_empty()) {
            for (name, current) in matcher.found(line) {
                failures.push(format!(
                    "{document}:{}: mentions the removed API `{name}`; write `{current}`",
                    index + 1
                ));
            }
        }
    }
    failures
}

fn bounded(line: &str, name: &str, start: usize, end: usize) -> bool {
    let bounded_start = is_word(name.chars().next());
    let bounded_end = is_word(name.chars().next_back());
    let before = line[..start].chars().next_back();
    let after = line[end..].chars().next();
    !(bounded_start && is_word(before)) && !(bounded_end && is_word(after))
}

fn is_word(character: Option<char>) -> bool {
    character.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 只留 Rust 源码的注释与字符串字面量，代码换成空格，行号不变；内联的 `#[cfg(test)] mod .. {` 之后是测试，置空。
pub(super) fn comments_and_strings(source: &str) -> String {
    let mut kept = Vec::new();
    let mut state = Lexer::Code;
    let mut testing = false;
    let lines: Vec<&str> = source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let next = lines.get(index + 1).map_or("", |next| next.trim_start());
        if line.trim() == "#[cfg(test)]"
            && next.starts_with("mod ")
            && next.trim_end().ends_with('{')
        {
            testing = true;
        }
        let text = state.line(line);
        kept.push(if testing { String::new() } else { text });
    }
    kept.join("\n")
}

/// 跨行的状态：块注释与普通字符串可以跨行，原始字符串记下结尾 `#` 的个数。
#[derive(Clone, Copy)]
enum Lexer {
    Code,
    Block,
    Text,
    Raw(usize),
}

impl Lexer {
    fn line(&mut self, line: &str) -> String {
        let characters: Vec<char> = line.chars().collect();
        let mut kept = String::new();
        let mut at = 0;
        while at < characters.len() {
            let character = characters[at];
            let next = characters.get(at + 1).copied();
            match *self {
                Lexer::Block if character == '*' && next == Some('/') => {
                    *self = Lexer::Code;
                    at += 1;
                }
                Lexer::Block => kept.push(character),
                Lexer::Text if character == '\\' => {
                    kept.extend(next);
                    at += 1;
                }
                Lexer::Text if character == '"' => {
                    *self = Lexer::Code;
                    kept.push(' ');
                }
                Lexer::Text => kept.push(character),
                Lexer::Raw(hashes) if character == '"' && closes(&characters[at + 1..], hashes) => {
                    *self = Lexer::Code;
                    kept.push(' ');
                    at += hashes;
                }
                Lexer::Raw(_) => kept.push(character),
                Lexer::Code => at = self.code(&characters, at, &mut kept),
            }
            at += 1;
        }
        if matches!(self, Lexer::Text | Lexer::Raw(_) | Lexer::Block) {
            kept.push(' ');
        }
        kept
    }

    /// 代码里的一个字符：进入注释或字符串时切换状态；返回最后消耗的位置。
    fn code(&mut self, characters: &[char], at: usize, kept: &mut String) -> usize {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        match (character, next) {
            ('/', Some('/')) => {
                kept.extend(&characters[at..]);
                characters.len()
            }
            ('/', Some('*')) => {
                *self = Lexer::Block;
                at + 1
            }
            ('"', _) => {
                *self = Lexer::Text;
                kept.push(' ');
                at
            }
            ('r', Some('"' | '#')) if !continues_identifier(characters, at) => {
                let hashes = characters[at + 1..]
                    .iter()
                    .take_while(|c| **c == '#')
                    .count();
                match characters.get(at + 1 + hashes) {
                    Some('"') => {
                        *self = Lexer::Raw(hashes);
                        kept.push(' ');
                        at + 1 + hashes
                    }
                    _ => at,
                }
            }
            ('\'', _) => {
                kept.push(' ');
                char_literal_end(characters, at)
            }
            _ => {
                kept.push(' ');
                at
            }
        }
    }
}

fn closes(rest: &[char], hashes: usize) -> bool {
    rest.len() >= hashes && rest[..hashes].iter().all(|c| *c == '#')
}

fn continues_identifier(characters: &[char], at: usize) -> bool {
    at > 0 && (characters[at - 1].is_alphanumeric() || characters[at - 1] == '_')
}

/// `'"'`、`'\''` 这类字符字面量跳到结尾的 `'`；生命周期 `'a` 原样跳过一个字符。
fn char_literal_end(characters: &[char], at: usize) -> usize {
    match (
        characters.get(at + 1),
        characters.get(at + 2),
        characters.get(at + 3),
    ) {
        (Some('\\'), Some(_), _) => characters[at + 3..]
            .iter()
            .position(|c| *c == '\'')
            .map_or(at, |offset| at + 3 + offset),
        (Some(_), Some('\''), _) => at + 2,
        _ => at,
    }
}
