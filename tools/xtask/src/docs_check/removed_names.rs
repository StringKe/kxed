//! 删除或改名的公开 API 散在教程、合同、README、告警、看板、脚本、配置与源码注释里，手工清零总会漏；按名单扫描现行
//! Markdown、脚本与配置全文，以及生产 `.rs` 的注释与字符串字面量。历史记录（CHANGELOG、UPGRADING、verification）照旧保留原文，
//! UPGRADING「改后」的代码块会被读者照抄，按现行写法检查，散文与「迁移」列由 `upgrading_links`、重复行由 `upgrading_duplicates` 核对。

use super::patch_retirement::HISTORY;
use super::renames::{renames, CURRENT_SECTIONS, INTERNAL, REMOVED};
use super::rust_text::comments_and_strings;
use super::{markdown, read, tracked, upgrading_duplicates, upgrading_links, Tracked};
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
    let mut failures = Vec::new();
    if tracked.is_file(UPGRADING) {
        let source = read(root, UPGRADING)?;
        documents.push((UPGRADING.to_owned(), after_blocks(&source)));
        let sections: Vec<(&str, &str)> = CURRENT_SECTIONS
            .iter()
            .copied()
            .chain(renames().map(|(name, _, section)| (*name, *section)))
            .collect();
        let matcher = Matcher::new(&removed)?;
        failures.extend(upgrading_links::check(&source, &matcher, &sections));
        failures.extend(upgrading_duplicates::check(&source, &matcher));
    }
    let scanned: Vec<(&str, &str)> = removed
        .into_iter()
        .chain(INTERNAL.iter().copied())
        .collect();
    failures.extend(report(&Matcher::new(&scanned)?, &documents));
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
