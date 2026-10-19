//! 破坏性变化的每一条都要链接到 UPGRADING 的对应小节，升级的人按链接拿到完整迁移步骤；
//! 其他分节的条目写出要应用改代码的措辞时同样要链接，否则 `cargo xtask upgrading --since` 列不出它。
//! 锚点是否存在由链接检查负责。每条与合同段落同一上限、同一数法：条目只写结论与链接，迁移细节留在 UPGRADING。

use super::markdown::line_of;
use super::paragraph_length::LIMIT;
use super::slug::slug;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

pub const CHANGELOG: &str = "CHANGELOG.md";
const SECTION: &str = "破坏性变化";
const UPGRADING: &str = "docs/UPGRADING.md#";
const UNRELEASED: &str = "Unreleased";
/// 要求已有应用改代码或手工处理的措辞；只收这类专指迁移动作的写法，「改用」这类也描述框架内部改动的词不收。
const MIGRATION: &[&str] = &["要自己", "的代码改", "需手工", "需要手工", "要手工"];
/// rebase 把两条条目拼进一行时留下的列表标记：标点之后紧跟 `- ` 不是正常写法。
const SPLICED: &[&str] = &["，- ", "。- ", "：- ", "；- "];

pub fn check(source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let entries = entries(source);
    for entry in &entries {
        let line = entry.line;
        let length = alphanumeric(&entry.text).chars().count();
        if length > LIMIT {
            failures.push(format!("{CHANGELOG}:{line}: an entry of {length} characters, inline code included; keep entries within {LIMIT}: one conclusion and a link, with the names and steps in the linked {UPGRADING}<anchor> section"));
        }
        if !entry.anchors.is_empty() {
            continue;
        }
        if entry.breaking {
            failures.push(format!(
                "{CHANGELOG}:{line}: a {SECTION} entry has no link to {UPGRADING}<anchor>"
            ));
        } else if let Some(phrase) = MIGRATION
            .iter()
            .find(|phrase| entry.text.contains(**phrase))
        {
            failures.push(format!("{CHANGELOG}:{line}: an entry outside {SECTION} asks applications to change code (`{phrase}`) but has no link to {UPGRADING}<anchor>; add an UPGRADING section and link it, or move the entry to {SECTION}"));
        }
    }
    failures.extend(spliced(&entries));
    failures
}

/// 同一版本同一分节里，一条的文字（只数字母、数字与汉字）与另一条相同或整条出现在另一条里，报含有它的那条；
/// 条目中间出现列表标记的同样失败。两种都是 rebase 拼接的残片，留着会让读者以为是两项变化。
fn spliced(entries: &[Entry]) -> Vec<String> {
    let mut failures: Vec<(usize, String)> = Vec::new();
    for entry in entries {
        if let Some(marker) = SPLICED.iter().find(|marker| entry.text.contains(**marker)) {
            let marker = marker.trim_end();
            failures.push((entry.line, format!("{CHANGELOG}:{}: an entry continues with the list marker `{marker}` mid-line, the leftover of two entries spliced together; keep each entry on its own line and delete the duplicate", entry.line)));
        }
    }
    let texts: Vec<String> = entries
        .iter()
        .map(|entry| alphanumeric(&entry.text))
        .collect();
    for (left, entry) in entries.iter().enumerate() {
        for (right, other) in entries.iter().enumerate().skip(left + 1) {
            let (outer, inner) = (&texts[left], &texts[right]);
            if entry.release != other.release
                || entry.section != other.section
                || outer.is_empty()
                || inner.is_empty()
            {
                continue;
            }
            if outer == inner {
                failures.push((other.line, format!("{CHANGELOG}:{}: repeats the entry at {CHANGELOG}:{} in the same section; keep one of them", other.line, entry.line)));
            } else if outer.contains(inner.as_str()) {
                failures.push((entry.line, format!("{CHANGELOG}:{}: contains the whole entry at {CHANGELOG}:{} of the same section; delete the copied part", entry.line, other.line)));
            } else if inner.contains(outer.as_str()) {
                failures.push((other.line, format!("{CHANGELOG}:{}: contains the whole entry at {CHANGELOG}:{} of the same section; delete the copied part", other.line, entry.line)));
            }
        }
    }
    failures.sort();
    failures.dedup();
    failures.into_iter().map(|(_, failure)| failure).collect()
}

fn alphanumeric(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

/// `## [Unreleased]` 下破坏性变化条目链接到的 UPGRADING 锚点；这些小节的引入提交行可以写 `Unreleased`。
pub fn unreleased_anchors(source: &str) -> BTreeSet<String> {
    entries(source)
        .into_iter()
        .filter(|entry| entry.breaking && entry.release.trim_matches(['[', ']']) == UNRELEASED)
        .flat_map(|entry| entry.anchors)
        .collect()
}

struct Entry {
    line: usize,
    release: String,
    /// 所在的三级标题，如「新增」「变更」。
    section: String,
    breaking: bool,
    text: String,
    anchors: Vec<String>,
}

/// 全部顶层列表项，嵌套子项的文字与链接并入所属的顶层项。
fn entries(source: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut heading: Option<(usize, String)> = None;
    let mut release = String::new();
    let mut subsection = String::new();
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
                        subsection.clear();
                    } else if level == 3 {
                        subsection = text.trim().to_owned();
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
                } else if let Some(entry) = item.as_mut() {
                    entry.text.push_str(&text);
                }
            }
            Event::Start(Tag::List(_)) => depth += 1,
            Event::End(TagEnd::List(_)) => depth -= 1,
            Event::Start(Tag::Item) if depth == 1 => {
                item = Some(Entry {
                    line: line_of(source, range.start),
                    release: release.clone(),
                    section: subsection.clone(),
                    breaking: section.is_some(),
                    text: String::new(),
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
