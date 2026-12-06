//! 文件上传的 MIME 与扩展名白名单解析及匹配逻辑。

use crate::sdui::schema::Closure;

/// `ImageUpload` 默认允许的图片 MIME 白名单。
pub const DEFAULT_IMAGE_MIME_TYPES: &[&str] =
    &["image/jpeg", "image/png", "image/webp", "image/gif"];

/// 将单个 accept 字符串（逗号分隔）、字符串切片或动态闭包转为规范化的白名单项列表。
pub trait IntoAccept {
    fn into_accept(self) -> Closure<Vec<String>>;
}

impl IntoAccept for &str {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(parse_accept_str(self))
    }
}

impl IntoAccept for String {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(parse_accept_str(&self))
    }
}

impl IntoAccept for Closure<String> {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::new(move |ctx| parse_accept_str(&self.get(ctx)))
    }
}

impl IntoAccept for &[&str] {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(normalize_items(self.iter().copied()))
    }
}

impl<const N: usize> IntoAccept for &[&str; N] {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(normalize_items(self.iter().copied()))
    }
}

impl IntoAccept for Vec<&str> {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(normalize_items(self))
    }
}

impl IntoAccept for &[String] {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(normalize_items(self.iter().map(String::as_str)))
    }
}

impl IntoAccept for Vec<String> {
    fn into_accept(self) -> Closure<Vec<String>> {
        Closure::value(normalize_items(self.iter().map(String::as_str)))
    }
}

pub(super) fn parse_accept_str(raw: &str) -> Vec<String> {
    normalize_items(raw.split(','))
}

fn normalize_items<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    items
        .into_iter()
        .flat_map(|item| item.split(','))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 校验文件的 `content_type` 或文件名扩展名是否命中 accept 白名单（大小写不敏感）。
pub(super) fn matches_accept(accepted: &[String], content_type: &str, name: &str) -> bool {
    if accepted.is_empty() {
        return true;
    }
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let lower_name = name.trim().to_ascii_lowercase();
    accepted.iter().any(|rule| {
        let rule = rule.trim().to_ascii_lowercase();
        if rule.is_empty() {
            return false;
        }
        if rule == "*/*" {
            return true;
        }
        if let Some(prefix) = rule.strip_suffix("/*") {
            return !mime.is_empty()
                && mime
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'));
        }
        if rule.starts_with('.') {
            return lower_name.ends_with(&rule);
        }
        !mime.is_empty() && mime == rule
    })
}
