use super::HeadTagError;
use kxed_view_core::HtmlBuffer;
use std::collections::BTreeMap;

pub(super) fn validate_attributes(
    attributes: &BTreeMap<String, String>,
) -> Result<(), HeadTagError> {
    for name in attributes.keys() {
        if name.is_empty()
            || name.chars().any(|character| {
                let code = u32::from(character);
                let is_noncharacter = (0xFDD0..=0xFDEF).contains(&code) || code & 0xFFFE == 0xFFFE;
                character.is_whitespace()
                    || character.is_control()
                    || is_noncharacter
                    || matches!(character, '=' | '>' | '"' | '\'' | '<' | '/')
            })
        {
            return Err(HeadTagError::InvalidAttribute(name.clone()));
        }
    }
    Ok(())
}

pub(super) fn write_attributes(buf: &mut HtmlBuffer, attributes: &BTreeMap<String, String>) {
    for (name, value) in attributes {
        buf.push_static(" ");
        buf.push_attr_escaped(name);
        buf.push_static("=\"");
        buf.push_attr_escaped(value);
        buf.push_static("\"");
    }
}

pub(super) fn is_json_script(attributes: &BTreeMap<String, String>) -> bool {
    let Some(script_type) = attributes.get("type") else {
        return false;
    };
    let mime = script_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        mime.as_str(),
        "application/ld+json" | "application/json" | "importmap" | "speculationrules"
    ) || mime.ends_with("+json")
}

/// 普通 JS 脚本保留 `<` 运算符，只转义会闭合元素或切换 HTML script 解析状态的 `</script` 与 `<!--`。
pub(super) fn write_js_script_escaped(buf: &mut HtmlBuffer, content: &str) {
    let bytes = content.as_bytes();
    let mut cursor = 0usize;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let rest = &bytes[index..];
        let is_end_tag = rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"</script");
        let is_comment_open = rest.starts_with(b"<!--");
        if is_end_tag || is_comment_open {
            if cursor < index {
                buf.push_raw(&content[cursor..index]);
            }
            buf.push_static("\\x3c");
            cursor = index + 1;
        } else {
            buf.push_raw(&content[cursor..=index]);
            cursor = index + 1;
        }
    }
    if cursor < content.len() {
        buf.push_raw(&content[cursor..]);
    }
}

pub(super) fn write_raw_end_tag_escaped(
    buf: &mut HtmlBuffer,
    content: &str,
    needle_lower: &str,
    escaped_less_than: &'static str,
) {
    let needle_len = needle_lower.len();
    let bytes = content.as_bytes();
    let needle_bytes = needle_lower.as_bytes();
    let mut cursor = 0usize;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let rest = &bytes[index..];
        if rest.len() >= needle_len && rest[..needle_len].eq_ignore_ascii_case(needle_bytes) {
            if cursor < index {
                buf.push_raw(&content[cursor..index]);
            }
            buf.push_static(escaped_less_than);
            cursor = index + 1;
        } else {
            buf.push_raw(&content[cursor..=index]);
            cursor = index + 1;
        }
    }
    if cursor < content.len() {
        buf.push_raw(&content[cursor..]);
    }
}

pub(super) fn write_void_tag(
    buf: &mut HtmlBuffer,
    name: &'static str,
    attributes: &BTreeMap<String, String>,
) {
    buf.push_static("<");
    buf.push_static(name);
    if name == "meta" {
        if let Some(http_equiv) = attributes.get("http-equiv") {
            buf.push_static(" http-equiv=\"");
            buf.push_attr_escaped(http_equiv);
            buf.push_static("\"");
            for (key, value) in attributes {
                if key == "http-equiv" {
                    continue;
                }
                buf.push_static(" ");
                buf.push_attr_escaped(key);
                buf.push_static("=\"");
                buf.push_attr_escaped(value);
                buf.push_static("\"");
            }
            buf.push_static(">");
            return;
        }
    }
    write_attributes(buf, attributes);
    buf.push_static(">");
}
