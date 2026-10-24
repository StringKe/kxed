//! 删除或改名的公开 API 散在教程、合同、README、告警、看板、脚本、配置与源码注释里，手工清零总会漏；按名单扫描现行
//! Markdown、脚本与配置全文，以及生产 `.rs` 的注释与字符串字面量。历史记录（CHANGELOG、UPGRADING、verification）照旧保留原文，
//! UPGRADING「改后」的代码块会被读者照抄，按现行写法检查，散文与「迁移」列由 `upgrading_links`、重复行由 `upgrading_duplicates` 核对。

use super::patch_retirement::HISTORY;
use super::renames::{renames, CURRENT_SECTIONS, INTERNAL, REMOVED};
use super::rust_text::{split, RustText};
use super::{
    code_identifiers, markdown, read, tracked, upgrading_duplicates, upgrading_links, Tracked,
};
use aho_corasick::AhoCorasick;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const UPGRADING: &str = "docs/UPGRADING.md";
const TABLES: &str = "tools/xtask/src/docs_check/renames";
const AFTER: &str = "改后";
/// 整份文本按现行写法检查的脚本、前端源码、看板与配置。
const TEXT_EXTENSIONS: &[&str] = &[".sh", ".ts", ".mjs", ".json", ".toml", ".yaml", ".yml"];
/// 不是本仓库手写的文本：上游补丁、逐字节等于上游发布物的 vendor、打包产物与锁文件。
const GENERATED: &[&str] = &["/assets/", "/vendor/", "-lock."];
/// 检测未改名的旧表结构要按旧列名查目录：只放行这些文件里整个字面量就是旧列名的字符串，注释与其余字面量照常检查。
const LEGACY_SCHEMA: &[(&str, &[&str])] = &[
    (
        "capabilities/task/src/storage/sql/schema/catalog.rs",
        &["due_unix_millis", "dead_unix_millis", "until_unix_millis"],
    ),
    (
        "plugins/auth/src/stateful/store/sql/schema.rs",
        &["idle_seconds"],
    ),
];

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

/// 按路径读一次的文本，Rust 文件另带一次拆好的 [`RustText`]，供本规则与 `code_identifiers` 共用。
pub(super) struct Source {
    pub(super) path: String,
    pub(super) text: String,
    pub(super) rust: Option<RustText>,
}

/// 本规则与 `code_identifiers` 要扫的全部文件。
pub(super) fn sources(root: &Path, tracked: &Tracked) -> Result<Vec<Source>> {
    let mut sources = Vec::new();
    for path in tracked
        .files()
        .filter(|path| is_scanned(path) || code_identifiers::is_scanned(path))
    {
        let text = read(root, path)?;
        let rust = path.ends_with(".rs").then(|| split(&text));
        sources.push(Source {
            path: path.to_owned(),
            text,
            rust,
        });
    }
    Ok(sources)
}

pub(super) fn run(root: &Path, tracked: &Tracked, sources: &[Source]) -> Result<Vec<String>> {
    let removed: Vec<(&str, &str)> = REMOVED
        .iter()
        .copied()
        .chain(renames().map(|(name, current, _)| (*name, *current)))
        .collect();
    let scanned: Vec<(&str, &str)> = removed
        .iter()
        .copied()
        .chain(INTERNAL.iter().copied())
        .collect();
    let mut failures = chained(&scanned);
    let upgrading = match tracked.is_file(UPGRADING) {
        true => Some(read(root, UPGRADING)?),
        false => None,
    };
    if let Some(source) = &upgrading {
        let sections: Vec<(&str, &str)> = CURRENT_SECTIONS
            .iter()
            .copied()
            .chain(renames().map(|(name, _, section)| (*name, *section)))
            .collect();
        let matcher = Matcher::new(&removed)?;
        failures.extend(upgrading_links::check(source, &matcher, &sections));
        failures.extend(upgrading_duplicates::check(source, &matcher));
    }
    let after = upgrading.as_deref().map(after_blocks);
    let legacy: Vec<(&str, String)> = sources
        .iter()
        .filter_map(|source| {
            Some((
                source.path.as_str(),
                legacy_prose(&source.path, &source.text)?,
            ))
        })
        .collect();
    let documents: Vec<(&str, &str)> = sources
        .iter()
        .filter(|source| is_scanned(&source.path))
        .filter(|source| !legacy.iter().any(|(path, _)| *path == source.path))
        .map(|source| match &source.rust {
            Some(rust) => (source.path.as_str(), rust.prose.as_str()),
            None => (source.path.as_str(), source.text.as_str()),
        })
        .chain(legacy.iter().map(|(path, prose)| (*path, prose.as_str())))
        .chain(after.as_deref().map(|after| (UPGRADING, after)))
        .collect();
    failures.extend(report(&Matcher::new(&scanned)?, &documents));
    Ok(failures)
}

/// 现行写法本身又被改名时，报告里的「write」会把读者引到另一个旧名；现行写法原样或去掉 `Type::` 前缀后都不能是任一条目的旧名。
pub(super) fn chained(entries: &[(&str, &str)]) -> Vec<String> {
    let names: BTreeSet<&str> = entries.iter().map(|(name, _)| *name).collect();
    entries
        .iter()
        .filter(|(_, current)| names.contains(current) || names.contains(leaf(current)))
        .map(|(name, current)| format!("{TABLES}: `{name}` lists `{current}` as its current form, but `{current}` is itself renamed; write the name it was renamed to"))
        .collect()
}

/// `Type::method` 这类标识符路径的最后一段；不是标识符路径时原样返回。
fn leaf(name: &str) -> &str {
    let segments: Vec<&str> = name.split("::").collect();
    let identifiers = segments.iter().all(|segment| {
        segment.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
            && segment
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
    });
    match identifiers {
        true => segments[segments.len() - 1],
        false => name,
    }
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

/// [`LEGACY_SCHEMA`] 登记的文件：放行的字面量换成等长空白后再取生产部分的注释与字符串，行号不变；其余文件返回 `None`。
pub(super) fn legacy_prose(path: &str, text: &str) -> Option<String> {
    let (_, names) = LEGACY_SCHEMA.iter().find(|(file, _)| *file == path)?;
    let mut text = text.to_owned();
    for name in *names {
        text = text.replace(
            &format!("\"{name}\""),
            &format!("\"{}\"", " ".repeat(name.len())),
        );
    }
    Some(split(&text).prose)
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
    let documents: Vec<(&str, &str)> = documents
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    Ok(report(&Matcher::new(removed)?, &documents))
}

fn report(matcher: &Matcher, documents: &[(&str, &str)]) -> Vec<String> {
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
