//! 开启网络 SQL feature 的下游照抄 README「依赖补丁」节的补丁表，漏一项就静默用上未修复的上游版本，
//! 所以该节的代码块与表格都要覆盖根 manifest 的全部补丁；默认组合不需要补丁，「快速开始」不得带补丁表。

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

pub(super) const MANIFEST: &str = "Cargo.toml";
pub(super) const README: &str = "README.md";
const REPOSITORY: &str = "https://github.com/StringKe/kxed.git";
const SECTION: &str = "依赖补丁";
const QUICK_START: &str = "快速开始";
const PATCH_TABLE: &str = "[patch.crates-io]";

/// 根 manifest 没有补丁表时 README 也不该再提补丁表，由 `patch_retirement` 扫描全部文档，本规则不再适用。
pub(super) fn check(manifest: &str, readme: &str) -> Vec<String> {
    let expected = match root_patches(manifest) {
        Ok(Some(expected)) => expected,
        Ok(None) => return Vec::new(),
        Err(message) => return vec![format!("{MANIFEST}: {message}")],
    };
    let mut failures = Vec::new();
    let fences = toml_fences(readme);
    for fence in &fences {
        if fence.section == QUICK_START && fence.body.contains(PATCH_TABLE) {
            failures.push(format!("{README}:{}: section {QUICK_START} must not carry {PATCH_TABLE}; the default features need no patch, the table belongs in section {SECTION}", fence.line));
        }
    }
    let patched: Vec<_> = fences
        .iter()
        .filter(|fence| fence.section != QUICK_START && fence.body.contains(PATCH_TABLE))
        .collect();
    if !patched.iter().any(|fence| fence.section == SECTION) {
        failures.push(format!(
            "{README} section {SECTION} has no toml code block with {PATCH_TABLE}"
        ));
    }
    for fence in patched {
        failures.extend(
            fence_failures(&fence.body, &expected)
                .into_iter()
                .map(|problem| format!("{README}:{}: {problem}", fence.line)),
        );
    }
    let listed = table_crates(readme);
    for name in expected.difference(&listed) {
        failures.push(format!(
            "{README} section {SECTION} has no row for patched crate `{name}`"
        ));
    }
    failures
}

/// 解析失败时按有补丁表处理，错误由 [`check`] 报告一次。
pub(super) fn has_patch_table(manifest: &str) -> bool {
    !matches!(root_patches(manifest), Ok(None))
}

fn root_patches(manifest: &str) -> Result<Option<BTreeSet<String>>, String> {
    let table: toml::Table = manifest.parse().map_err(|error| format!("{error}"))?;
    let patches = table
        .get("patch")
        .and_then(|patch| patch.get("crates-io"))
        .and_then(toml::Value::as_table);
    Ok(patches.map(|patches| patches.keys().cloned().collect()))
}

fn fence_failures(fence: &str, expected: &BTreeSet<String>) -> Vec<String> {
    let table: toml::Table = match fence.parse() {
        Ok(table) => table,
        Err(error) => {
            return vec![format!(
                "the [patch.crates-io] block does not parse: {error}"
            )]
        }
    };
    let Some(patches) = table
        .get("patch")
        .and_then(|patch| patch.get("crates-io"))
        .and_then(toml::Value::as_table)
    else {
        return vec!["the [patch.crates-io] block has no patch table".to_owned()];
    };
    let listed: BTreeSet<String> = patches.keys().cloned().collect();
    let mut failures: Vec<String> = expected
        .difference(&listed)
        .map(|name| format!("[patch.crates-io] omits `{name}` that the root Cargo.toml patches"))
        .chain(listed.difference(expected).map(|name| {
            format!("[patch.crates-io] lists `{name}` that the root Cargo.toml does not patch")
        }))
        .collect();
    for (name, value) in patches {
        if value.get("git").and_then(toml::Value::as_str) != Some(REPOSITORY) {
            failures.push(format!(
                "[patch.crates-io] `{name}` must be {{ git = \"{REPOSITORY}\" }}"
            ));
        }
    }
    failures
}

struct Fence {
    line: usize,
    section: String,
    body: String,
}

/// 带行号与所在二级标题的 toml 代码块。
fn toml_fences(readme: &str) -> Vec<Fence> {
    let mut fences = Vec::new();
    let mut section = String::new();
    let mut heading: Option<String> = None;
    let mut open: Option<Fence> = None;
    for (event, range) in Parser::new(readme).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) => heading = Some(String::new()),
            Event::End(TagEnd::Heading(HeadingLevel::H2)) => {
                section = heading.take().unwrap_or_default().trim().to_owned()
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                if info.split([' ', ',']).next() == Some("toml") =>
            {
                open = Some(Fence {
                    line: line_of(readme, range.start),
                    section: section.clone(),
                    body: String::new(),
                });
            }
            Event::Text(text) | Event::Code(text) if heading.is_some() => {
                heading.as_mut().expect("inside a heading").push_str(&text)
            }
            Event::Text(text) => {
                if let Some(fence) = open.as_mut() {
                    fence.body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => fences.extend(open.take()),
            _ => {}
        }
    }
    fences
}

/// 「依赖补丁」一节里各表格行第一列的反引号 crate 名。
fn table_crates(readme: &str) -> BTreeSet<String> {
    let mut crates = BTreeSet::new();
    let mut section: Option<HeadingLevel> = None;
    let mut heading: Option<(HeadingLevel, String)> = None;
    let mut column = 0;
    let mut in_head = false;
    for event in Parser::new_ext(readme, pulldown_cmark::Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => heading = Some((level, String::new())),
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text)) = heading.take() {
                    if text.trim() == SECTION {
                        section = Some(level);
                    } else if section.is_some_and(|open| level <= open) {
                        section = None;
                    }
                }
            }
            Event::Text(text) | Event::Code(text) if heading.is_some() => {
                if let Some((_, title)) = heading.as_mut() {
                    title.push_str(&text);
                }
            }
            Event::Start(Tag::TableHead) => in_head = true,
            Event::End(TagEnd::TableHead) => in_head = false,
            Event::Start(Tag::TableRow) => column = 0,
            Event::End(TagEnd::TableCell) => column += 1,
            Event::Code(name) if section.is_some() && !in_head && column == 0 => {
                crates.insert(name.to_string());
            }
            _ => {}
        }
    }
    crates
}

pub(super) fn line_of(source: &str, offset: usize) -> usize {
    source[..offset].matches('\n').count() + 1
}
