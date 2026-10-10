//! 破坏性变化的每一条都要链接到 UPGRADING 的对应小节，升级的人按链接拿到完整迁移步骤；
//! 锚点是否存在由链接检查负责。

use super::markdown::line_of;
use super::slug::slug;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

pub const CHANGELOG: &str = "CHANGELOG.md";
const SECTION: &str = "破坏性变化";
const UPGRADING: &str = "docs/UPGRADING.md#";
const UNRELEASED: &str = "Unreleased";

pub fn check(source: &str) -> Vec<String> {
    breaking_entries(source)
        .into_iter()
        .filter(|entry| entry.anchors.is_empty())
        .map(|entry| {
            format!(
                "{CHANGELOG}:{}: a {SECTION} entry has no link to {UPGRADING}<anchor>",
                entry.line
            )
        })
        .collect()
}

/// `## [Unreleased]` 下破坏性变化条目链接到的 UPGRADING 锚点；这些小节的引入提交行可以写 `Unreleased`。
pub fn unreleased_anchors(source: &str) -> BTreeSet<String> {
    breaking_entries(source)
        .into_iter()
        .filter(|entry| entry.release.trim_matches(['[', ']']) == UNRELEASED)
        .flat_map(|entry| entry.anchors)
        .collect()
}

struct Entry {
    line: usize,
    release: String,
    anchors: Vec<String>,
}

fn breaking_entries(source: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut heading: Option<(usize, String)> = None;
    let mut release = String::new();
    let mut section: Option<usize> = None;
    let mut depth = 0;
    let mut item: Option<Entry> = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some((level as usize, String::new()))
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text)) = heading.take() {
                    if level == 2 {
                        release = text.trim().to_owned();
                    }
                    if text.trim() == SECTION {
                        section = Some(level);
                    } else if section.is_some_and(|open| level <= open) {
                        section = None;
                    }
                }
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, title)) = heading.as_mut() {
                    title.push_str(&text);
                }
            }
            Event::Start(Tag::List(_)) => depth += 1,
            Event::End(TagEnd::List(_)) => depth -= 1,
            Event::Start(Tag::Item) if section.is_some() && depth == 1 => {
                item = Some(Entry {
                    line: line_of(source, range.start),
                    release: release.clone(),
                    anchors: Vec::new(),
                });
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some(entry) = item.as_mut() {
                    let target = dest_url.strip_prefix("./").unwrap_or(&dest_url);
                    let anchor = target.strip_prefix(UPGRADING).unwrap_or_default();
                    if !anchor.is_empty() {
                        let decoded = percent_decode_str(anchor).decode_utf8_lossy();
                        entry.anchors.push(slug(&decoded));
                    }
                }
            }
            Event::End(TagEnd::Item) if depth == 1 => entries.extend(item.take()),
            _ => {}
        }
    }
    entries
}
