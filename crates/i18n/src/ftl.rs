use std::collections::BTreeSet;

/// 从 FTL 源码提取出的单条消息摘要：供按前缀导出与词库完整性检查共用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedMessage {
    pub(crate) key: String,
    pub(crate) has_value: bool,
    pub(crate) variables: BTreeSet<String>,
}

/// 解析 FTL 源码中的顶层消息条目（忽略注释与 `-term` 术语），提取消息键、是否有主值以及全部外部变量名（`$var`）。
pub(crate) fn extract_messages(source: &str) -> Vec<ParsedMessage> {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut messages = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        let Some((key, rest)) = parse_message_header(line) else {
            index += 1;
            continue;
        };

        let mut value_lines = Vec::new();
        let mut attr_lines = Vec::new();
        let mut in_attr = false;

        if !rest.trim().is_empty() {
            value_lines.push(rest);
        }

        index += 1;
        while index < lines.len() {
            let next = lines[index];
            if next.is_empty() || next.starts_with(' ') || next.starts_with('\t') {
                let trimmed = next.trim_start();
                if is_attribute_header(trimmed) {
                    in_attr = true;
                    if let Some((_, attr_rest)) = trimmed.split_once('=') {
                        attr_lines.push(attr_rest);
                    }
                } else if in_attr {
                    attr_lines.push(next);
                } else {
                    value_lines.push(next);
                }
                index += 1;
            } else {
                break;
            }
        }

        let value_body = value_lines.join("\n");
        let has_value = !value_body.trim().is_empty();
        let mut variables = BTreeSet::new();
        collect_pattern_variables(&value_body, &mut variables);
        if !attr_lines.is_empty() {
            let attr_body = attr_lines.join("\n");
            collect_pattern_variables(&attr_body, &mut variables);
        }

        messages.push(ParsedMessage {
            key: key.to_owned(),
            has_value,
            variables,
        });
    }

    messages
}

fn parse_message_header(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let first = *bytes.first()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    let key = &line[..end];
    let after = line[end..].trim_start_matches([' ', '\t']);
    let rest = after.strip_prefix('=')?;
    Some((key, rest))
}

fn is_attribute_header(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('.') else {
        return false;
    };
    let bytes = rest.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    let mut end = 1;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    rest[end..].trim_start_matches([' ', '\t']).starts_with('=')
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// 在 Fluent pattern 文本中扫描所有 `{ ... }` placeable 里的外部变量引用 `$var`。
pub(crate) fn collect_pattern_variables(pattern: &str, out: &mut BTreeSet<String>) {
    let bytes = pattern.as_bytes();
    let mut cursor = 0;
    scan_pattern(bytes, &mut cursor, false, out);
}

fn scan_pattern(bytes: &[u8], cursor: &mut usize, stop_at_brace: bool, out: &mut BTreeSet<String>) {
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'{' => {
                *cursor += 1;
                scan_placeable(bytes, cursor, out);
            }
            b'}' if stop_at_brace => return,
            _ => {
                *cursor += 1;
            }
        }
    }
}

/// 扫描单个 `{ ... }` placeable：支持内联表达式、字符串字面量、嵌套 placeable 与 `->` 选择表达式。
fn scan_placeable(bytes: &[u8], cursor: &mut usize, out: &mut BTreeSet<String>) {
    let mut in_variants = false;
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'}' => {
                *cursor += 1;
                return;
            }
            b'"' if !in_variants => {
                skip_string_literal(bytes, cursor);
            }
            b'$' if !in_variants => {
                *cursor += 1;
                if let Some(name) = read_identifier(bytes, cursor) {
                    out.insert(name);
                }
            }
            b'-' if !in_variants && bytes.get(*cursor + 1) == Some(&b'>') => {
                *cursor += 2;
                in_variants = true;
            }
            b'{' => {
                *cursor += 1;
                scan_placeable(bytes, cursor, out);
            }
            b'[' if in_variants => {
                // 跳过变体键 `[one]` / `[other]`，之后继续以 pattern 模式扫描变体正文。
                while *cursor < bytes.len() && bytes[*cursor] != b']' {
                    *cursor += 1;
                }
                if *cursor < bytes.len() {
                    *cursor += 1;
                }
            }
            _ => {
                *cursor += 1;
            }
        }
    }
}

fn skip_string_literal(bytes: &[u8], cursor: &mut usize) {
    *cursor += 1; // opening `"`
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'\\' => {
                *cursor += 2;
            }
            b'"' => {
                *cursor += 1;
                return;
            }
            _ => {
                *cursor += 1;
            }
        }
    }
}

fn read_identifier(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    let first = *bytes.get(*cursor)?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let start = *cursor;
    *cursor += 1;
    while *cursor < bytes.len() && is_ident_continue(bytes[*cursor]) {
        *cursor += 1;
    }
    std::str::from_utf8(&bytes[start..*cursor])
        .ok()
        .map(str::to_owned)
}
