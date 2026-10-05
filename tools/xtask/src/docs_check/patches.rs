//! README 的快速开始片段被下游原样复制，CI 的 readme-consumer 也按它构建；补丁表漏一项时，
//! 下游会静默用上未修复的上游版本，所以片段与「依赖补丁」表都要覆盖根 manifest 的全部补丁。

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

pub(super) const MANIFEST: &str = "Cargo.toml";
pub(super) const README: &str = "README.md";
const REPOSITORY: &str = "https://github.com/StringKe/kxed.git";
const SECTION: &str = "依赖补丁";

pub(super) fn check(manifest: &str, readme: &str) -> Vec<String> {
    let expected = match root_patches(manifest) {
        Ok(expected) => expected,
        Err(message) => return vec![format!("{MANIFEST}: {message}")],
    };
    let mut failures = Vec::new();
    let fences = patch_fences(readme);
    if fences.is_empty() {
        failures.push(format!(
            "{README} has no toml code block with [patch.crates-io]"
        ));
    }
    for (line, fence) in fences {
        failures.extend(
            fence_failures(&fence, &expected)
                .into_iter()
                .map(|problem| format!("{README}:{line}: {problem}")),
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

fn root_patches(manifest: &str) -> Result<BTreeSet<String>, String> {
    let table: toml::Table = manifest.parse().map_err(|error| format!("{error}"))?;
    let patches = table
        .get("patch")
        .and_then(|patch| patch.get("crates-io"))
        .and_then(toml::Value::as_table)
        .ok_or("has no [patch.crates-io] table")?;
    Ok(patches.keys().cloned().collect())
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

/// 带行号的 toml 代码块，只取内容里出现 `[patch.crates-io]` 的那些。
fn patch_fences(readme: &str) -> Vec<(usize, String)> {
    let mut fences = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for (event, range) in Parser::new(readme).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                if info.split([' ', ',']).next() == Some("toml") =>
            {
                open = Some((line_of(readme, range.start), String::new()));
            }
            Event::Text(text) => {
                if let Some((_, body)) = open.as_mut() {
                    body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((line, body)) = open.take() {
                    if body.contains("[patch.crates-io]") {
                        fences.push((line, body));
                    }
                }
            }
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
