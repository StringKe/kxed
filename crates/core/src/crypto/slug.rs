/// `app.name` 最大字节数（trim 后）。
pub const MAX_APP_NAME_BYTES: usize = 128;
/// `app.slug` 与派生 Cookie 前缀最大字节数。
pub const MAX_APP_SLUG_BYTES: usize = 32;
/// 混合 ASCII 与非 ASCII 名称时 ASCII 片段上限，为 `_` 与 8 位哈希留足空间。
const MAX_MIXED_ASCII_BYTES: usize = 23;
const HASH_HEX_LEN: usize = 8;

/// 校验显式 `app.slug`：`1..=32` 字节的 `[a-z0-9_]`，且不以 `_` 开头或结尾。
pub fn is_valid_app_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_APP_SLUG_BYTES
        && !slug.starts_with('_')
        && !slug.ends_with('_')
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// 从 `app.name` 确定性派生合法 slug，保证集群所有节点一致且不同语言应用名同域不碰撞。
pub fn slugify_app_name(name: &str) -> String {
    let trimmed = name.trim();
    let ascii = normalize_ascii_fragment(trimmed);
    if trimmed.is_ascii() && !ascii.is_empty() {
        return truncate_slug(&ascii, MAX_APP_SLUG_BYTES);
    }
    let hash = blake3::hash(trimmed.as_bytes()).to_hex();
    let suffix = &hash[..HASH_HEX_LEN];
    if ascii.is_empty() {
        return format!("app_{suffix}");
    }
    let head = truncate_slug(&ascii, MAX_MIXED_ASCII_BYTES);
    format!("{head}_{suffix}")
}

/// 为逻辑 Cookie 名拼接前缀，并把 RFC 6265 安全前缀 `__Host-` / `__Secure-` 保持在最前。
pub fn format_cookie_name(prefix: Option<&str>, logical: &str) -> String {
    let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty()) else {
        return logical.to_owned();
    };
    if let Some(rest) = logical.strip_prefix("__Host-") {
        format!("__Host-{prefix}_{rest}")
    } else if let Some(rest) = logical.strip_prefix("__Secure-") {
        format!("__Secure-{prefix}_{rest}")
    } else {
        format!("{prefix}_{logical}")
    }
}

/// 为通用命名空间或键前缀拼接应用前缀；未配置前缀时使用 `"kxed"` 兜底，供 Redis、Task、MQ 等组件统一复用。
pub fn format_prefixed_name(prefix: Option<&str>, separator: &str, suffix: &str) -> String {
    let head = prefix.filter(|prefix| !prefix.is_empty()).unwrap_or("kxed");
    format!("{head}{separator}{suffix}")
}

fn normalize_ascii_fragment(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_APP_SLUG_BYTES));
    let mut prev_sep = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn truncate_slug(ascii: &str, max_bytes: usize) -> String {
    let end = ascii.len().min(max_bytes);
    ascii[..end].trim_end_matches('_').to_owned()
}
