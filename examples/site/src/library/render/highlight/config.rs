//! TOML 与 YAML：逐行认出表头与键，值部分交给配置语言的值词法。

use super::{is_word, scan, span, take, CONFIG};

pub(super) fn per_line(code: &str, line: fn(&str, &mut String)) -> String {
    let mut out = String::with_capacity(code.len() * 2);
    for (index, text) in code.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        line(text, &mut out);
    }
    out
}

pub(super) fn toml_line(line: &str, out: &mut String) {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    out.push_str(indent);
    if trimmed.starts_with('[') {
        let end = trimmed.find(']').map_or(trimmed.len(), |at| at + 1);
        let end = if trimmed[end..].starts_with(']') {
            end + 1
        } else {
            end
        };
        span(out, "t", &trimmed[..end]);
        out.push_str(&scan(&trimmed[end..], &CONFIG));
    } else {
        key_value(trimmed, '=', out);
    }
}

pub(super) fn yaml_line(line: &str, out: &mut String) {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    out.push_str(indent);
    let (dash, body) = match trimmed.strip_prefix("- ") {
        Some(body) => ("- ", body),
        None => ("", trimmed),
    };
    out.push_str(dash);
    key_value(body, ':', out);
}

/// `键 = 值` 或 `键: 值`：键着色，值按配置语言的值词法扫描；没有键就整行当值。
fn key_value(text: &str, separator: char, out: &mut String) {
    let key_end = take(text, 0, |character| {
        is_word(character) || "-.\"".contains(character)
    });
    let after = text[key_end..].trim_start();
    if key_end > 0 && after.starts_with(separator) && !text.starts_with('#') {
        span(out, "a", &text[..key_end]);
        out.push_str(&scan(&text[key_end..], &CONFIG));
    } else {
        out.push_str(&scan(text, &CONFIG));
    }
}
