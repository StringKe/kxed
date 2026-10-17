//! 跨文档的「第 N 节」引用要链到标题锚点：只链文件时，目标文档重排章节后节号静默过期，链接检查拦不住；
//! 带上锚点后，章节改名或删除由链接检查报出。

use super::markdown::{line_of, options};
use pulldown_cmark::{Event, Parser, Tag};

/// 链接与节号之间允许出现的连接字符。
const JOINERS: &[char] = &[' ', '，', ',', '的'];

pub(super) fn check(document: &str, source: &str) -> Vec<String> {
    Parser::new_ext(source, options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Link { dest_url, .. }) if is_bare_document(&dest_url) => {
                let after = source[range.end..].trim_start_matches(JOINERS);
                let number = section_number(after)?;
                Some((line_of(source, range.start), dest_url.to_string(), number))
            }
            _ => None,
        })
        .map(|(line, target, number)| format!("{document}:{line}: the reference to section {number} links {target} without its heading anchor; write [.. 第 {number} 节]({target}#<anchor>)"))
        .collect()
}

fn is_bare_document(target: &str) -> bool {
    target.ends_with(".md") && !target.contains('#') && !target.contains("://")
}

/// 「第 7.10 节」或英文版的「section 7.10」里的节号。
fn section_number(text: &str) -> Option<String> {
    let (rest, suffix) = match text.strip_prefix("第") {
        Some(rest) => (rest.trim_start(), Some("节")),
        None => (text.strip_prefix("section ")?, None),
    };
    let number: String = rest
        .chars()
        .take_while(|character| character.is_ascii_digit() || *character == '.')
        .collect();
    let number = number.trim_end_matches('.');
    if !number.starts_with(|character: char| character.is_ascii_digit()) {
        return None;
    }
    let tail = rest[number.len()..].trim_start();
    match suffix {
        Some(suffix) if !tail.starts_with(suffix) => None,
        _ => Some(number.to_owned()),
    }
}
