//! `Sec-CH-UA*` User-Agent Client Hints 结构化模型与 RFC 8941 Header 解析。

use axum::http::HeaderMap;
use kxed_utils::text::truncate_bytes;
use serde::{Deserialize, Serialize};

const MAX_HINT_HEADER_BYTES: usize = 1_024;
const MAX_BRAND_ITEMS: usize = 16;

/// `Sec-CH-UA` 与 `Sec-CH-UA-Full-Version-List` 中的单条品牌与版本条目。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BrandVersion {
    /// 浏览器或引擎品牌名。
    pub brand: String,
    /// 主版本或完整版本号。
    pub version: String,
}

impl BrandVersion {
    /// 创建一条品牌与版本记录。
    pub fn new(brand: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            brand: brand.into(),
            version: version.into(),
        }
    }
}

/// 现代浏览器发送的 `Sec-CH-UA*` User-Agent Client Hints 结构化集合。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ClientHints {
    /// `Sec-CH-UA` 品牌与主版本列表。
    pub brands: Vec<BrandVersion>,
    /// `Sec-CH-UA-Full-Version-List` 品牌与完整版本列表。
    pub full_version_list: Vec<BrandVersion>,
    /// `Sec-CH-UA-Mobile` 移动端指示（`?1` 为 `true`，`?0` 为 `false`）。
    pub mobile: Option<bool>,
    /// `Sec-CH-UA-Platform` 操作系统平台名。
    pub platform: Option<String>,
    /// `Sec-CH-UA-Platform-Version` 操作系统平台完整版本。
    pub platform_version: Option<String>,
    /// `Sec-CH-UA-Model` 真实设备型号（弥补 Chrome Android 冻结为 `K` 的型号）。
    pub model: Option<String>,
}

impl ClientHints {
    /// 创建空的 [`ClientHints`]。
    pub fn new() -> Self {
        Self::default()
    }

    /// 从 HTTP 请求头中提取全部 `Sec-CH-UA*` Client Hints 字段。
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let brands = header_str(headers, "sec-ch-ua")
            .map(parse_brand_list)
            .unwrap_or_default();
        let full_version_list = header_str(headers, "sec-ch-ua-full-version-list")
            .map(parse_brand_list)
            .unwrap_or_default();
        let mobile = header_str(headers, "sec-ch-ua-mobile").and_then(parse_sf_bool);
        let platform = header_str(headers, "sec-ch-ua-platform").and_then(parse_sf_string);
        let platform_version =
            header_str(headers, "sec-ch-ua-platform-version").and_then(parse_sf_string);
        let model = header_str(headers, "sec-ch-ua-model").and_then(parse_sf_string);
        Self {
            brands,
            full_version_list,
            mobile,
            platform,
            platform_version,
            model,
        }
    }

    /// 是否未携带任何 Client Hints 字段。
    pub fn is_empty(&self) -> bool {
        self.brands.is_empty()
            && self.full_version_list.is_empty()
            && self.mobile.is_none()
            && self.platform.is_none()
            && self.platform_version.is_none()
            && self.model.is_none()
    }

    #[must_use]
    pub fn with_brands(mut self, brands: Vec<BrandVersion>) -> Self {
        self.brands = brands;
        self
    }

    #[must_use]
    pub fn with_full_version_list(mut self, list: Vec<BrandVersion>) -> Self {
        self.full_version_list = list;
        self
    }

    #[must_use]
    pub fn with_mobile(mut self, mobile: bool) -> Self {
        self.mobile = Some(mobile);
        self
    }

    #[must_use]
    pub fn with_platform(mut self, platform: impl Into<String>) -> Self {
        self.platform = Some(platform.into());
        self
    }

    #[must_use]
    pub fn with_platform_version(mut self, version: impl Into<String>) -> Self {
        self.platform_version = Some(version.into());
        self
    }

    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// 生成有界的缓存键分量，避免异常超长 Client Hints 占用过多缓存内存。
    pub(crate) fn cache_key(&self, max_bytes: usize) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut key = String::with_capacity(96);
        append_brands(&mut key, "f=", &self.full_version_list);
        append_brands(&mut key, ";b=", &self.brands);
        if let Some(mobile) = self.mobile {
            key.push_str(if mobile { ";m=1" } else { ";m=0" });
        }
        if let Some(platform) = &self.platform {
            key.push_str(";p=");
            key.push_str(platform);
        }
        if let Some(version) = &self.platform_version {
            key.push_str(";pv=");
            key.push_str(version);
        }
        if let Some(model) = &self.model {
            key.push_str(";md=");
            key.push_str(model);
        }
        if key.len() > max_bytes {
            truncate_bytes(&key, max_bytes).to_owned()
        } else {
            key
        }
    }
}

fn append_brands(target: &mut String, prefix: &str, list: &[BrandVersion]) {
    if list.is_empty() {
        return;
    }
    target.push_str(prefix);
    for (index, item) in list.iter().take(MAX_BRAND_ITEMS).enumerate() {
        if index > 0 {
            target.push(',');
        }
        target.push_str(&item.brand);
        target.push('/');
        target.push_str(&item.version);
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(name)?.to_str().ok()?;
    Some(truncate_bytes(raw, MAX_HINT_HEADER_BYTES))
}

fn parse_sf_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "?1" | "1" | "true" => Some(true),
        "?0" | "0" | "false" => Some(false),
        _ => None,
    }
}

fn parse_sf_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let decoded = if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        unescape_quoted(&trimmed[1..trimmed.len() - 1])
    } else {
        trimmed.to_owned()
    };
    let clean = decoded.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

fn parse_brand_list(raw: &str) -> Vec<BrandVersion> {
    let mut items = Vec::new();
    for segment in split_outside_quotes(raw, ',') {
        if items.len() >= MAX_BRAND_ITEMS {
            break;
        }
        let mut parts = split_outside_quotes(segment, ';');
        let Some(brand_raw) = parts.next() else {
            continue;
        };
        let Some(brand) = parse_sf_string(brand_raw) else {
            continue;
        };
        let mut version = String::new();
        for param in parts {
            let trimmed = param.trim();
            if let Some((key, value)) = trimmed.split_once('=') {
                if key.trim().eq_ignore_ascii_case("v") {
                    version = parse_sf_string(value).unwrap_or_default();
                    break;
                }
            }
        }
        items.push(BrandVersion { brand, version });
    }
    items
}

fn split_outside_quotes(input: &str, delimiter: char) -> impl Iterator<Item = &str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
        } else if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == delimiter && !in_quotes {
            parts.push(&input[start..idx]);
            start = idx + ch.len_utf8();
        }
    }
    parts.push(&input[start..]);
    parts.into_iter()
}

fn unescape_quoted(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    out
}
