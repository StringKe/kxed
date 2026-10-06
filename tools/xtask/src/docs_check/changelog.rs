//! 破坏性变化的每一条都要链接到 UPGRADING 的对应小节，升级的人按链接拿到完整迁移步骤；
//! 锚点是否存在由链接检查负责。

use super::markdown::line_of;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

pub const CHANGELOG: &str = "CHANGELOG.md";
const SECTION: &str = "破坏性变化";
const UPGRADING: &str = "docs/UPGRADING.md#";

pub fn check(source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let mut heading: Option<(usize, String)> = None;
    let mut section: Option<usize> = None;
    let mut depth = 0;
    let mut item: Option<(usize, bool)> = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some((level as usize, String::new()))
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text)) = heading.take() {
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
                item = Some((line_of(source, range.start), false))
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some((_, linked)) = item.as_mut() {
                    let target = dest_url.strip_prefix("./").unwrap_or(&dest_url);
                    *linked |= target.starts_with(UPGRADING) && target.len() > UPGRADING.len();
                }
            }
            Event::End(TagEnd::Item) if depth == 1 => {
                if let Some((line, false)) = item.take() {
                    failures.push(format!(
                        "{CHANGELOG}:{line}: a {SECTION} entry has no link to {UPGRADING}<anchor>"
                    ));
                }
            }
            _ => {}
        }
    }
    failures
}
