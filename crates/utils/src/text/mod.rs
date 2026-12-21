//! 文本规范化、HTML/XML 转义、文件名清洗、安全截断、公式防注入清洗、敏感字段脱敏以及 URL / Host 规范化。

mod escape;
mod invisible;
mod mask;

pub use escape::{
    escape_html, escape_html_attr, escape_html_text, escape_xml, sanitize_filename,
    sanitize_filename_ascii,
};
pub use invisible::{
    contains_invisible_or_control, is_forbidden_identifier_char, is_invisible_or_bidi_char,
    is_safe_display_text, normalize_display_text, normalize_identifier,
    strip_invisible_and_control,
};
pub use mask::{mask_email, mask_phone, mask_token, mask_url_credentials};

use std::net::Ipv6Addr;
use std::str::FromStr;
use unicode_normalization::UnicodeNormalization;

/// 对文本执行 Unicode NFKC 兼容性规范化，消除全角字符与异形码位差异。
pub fn normalize_nfkc(input: &str) -> String {
    input.nfkc().collect()
}

/// 经 NFKC 规范化后提取 ASCII 标识符：非字母数字折为单个 `_`，去除首尾下划线。
pub fn clean_identifier(input: &str) -> String {
    ascii_words(input, '_')
}

/// 生成 URL 友好的小写连字符 Slug（经 NFKC 规范化，连续非字母数字折叠为单个 `-`）。
pub fn slugify(input: &str) -> String {
    ascii_words(input, '-')
}

fn ascii_words(input: &str, separator: char) -> String {
    let mut output = String::with_capacity(input.len());
    let mut between = false;
    for character in input.nfkc() {
        if character.is_ascii_alphanumeric() {
            if between {
                output.push(separator);
            }
            output.push(character.to_ascii_lowercase());
            between = false;
        } else {
            between = !output.is_empty();
        }
    }
    output
}

/// 按 UTF-8 字符数零分配截断字符串，保证不劈断多字节码位。
pub fn truncate_chars(input: &str, max_chars: usize) -> &str {
    if input.len() <= max_chars {
        return input;
    }
    match input.char_indices().nth(max_chars) {
        Some((byte_index, _)) => &input[..byte_index],
        None => input,
    }
}

/// 按 UTF-8 字节上限零分配截断字符串，向下回退到最近合法字符边界。
pub fn truncate_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    &input[..input.floor_char_boundary(max_bytes)]
}

/// 按字符上限截断并在发生截断时移除尾部空白并追加 `...`。
pub fn truncate_chars_with_ellipsis(input: &str, max_chars: usize) -> String {
    let head = truncate_chars(input, max_chars);
    if head.len() == input.len() {
        head.to_owned()
    } else {
        let head = head.trim_end();
        let mut preview = String::with_capacity(head.len() + 3);
        preview.push_str(head);
        preview.push_str("...");
        preview
    }
}

/// 判断文本单元格是否具备电子表格公式注入风险（豁免纯十进制有限带符号数字）。
pub fn is_formula_like_cell(cell: &str) -> bool {
    if !cell.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        return false;
    }
    !is_plain_signed_decimal(cell)
}

/// 对电子表格单元格防公式注入：危险前缀文本前置单引号 `'`，纯十进制有限数字原样保留。
pub fn sanitize_spreadsheet_cell(cell: &str) -> String {
    if is_formula_like_cell(cell) {
        format!("'{cell}")
    } else {
        cell.to_owned()
    }
}

/// 规范化主机名（去空白、小写、剥尾点与可选默认端口语法校验）；含控制字符或非法片段返回 `None`。
pub fn normalize_host(host: &str) -> Option<String> {
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|byte| byte <= 0x20 || byte == 0x7f) {
        return None;
    }
    if trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('@')
    {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (addr, tail) = rest.split_once(']')?;
        let parsed = Ipv6Addr::from_str(addr).ok()?;
        if tail.is_empty() {
            return Some(format!("[{parsed}]"));
        }
        let port = tail.strip_prefix(':')?;
        let port_num = port.parse::<u16>().ok()?;
        return Some(format!("[{parsed}]:{port_num}"));
    }
    let (name, port) = match trimmed.rsplit_once(':') {
        Some((left, right)) if !left.contains(':') => (left, Some(right.parse::<u16>().ok()?)),
        Some(_) => return None,
        None => (trimmed, None),
    };
    let clean_name = name.trim_end_matches('.').to_ascii_lowercase();
    if clean_name.is_empty()
        || !clean_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
        || clean_name.starts_with('.')
        || clean_name.contains("..")
    {
        return None;
    }
    match port {
        Some(port_num) => Some(format!("{clean_name}:{port_num}")),
        None => Some(clean_name),
    }
}

/// 规范化 HTTP(S) 或通用 URL：小写 scheme 与 host、去除默认端口、空路径补 `/` 并折叠双斜杠。
pub fn normalize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.contains("://") {
        return None;
    }
    let mut builder = crate::url::UrlBuilder::parse(trimmed).ok()?;
    builder = if builder.path_str().is_empty() {
        builder.path("/")
    } else {
        builder.normalize_path()
    };
    Some(builder.build())
}

fn is_plain_signed_decimal(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(['+', '-']) else {
        return false;
    };
    let all_digits =
        |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let valid_shape = match rest.split_once('.') {
        Some((whole, frac)) => all_digits(whole) && all_digits(frac),
        None => all_digits(rest),
    };
    valid_shape && text.parse::<f64>().is_ok_and(f64::is_finite)
}
