/// 两段式快慢路径文本转义（转义 `&` `<` `>`），首次命中即从命中位置切入，避免二次扫描前缀。
#[inline]
pub fn escape_text_into(out: &mut String, input: &str) {
    if input.is_empty() {
        return;
    }
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if matches!(bytes[i], b'&' | b'<' | b'>') {
            escape_text_from(out, input, i);
            return;
        }
        i += 1;
    }
    out.push_str(input);
}

#[inline]
fn escape_text_from(out: &mut String, input: &str, first: usize) {
    let bytes = input.as_bytes();
    out.reserve(bytes.len() + 8);
    if first > 0 {
        out.push_str(&input[..first]);
    }
    let mut last = first;
    let mut i = first;
    while i < bytes.len() {
        let esc = match bytes[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => {
                i += 1;
                continue;
            }
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        i += 1;
        last = i;
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// 两段式快慢路径属性转义（统一转义 `&` `<` `>` `"` `'`）。
#[inline]
pub fn escape_attr_into(out: &mut String, input: &str) {
    if input.is_empty() {
        return;
    }
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if matches!(bytes[i], b'&' | b'<' | b'>' | b'"' | b'\'') {
            escape_attr_from(out, input, i);
            return;
        }
        i += 1;
    }
    out.push_str(input);
}

#[inline]
fn escape_attr_from(out: &mut String, input: &str, first: usize) {
    let bytes = input.as_bytes();
    out.reserve(bytes.len() + 8);
    if first > 0 {
        out.push_str(&input[..first]);
    }
    let mut last = first;
    let mut i = first;
    while i < bytes.len() {
        let esc = match bytes[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => {
                i += 1;
                continue;
            }
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        i += 1;
        last = i;
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// 可逆 HTML 注释键编码（percent-encoding `%`、`-`、`>`、`<`），防止 `-->` 闭合注入并与浏览器 `decodeURIComponent` 精确互逆。
#[inline]
pub fn encode_comment_key_into(out: &mut String, input: &str) {
    if input.is_empty() {
        return;
    }
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if matches!(bytes[i], b'%' | b'-' | b'>' | b'<') {
            encode_comment_key_from(out, input, i);
            return;
        }
        i += 1;
    }
    out.push_str(input);
}

#[cold]
#[inline(never)]
fn encode_comment_key_from(out: &mut String, input: &str, first: usize) {
    let bytes = input.as_bytes();
    out.reserve(bytes.len() + 8);
    if first > 0 {
        out.push_str(&input[..first]);
    }
    let mut last = first;
    let mut i = first;
    while i < bytes.len() {
        let esc = match bytes[i] {
            b'%' => "%25",
            b'-' => "%2D",
            b'>' => "%3E",
            b'<' => "%3C",
            _ => {
                i += 1;
                continue;
            }
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        i += 1;
        last = i;
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// 校验动态属性名是否安全：
/// - 非空且仅含 ASCII 字母、数字、`-`、`_`、`:`、`.`、`@`（支持 Alpine `@click` / `:class` / `x-on:*`）；
/// - 严禁 HTML 内联 `on*` 事件属性（如 `onclick`/`onerror`），防止动态属性展开注入脚本。
pub fn is_safe_attr_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    let bytes = name.as_bytes();
    let first = bytes[0];
    let valid_first = first.is_ascii_alphabetic() || matches!(first, b':' | b'@' | b'_');
    if !valid_first {
        return false;
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.' | b'@'))
    {
        return false;
    }
    // 禁止原生内联事件属性 on*（但允许命名空间 `on:*` 经框架协议处理，此处动态 HTML 属性同样拦截纯 `on<alpha>`）
    if bytes.len() >= 3
        && bytes[0].eq_ignore_ascii_case(&b'o')
        && bytes[1].eq_ignore_ascii_case(&b'n')
        && bytes[2].is_ascii_alphabetic()
    {
        return false;
    }
    true
}

/// 校验 URL 属性值（`href`、`src`、`action`、`formaction` 等）是否安全，拦截 `javascript:` / `vbscript:` / 危险 `data:`。
#[inline]
pub fn is_safe_url(url: &str) -> bool {
    if !url.bytes().any(|b| b.is_ascii_control()) {
        return is_safe_url_clean(url.trim());
    }
    is_safe_url_slow(url)
}

#[cold]
#[inline(never)]
fn is_safe_url_slow(url: &str) -> bool {
    let cleaned: String = url.chars().filter(|c| !c.is_ascii_control()).collect();
    is_safe_url_clean(cleaned.trim())
}

#[inline]
fn is_safe_url_clean(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    // 相对路径、锚点、查询参数
    if trimmed.starts_with('/')
        || trimmed.starts_with('#')
        || trimmed.starts_with('?')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
    {
        return !trimmed.starts_with("//") || is_safe_scheme_prefix(trimmed);
    }
    // 检查是否存在 scheme（首个 `:` 出现在 `/` `?` `#` 之前）
    let colon_pos = trimmed.find(':');
    let delim_pos = trimmed.find(['/', '?', '#']);
    match (colon_pos, delim_pos) {
        (Some(c), Some(d)) if c < d => is_allowed_scheme(&trimmed[..c]),
        (Some(c), None) => is_allowed_scheme(&trimmed[..c]),
        _ => true,
    }
}

fn is_safe_scheme_prefix(_url: &str) -> bool {
    // 允许协议相对 URL（如 //cdn.example.com/a.js），不构成 javascript: 注入
    true
}

fn is_allowed_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("http")
        || scheme.eq_ignore_ascii_case("https")
        || scheme.eq_ignore_ascii_case("mailto")
        || scheme.eq_ignore_ascii_case("tel")
}

/// 判断属性名是否为 URL 敏感属性。
#[inline]
pub fn is_url_attr(name: &str) -> bool {
    name.eq_ignore_ascii_case("href")
        || name.eq_ignore_ascii_case("src")
        || name.eq_ignore_ascii_case("action")
        || name.eq_ignore_ascii_case("formaction")
        || name.eq_ignore_ascii_case("xlink:href")
}
