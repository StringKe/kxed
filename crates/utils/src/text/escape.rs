//! HTML/XML 安全转义（无特殊字符零分配）与下载/存储文件名清洗。

use std::borrow::Cow;

/// 转义 HTML 文本与属性中的 5 个特殊字符：`&` `<` `>` `"` `'`（单引号编码为 `&#39;`）；无特殊字符时零分配。
pub fn escape_html(input: &str) -> Cow<'_, str> {
    escape_markup(input, "&#39;")
}

/// 转义 HTML 文本节点中的 3 个特殊字符：`&` `<` `>`；无特殊字符时零分配。
pub fn escape_html_text(input: &str) -> Cow<'_, str> {
    if !input.bytes().any(|b| matches!(b, b'&' | b'<' | b'>')) {
        return Cow::Borrowed(input);
    }
    let mut output = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            other => output.push(other),
        }
    }
    Cow::Owned(output)
}

/// 转义 HTML 属性值（与 [`escape_html`] 一致，兼容双引号与单引号包裹的属性）。
pub fn escape_html_attr(input: &str) -> Cow<'_, str> {
    escape_html(input)
}

/// 转义 XML / SVG 文本与属性中的 5 个特殊字符：`&` `<` `>` `"` `'`（单引号编码为 `&apos;`）；无特殊字符时零分配。
pub fn escape_xml(input: &str) -> Cow<'_, str> {
    escape_markup(input, "&apos;")
}

/// 清洗文件名：剥离路径分隔符、控制字符、Windows 非法字符与前导 `.`，按字符数截断；结果为空时回退 `fallback`。
pub fn sanitize_filename(raw: &str, fallback: &str, max_chars: usize) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned
        .trim_start_matches(|ch: char| ch == '.' || ch.is_whitespace())
        .trim_end();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return fallback.to_owned();
    }
    let limited = super::truncate_chars(trimmed, max_chars).trim();
    if limited.is_empty() {
        fallback.to_owned()
    } else {
        limited.to_owned()
    }
}

/// 严格 ASCII 文件名清洗：仅保留 ASCII 字母数字与 `._-`，其余替换为 `_`，剥离前导 `.` 与连续 `_`。
pub fn sanitize_filename_ascii(raw: &str, fallback: &str, max_chars: usize) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            cleaned.push(ch);
        } else {
            cleaned.push('_');
        }
    }
    let trimmed = cleaned.trim_start_matches(['.', '_']).trim_end_matches('_');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return fallback.to_owned();
    }
    let limited = super::truncate_chars(trimmed, max_chars);
    if limited.is_empty() {
        fallback.to_owned()
    } else {
        limited.to_owned()
    }
}

fn escape_markup<'a>(input: &'a str, single_quote: &str) -> Cow<'a, str> {
    if !input
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return Cow::Borrowed(input);
    }
    let mut output = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str(single_quote),
            other => output.push(other),
        }
    }
    Cow::Owned(output)
}
