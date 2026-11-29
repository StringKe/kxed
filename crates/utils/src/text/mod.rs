//! 文本规范化、安全截断、公式防注入清洗、敏感字段脱敏以及 URL / Host 规范化。

mod mask;

pub use mask::{mask_email, mask_phone, mask_token, mask_url_credentials};

use unicode_normalization::UnicodeNormalization;

/// 对文本执行 Unicode NFKC 兼容性规范化，消除全角字符与异形码位差异。
pub fn normalize_nfkc(input: &str) -> String {
    input.nfkc().collect()
}

/// 经 NFKC 规范化后提取 ASCII 标识符：非字母数字折为单个 `_`，去除首尾下划线。
pub fn clean_identifier(input: &str) -> String {
    let normalized = normalize_nfkc(input);
    let mut output = String::with_capacity(normalized.len());
    let mut last_sep = true;
    for character in normalized.chars() {
        if character.is_ascii_alphanumeric() {
            output.push(character.to_ascii_lowercase());
            last_sep = false;
        } else if !last_sep {
            output.push('_');
            last_sep = true;
        }
    }
    while output.ends_with('_') {
        output.pop();
    }
    output
}

/// 生成 URL 友好的小写连字符 Slug（经 NFKC 规范化，连续非字母数字折叠为单个 `-`）。
pub fn slugify(input: &str) -> String {
    let normalized = normalize_nfkc(input);
    let mut output = String::with_capacity(normalized.len());
    let mut last_dash = true;
    for character in normalized.chars() {
        if character.is_ascii_alphanumeric() {
            output.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            output.push('-');
            last_dash = true;
        }
    }
    while output.ends_with('-') {
        output.pop();
    }
    output
}

/// 按 UTF-8 字符数零分配截断字符串，保证不劈断多字节码位。
pub fn truncate_chars(input: &str, max_chars: usize) -> &str {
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
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// 按字符上限截断并在发生截断时移除尾部空白并追加 `...`。
pub fn truncate_chars_with_ellipsis(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    let head = truncate_chars(input, max_chars);
    format!("{}...", head.trim_end())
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
        if addr.is_empty()
            || !addr
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
        {
            return None;
        }
        let addr_lower = addr.to_ascii_lowercase();
        if tail.is_empty() {
            return Some(format!("[{addr_lower}]"));
        }
        let port = tail.strip_prefix(':')?;
        let port_num = port.parse::<u16>().ok()?;
        return Some(format!("[{addr_lower}]:{port_num}"));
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

/// 规范化 HTTP(S) 或通用 URL：小写 scheme 与 host、去除 `http:80` / `https:443` 默认端口、空路径补 `/`。
pub fn normalize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let scheme_lower = scheme.to_ascii_lowercase();
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(authority_end);
    let (userinfo, host_part) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let normalized_host = strip_default_port(&scheme_lower, &normalize_host(host_part)?);
    let (path, tail) = match suffix.find(['?', '#']) {
        Some(pos) => (&suffix[..pos], &suffix[pos..]),
        None => (suffix, ""),
    };
    let normalized_path = normalize_path(path);
    let mut output = String::with_capacity(trimmed.len() + 2);
    output.push_str(&scheme_lower);
    output.push_str("://");
    if let Some(user) = userinfo {
        output.push_str(user);
        output.push('@');
    }
    output.push_str(&normalized_host);
    output.push_str(&normalized_path);
    output.push_str(tail);
    Some(output)
}

fn strip_default_port(scheme: &str, host: &str) -> String {
    let default_port = match scheme {
        "http" | "ws" => Some(":80"),
        "https" | "wss" => Some(":443"),
        _ => None,
    };
    if let Some(suffix) = default_port {
        if let Some(stripped) = host.strip_suffix(suffix) {
            return stripped.to_owned();
        }
    }
    host.to_owned()
}

fn normalize_path(path: &str) -> String {
    if path.is_empty() {
        return "/".to_owned();
    }
    let mut output = String::with_capacity(path.len());
    let mut prev_slash = false;
    for character in path.chars() {
        if character == '/' {
            if !prev_slash {
                output.push('/');
            }
            prev_slash = true;
        } else {
            output.push(character);
            prev_slash = false;
        }
    }
    output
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
